import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Headphones, Languages, Loader2, Save, X } from "lucide-react";
import samples from "../../data/voiceTransferSamples.json";
import { named } from "../../lib/a11y";
import { api, ApiError, JobCancelledError, type TransferAction, type TransferMode, type TransferReference, type TransferResult, type TransferSound, type VoiceEntry } from "../../lib/api";
import { useEscapeLayer } from "../../lib/escape";
import { openSettings } from "../../lib/settingsNav";
import { playSfx } from "../../lib/sfx";
import { useStore } from "../../store";
import Hint, { Tip } from "../Hint";
import { errorText, prettyVoice, voiceLabel } from "../../lib/voices";

const field = "w-full bg-[var(--color-surface-2)] border border-[var(--color-border)] rounded-md px-2.5 py-1.5 text-[13px] focus:border-[var(--color-accent)] focus:outline-none disabled:opacity-60";
const secondary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-[var(--color-border)] text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40";
const primary = "inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-[var(--color-accent)] text-[var(--color-on-accent)] text-[12px] font-semibold disabled:opacity-40";

const qwenStress = "qwen3-tts-ru";
const qwenBase = "qwen3-tts";
const consentKey = "speech.voiceTransfer.recipient.v1";

// Keep unpublished text only in this window's memory, isolated by the source recording and language.
const sessionTexts = new Map<string, { lang: string; texts: Record<string, string> }>();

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

function playOne(event: React.SyntheticEvent<HTMLDivElement>) {
  for (const audio of event.currentTarget.querySelectorAll("audio")) {
    if (audio !== event.target && !audio.paused) audio.pause();
  }
}

function suggestedName(voice: string, lang: string) {
  const base = Array.from(voice.replace(/[<>:"/\\|?*]/g, " ")).slice(0, 47 - lang.length).join("").trimEnd();
  return `${base} ${lang.toUpperCase()}`;
}

export default function VoiceTransfer({ source, onClose, onKept }: { source: VoiceEntry; onClose: () => void; onKept: (name: string) => void }) {
  const { t, i18n } = useTranslation();
  const label = voiceLabel(source);
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const display = new Intl.DisplayNames([locale], { type: "language" });
  const sourceKey = JSON.stringify([source.name, source.audio_revision, source.card.lang]);
  const [saved] = useState(() => sessionTexts.get(sourceKey));
  const [lang, setLang] = useState(() => {
    if (saved) return saved.lang;
    const preferred = locale.split("-")[0];
    if (preferred !== source.card.lang && Object.hasOwn(samples, preferred)) return preferred;
    return source.card.lang === "en" ? "zh" : "en";
  });
  const [initialLang] = useState(lang);
  const [texts, setTexts] = useState<Record<string, string>>(() => saved?.texts ?? {});
  const text = texts[lang] ?? example(lang);
  const [name, setName] = useState(() => suggestedName(label, lang));
  const [clip, setClip] = useState<TransferReference | null>(null);
  const [bounds, setBounds] = useState({ start: "", end: "" });
  const [transcript, setTranscript] = useState("");
  const [manualEngine, setManualEngine] = useState<string | null>(null);
  const engineId = manualEngine ?? (
    lang === "ru" && clip?.engines.some(e => e.id === qwenStress && !e.unavailable) ? qwenStress : qwenBase
  );
  const engineName = (id: string, name: string) => id === qwenStress ? t("voices.transferRussian") : name;
  const [takes, setTakes] = useState<TransferResult[]>([]);
  const [blind, setBlind] = useState<TransferResult[] | null>(null);
  const [pick, setPick] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [playbackError, setPlaybackError] = useState("");
  const [selected, setSelected] = useState("");
  const [group, setGroup] = useState(true);
  const [variant, setVariant] = useState(display.of(lang) ?? lang);
  const [fresh, setFresh] = useState(false);
  const [draft, setDraft] = useState("");
  const [confirm, setConfirm] = useState<TransferAction | null>(null);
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
  const [jobId, setJobId] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const [status, setStatus] = useState("");
  const [error, setError] = useState<{ detail: string; missingModel?: boolean } | null>(null);
  const engine = clip?.engines.find(e => e.id === engineId);
  const languages = [...new Set([...Object.keys(samples), ...(clip?.engines.flatMap(e => e.languages) ?? [])])];
  const supported = !!engine && (!engine.languages.length || engine.languages.includes(lang));
  const fits = !!engine && Array.from(text.trim()).length <= engine.max_chars;
  const start = Number(bounds.start);
  const end = Number(bounds.end);
  const changed = !!clip && (bounds.start === "" || bounds.end === "" || start !== clip.start || end !== clip.end);
  const limit = Math.min(clip?.limit ?? 12, engine?.max_reference_secs ?? 12);
  const tooLong = engineId === qwenStress && !!clip && clip.end - clip.start > limit + 1e-8;
  const canCut = !!clip && !!bounds.start && !!bounds.end && start >= 0 && end <= clip.duration && end - start >= 0.5 && end - start <= limit + 1e-8;
  const ready = !busy && !tooLong && !changed && !!text.trim() && supported && fits && !engine?.unavailable;
  const seed = fresh ? undefined : takes[0]?.seed;
  const current = takes.find(take => take.id === selected);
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
    let active = true;
    const timer = setTimeout(() => {
      api.voiceTransferReference(source.name, source.audio_revision, undefined, initialLang === "ru" ? qwenStress : undefined).then(reference => {
        if (!active) return;
        setClip(reference);
        setBounds({ start: String(reference.start), end: String(reference.end) });
        setTranscript(reference.transcript ?? "");
      }).catch((e: unknown) => { if (active) setError({ detail: errorText(e) }); });
    }, 0);
    return () => { active = false; clearTimeout(timer); };
  }, [source.name, source.audio_revision, initialLang]);

  const cut = async () => {
    if (busy || !clip || !canCut) return;
    setBusy("cut");
    try {
      const next = await api.voiceTransferReference(source.name, clip.audio_revision, { start, end }, engineId);
      reset();
      setClip(next);
      setBounds({ start: String(next.start), end: String(next.end) });
      setTranscript(next.transcript ?? "");
    } catch (e) {
      setError({ detail: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const editText = (value: string) => {
    const next = { ...texts, [lang]: value };
    setTexts(next);
    sessionTexts.set(sourceKey, { lang, texts: next });
    reset();
  };

  const changeLang = (next: string) => {
    if (lang === next) return;
    setLang(next);
    sessionTexts.set(sourceKey, { lang: next, texts });
    setName(suggestedName(label, next));
    setVariant(display.of(next) ?? next);
    reset();
  };

  const generate = async (mode: TransferMode, action?: TransferAction, allow = false) => {
    if (!clip || busy || inFlight.current || changed || !supported || (!action && !ready) || (action === "phrase" && (!fits || !text.trim())) || (mode === "with_transcript" && !transcript.trim())) return;
    if (action && clip.assistant.external) {
      try {
        if (allow) localStorage.setItem(consentKey, clip.assistant.revision);
        else if (localStorage.getItem(consentKey) !== clip.assistant.revision) {
          setConfirm(action);
          return;
        }
      } catch (e) {
        setError({ detail: errorText(e) });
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
    try {
      const { job_id } = await api.voiceTransfer(source.name, lang, action === "draft" ? "" : text.trim(), {
        engine: engineId, reference_id: clip.id, reference_mode: mode,
        reference_text: mode === "with_transcript" ? transcript.trim() : undefined, seed: action ? undefined : seed,
        action, assistant_revision: action && clip.assistant.revision,
        confirm_send: action && clip.assistant.external,
      });
      setJobId(job_id);
      useStore.getState().setProgress(kind, "", null);
      const result = (await api.watchJob(job_id, (event) => {
        if (event.type === "progress" || event.type === "running" || event.type === "queued") {
          useStore.getState().setProgress(event.stage || kind, event.msg || "", event.pct ?? null);
          if (event.msg) setStatus(event.msg);
        }
      })) as TransferResult | { draft: string };
      useStore.getState().setProgress("done", t("bridge.jobDone", { kind: jobLabel }), null);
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
        useStore.getState().setProgress("done", cancelled, null);
        setStatus(cancelled);
      } else {
        const detail = e instanceof Error ? e.message : String(e);
        useStore.getState().setProgress("error", t("bridge.jobFailed", { kind: jobLabel, error: detail }), null);
        playSfx("error");
        setStatus("");
        setError({ detail: errorText(e), missingModel: e instanceof ApiError && e.code === "transfer_model_missing" });
      }
    } finally {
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
    if (!current || busy) return;
    setBusy("save");
    setError(null);
    try {
      const { voice } = await api.voiceTransferKeep(current.id, name.trim(), group ? variant.trim() : undefined);
      onKept(voice.name);
    } catch (e) {
      setError({ detail: errorText(e) });
    } finally {
      setBusy(null);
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

  if (blind && clip) {
    const original = blind.find(take => take.metrics?.reference)?.metrics?.reference;
    const player = (id: string, title: string) => <>
      <audio ref={pauseOnUnmount} controls preload="none" src={api.voiceTransferSampleUrl(id)} aria-label={title}
        onError={() => setPlaybackError(id)} className="block h-9 w-full" />
      {playbackError === id && <p role="alert" className="text-[var(--color-warn)]">{t("voices.transferPlaybackError")}</p>}
    </>;
    return (
      <div key="blind" className="fixed inset-0 z-[70] grid place-items-center glass-scrim anim-fade" onClick={e => e.stopPropagation()}>
        <div role="dialog" aria-modal="true" aria-labelledby="blind-title" onPlayCapture={playOne} onClick={e => e.stopPropagation()}
          className="w-[min(94vw,680px)] max-h-[90vh] overflow-y-auto rounded-xl glass-panel anim-pop p-5 space-y-4 text-xs">
          <div className="flex items-center justify-between gap-2">
            <h2 id="blind-title" className="flex items-center gap-2 font-semibold text-base"><Headphones size={18} />{t("voices.transferBlind")}</h2>
            <button type="button" onClick={() => setBlind(null)} {...named(t("a11y.close"))} className="p-1"><X size={16} /></button>
          </div>
          <p>{t("voices.transferBlindHint")}</p>
          <div className="space-y-2 border-b border-[var(--color-border)] pb-3">
            <strong>{t("voices.transferBlindSource")} · {label}</strong>
            {player(clip.id, t("voices.transferBlindSource"))}
            {revealed && original && <p>{describe(original)}</p>}
          </div>
          <blockquote lang={lang} className="text-sm break-words">{text.trim()}</blockquote>
          {blind.map((take, index) => {
            const title = t("voices.transferBlindTake", { letter: takeLetter(index) });
            return <div key={take.id} className="space-y-2">
              <label className="flex gap-2 items-center font-semibold cursor-pointer">
                <input type="radio" name="blind-take" checked={pick === take.id} onChange={() => setPick(take.id)} />
                {title}
              </label>
              {player(take.id, title)}
              {revealed && <div className="space-y-1"><p>{takeTitle(take)}</p>{measurements(take)}</div>}
            </div>;
          })}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <button type="button" className={secondary} aria-expanded={revealed} onClick={() => setRevealed(!revealed)}>
              {t(revealed ? "voices.transferBlindHide" : "voices.transferBlindShow")}
            </button>
            <button type="button" className={primary} disabled={!pick} onClick={() => { setSelected(pick); setBlind(null); }}>
              {t("voices.transferBlindChoose")}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="fixed inset-0 z-[70] grid place-items-center glass-scrim anim-fade" onClick={e => e.stopPropagation()}>
      <div role="dialog" onPlayCapture={playOne} aria-modal="true" aria-labelledby="voice-transfer-title" className="w-[min(94vw,620px)] max-h-[90vh] space-y-4 overflow-y-auto rounded-xl glass-panel anim-pop p-5" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center justify-between gap-3">
          <h2 id="voice-transfer-title" className="flex items-center gap-2 font-semibold"><Languages size={17} className="text-[var(--color-accent)]" />{t("voices.transfer")}</h2>
          <button type="button" onClick={onClose} disabled={!!busy} {...named(t("a11y.close"))} className="p-1 text-[var(--color-muted)] hover:text-[var(--color-text)] disabled:opacity-40"><X size={16} /></button>
        </div>
        <p className="text-[12px] text-[var(--color-muted)]">{t("voices.transferHint", { name: label })}</p>
        {!clip && !error && <p role="status">{t("voices.transferWorking")}</p>}
        {clip && <>
          <div className="space-y-2">
            <audio ref={pauseOnUnmount} controls preload="metadata" src={api.voiceTransferSampleUrl(clip.id)} aria-label={t("voices.transferSource")}
              onError={() => setError({ detail: t("voices.transferPlaybackError") })} className="block h-9 w-full" />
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
            <button className={secondary} disabled={!!busy} onClick={() => { onClose(); openSettings("models"); }}>{t("prefs.sections.models")}</button>
          </p> : !supported && <p role="alert" className="text-xs text-[var(--color-warn)]">{t("voices.transferUnsupported")}</p>}
          <details className="space-y-2 text-xs">
            <summary className="cursor-pointer break-words">{t("voices.transferHelper", { name: clip.assistant.label })}</summary>
            <div className="flex flex-wrap gap-2">
              <Tip text={t("voices.transferDraftHint")}>
                <button type="button" disabled={!!busy || changed || !supported || !transcript.trim()} className={secondary}
                  onClick={() => void generate("with_transcript", "draft")}>{t("voices.transferDraft")}</button>
              </Tip>
              <Tip text={t("voices.transferPhraseHint")}>
                <button type="button" disabled={!!busy || changed || !supported || !fits || !text.trim()} className={secondary}
                  onClick={() => void generate("audio_only", "phrase")}>{t("voices.transferPhrase")}</button>
              </Tip>
            </div>
            {confirm && <div className="space-y-2 rounded-md bg-[var(--color-surface-2)] p-3">
              <p>{t("voices.transferPrivacy", { name: clip.assistant.label })}</p>
              <p className="break-words">{confirm === "draft" ? transcript : text}</p>
              <button type="button" className={primary} onClick={() => void generate(confirm === "draft" ? "with_transcript" : "audio_only", confirm, true)}>{t("voices.transferAllow")}</button>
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
              <button type="button" className={secondary} disabled={!!busy || changed || !takes.length}
                onClick={() => { setPick(""); setRevealed(false); setPlaybackError(""); setBlind(shuffled(takes)); }}>
                <Headphones size={15} />{t("voices.transferBlind")}
              </button>
            </Tip>
            {!takes.length && <span className="text-[var(--color-muted)]">{t("voices.transferBlindEmpty")}</span>}
          </div>
          {takes.length > 0 && <div className="space-y-3 border-t border-[var(--color-border)] pt-3 text-xs">
            <details className="space-y-3" open={!!current}>
              <summary className="cursor-pointer font-medium">{t("voices.transferBlindShow")} · {number(takes.length)}</summary>
              <p>{t("voices.transferListen")}</p>
              {takes[0].metrics?.reference && <p>{t("voices.transferOriginal", { sound: describe(takes[0].metrics.reference) })}</p>}
              {takes.map(take => <div key={take.id} className="space-y-1">
                <label className="flex items-center gap-2 font-medium">
                  <input type="radio" name="transfer-take" checked={take.id === selected} onChange={() => setSelected(take.id)} disabled={!!busy} />
                  {takeTitle(take)}
                </label>
                <audio ref={pauseOnUnmount} controls preload="metadata" src={api.voiceTransferSampleUrl(take.id)} aria-label={t("voices.transferPreview")}
                  onError={() => setError({ detail: t("voices.transferPlaybackError") })} className="block h-9 w-full" />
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
            <button type="button" onClick={() => void save()} disabled={!!busy || changed || !current || !name.trim() || (group && !variant.trim())} className={primary}>
              {busy === "save" ? <Loader2 size={14} className="animate-spin" /> : <Save size={14} />}{t("voices.designKeep")}
            </button>
          </div>}
        </>}
        {error && (
          <div className="space-y-2">
            <p role="alert" className="text-[12px] text-[var(--color-warn)] break-words">{error.detail}</p>
            {error.missingModel && <button type="button" onClick={() => { onClose(); openSettings("models"); }} className={secondary}>{t("prefs.sections.models")}</button>}
          </div>
        )}
      </div>
    </div>
  );
}
