import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Block } from "../../lib/speech";
import type { ActingScope } from "../../lib/performance/editor";
import { canPlanLine, checkLineReview, sameRevision, verifyAudioRange,
  type AnchorEdit, type LineIssue, type LineReview, type LineScope } from "../../lib/performance/lineEditor";
import { fromSelection } from "../../lib/performance/ranges";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import SampleCapture from "./SampleCapture";
import { reviewButton } from "../speech/directorReviewUi";

type Props = { pid: string; block: Block; scope: ActingScope & { line: LineScope } };
const inputStyle = "rounded border border-[var(--color-border)] p-1 bg-[var(--color-surface)]";

export default function LineReviewEditor({ pid, block, scope }: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  return <section className="space-y-2 rounded border border-[var(--color-border)] p-2">
    <button type="button" className={reviewButton} aria-expanded={open} onClick={() => setOpen(!open)}>{t("actingLine.title")}</button>
    {open && <LineWorkspace key={scope.key} pid={pid} block={block} scope={scope} />}
  </section>;
}

function LineWorkspace({ pid, block, scope }: Props) {
  const line = scope.line;
  const { t } = useTranslation();
  const [capture, setCapture] = useState(false);
  const [ready, setReady] = useState(false);
  const [review, setReview] = useState<LineReview>();
  const [transcript, setTranscript] = useState("");
  const [edits, setEdits] = useState<Record<string, { from: number; to: number }>>({});
  const [anchors, setAnchors] = useState<AnchorEdit[]>([]);
  const [frame, setFrame] = useState(0);
  const [dirty, setDirty] = useState(false);
  const [language, setLanguage] = useState(false);
  const [pronunciation, setPronunciation] = useState(false);
  const [preview, setPreview] = useState<Awaited<ReturnType<LineScope["preview"]>>>();
  const [style, setStyle] = useState<string[]>();
  const [busy, setBusy] = useState(false);
  const [issue, setIssue] = useState<LineIssue>();
  const [error, setError] = useState("");
  const [url, setUrl] = useState("");
  const op = useRef<AbortController | null>(null);
  const audioUrl = useRef("");
  const wordPlayer = useRef<HTMLAudioElement | null>(null);
  const selectedText = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    return () => { op.current?.abort(); if (audioUrl.current) URL.revokeObjectURL(audioUrl.current); };
  }, []);
  const playerRef = useCallback((audio: HTMLAudioElement | null) => {
    if (!audio && wordPlayer.current && !wordPlayer.current.paused) wordPlayer.current.pause();
    wordPlayer.current = audio;
  }, []);
  function releaseAudio() {
    if (wordPlayer.current && !wordPlayer.current.paused) wordPlayer.current.pause();
    if (audioUrl.current) { URL.revokeObjectURL(audioUrl.current); audioUrl.current = ""; setUrl(""); }
  }

  function invalidate() {
    setDirty(true); setLanguage(false); setPronunciation(false); setPreview(undefined); setStyle(undefined);
    setIssue(undefined); setError("");
    releaseAudio();
  }

  function install(value: LineReview) {
    const problem = checkLineReview(value, line.reading, pid, block.id, scope.revision);
    setIssue(problem);
    if (problem) { setReview(undefined); return; }
    setReview(value); setTranscript(value.transcript); setEdits({}); setDirty(false);
    setLanguage(false); setPronunciation(false);
  }

  async function run(work: (signal: AbortSignal) => Promise<void>) {
    if (op.current) return;
    const request = new AbortController();
    op.current = request;
    setBusy(true); setIssue(undefined); setError("");
    try { await work(request.signal); }
    catch (e) { if (!request.signal.aborted) setError(errorText(e)); }
    finally { if (op.current === request) { op.current = null; if (!request.signal.aborted) setBusy(false); } }
  }

  function addAnchor(kind: AnchorEdit["kind"]) {
    if (!review || !selectedText.current) return;
    if (!Number.isSafeInteger(frame) || frame < review.audio.from || frame > review.audio.to) {
      setIssue("ambiguousAnchor"); return;
    }
    const el = selectedText.current;
    try {
      const selection = fromSelection(line.reading.prepared, el.selectionStart, el.selectionEnd);
      invalidate();
      setAnchors([...anchors, { kind, selection, audioFrame: frame }]);
    } catch { setIssue("ambiguousAnchor"); }
  }

  function analyze(signal: AbortSignal) {
    return line.analyze(signal).then(result => {
      if (!signal.aborted) { setAnchors([]); install(result); }
    });
  }

  async function recheck(signal: AbortSignal) {
    if (!review) return;
    const timings = Object.entries(edits).map(([id, edit]) => ({ id, ...edit }));
    if (timings.some(x => !verifyAudioRange(review.audio, x.from, x.to))) { setIssue("ambiguousAnchor"); return; }
    const result = await line.recheck({ review: review.id, transcript, timings, anchors }, signal);
    if (signal.aborted) return;
    if (result.id === review.id) { setIssue("staleReading"); return; }
    install(result);
  }

  async function listen(from: number, to: number, signal: AbortSignal) {
    if (!review || !verifyAudioRange(review.audio, from, to)) { setIssue("ambiguousAnchor"); return; }
    const audio = await line.listen(review.id, from, to, signal);
    if (signal.aborted) return;
    const next = URL.createObjectURL(audio);
    releaseAudio();
    audioUrl.current = next;
    setUrl(next);
  }

  async function plan(signal: AbortSignal) {
    if (!review || !language || !pronunciation || dirty || !canPlanLine(review)) return;
    const result = await line.preview(review.id, { language: true, pronunciation: true }, signal);
    if (signal.aborted) return;
    const p = result.plan;
    if (p.route !== "tts_line" || p.sample?.purpose !== "line" || p.conversion || p.snapshot.projectId !== pid ||
        p.snapshot.blockId !== block.id || p.snapshot.revision !== scope.revision ||
        p.snapshot.voiceFingerprint !== line.voiceFingerprint ||
        p.snapshot.languagePlan.speechLang.effective !== line.reading.languages.speechLang.effective ||
        !sameRevision(p.snapshot.reading.selected,line.reading.reading)) {
      setIssue("staleReading");
      return;
    }
    setPreview(result);
  }

  const controls = (content: ReactNode) => <fieldset className="grid gap-2" disabled={busy || capture}>{content}</fieldset>;
  const trusted = scope.personOnly ? PERSON_ONLY : {};
  return <div className="space-y-2 text-xs">
    <p>{t("actingLine.noReplacement")}</p>
    <div className="grid gap-2">
      <label>{t("actingLine.original")}<textarea readOnly rows={2} className={inputStyle + " w-full"} value={line.reading.original} /></label>
      <label>{t("actingLine.selected")}<textarea readOnly rows={2} className={inputStyle + " w-full"} value={line.reading.selected} /></label>
      <label>{t("actingLine.prepared")}<textarea readOnly rows={2} ref={selectedText} className={inputStyle + " w-full"} value={line.reading.prepared} /></label>
    </div>
    <p>{t("styleEditor.languages")}: {line.reading.languages.sourceLang.effective} → {line.reading.languages.textLang.effective} → {line.reading.languages.speechLang.effective}</p>
    {line.reading.languages.segments.map(segment => <p key={segment.from}>{segment.expected}: {segment.speechLang.effective}</p>)}
    <button type="button" className={reviewButton} disabled={busy} onClick={() => {
      invalidate(); setReady(false); setReview(undefined); setCapture(!capture);
    }}>{capture ? t("common.cancel") : t("actingCapture.line")}</button>
    {capture && <SampleCapture driver={line.capture} scopeKey={scope.key + ":line"} personOnly={scope.personOnly} reading={line.reading.reading}
      take={block.active ? { block: block.id, take: block.active } : undefined} onConfirmed={() => { setCapture(false); setReady(true); }} />}
    {controls(<>
      {ready && !review && <button type="button" className={reviewButton} onClick={() => void run(analyze)}>{t("actingLine.align")}</button>}
      {review && <>
        <label>{t("actingLine.transcript")}<textarea value={transcript} rows={2} className={inputStyle + " w-full"}
          onChange={e => { setTranscript(e.target.value); invalidate(); }} /></label>
        <ul className="space-y-1">{review.timings.map(unit => {
          const timing = edits[unit.id] ?? unit;
          function adjust(edge: "from" | "to", value: number) {
            setEdits({ ...edits, [unit.id]: { from: timing.from, to: timing.to, [edge]: value } });
            invalidate();
          }
          return <li key={unit.id} className="grid gap-1 border rounded p-2">
            <p>{unit.expected.expected} · {t(`actingLine.${unit.status}`)}</p>
            <div className="flex flex-wrap gap-2">
              <label>{t("actingCapture.from")} <input type="number" className={inputStyle} value={Number.isNaN(timing.from) ? "" : timing.from}
                onChange={e => adjust("from",e.target.valueAsNumber)} /></label>
              <label>{t("actingCapture.to")} <input type="number" className={inputStyle} value={Number.isNaN(timing.to) ? "" : timing.to}
                onChange={e => adjust("to",e.target.valueAsNumber)} /></label>
              <button type="button" className={reviewButton} disabled={dirty || !verifyAudioRange(review.audio,timing.from,timing.to)} onClick={() =>
                void run(signal => listen(Math.max(review.audio.from,timing.from - Math.floor(review.audio.sampleRate / 4)),
                  Math.min(review.audio.to,timing.to + Math.floor(review.audio.sampleRate / 4)),signal))}>{t("actingLine.word")}</button>
            </div>
          </li>;
        })}</ul>
        {url && <audio key={url} ref={playerRef} controls preload="none" src={url} />}
        <div className="flex flex-wrap gap-2">
          <label>{t("actingLine.anchorFrame")} <input className={inputStyle} type="number" min={review.audio.from} max={review.audio.to} value={Number.isNaN(frame) ? "" : frame}
            onChange={e => setFrame(e.target.valueAsNumber)} /></label>
          <button type="button" className={reviewButton} onClick={() => addAnchor("focus")}>{t("styleEditor.focus")}</button>
          <button type="button" className={reviewButton} onClick={() => addAnchor("pause")}>{t("styleEditor.after")}</button>
        </div>
        {anchors.map((a,i) => <button type="button" key={i} className={reviewButton} onClick={() => {
          invalidate(); setAnchors(anchors.filter((_,j) => j !== i));
        }}>{a.selection.expected} · {t(a.kind === "focus" ? "styleEditor.focus" : "styleEditor.pause")} {a.audioFrame} ×</button>)}
        {review.issues.map((reason,i) => <p key={i} role="status">{t(`actingLine.${reason}`)}</p>)}
        {review.wer !== undefined && <p>{t("actingLine.wer", { percent: Math.round(review.wer * 100) })}</p>}
        {review.cer !== undefined && <p>{t("actingLine.cer", { percent: Math.round(review.cer * 100) })}</p>}
        <button type="button" className={reviewButton} disabled={!dirty || !transcript.trim()} {...trusted}
          onClick={e => { if (!scope.personOnly || byPerson(e)) void run(recheck); }}>{t("actingLine.recheck")}</button>
        {!dirty && canPlanLine(review) && <>
          <label><input type="checkbox" {...trusted} checked={language}
            onChange={e => { if (!scope.personOnly || byPerson(e)) { setLanguage(e.target.checked); setPreview(undefined); } }} /> {t("actingLine.confirmLanguages")}</label>
          <label><input type="checkbox" {...trusted} checked={pronunciation}
            onChange={e => { if (!scope.personOnly || byPerson(e)) { setPronunciation(e.target.checked); setPreview(undefined); } }} /> {t("actingLine.confirmPronunciation")}</label>
          <button type="button" className={reviewButton} disabled={!language || !pronunciation}
            onClick={() => void run(plan)}>{t("styleEditor.preview")}</button>
        </>}
        {!dirty && review.issues.length > 0 && line.previewStyle && <button type="button" className={reviewButton} {...trusted}
          onClick={e => { if (!scope.personOnly || byPerson(e)) void run(async signal => {
            const result = await line.previewStyle!(review.id,signal);
            if (!signal.aborted) setStyle(result.limitations);
          }); }}>{t("actingLine.separateStyle")}</button>}
        {style && <p role="status">{t("actingLine.separateStyle")} · {style.join("; ")}</p>}
        {preview && <div className="space-y-1">
          <p>{preview.plan.engine} · {preview.plan.voiceId}</p>
          {[...preview.plan.commands,...preview.plan.losses,...preview.limitations].map((item,i) => <p key={i}>{item}</p>)}
          <p>{t("actingLine.previewOnly")}</p>
        </div>}
      </>}
    </>)}
    {busy && <button type="button" className={reviewButton} onClick={() => {
      op.current?.abort(); op.current = null; setBusy(false);
    }}>{t("audioTools.cancel")}</button>}
    {issue && <p role="alert">{t(`actingLine.${issue}`)}</p>}
    {error && <p role="alert">{error}</p>}
  </div>;
}
