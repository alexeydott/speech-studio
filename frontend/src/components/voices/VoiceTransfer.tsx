import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Headphones, HelpCircle, Languages, Loader2, Save, X } from "lucide-react";
import samples from "../../data/voiceTransferSamples.json";
import { named } from "../../lib/a11y";
import { api, ApiError, JobCancelledError, type TransferAction, type TransferMode, type TransferReference, type TransferResult, type TransferSound, type VoiceEntry } from "../../lib/api";
import { useEscapeLayer } from "../../lib/escape";
import { openHelp, openSettings } from "../../lib/settingsNav";
import TransferDialog from "./TransferDialog";
import { dropTransferDraft, readTransferDraft, restoreTransfer, transferKey, writeTransferDraft } from "./transferDraft";
import { playSfx } from "../../lib/sfx";
import { useStore } from "../../store";
import Hint, { Tip } from "../Hint";
import { errorText, prettyVoice, voiceLabel } from "../../lib/voices";

const field = "w-full bg-[var(--color-surface-2)] border border-[var(--color-border)] rounded-md px-2.5 py-1.5 text-[13px] focus:border-[var(--color-accent)] focus:outline-none disabled:opacity-60";
const secondary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[var(--color-border)] text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40";
const primary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-[var(--color-accent)] text-[var(--color-on-accent)] text-[12px] font-semibold disabled:opacity-40";

const qwenStress = "qwen3-tts-ru";
const qwenBase = "qwen3-tts";
// Decimal seconds from the range fields can miss an exact boundary after subtraction.
const rangeEpsilon = 1e-8;
type ReviewedText = { action: TransferAction; input: string; identity: string };


function example(lang: string) {
  return Object.hasOwn(samples, lang) ? samples[lang as keyof typeof samples] : "";
}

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
  const base = Array.from(voice.replace(/[<>:"/\\|?*]/g, " ")).slice(0, 47 - lang.length).join("").trimEnd();
  return `${base} ${lang.toUpperCase()}`;
}

export default function VoiceTransfer({ source, onClose, onKept, onModels }: { source: VoiceEntry; onClose: () => void; onKept: (name: string) => void; onModels?: () => void }) {
  const { t, i18n } = useTranslation();
  const label = voiceLabel(source);
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const display = new Intl.DisplayNames([locale], { type: "language" });
  const sourceKey = transferKey(source);
  const [saved] = useState(() => readTransferDraft(sourceKey));
  const [resetVersion, setResetVersion] = useState(0);
  const [retry, setRetry] = useState(0);
  const [recheck, setRecheck] = useState<{ draft: ReturnType<typeof readTransferDraft> } | null>(null);
  const [askReset, setAskReset] = useState(false);
  const [trimmed, setTrimmed] = useState(false);
  const persist = useRef(true);
  const alive = useRef(true);
  const ownedJob = useRef<string | null>(null);
  const [lang, setLang] = useState(() => {
    if (saved) return saved.lang;
    const preferred = locale.split("-")[0];
    if (preferred !== source.card.lang && Object.hasOwn(samples, preferred)) return preferred;
    return source.card.lang === "en" ? "zh" : "en";
  });
  const [initialLang] = useState(lang);
  const [texts, setTexts] = useState<Record<string, string>>(() => saved?.texts ?? {});
  const text = texts[lang] ?? example(lang);
  const [name, setName] = useState(() => saved?.name ?? suggestedName(label, lang));
  const [clip, setClip] = useState<TransferReference | null>(null);
  const [bounds, setBounds] = useState({ start: "", end: "" });
  const [transcript, setTranscript] = useState("");
  const [manualEngine, setManualEngine] = useState<string | null>(saved?.manualEngine ?? null);
  const available = clip?.engines.filter(e => !e.unavailable && (!e.languages.length || e.languages.includes(lang))) ?? [];
  const engineId = manualEngine ?? (
    lang === "ru" && available.some(e => e.id === qwenStress) ? qwenStress :
      available.find(e => e.id === qwenBase)?.id ?? available[0]?.id ?? qwenBase
  );
  const engineName = (id: string, name: string) => id === qwenStress ? t("voices.transferRussian") : name;
  const [takes, setTakes] = useState<TransferResult[]>([]);
  const [blind, setBlind] = useState<TransferResult[] | null>(null);
  const [pick, setPick] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [failedAudio, setFailedAudio] = useState<Set<string>>(() => new Set());
  const [selected, setSelected] = useState("");
  const [group, setGroup] = useState(saved?.group ?? true);
  const [variant, setVariant] = useState(saved?.variant ?? display.of(lang) ?? lang);
  const [fresh, setFresh] = useState(false);
  const [draft, setDraft] = useState("");
  const [confirm, setConfirm] = useState<ReviewedText | null>(null);
  // Older backends cannot promise a single recipient for an external helper request.
  const helperReady = clip && (clip.assistant.ready ?? !clip.assistant.external);
  const [busy, setBusy] = useState<"generate" | "save" | "cut" | null>(null);
  const inFlight = useRef(false);
  const [assisting, setAssisting] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    if (!assisting) return;
    const start = Date.now();
    const timer = setInterval(() => setElapsed(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => clearInterval(timer);
  }, [assisting]);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      const id = ownedJob.current;
      if (id) void api.cancelJob(id).catch(() => { /* already terminal */ });
    };
  }, []);
  const openModels = () => {
    if (onModels) onModels();
    else { onClose(); openSettings("models"); }
  };
  const [jobId, setJobId] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const [status, setStatus] = useState("");
  const [recovery, setRecovery] = useState<"source" | "samples" | null>(null);
  const [error, setError] = useState<{ detail: string; missingModel?: boolean } | null>(null);
  const engine = clip?.engines.find(e => e.id === engineId);
  const languages = [...new Set([...Object.keys(samples), ...(clip?.engines.flatMap(e => e.languages) ?? [])])];
  const supported = !!engine && (!engine.languages.length || engine.languages.includes(lang));
  const fits = !!engine && Array.from(text.trim()).length <= engine.max_chars;
  const start = Number(bounds.start);
  const end = Number(bounds.end);
  const changed = !!clip && (bounds.start === "" || bounds.end === "" || start !== clip.start || end !== clip.end);
  const limit = engine?.max_reference_secs ?? clip?.limit ?? 12;
  const tooLong = !!clip && clip.end - clip.start > limit + rangeEpsilon;
  const canCut = !!clip && !!bounds.start && !!bounds.end && start >= 0 && end <= clip.duration && end - start >= 0.5 - rangeEpsilon && end - start <= limit + rangeEpsilon;
  const ready = !busy && !tooLong && !changed && !!text.trim() && supported && fits && !engine?.unavailable;
  const seed = fresh ? undefined : takes[0]?.seed;
  const current = takes.find(take => take.id === selected);
  const hasDraft = (!!saved && !resetVersion) || trimmed || changed || lang !== initialLang || !!manualEngine ||
    !!draft || Object.keys(texts).length > 0 || takes.length > 0 || (clip != null && transcript !== (clip.transcript ?? "")) ||
    !group || name !== suggestedName(label, lang) || variant !== (display.of(lang) ?? lang);
  useLayoutEffect(() => {
    if (!clip || !persist.current) return;
    if (!hasDraft) { dropTransferDraft(sourceKey); return; }
    const range = { id: clip.id, start: clip.start, end: clip.end,
      audio_revision: clip.audio_revision, origin_revision: clip.origin_revision };
    writeTransferDraft(sourceKey, { lang, texts, manualEngine, range, bounds, transcript, takes, selected,
      name, group, variant, fresh, draft });
  }, [sourceKey, clip, lang, texts, manualEngine, bounds, transcript, takes, selected, name, group, variant, fresh, draft, hasDraft]);
  const number = (value: number, digits = 1) => value.toLocaleString(locale, { maximumFractionDigits: digits });
  const describe = (sound: TransferSound) => t("voices.transferSound", {
    seconds: number(sound.seconds), quiet: number(sound.quiet_ms / 1000, 2), pitch: sound.pitch ? t("voices.transferPitch", {
      hz: number(sound.pitch.median_hz), span: number(sound.pitch.span_st), coverage: number(sound.pitch.coverage * 100, 0),
    }) : t("voices.transferNoPitch"),
  });
  const reset = () => {
    setDraft("");
    setConfirm(null);
    setTakes([]);
    setSelected("");
    setFresh(false);
    setStatus("");
    setError(null);
  };
  // Consume Escape so it cannot dismiss the voice library underneath the unsaved takes.
  useEscapeLayer(() => undefined);

  useEffect(() => {
    const controller = new AbortController();
    const restore = recheck ? recheck.draft : resetVersion ? undefined : saved;
    const timer = setTimeout(() => {
      const initialEngine = initialLang === "ru" ? qwenStress : undefined;
      restoreTransfer(source.name, source.audio_revision, initialEngine, restore, controller.signal).then(result => {
        if (controller.signal.aborted) return;
        persist.current = true;
        setClip(result.clip);
        if (restore && result.same) {
          setBounds(restore.bounds);
          setTranscript(restore.transcript);
          setTakes(result.takes);
          setSelected(result.takes.some(take => take.id === restore.selected) ? restore.selected : "");
          setFresh(restore.fresh);
          setDraft(restore.draft);
          if (result.takes.length !== restore.takes.length) setRecovery("samples");
        } else {
          setBounds({ start: String(result.clip.start), end: String(result.clip.end) });
          setTranscript(result.clip.transcript ?? "");
          if (restore) setRecovery("source");
        }
      }).catch((e: unknown) => { if (!controller.signal.aborted) setError({ detail: errorText(e) }); });
    }, 0);
    return () => { controller.abort(); clearTimeout(timer); };
  }, [source.name, source.audio_revision, initialLang, saved, resetVersion, retry, recheck]);

  const recheckSource = () => {
    if (busy || inFlight.current) return;
    // Do not parse translated backend errors or guess whether a transient failure means expiry.
    // Rescreen the current snapshot. Only show choices whose provenance and files still match.
    setRecheck({ draft: readTransferDraft(sourceKey) });
    setClip(null);
    setRecovery(null);
    reset();
  };

  const discard = () => {
    persist.current = false;
    dropTransferDraft(sourceKey);
    setClip(null);
    setAskReset(false);
    setRecheck(null);
    setTrimmed(false);
    setRecovery(null);
    setManualEngine(null);
    setBounds({ start: "", end: "" });
    setTranscript("");
    setTexts({});
    setName(suggestedName(label, lang));
    setVariant(display.of(lang) ?? lang);
    setGroup(true);
    reset();
    setResetVersion(n => n + 1);
  };

  const cut = async () => {
    if (busy || inFlight.current || !clip || !canCut) return;
    inFlight.current = true;
    setBusy("cut");
    try {
      const next = await api.voiceTransferReference(source.name, clip.audio_revision, { start, end }, engineId);
      if (!alive.current) return;
      reset();
      setClip(next);
      setTrimmed(true);
      setBounds({ start: String(next.start), end: String(next.end) });
      setTranscript(next.transcript ?? "");
      setRecovery(null);
    } catch (e) {
      if (alive.current) setError({ detail: errorText(e) });
    } finally {
      inFlight.current = false;
      if (alive.current) setBusy(null);
    }
  };

  const editText = (value: string) => {
    const next = { ...texts, [lang]: value };
    setTexts(next);
    reset();
  };

  const changeLang = (next: string) => {
    if (lang === next) return;
    setLang(next);
    setName(suggestedName(label, next));
    setVariant(display.of(next) ?? next);
    reset();
  };

  const generate = async (mode: TransferMode, action?: TransferAction, reviewed?: ReviewedText) => {
    if (!clip || busy || inFlight.current || changed || !supported || (!action && !ready) || (action === "phrase" && (!fits || !text.trim())) || (mode === "with_transcript" && !transcript.trim())) return;
    if (action && !helperReady) return;
    if (action && clip.assistant.external) {
      const input = (action === "draft" ? transcript : text).trim();
      const identity = JSON.stringify([action, input, clip.id, clip.assistant.revision, source.name, lang, engineId]);
      if (reviewed?.identity !== identity) {
        setConfirm({ action, input, identity });
        return;
      }
    }
    setConfirm(null);
    inFlight.current = true;
    if (action) {
      setDraft("");
      setAssisting(true);
      setElapsed(0);
    }
    setBusy("generate");
    setStatus("");
    setError(null);
    const kind = "voice_transfer";
    const jobLabel = t("jobs.kind.voice_transfer");
    let submittedId: string | undefined;
    const finish = (stage: "done" | "error", message: string) => {
      const store = useStore.getState();
      if (submittedId && store.progress.jobId === submittedId) store.setProgress(stage, message, null);
      else if (alive.current) store.pushActivity(message, stage);
    };
    try {
      const { job_id } = await api.voiceTransfer(source.name, lang, action === "draft" ? "" : text.trim(), {
        engine: engineId, reference_id: clip.id, reference_mode: mode,
        reference_text: mode === "with_transcript" ? transcript.trim() : undefined, seed: action ? undefined : seed,
        action, assistant_revision: action && clip.assistant.revision,
        confirm_send: action && clip.assistant.external,
      });
      if (!alive.current) { void api.cancelJob(job_id).catch(() => { /* already terminal */ }); return; }
      submittedId = job_id;
      ownedJob.current = job_id;
      setJobId(job_id);
      useStore.getState().setProgress(kind, "", null, job_id);
      const result = (await api.watchJob(job_id, (event) => {
        if (!alive.current) return;
        if (event.type === "progress" || event.type === "running" || event.type === "queued") {
          useStore.getState().setProgress(event.stage || kind, event.msg || "", event.pct ?? null, job_id);
          if (event.msg) setStatus(event.msg);
        }
      })) as TransferResult | { draft: string };
      finish("done", t("bridge.jobDone", { kind: jobLabel }));
      if (!alive.current) return;
      playSfx("success");
      if ("draft" in result) setDraft(result.draft);
      else {
        setTakes(previous => [result, ...previous]);
        setFresh(false);
      }
      setStatus("");
    } catch (e) {
      if (e instanceof JobCancelledError) {
        const cancelled = t("jobs.cancelledKind", { kind: jobLabel });
        finish("done", cancelled);
        if (!alive.current) return;
        setStatus(cancelled);
      } else {
        const detail = e instanceof Error ? e.message : String(e);
        finish("error", t("bridge.jobFailed", { kind: jobLabel, error: detail }));
        if (!alive.current) return;
        playSfx("error");
        setStatus("");
        setError({ detail: errorText(e), missingModel: e instanceof ApiError && e.code === "transfer_model_missing" });
      }
    } finally {
      ownedJob.current = null;
      inFlight.current = false;
      setAssisting(false);
      setJobId(null);
      setStopping(false);
      setBusy(null);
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
    if (!current || failedAudio.has(current.id) || busy || inFlight.current || changed) return;
    inFlight.current = true;
    setBusy("save");
    setError(null);
    try {
      const { voice } = await api.voiceTransferKeep(current.id, name.trim(), group ? variant.trim() : undefined);
      if (!alive.current) return;
      persist.current = false;
      dropTransferDraft(sourceKey);
      onKept(voice.name);
    } catch (e) {
      if (alive.current) setError({ detail: errorText(e) });
    } finally {
      inFlight.current = false;
      if (alive.current) setBusy(null);
    }
  };

  const takeTitle = (take: TransferResult) => <>
    {engineName(take.engine, clip?.engines.find(e => e.id === take.engine)?.name ?? take.engine)} · {t(take.reference_mode === "with_transcript" ? "voices.transferWithText" : "voices.transferAudioOnly")} · {t("speech.seed")} {number(take.seed)}
  </>;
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
    const original = blind.find(take => take.metrics?.reference)?.metrics?.reference;
    return (
      <TransferDialog blind onPlay={playOne}>
          <div className="flex items-center justify-between gap-2">
            <h2 id="blind-title" className="flex items-center gap-2 font-semibold text-base"><Headphones size={18} />{t("voices.transferBlind")}</h2>
            <button type="button" data-transfer-close onClick={() => setBlind(null)} {...named(t("a11y.close"))} className="p-1"><X size={16} /></button>
          </div>
          <p>{t("voices.transferBlindHint")}</p>
          <div className="space-y-2 border-b border-[var(--color-border)] pb-3">
            <strong>{t("voices.transferBlindSource")} · {label}</strong>
            {player(clip.id, t("voices.transferBlindSource"), "none")}
            {revealed && original && <p>{describe(original)}</p>}
          </div>
          {revealed && comparisonNotes(blind)}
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
      </TransferDialog>
    );
  }

  return (
    <TransferDialog onPlay={playOne}>
        <div className="flex items-center justify-between gap-3">
          <h2 id="voice-transfer-title" className="flex items-center gap-2 font-semibold"><Languages size={17} className="text-[var(--color-accent)]" />{t("voices.transfer")}</h2>
          <button type="button" onClick={onClose} disabled={!!busy} {...named(t("a11y.close"))} className="p-1 text-[var(--color-muted)] hover:text-[var(--color-text)] disabled:opacity-40"><X size={16} /></button>
        </div>
        <p className="text-[12px] text-[var(--color-muted)]">{t("voices.transferHint", { name: label })}</p>
        <button type="button" className="inline-flex items-center gap-1.5 text-xs text-[var(--color-accent)] underline underline-offset-2 hover:text-[var(--color-text)]"
          onClick={e => {
            for (const audio of e.currentTarget.closest('[role="dialog"]')?.querySelectorAll("audio") ?? []) {
              if (!audio.paused) audio.pause();
            }
            openHelp("voice-transfer");
          }}>
          <HelpCircle size={14} aria-hidden="true" />{t("voices.transferOpenGuide")}
        </button>
        {((clip && hasDraft) || (!!saved && error)) ?
          <div className="flex flex-wrap items-center gap-2 text-xs">
            {askReset ? <>
              <span>{t("voices.transferResetHint")}</span>
              <button type="button" className={secondary} disabled={!!busy} onClick={discard}>{t("voices.transferReset")}</button>
              <button type="button" className={secondary} onClick={()=>setAskReset(false)}>{t("jobs.cancel")}</button>
            </> : <button type="button" className={secondary} disabled={!!busy} onClick={()=>setAskReset(true)}>{t("voices.transferReset")}</button>}
          </div> : null}
        {!clip && !error && <p role="status">{t("voices.transferWorking")}</p>}
        {clip && <>
          <div className="space-y-2">
            {player(clip.id, t("voices.transferSource"), "metadata")}
            <details className="space-y-2 text-xs">
              <summary className="cursor-pointer">{t("voices.transferBounds", { limit: number(limit), duration: number(clip.duration, 3) })}</summary>
              <div className="flex flex-wrap items-end gap-2">
                {(["start", "end"] as const).map(edge => <label key={edge} className="w-28 space-y-1">
                  <span>{t(edge === "start" ? "voices.trimStart" : "voices.trimEnd", { s: number(Number(bounds[edge]), 3) })}</span>
                  <input type="number" min={0} max={clip.duration} step="any" value={bounds[edge]} disabled={!!busy} className={field}
                    onChange={e => { setBounds({ ...bounds, [edge]: e.target.value }); setConfirm(null); }} />
                </label>)}
                <button type="button" disabled={!!busy || !changed || !canCut} className={secondary} onClick={() => void cut()}>{t("voices.transferCut")}</button>
                {changed && <button type="button" className={secondary} disabled={!!busy} onClick={() => setBounds({ start: String(clip.start), end: String(clip.end) })}>{t("jobs.cancel")}</button>}
              </div>
            </details>
            {tooLong && <p role="alert" className="text-xs text-[var(--color-warn)]">{t("voices.transferShorten", { seconds: number(limit) })}</p>}
            {changed && <p role="status" className="text-xs">{t("voices.transferPending")}</p>}
            <label className="block space-y-1 text-xs">
              <span>{t("voices.transferSource")} <Hint text={t("voices.transferSourceHint")} /></span>
              <textarea lang={source.card.lang || undefined} value={transcript} rows={2} disabled={!!busy}
                className={field} onChange={e => { setTranscript(e.target.value); reset(); }} />
            </label>
          </div>
          <div className="grid grid-cols-2 gap-3 text-xs">
            <label className="space-y-1">
              <span>{t("speech.engine")} <Hint text={t("voices.transferEngineHint")} /></span>
              <select className={field} disabled={!!busy} value={engineId} onChange={e => { setManualEngine(e.target.value); setError(null); setConfirm(null); setDraft(""); }}>
                {clip.engines.map(e => <option key={e.id} value={e.id}>{engineName(e.id, e.name)}</option>)}
              </select>
            </label>
            <label className="space-y-1">
              <span>{t("voices.transferLanguage")} <Hint text={t("voices.transferLanguageHint")} /></span>
              <select value={lang} onChange={e => changeLang(e.target.value)} disabled={!!busy} className={field}>
                {languages.filter(code => code !== source.card.lang).map(code =>
                  <option key={code} value={code} disabled={engineId !== qwenStress && !!engine?.languages.length && !engine.languages.includes(code)}>{display.of(code) ?? code}</option>)}
              </select>
            </label>
          </div>
          {engine?.unavailable ? <p role="alert" className="text-xs text-[var(--color-warn)]">{engine.unavailable}{" "}
            <button className={secondary} disabled={!!busy} onClick={openModels}>{t("prefs.sections.models")}</button>
          </p> : !supported && <p role="alert" className="text-xs text-[var(--color-warn)]">{t("voices.transferUnsupported")}</p>}
          <details className="space-y-2 text-xs">
            <summary className="cursor-pointer break-words">{t("voices.transferHelper", { name: clip.assistant.label })}</summary>
            {!helperReady && <p role="status">{clip.assistant.unavailable_reason || t("voices.transferHelperUnavailable")}</p>}
            <div className="flex flex-wrap gap-2">
              <Tip text={t("voices.transferDraftHint")}>
                <button type="button" disabled={!helperReady || !!busy || changed || !supported || !transcript.trim()} className={secondary}
                  onClick={() => void generate("with_transcript", "draft")}>{t("voices.transferDraft")}</button>
              </Tip>
              <Tip text={t("voices.transferPhraseHint")}>
                <button type="button" disabled={!helperReady || !!busy || changed || !supported || !fits || !text.trim()} className={secondary}
                  onClick={() => void generate("audio_only", "phrase")}>{t("voices.transferPhrase")}</button>
              </Tip>
            </div>
            {helperReady && confirm && <div className="space-y-2 rounded-md bg-[var(--color-surface-2)] p-3">
              <p>{t("voices.transferPrivacy", { name: clip.assistant.label })}</p>
              <p className="whitespace-pre-wrap break-words">{confirm.input}</p>
              <button type="button" disabled={!!busy} className={primary} onClick={() => void generate(confirm.action === "draft" ? "with_transcript" : "audio_only", confirm.action, confirm)}>{t("voices.transferAllow")}</button>
              <button type="button" className={secondary} onClick={() => setConfirm(null)}>{t("jobs.cancel")}</button>
            </div>}
            {draft && <div className="space-y-2 rounded-md bg-[var(--color-surface-2)] p-3">
              <p lang={lang}>{draft}</p>
              <button type="button" disabled={!!busy || changed || draft === text.trim()} className={secondary} onClick={() => editText(draft)}>{t("voices.transferApply")}</button>
            </div>}
          </details>
          {assisting && <div className="flex flex-wrap items-center gap-2 rounded-md bg-[var(--color-surface-2)] p-3 text-xs">
            <Loader2 aria-hidden className="animate-spin shrink-0" size={16} />
            <span role="status" className="flex-1">{stopping ? t("jobs.cancelling") : status || t("voices.transferAssistantStarting")}</span>
            <span className="tabular-nums">{t("voices.transferElapsed", { seconds: number(elapsed, 0) })}</span>
            {jobId && <button type="button" className={secondary} disabled={stopping} onClick={() => void stop()}>{t("jobs.cancel")}</button>}
          </div>}
          <label className="block space-y-1 text-xs">
            {engineId === qwenStress && supported && <span className="block text-[var(--color-muted)]">{t(clip.ruaccent ? "voices.transferAutoStress" : "voices.transferManualStress")}</span>}
            <span>{t("voices.transferText")} · {number(Array.from(text.trim()).length)}/{number(engine?.max_chars ?? 240)} <Hint text={t("voices.transferTextHint")} /></span>
            <textarea lang={lang} value={text} rows={3} disabled={!!busy} aria-invalid={!fits} className={field}
              onChange={e => editText(e.target.value)} />
          </label>
          <p id="transfer-mode-help" className="text-xs leading-relaxed text-[var(--color-muted)]">
            {t(engine?.requires_text ? "voices.transferModeRequired" : "voices.transferModeHint")}
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Tip text={t("voices.transferWithTextHint")}>
              <button type="button" aria-describedby="transfer-mode-help" onClick={() => void generate("with_transcript")} disabled={!ready || !transcript.trim()} className={primary}>
                {!assisting && busy === "generate" && <Loader2 size={14} className="animate-spin" />}{t("voices.transferWithText")}
              </button>
            </Tip>
            {!engine?.requires_text && <Tip text={t("voices.transferAudioOnlyHint")}>
              <button type="button" aria-describedby="transfer-mode-help" onClick={() => void generate("audio_only")} disabled={!ready} className={secondary}>{t("voices.transferAudioOnly")}</button>
            </Tip>}
            {!assisting && jobId && <button type="button" onClick={() => void stop()} disabled={stopping} className={secondary}>{t(stopping ? "jobs.cancelling" : "jobs.cancel")}</button>}
            {takes.length > 0 && <label className="flex items-center gap-2 text-xs"><input type="checkbox" checked={fresh} onChange={e => setFresh(e.target.checked)} disabled={!!busy} />{t("voices.transferFresh")} <Hint text={t("voices.transferSeedHint")} /></label>}
            {!assisting && <span role="status" className="text-xs text-[var(--color-muted)]">{stopping ? t("jobs.cancelling") : status || (busy === "generate" ? t("voices.transferWorking") : "")}</span>}
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <Tip text={t("voices.transferBlindHint")}>
              <button type="button" data-transfer-compare className={secondary} disabled={!!busy || changed || !takes.length}
                onClick={() => { setPick(""); setRevealed(false); setBlind(shuffled(takes)); }}>
                <Headphones size={15} />{t("voices.transferBlind")}
              </button>
            </Tip>
            {!takes.length && <span className="text-[var(--color-muted)]">{t("voices.transferBlindEmpty")}</span>}
          </div>
          {takes.length > 0 && <div className="space-y-3 border-t border-[var(--color-border)] pt-3 text-xs">
            <details className="space-y-3" open={!!current}>
              <summary className="cursor-pointer font-medium">{t("voices.transferBlindShow")} · {number(takes.length)}</summary>
              <p>{t("voices.transferListen")}</p>
              {comparisonNotes(takes)}
              {takes[0].metrics?.reference && <p>{t("voices.transferOriginal", { sound: describe(takes[0].metrics.reference) })}</p>}
              {takes.map(take => <div key={take.id} className="space-y-1">
                <label className="flex items-center gap-2 font-medium">
                  <input type="radio" name="transfer-take" checked={take.id === selected} onChange={() => setSelected(take.id)} disabled={!!busy || failedAudio.has(take.id)} />
                  {takeTitle(take)}
                </label>
                {player(take.id, t("voices.transferPreview"), "metadata")}
                {measurements(take)}
              </div>)}
            </details>
            <label className="block space-y-1">
              <span>{t("voices.designName")}</span>
              <input value={name} onChange={e => setName(e.target.value)} maxLength={48} disabled={!!busy} className={field} />
            </label>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={group} disabled={!!busy} onChange={e => setGroup(e.target.checked)} />
              {t("voices.transferGroup", { name: prettyVoice(clip.base) })}
            </label>
            {group && <label className="block space-y-1">
              <span>{t("voices.variantName")}</span>
              <input value={variant} onChange={e => setVariant(e.target.value)} maxLength={32} disabled={!!busy} className={field} />
            </label>}
            <button type="button" onClick={() => void save()} disabled={!!busy || changed || !current || failedAudio.has(current.id) || !name.trim() || (group && !variant.trim())} className={primary}>
              {busy === "save" ? <Loader2 size={14} className="animate-spin" /> : <Save size={14} />}{t("voices.designKeep")}
            </button>
          </div>}
        </>}
        {clip && error && <button type="button" disabled={!!busy} className={secondary} onClick={recheckSource}>{t("voices.transferRecheck")}</button>}
        {!clip && error && <button type="button" className={secondary} onClick={() => { setError(null); setRetry(n => n + 1); }}>{t("voices.transferRetry")}</button>}
        {recovery && <p role="status">{t(recovery==="source"?"voices.transferSourceChanged":"voices.transferSamplesExpired")}</p>}
        {error && (
          <div className="space-y-2">
            <p role="alert" className="text-[12px] text-[var(--color-warn)] break-words">{error.detail}</p>
            {error.missingModel && <button type="button" onClick={openModels} className={secondary}>{t("prefs.sections.models")}</button>}
          </div>
        )}
    </TransferDialog>
  );
}
