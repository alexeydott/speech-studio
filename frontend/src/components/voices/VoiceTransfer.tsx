import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Headphones, Languages, Loader2, Save, X } from "lucide-react";
import samples from "../../data/voiceTransferSamples.json";
import { named } from "../../lib/a11y";
import { api, ApiError, JobCancelledError, type TransferAction, type TransferSound, type TransferMode, type TransferReference, type TransferResult, type VoiceEntry } from "../../lib/api";
import { useEscapeLayer } from "../../lib/escape";
import i18n from "../../lib/i18n";
import { openSettings } from "../../lib/settingsNav";
import { playSfx } from "../../lib/sfx";
import { useStore } from "../../store";
import { errorText, prettyVoice, voiceLabel } from "../../lib/voices";
import Hint, { Tip } from "../Hint";
import TransferDialog from "./TransferDialog";
import VoiceTransferArticle from "../shell/VoiceTransferArticle";
import { dropTransferDraft, readTransferDraft, transferKey, writeTransferDraft } from "./transferDraft";

const qwenBase = "qwen3-tts", qwenStress = "qwen3-tts-ru";
function example(lang: string) { return Object.hasOwn(samples, lang) ? samples[lang as keyof typeof samples] : ""; }

const field = "w-full bg-[var(--color-surface-2)] border border-[var(--color-border)] rounded-md px-2.5 py-1.5 text-[13px] focus:border-[var(--color-accent)] focus:outline-none disabled:opacity-60";
const secondary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[var(--color-border)] text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40";
const primary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-[var(--color-accent)] text-[var(--color-on-accent)] text-[12px] font-semibold disabled:opacity-40";

function shuffled(takes: TransferResult[]) {
  const order = [...takes];
  for (let i = order.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [order[i], order[j]] = [order[j], order[i]];
  }
  return order;
}

function takeLetter(index: number): string {
  return (index < 26 ? "" : takeLetter(Math.floor(index / 26) - 1)) + String.fromCharCode(65 + index % 26);
}

function pauseOnUnmount(audio: HTMLAudioElement | null) {
  if (audio) return () => { if (!audio.paused) audio.pause(); };
}

function playOne(event: React.SyntheticEvent<HTMLElement>) {
  for (const audio of event.currentTarget.querySelectorAll("audio")) {
    if (audio !== event.target && !audio.paused) audio.pause();
  }
}

function suggestedName(voice: string, lang: string) {
  const base = Array.from(voice).slice(0, 45).join("").trimEnd();
  return `${base} ${lang.toUpperCase()}`;
}

type ReviewedText = { action: TransferAction; input: string; identity: string };

type Props = { source: VoiceEntry; onClose: () => void; onKept: (name: string) => void };

export default function VoiceTransfer(props: Props) {
  const sessionKey = transferKey(props.source);
  // Do not dismiss this layer when closing a native select.
  useEscapeLayer(() => {});
  return <TransferDialog sessionKey={sessionKey}><TransferSession key={sessionKey} {...props} /></TransferDialog>;
}

function cancelAbandonedJob(id: string) {
  void api.cancelJob(id).catch((e: unknown) => {
    useStore.getState().pushActivity(i18n.t("jobs.cancelFailed", { id, error: errorText(e) }), "error");
  });
}

function TransferSession({ source, onClose, onKept }: Props) {
  const { t, i18n } = useTranslation();
  const label = voiceLabel(source);
  const display = new Intl.DisplayNames([i18n.resolvedLanguage ?? i18n.language], { type: "language" });
  const sourceKey = transferKey(source);
  const [saved, setSaved] = useState(() => readTransferDraft(sourceKey));
  const [showGuide, setShowGuide] = useState(false);
  const [askReset, setAskReset] = useState(false);
  const [lang, setLang] = useState<string>(() =>
    saved && saved.lang !== source.card.lang
      ? saved.lang : source.card.lang === "zh" ? "en" : "zh");
  const [texts, setTexts] = useState<Record<string, string>>(() => saved?.texts ?? {});
  const text = texts[lang] ?? example(lang);
  const [name, setName] = useState(() => saved?.name ?? suggestedName(label, lang));
  const [clip, setClip] = useState<TransferReference | null>(null);
  const [manualEngine, setManualEngine] = useState<string | null>(saved?.manualEngine ?? null);
  const available = clip?.engines.filter(e => !e.unavailable && (!e.languages.length || e.languages.includes(lang))) ?? [];
  const engineId = manualEngine ?? (lang === "ru" && available.some(e => e.id === qwenStress) ? qwenStress : available.find(e => e.id === qwenBase)?.id ?? available[0]?.id ?? qwenBase);
  const engine = clip?.engines.find(e => e.id === engineId);
  const engineName = (id: string, name: string) => id === qwenStress ? t("voices.transferRussian") : name;
  const languages = [...new Set([...Object.keys(samples), ...(clip?.engines.flatMap(e => e.languages) ?? [])])];
  const supported = !!engine && (!engine.languages.length || engine.languages.includes(lang));
  const [bounds, setBounds] = useState({ start: "", end: "" });
  const [transcript, setTranscript] = useState("");
  const [takes, setTakes] = useState<TransferResult[]>([]);
  const [blind, setBlind] = useState<TransferResult[] | null>(null);
  const [pick, setPick] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [selected, setSelected] = useState("");
  const [failedAudio, setFailedAudio] = useState<Set<string>>(() => new Set());
  const [fresh, setFresh] = useState(false);
  const [group, setGroup] = useState(saved?.group ?? true);
  const [variant, setVariant] = useState(saved?.variant ?? display.of(lang) ?? lang);
  const [retry, setRetry] = useState(0);
  const [recovery, setRecovery] = useState<"source" | "samples" | null>(null);
  const current = takes.find(take => take.id === selected);
  const start = Number(bounds.start), end = Number(bounds.end);
  const changed = !!clip && (!bounds.start || !bounds.end || start !== clip.start || end !== clip.end);
  const limit = engine?.max_reference_secs ?? clip?.limit ?? 12;
  const tooLong = !!clip && clip.end - clip.start > limit + 1e-8;
  const canCut = !!clip && !!bounds.start && !!bounds.end && start >= 0 && end <= clip.duration &&
    end - start >= 0.5 - 1e-8 && end - start <= limit + 1e-8;
  const ready = !!clip && !!engine && supported && !engine.unavailable && !tooLong && !changed && !!text.trim() && Array.from(text.trim()).length <= engine.max_chars;
  const inFlight = useRef(false);
  const number = (value: number, digits = 1) => value.toLocaleString(i18n.resolvedLanguage ?? i18n.language, { maximumFractionDigits: digits });
  const reset = () => {
    setDraft(""); setConfirm(null);
    setTakes([]); setSelected(""); setBlind(null); setPick(""); setFresh(false);
    setFailedAudio(new Set()); setStatus(""); setError(null);
  };
  const [draft, setDraft] = useState("");
  const [confirm, setConfirm] = useState<ReviewedText | null>(null);
  const assistant = clip?.assistant;
  const helperReady = !!assistant && (assistant.ready ?? !assistant.external);
  const [assisting, setAssisting] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    if (!assisting) return;
    const start = Date.now();
    const timer = setInterval(() => setElapsed(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => clearInterval(timer);
  }, [assisting]);
  const [busy, setBusy] = useState<"generate" | "save" | "cut" | null>(null);
  const [jobId, setJobId] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const [status, setStatus] = useState("");
  const [error, setError] = useState<{ detail: string; missingModel?: boolean } | null>(null);
  const active = useRef(true);
  const ownedJob = useRef<string | null>(null);
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      if (ownedJob.current) cancelAbandonedJob(ownedJob.current);
    };
  }, []);
  useLayoutEffect(() => {
    writeTransferDraft(sourceKey, { lang, texts, name, group, variant, manualEngine,
      reviewed: clip ? { range: clip, bounds, transcript, takes, selected, fresh } : saved?.reviewed });
  }, [sourceKey, lang, texts, name, group, variant, manualEngine, clip, bounds, transcript, takes, selected, fresh, saved]);
  useEffect(() => {
    const controller = new AbortController();
    const previous = saved?.reviewed;
    const range = previous && { start: previous.range.start, end: previous.range.end };
    api.voiceTransferReference(source.name, source.audio_revision, range, range ? undefined : saved?.manualEngine ?? (saved?.lang === "ru" ? qwenStress : undefined)).then(async next => {
      if (controller.signal.aborted) return;
      if (previous && next.origin_revision && next.origin_revision === previous.range.origin_revision &&
        await api.voiceTransferSampleExists(previous.range.id, controller.signal)) {
        const live = await Promise.all(previous.takes.map(take => api.voiceTransferSampleExists(take.id, controller.signal)));
        if (controller.signal.aborted) return;
        next = { ...next, id: previous.range.id };
        const valid = previous.takes.filter((_, i) => live[i]);
        setTakes(valid); setSelected(valid.some(take => take.id === previous.selected) ? previous.selected : "");
        setFresh(previous.fresh); setBounds(previous.bounds); setTranscript(previous.transcript);
        if (valid.length !== previous.takes.length) setRecovery("samples");
      } else {
        if (controller.signal.aborted) return;
        setBounds({start: String(next.start), end: String(next.end)});
        setTranscript(next.transcript ?? "");
        if (previous) setRecovery("source");
      }
      setClip(next);
    }).catch(e => { if (!controller.signal.aborted) setError({ detail: errorText(e) }); });
    return () => controller.abort();
  }, [source.name, source.audio_revision, saved, retry]);

  const cut = async () => {
    if (!clip || !canCut || inFlight.current) return;
    inFlight.current = true; setBusy("cut");
    try {
      const next = await api.voiceTransferReference(source.name, clip.audio_revision, { start, end }, engineId);
      if (!active.current) return;
      reset(); setRecovery(null); setClip(next); setBounds({ start: String(next.start), end: String(next.end) }); setTranscript(next.transcript ?? "");
    } catch (e) { if (active.current) setError({ detail: errorText(e) }); }
    finally { inFlight.current = false; if (active.current) setBusy(null); }
  };

  const startOver = () => {
    if (inFlight.current) return;
    dropTransferDraft(sourceKey); setSaved(undefined); setClip(null); setAskReset(false); setRecovery(null);
    const initial = source.card.lang === "zh" ? "en" : "zh";
    setLang(initial); setTexts({}); setName(suggestedName(label, initial)); setManualEngine(null);
    setGroup(true); setVariant(display.of(initial) ?? initial); setTranscript(""); setBounds({start:"",end:""}); reset(); setRetry(n => n + 1);
  };

  const changeLang = (next: string) => {
    setLang(next);
    if (name === suggestedName(label, lang)) setName(suggestedName(label, next));
    setVariant(display.of(next) ?? next);
    reset();
  };

  const generate = async (mode: TransferMode, action?: TransferAction, reviewed?: ReviewedText) => {
    if (!clip || !engine || changed || !supported || inFlight.current || (!action && !ready) ||
      (mode === "with_transcript" && !transcript.trim()) || (!action && mode === "audio_only" && engine.requires_text) ||
      (action === "phrase" && (!text.trim() || Array.from(text.trim()).length > engine.max_chars))) return;
    if (action && (!helperReady || !assistant)) return;
    if (action && assistant?.external) {
      const input = (action === "draft" ? transcript : text).trim();
      const identity = JSON.stringify([action, input, clip.id, assistant.revision, source.name, lang, engineId]);
      if (reviewed?.identity !== identity) { setConfirm({ action, input, identity }); return; }
    }
    setConfirm(null);
    if (action) { setDraft(""); setElapsed(0); setAssisting(true); }
    inFlight.current = true;
    setBusy("generate");
    setStatus("");
    setError(null);
    const kind = "voice_transfer";
    const jobLabel = t("jobs.kind.voice_transfer");
    let admitted: string | null = null;
    const publishProgress = (stage: string, msg: string, pct: number | null = null, running = false) => {
      const store = useStore.getState();
      const current = store.progress;
      if (admitted && (current.jobId === admitted || !current.stage || current.stage === "done" ||
        current.stage === "error" || (active.current && running))) store.setProgress(stage, msg, pct, admitted);
    };
    const finishProgress = (stage: "done" | "error", msg: string) => {
      const store = useStore.getState();
      if (admitted && store.progress.jobId === admitted) store.setProgress(stage, msg, null, admitted);
      else if (admitted || !active.current || stage === "error") store.pushActivity(msg, stage);
    };
    try {
      const { job_id } = await api.voiceTransfer(source.name, lang, action === "draft" ? "" : text.trim(), { engine: engineId, reference_id: clip.id, reference_mode: mode, reference_text: mode === "with_transcript" ? transcript.trim() : undefined, seed: action || fresh ? undefined : takes[0]?.seed, action, assistant_revision: action ? assistant?.revision : undefined, confirm_send: action ? assistant?.external : undefined });
      admitted = job_id;
      ownedJob.current = job_id;
      publishProgress(kind, "");
      if (active.current) setJobId(job_id);
      else cancelAbandonedJob(job_id);
      const result = (await api.watchJob(job_id, (event) => {
        if (event.type === "progress" || event.type === "running" || event.type === "queued") {
          publishProgress(event.stage || kind, event.msg || "", event.pct ?? null, event.type !== "queued");
          if (active.current && event.msg) setStatus(event.msg);
        }
      })) as TransferResult | { draft: string };
      finishProgress("done", t("bridge.jobDone", { kind: jobLabel }));
      if (!active.current) return;
      playSfx("success");
      if ("draft" in result) setDraft(result.draft);
      else { setTakes(previous => [result, ...previous]); setFresh(false); }
    } catch (e) {
      if (e instanceof JobCancelledError) {
        const cancelled = t("jobs.cancelledKind", { kind: jobLabel });
        finishProgress("done", cancelled);
        if (!active.current) return;
        setStatus(cancelled);
      } else {
        const detail = e instanceof Error ? e.message : String(e);
        finishProgress("error", t("bridge.jobFailed", { kind: jobLabel, error: detail }));
        if (!active.current) return;
        playSfx("error");
        setStatus("");
        setError({ detail: errorText(e), missingModel: e instanceof ApiError && e.code === "transfer_model_missing" });
      }
    } finally {
      inFlight.current = false;
      ownedJob.current = null;
      if (active.current) {
        setAssisting(false);
        setJobId(null);
        setStopping(false);
        setBusy(null);
      }
    }
  };

  const stop = async () => {
    if (!jobId || stopping) return;
    setStopping(true);
    try {
      await api.cancelJob(jobId);
    } catch (e) {
      setError({ detail: errorText(e) });
      setStopping(false);
    }
  };

  const save = async () => {
    if (!current || inFlight.current || changed || failedAudio.has(current.id)) return;
    inFlight.current = true;
    setBusy("save");
    setError(null);
    try {
      const { voice } = await api.voiceTransferKeep(current.id, name.trim(), group ? variant.trim() : undefined);
      if (active.current) {
        dropTransferDraft(sourceKey);
        onKept(voice.name);
      }
    } catch (e) {
      setError({ detail: errorText(e) });
    } finally {
      inFlight.current = false;
      if (active.current) setBusy(null);
    }
  };

  const takeTitle = (take: TransferResult) => <>{engineName(take.engine, clip?.engines.find(e => e.id === take.engine)?.name ?? take.engine)} · {t(take.reference_mode === "with_transcript" ? "voices.transferWithText" : "voices.transferAudioOnly")} · {t("speech.seed")} {number(take.seed)}</>;
  const describe = (sound: TransferSound) => t("voices.transferSound", {
    seconds: number(sound.seconds), quiet: number(sound.quiet_ms / 1000, 2), pitch: sound.pitch ? t("voices.transferPitch", {
      hz: number(sound.pitch.median_hz), span: number(sound.pitch.span_st), coverage: number(sound.pitch.coverage * 100, 0),
    }) : t("voices.transferNoPitch"),
  });
  const measurements = (take: TransferResult) => <>
    <p className="text-[var(--color-muted)]">{take.metrics?.sample && describe(take.metrics.sample)}{" "}
      {take.metrics?.similarity == null ? t("voices.transferNoScore") : t("voices.transferScore", { score: number(take.metrics.similarity, 3) })}</p>
    {take.engine === qwenStress && <p className="break-words"><strong>{t("voices.transferPayload")}</strong> · <span lang="ru">{take.engine_text}</span></p>}
    {take.metrics?.error && <p className="text-[var(--color-warn)]">{take.metrics.error}</p>}
  </>;

  const comparisonNotes = (items: TransferResult[]) => {
    if (items.length < 2) return null;
    const stamps = items.map(take => take.config_revision).filter((stamp): stamp is string => !!stamp);
    const different = new Set(stamps).size > 1 || new Set(items.map(take => take.engine)).size > 1;
    return <>
      {new Set(items.map(take => take.seed)).size > 1 && <p role="status">{t("voices.transferDifferentSeeds")}</p>}
      {different ? <p role="status">{t("voices.transferConfigDifferent")}</p> :
        stamps.length !== items.length && <p role="status">{t("voices.transferConfigUnknown")}</p>}
    </>;
  };

  const player = (id: string, title: string, preload: "none" | "metadata") => <div>
    <audio ref={pauseOnUnmount} controls preload={preload} src={api.voiceTransferSampleUrl(id)} aria-label={title}
      onError={() => {
        setFailedAudio(previous => previous.has(id) ? previous : new Set([...previous, id]));
        if (pick === id) setPick("");
        if (selected === id) setSelected("");
      }}
      onCanPlay={() => setFailedAudio(previous => {
        if (!previous.has(id)) return previous;
        const next = new Set(previous); next.delete(id); return next;
      })}
      className="block h-9 w-full" />
    {failedAudio.has(id) && <p role="alert" className="text-[var(--color-warn)]">{t("voices.transferPlaybackError")}{" "}
      <button type="button" className="underline" onClick={e => e.currentTarget.closest("div")?.querySelector("audio")?.load()}>{t("voices.transferRetry")}</button></p>}
  </div>;

  if (blind && clip) {
    return (
      <div onPlay={playOne}>
          <div className="flex items-center justify-between gap-2">
            <h2 id="voice-transfer-title" className="flex items-center gap-2 font-semibold text-base"><Headphones size={18} />{t("voices.transferBlind")}</h2>
            <button type="button" data-transfer-close onClick={() => setBlind(null)} {...named(t("a11y.close"))} className="p-1"><X size={16} /></button>
          </div>
          <p>{t("voices.transferBlindHint")}</p>
          <div className="space-y-2 border-b border-[var(--color-border)] pb-3">
            <strong>{t("voices.transferBlindSource")} · {label}</strong>
            {player(clip.id, t("voices.transferBlindSource"), "none")}
          </div>
          {revealed && comparisonNotes(blind)}
          {revealed && blind[0]?.metrics?.reference && <p>{describe(blind[0].metrics.reference)}</p>}
          <blockquote lang={lang} className="text-sm break-words">{text.trim()}</blockquote>
          {blind.map((take, index) => {
            const title = t("voices.transferBlindTake", { letter: takeLetter(index) });
            return <div key={take.id} className="space-y-2">
              <label className="flex gap-2 items-center font-semibold cursor-pointer">
                <input type="radio" name="blind-take" checked={pick === take.id} disabled={failedAudio.has(take.id)} onChange={() => setPick(take.id)} />
                {title}
              </label>
              {player(take.id, title, "none")}
              {revealed && <div className="space-y-1"><p>{takeTitle(take)}</p>{measurements(take)}</div>}
            </div>;
          })}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <button type="button" className={secondary} aria-expanded={revealed} onClick={() => setRevealed(!revealed)}>
              {t(revealed ? "voices.transferBlindHide" : "voices.transferBlindShow")}
            </button>
            <button type="button" className={primary} disabled={!pick || failedAudio.has(clip.id) || failedAudio.has(pick)} onClick={() => { setSelected(pick); setBlind(null); }}>
              {t("voices.transferBlindChoose")}
            </button>
          </div>
      </div>
    );
  }

  return (
    <div className="space-y-4" onPlay={playOne}>
        <div className="flex items-center justify-between gap-3">
          <h2 id="voice-transfer-title" className="flex items-center gap-2 font-semibold"><Languages size={17} className="text-[var(--color-accent)]" />{t("voices.transfer")}</h2>
          <button type="button" onClick={onClose} disabled={!!busy} {...named(t("a11y.close"))} className="p-1 text-[var(--color-muted)] hover:text-[var(--color-text)] disabled:opacity-40"><X size={16} /></button>
        </div>
        <p className="text-[12px] text-[var(--color-muted)]">{t("voices.transferHint", { name: label })}</p>
        <div className="flex flex-wrap gap-2 items-center text-xs">
          <button type="button" className={secondary} aria-expanded={showGuide} onClick={() => setShowGuide(v => !v)}>{t("voices.transferGuide")}</button>
          {!askReset ? <button type="button" className={secondary} disabled={!!busy || !clip} onClick={() => setAskReset(true)}>{t("voices.transferReset")}</button> : <><span>{t("voices.transferResetHint")}</span><button type="button" className={primary} disabled={!!busy} onClick={startOver}>{t("voices.transferReset")}</button><button type="button" className={secondary} onClick={() => setAskReset(false)}>{t("jobs.cancel")}</button></>}
        </div>
        {showGuide && <VoiceTransferArticle />}
        {!clip && !error && <p role="status">{t("voices.transferWorking")}</p>}
        {!clip && error && <button className={secondary} onClick={() => {setError(null); setRetry(n => n + 1);}}>{t("voices.transferRetry")}</button>}
        {clip && <div className="space-y-2">
          {player(clip.id, t("voices.transferBlindSource"), "metadata")}
          <details className="space-y-2 text-xs">
            <summary className="cursor-pointer">{t("voices.transferBounds", { limit: number(limit), duration: number(clip.duration, 3) })}</summary>
            <div className="flex flex-wrap items-end gap-2">
              {(["start", "end"] as const).map(edge => <label key={edge} className="w-28 space-y-1">
                <span>{t(edge === "start" ? "voices.trimStart" : "voices.trimEnd", { s: number(Number(bounds[edge]), 3) })}</span>
                <input type="number" min={0} max={clip.duration} step="any" value={bounds[edge]} disabled={!!busy} className={field}
                  onChange={e => setBounds({ ...bounds, [edge]: e.target.value })} />
              </label>)}
              <button type="button" disabled={!!busy || !changed || !canCut} className={secondary} onClick={() => void cut()}>{t("voices.transferCut")}</button>
              {changed && <button type="button" className={secondary} disabled={!!busy} onClick={() => setBounds({ start: String(clip.start), end: String(clip.end) })}>{t("jobs.cancel")}</button>}
            </div>
          </details>
          {tooLong && <p role="alert" className="text-xs text-[var(--color-warn)]">{t("voices.transferShorten", { seconds: number(limit) })}</p>}
          {changed && <p role="status" className="text-xs">{t("voices.transferPending")}</p>}
          <label className="block space-y-1 text-xs"><span>{t("voices.transferSource")} <Hint text={t("voices.transferSourceHint")} /></span>
            <textarea lang={source.card.lang || undefined} value={transcript} rows={2} disabled={!!busy} className={field}
              onChange={e => { setTranscript(e.target.value); reset(); }} /></label>
        </div>}
        {clip && <label className="block space-y-1 text-xs">
          <span>{t("speech.engine")} <Hint text={t("voices.transferEngineHint")} /></span>
          <select className={field} value={engineId} disabled={!!busy} onChange={e => {setManualEngine(e.target.value); setError(null); setConfirm(null); setDraft("");}}>
            {clip.engines.map(e => <option key={e.id} value={e.id}>{engineName(e.id, e.name)}</option>)}
          </select>
        </label>}
        {engine?.unavailable ? <p role="alert" className="text-xs text-[var(--color-warn)]">{engine.unavailable}</p> : clip && !supported && <p role="alert" className="text-xs text-[var(--color-warn)]">{t("voices.transferUnsupported")}</p>}
        <label className="block space-y-1 text-[12px] text-[var(--color-muted)]">
          <span>{t("voices.transferLanguage")} <Hint text={t("voices.transferLanguageHint")} /></span>
          <select value={lang} onChange={(e) => changeLang(e.target.value)} disabled={!!busy || !clip} className={field}>
            {languages.filter((code) => code !== source.card.lang).map((code) => <option key={code} value={code} disabled={engineId !== qwenStress && !!engine?.languages.length && !engine.languages.includes(code)}>{display.of(code) ?? code}</option>)}
          </select>
        </label>
        <label className="block space-y-1 text-[12px] text-[var(--color-muted)]">
          <span>{t("voices.transferText")} <Hint text={t("voices.transferTextHint")} /></span>
          <textarea lang={lang} value={text} rows={3} maxLength={engine?.max_chars ?? 240} disabled={!!busy || !clip} className={`${field} resize-y`} onChange={(e) => { const value = e.target.value; setTexts(cur => ({ ...cur, [lang]: value })); reset(); }} />
        </label>
        {assistant && <details className="space-y-2 text-xs">
            <summary className="cursor-pointer break-words">{t("voices.transferHelper", { name: assistant.label })}</summary>
            {!helperReady && <p role="status">{assistant.unavailable_reason || t("voices.transferHelperUnavailable")}</p>}
            <div className="flex flex-wrap gap-2">
              <Tip text={t("voices.transferDraftHint")}>
                <button type="button" disabled={!helperReady || !!busy || changed || !supported || !transcript.trim()} className={secondary}
                  onClick={() => void generate("with_transcript", "draft")}>{t("voices.transferDraft")}</button>
              </Tip>
              <Tip text={t("voices.transferPhraseHint")}>
                <button type="button" disabled={!helperReady || !!busy || changed || !supported || !engine || Array.from(text.trim()).length > engine.max_chars || !text.trim()} className={secondary}
                  onClick={() => void generate("audio_only", "phrase")}>{t("voices.transferPhrase")}</button>
              </Tip>
            </div>
            {helperReady && confirm && <div className="space-y-2 rounded-md bg-[var(--color-surface-2)] p-3">
              <p>{t("voices.transferPrivacy", { name: assistant.label })}</p>
              <p className="whitespace-pre-wrap break-words">{confirm.input}</p>
              <button type="button" disabled={!!busy} className={primary} onClick={() => void generate(confirm.action === "draft" ? "with_transcript" : "audio_only", confirm.action, confirm)}>{t("voices.transferAllow")}</button>
              <button type="button" className={secondary} onClick={() => setConfirm(null)}>{t("jobs.cancel")}</button>
            </div>}
            {draft && <div className="space-y-2 rounded-md bg-[var(--color-surface-2)] p-3">
              <p lang={lang}>{draft}</p>
              <button type="button" disabled={!!busy || changed || draft === text.trim()} className={secondary} onClick={() => { setTexts(cur => ({ ...cur, [lang]: draft })); reset(); }}>{t("voices.transferApply")}</button>
            </div>}
          </details>}
        {engineId === qwenStress && <p className="text-xs text-[var(--color-muted)]">{t(clip?.ruaccent ? "voices.transferAutoStress" : "voices.transferManualStress")}</p>}
        {engine?.requires_text && <p className="text-xs">{t("voices.transferModeRequired")}</p>}
        {assisting && <div className="flex flex-wrap items-center gap-2 rounded-md bg-[var(--color-surface-2)] p-3 text-xs">
            <Loader2 aria-hidden className="animate-spin shrink-0" size={16} />
            <span role="status" className="flex-1">{stopping ? t("jobs.cancelling") : status || t("voices.transferAssistantStarting")}</span>
            <span className="tabular-nums">{t("voices.transferElapsed", { seconds: number(elapsed, 0) })}</span>
            {jobId && <button type="button" className={secondary} disabled={stopping} onClick={() => void stop()}>{t("jobs.cancel")}</button>}
          </div>}
        <div className="flex flex-wrap items-center gap-2">
          <Tip text={t("voices.transferWithTextHint")}><button type="button" onClick={() => void generate("with_transcript")} disabled={!!busy || !ready || !transcript.trim() || (!!clip && failedAudio.has(clip.id))} className={primary}>{t("voices.transferWithText")}</button></Tip>
          <Tip text={t("voices.transferAudioOnlyHint")}><button type="button" onClick={() => void generate("audio_only")} disabled={!!busy || !ready || !!engine?.requires_text || (!!clip && failedAudio.has(clip.id))} className={secondary}>{t("voices.transferAudioOnly")}</button></Tip>
          {!assisting && jobId && <button type="button" onClick={() => void stop()} disabled={stopping} className={secondary}>{t(stopping ? "jobs.cancelling" : "jobs.cancel")}</button>}
          {takes.length > 0 && <label className="flex items-center gap-2 text-xs"><input type="checkbox" checked={fresh} onChange={e => setFresh(e.target.checked)} disabled={!!busy} />{t("voices.transferFresh")} <Hint text={t("voices.transferSeedHint")} /></label>}
          <span role="status" className="text-xs text-[var(--color-muted)]">{stopping ? t("jobs.cancelling") : status || (busy === "generate" ? t("voices.transferWorking") : "")}</span>
        </div>
        <Tip text={t("voices.transferBlindHint")}><button type="button" data-transfer-compare className={secondary} disabled={!!busy || changed || !takes.length}
          onClick={() => { setPick(""); setRevealed(false); setBlind(shuffled(takes)); }}><Headphones size={15} />{t("voices.transferBlind")}</button></Tip>
        {takes.length > 0 && clip && <div className="space-y-3 border-t border-[var(--color-border)] pt-3 text-xs">
          <details className="space-y-3" open={!!current}>
            <summary className="cursor-pointer font-medium">{t("voices.transferBlindShow")} · {number(takes.length)}</summary>
            {comparisonNotes(takes)}
            {takes.map(take => <div key={take.id} className="space-y-1">
              <label className="flex items-center gap-2 font-medium"><input type="radio" name="transfer-take" checked={selected === take.id}
                onChange={() => setSelected(take.id)} disabled={!!busy || failedAudio.has(take.id)} />{takeTitle(take)}</label>
              {player(take.id, t("voices.transferPreview"), "metadata")}{measurements(take)}
            </div>)}
          </details>
          <label className="block space-y-1"><span>{t("voices.designName")}</span>
            <input value={name} onChange={e => setName(e.target.value)} maxLength={48} disabled={!!busy} className={field} /></label>
          <label className="flex items-center gap-2"><input type="checkbox" checked={group} disabled={!!busy} onChange={e => setGroup(e.target.checked)} />
            {t("voices.transferGroup", { name: prettyVoice(clip.base) })}</label>
          {group && <label className="block space-y-1"><span>{t("voices.variantName")}</span><input value={variant} onChange={e => setVariant(e.target.value)} maxLength={32} disabled={!!busy} className={field}/></label>}
          <button type="button" onClick={() => void save()} disabled={!!busy || changed || !current || failedAudio.has(current.id) || !name.trim() || (group && !variant.trim())} className={primary}>
            {busy === "save" ? <Loader2 size={14} className="animate-spin" /> : <Save size={14} />}{t("voices.designKeep")}
          </button>
        </div>}
        {recovery && <p role="status">{t(recovery === "source" ? "voices.transferSourceChanged" : "voices.transferSamplesExpired")}</p>}
        {error && (
          <div className="space-y-2">
            <p role="alert" className="text-[12px] text-[var(--color-warn)] break-words">{error.detail}</p>
            {error.missingModel && <button type="button" onClick={() => { onClose(); openSettings("models"); }} className={secondary}>{t("prefs.sections.models")}</button>}
          </div>
        )}
    </div>
  );
}
