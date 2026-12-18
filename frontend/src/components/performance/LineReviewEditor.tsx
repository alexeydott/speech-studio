import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Block } from "../../lib/speech";
import { useMeasuredActingStyle, type ActingScope, type BeginEditorWrite } from "../../lib/performance/editor";
import type { StyleRevision } from "../../lib/performance/types";
import { canPlanLine, checkLineReview, sameRevision, stylePauseClasses, verifyAudioRange,
  type AnchorEdit, type LineIssue, type LineProfile, type LineReview, type LineScope, type StyleMeasureRole, type StyleTimingAnalysis } from "../../lib/performance/lineEditor";
import { fromSelection } from "../../lib/performance/ranges";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText, referenceLanguageName } from "../../lib/voices";
import { styleDetail } from "../../lib/performance/styleLabels";
import PrivateLineAudition from "./PrivateLineAudition";
import SampleCapture from "./SampleCapture";
import VoiceConversionUnavailable from "./VoiceConversionUnavailable";
import { reviewButton } from "../speech/directorReviewUi";

type Props = { beginWrite?:BeginEditorWrite; writeBlocked?:boolean; startOpen?: boolean; initialProfile?: LineProfile; pid: string; block: Block; scope: ActingScope; onCompare?: (take: number) => void; onMeasuredStyle?: (style: StyleRevision) => void };
const profiles: LineProfile[] = ["ru@1","zh@1"];
const inputStyle = "rounded border border-[var(--color-border)] p-1 bg-[var(--color-surface)]";

export default function LineReviewEditor({ pid, block, scope, onCompare, onMeasuredStyle, startOpen, initialProfile, beginWrite, writeBlocked }: Props) {
  const help = useActingHelp("line");
  const { t } = useTranslation();
  const [open, setOpen] = useState(!!startOpen);
  return <section className="space-y-2 rounded border border-[var(--color-border)] p-2">
    <ActingHelpNotes help={help} visible={open ? undefined : "line"} />
    <button {...help.control("line")} type="button" className={reviewButton} aria-expanded={open} onClick={() => setOpen(!open)}>{t("actingLine.title")}</button>
    {open && <>
      <LineSetup key={scope.key} initialProfile={initialProfile} pid={pid} block={block} scope={scope} onCompare={onCompare} onMeasuredStyle={onMeasuredStyle} beginWrite={beginWrite} writeBlocked={writeBlocked} />
      <VoiceConversionUnavailable />
    </>}
  </section>;
}

function LineSetup({ pid, block, scope, onCompare, onMeasuredStyle, initialProfile, beginWrite, writeBlocked }: Props) {
  const help = useActingHelp("line");
  const { t } = useTranslation();
  const [profile, setProfile] = useState<LineProfile | "">(initialProfile ?? "");
  const [opened, setOpened] = useState<LineScope>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const op = useRef<AbortController | null>(null);
  useEffect(() => () => { op.current?.abort(); }, []);
  async function load() {
    if (!profile || !scope.openLine || op.current) return;
    const request = new AbortController();
    op.current = request;
    setBusy(true); setError("");
    try {
      const line = await scope.openLine(profile,request.signal);
      if (!request.signal.aborted) setOpened(line);
    } catch (e) { if (!request.signal.aborted) setError(errorText(e)); }
    finally { op.current = null; if (!request.signal.aborted) setBusy(false); }
  }
  const line = opened ?? (initialProfile ? undefined : scope.line);
  if (line) return <LineWorkspace pid={pid} block={block} scope={{ ...scope,line }} onCompare={onCompare} onMeasuredStyle={onMeasuredStyle} beginWrite={beginWrite} writeBlocked={writeBlocked} />;
  return <section className="grid gap-2">
    <ActingHelpNotes help={help} visible="line" />
    <label>{t("actingLine.profile")} <select {...help.control("line")} value={profile} disabled={busy} onChange={e => setProfile(e.target.value as typeof profile)}>
      <option value="">—</option>{profiles.map(profile => <option key={profile} value={profile}>{t(profile === "ru@1" ? "actingLineLabels.russian" : "actingLineLabels.mandarin")}</option>)}
    </select></label>
    <button {...help.control("line")} {...(initialProfile ? PERSON_ONLY : {})} type="button" className={reviewButton} disabled={!profile || busy} onClick={e => { if (!initialProfile || byPerson(e)) void load(); }}>{t("actingLine.openReading")}</button>
    {error && <p role="alert">{error}</p>}
  </section>;
}

function LineWorkspace({ pid, block, scope, onCompare, onMeasuredStyle, beginWrite, writeBlocked }: Props & {scope: ActingScope & {line: LineScope}}) {
  const line = scope.line;
  const measuredProject = useMeasuredActingStyle(pid);
  const help = useActingHelp("line", "anchors", "retain", "losses");
  const { t, i18n } = useTranslation();
  const languageName = (code: string) => {
    try { return referenceLanguageName(code,i18n?.resolvedLanguage ?? i18n?.language ?? "en"); }
    catch { return code; }
  };
  const [capture, setCapture] = useState(false);
  const [ready, setReady] = useState(!!line.live?.retained);
  const [projectConsent, setProjectConsent] = useState(false);
  const [sessionRecording, setSessionRecording] = useState(false);
  const [accepted, setAccepted] = useState(false);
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
  const [neutralReview, setNeutralReview] = useState<string>();
  const [sameSpeaker, setSameSpeaker] = useState(false);
  const [privatePlanGeneration, setPrivatePlanGeneration] = useState(0);
  const [timingStyle, setTimingStyle] = useState<{analysis: StyleTimingAnalysis; style: StyleRevision}>();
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
    setAccepted(false); setDirty(true); setLanguage(false); setPronunciation(false); setSameSpeaker(false); setPreview(undefined); setStyle(undefined); setTimingStyle(undefined);
    setIssue(undefined); setError("");
    releaseAudio();
  }

  function install(value: LineReview) {
    releaseAudio();
    const problem = checkLineReview(value, line.reading, pid, block.id, scope.revision);
    setIssue(problem);
    if (problem) { setReview(undefined); return; }
    setReview(value); setTranscript(value.transcript); setEdits({}); setDirty(false);
    setLanguage(false); setPronunciation(false);
  }

  async function run(work: (signal: AbortSignal) => Promise<void>, keepReviewNotice = false, mutating = false) {
    if (op.current) return;
    const release=mutating ? beginWrite?.() : undefined;
    if (mutating && beginWrite && !release) return;
    const request = new AbortController();
    op.current = request;
    setBusy(true);
    if (!keepReviewNotice) { setIssue(undefined); setError(""); }
    try { await work(request.signal); }
    catch (e) { if (!request.signal.aborted) setError(errorText(e)); }
    finally { release?.(); if (op.current === request) { op.current = null; if (!request.signal.aborted) setBusy(false); } }
  }

  function addAnchor(kind: AnchorEdit["kind"]) {
    if (!review || !selectedText.current) return;
    if (!Number.isSafeInteger(frame) || frame < review.audio.from || frame > review.audio.to) {
      setIssue("ambiguousAnchor"); return;
    }
    const el = selectedText.current;
    try {
      const selection = fromSelection(line.reading.selected, el.selectionStart, el.selectionEnd);
      invalidate();
      setAnchors([...anchors, { kind, selection, audioFrame: frame }]);
    } catch { setIssue("ambiguousAnchor"); }
  }

  function analyze(signal: AbortSignal) {
    return line.analyze(signal).then(result => {
      if (!signal.aborted) { setAnchors([]); install(result); }
    });
  }

  const canCorrectTranscript = !!(line.live && !line.live.retained && review?.canEditTranscript === true);
  const correction = !!(canCorrectTranscript && review && transcript !== review.transcript);
  // Unverified pause/focus edits cannot authorize a plan. In live review only,
  // the server can still return the original, unedited word intervals.
  const canListenWords = !dirty || (!!line.live && !correction && Object.keys(edits).length === 0);

  async function recheck(signal: AbortSignal) {
    if (!review) return;
    const timings = line.live ? review.timings.map(({id,from,to}) => ({id,from,to})) : Object.entries(edits).map(([id, edit]) => ({ id, ...edit }));
    if (timings.some(x => !verifyAudioRange(review.audio, x.from, x.to))) { setIssue("ambiguousAnchor"); return; }
    releaseAudio();
    const result = await line.recheck({ review: review.id, transcript, timings, anchors: correction ? [] : anchors }, signal);
    if (signal.aborted) return;
    if (result.id === review.id) { setIssue("staleReading"); return; }
    if (correction) setAnchors([]);
    install(result);
  }

  async function measureStyle(role: StyleMeasureRole, signal: AbortSignal) {
    if (!line.measureStyle || !review || !onMeasuredStyle || !sessionRecording || dirty ||
        !sameSpeaker || !language || !pronunciation || !canPlanLine(review)) return;
    if (role === "demonstrated" && (!neutralReview || neutralReview === review.id)) return;
    // The transport retires the pending private audition before requesting
    // measurement. Drop its plan and local audio even if measurement fails.
    setPrivatePlanGeneration(previous => previous + 1);
    const result = await line.measureStyle(review.id,role,signal);
    if (signal.aborted) return;
    if (result.status === "neutral_ready") {
      setNeutralReview(review.id);
      setTimingStyle(undefined);
    } else {
      setTimingStyle({analysis: result.analysis,style: result.style});
      measuredProject?.set?.(result.style);
      setNeutralReview(undefined);
    }
    setSameSpeaker(false);
  }

  async function listen(from: number, to: number, signal: AbortSignal) {
    if (!canListenWords || !review || !verifyAudioRange(review.audio, from, to)) { setIssue("ambiguousAnchor"); return; }
    // Do not leave a previously fetched clip available if the current scope
    // or recording is rejected by the server.
    releaseAudio();
    const audio = await line.listen(review.id, from, to, signal);
    if (signal.aborted) return;
    const next = URL.createObjectURL(audio);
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
    <ActingHelpNotes help={help} visible="line" />
    <p>{t("actingLine.noReplacement")}</p>
    <div className="grid gap-2">
      <label>{t("actingLine.original")}<textarea {...help.control("line")} readOnly rows={2} className={inputStyle + " w-full"} value={line.reading.original} /></label>
      <label>{t("actingLine.selected")}<textarea {...help.control("line")} readOnly rows={2} className={inputStyle + " w-full"} ref={selectedText} value={line.reading.selected} /></label>
      <label>{t("actingLine.prepared")}<textarea {...help.control("line")} readOnly rows={2} className={inputStyle + " w-full"} value={line.reading.prepared} /></label>
    </div>
    <dl className="grid grid-cols-[auto_1fr] gap-x-2">
      <dt>{t("actingLineLabels.source")}</dt><dd>{languageName(line.reading.languages.sourceLang.effective)}</dd>
      <dt>{t("actingLineLabels.selected")}</dt><dd>{languageName(line.reading.languages.textLang.effective)}</dd>
      <dt>{t("actingLineLabels.spoken")}</dt><dd>{languageName(line.reading.languages.speechLang.effective)}</dd>
    </dl>
    {line.reading.languages.segments.map(segment => <p key={segment.from}>{segment.expected}: {languageName(segment.speechLang.effective)}</p>)}
    {!line.live?.retained && <button {...help.control("line")} type="button" className={reviewButton} disabled={busy} onClick={() => {
      invalidate(); setProjectConsent(false); setSessionRecording(false); setReady(false); setReview(undefined); setCapture(!capture);
    }}>{capture ? t("common.cancel") : t("actingCapture.line")}</button>}
    {capture && <SampleCapture driver={line.capture} scopeKey={scope.key + ":line"} personOnly={scope.personOnly} reading={line.reading.reading} beginWrite={beginWrite} writeBlocked={writeBlocked}
      fixedSampleLang={line.live?.sampleLang} allowProject={line.live?.canRetain}
      take={block.active ? { block: block.id, take: block.active } : undefined} onConfirmed={storage => { measuredProject?.set?.(); setCapture(false); setReady(true); setProjectConsent(storage === "project"); setSessionRecording(storage === "session"); }} />}
    {controls(<>
      {ready && !review && <button {...help.control("line")} type="button" className={reviewButton} onClick={() => void run(analyze)}>{t("actingLine.align")}</button>}
      {review && <>
        <label>{t(line.live && !canCorrectTranscript ? "actingLine.asrTranscript" : "actingLine.transcript")}<textarea {...help.control("line")} readOnly={!!line.live && !canCorrectTranscript} value={transcript} rows={2} className={inputStyle + " w-full"}
          onChange={e => { setTranscript(e.target.value); invalidate(); }} /></label>
        {canCorrectTranscript && <p>{t("actingLine.lexicalCorrection")}</p>}
        <ul className="space-y-1">{review.timings.map(unit => {
          const timing = edits[unit.id] ?? unit;
          const playback = line.live ? unit : timing;
          function adjust(edge: "from" | "to", value: number) {
            setEdits({ ...edits, [unit.id]: { from: timing.from, to: timing.to, [edge]: value } });
            invalidate();
          }
          return <li key={unit.id} className="grid gap-1 border rounded p-2">
            <p>{unit.expected.expected} · {t(`actingLine.${unit.status}`)}</p>
            <div className="flex flex-wrap gap-2">
              <label>{t("actingCapture.from")} <input {...help.control("anchors")} type="number" readOnly={!!line.live} className={inputStyle} value={Number.isNaN(timing.from) ? "" : timing.from}
                onChange={e => adjust("from",e.target.valueAsNumber)} /></label>
              <label>{t("actingCapture.to")} <input {...help.control("anchors")} type="number" readOnly={!!line.live} className={inputStyle} value={Number.isNaN(timing.to) ? "" : timing.to}
                onChange={e => adjust("to",e.target.valueAsNumber)} /></label>
              <button {...help.control("anchors")} type="button" className={reviewButton}
                disabled={!canListenWords || !verifyAudioRange(review.audio,playback.from,playback.to)} onClick={() =>
                  void run(signal => listen(Math.max(review.audio.from,playback.from - Math.floor(review.audio.sampleRate / 4)),
                    Math.min(review.audio.to,playback.to + Math.floor(review.audio.sampleRate / 4)),signal),dirty)}>{t("actingLine.word")}</button>
            </div>
          </li>;
        })}</ul>
        {url && <audio {...help.control("line")} key={url} ref={playerRef} controls preload="none" src={url} />}
        <div className="flex flex-wrap gap-2">
          <label>{t("actingLine.anchorFrame")} <input {...help.control("anchors")} className={inputStyle} type="number" min={review.audio.from} max={review.audio.to} value={Number.isNaN(frame) ? "" : frame}
            onChange={e => setFrame(e.target.valueAsNumber)} /></label>
          <button {...help.control("anchors")} type="button" className={reviewButton} onClick={() => addAnchor("focus")}>{t("styleEditor.focus")}</button>
          <button {...help.control("anchors")} type="button" className={reviewButton} onClick={() => addAnchor("pause")}>{t("styleEditor.after")}</button>
        </div>
        {anchors.map((a,i) => <button {...help.control("anchors")} type="button" key={i} className={reviewButton} onClick={() => {
          invalidate(); setAnchors(anchors.filter((_,j) => j !== i));
        }}>{a.selection.expected} · {t(a.kind === "focus" ? "styleEditor.focus" : "styleEditor.pause")} {a.audioFrame} ×</button>)}
        {review.issues.map((reason,i) => <p key={i} role="status">{t(`actingLine.${reason}`)}</p>)}
        {review.wer !== undefined && <p>{t("actingLine.wer", { percent: Math.round(review.wer * 100) })}</p>}
        {review.cer !== undefined && <p>{t("actingLine.cer", { percent: Math.round(review.cer * 100) })}</p>}
        <button {...help.control("line")} type="button" className={reviewButton} disabled={!dirty || !transcript.trim()} {...trusted}
          onClick={e => { if (!scope.personOnly || byPerson(e)) void run(recheck); }}>{t(correction ? "actingLine.correctAndClear" : "actingLine.recheck")}</button>
        {!dirty && canPlanLine(review) && (!line.live || line.live.retained || (line.retain && projectConsent) || (line.privateAudition && sessionRecording)) && <>
          <label><input {...help.control("line")} type="checkbox" {...trusted} checked={language}
            onChange={e => { if (!scope.personOnly || byPerson(e)) { setLanguage(e.target.checked); setPreview(undefined); } }} /> {t("actingLine.confirmLanguages")}</label>
          <label><input {...help.control("line")} type="checkbox" {...trusted} checked={pronunciation}
            onChange={e => { if (!scope.personOnly || byPerson(e)) { setPronunciation(e.target.checked); setPreview(undefined); } }} /> {t("actingLine.confirmPronunciation")}</label>
          {(!line.live || line.live.retained) && <button {...help.control("line")} type="button" className={reviewButton} disabled={!language || !pronunciation}
            onClick={() => void run(plan)}>{t("styleEditor.preview")}</button>}
          {line.retain && projectConsent && !line.live?.retained && <button {...help.control("retain")} type="button" className={reviewButton} {...PERSON_ONLY}
            disabled={writeBlocked || !language || !pronunciation} onClick={e => { if (byPerson(e)) void run(signal => line.retain!(review.id,signal),false,true); }}>
            {t("actingLine.retain")}</button>}
        </>}
        {line.measureStyle && onMeasuredStyle && sessionRecording && !dirty && canPlanLine(review) && <section className="grid gap-1 rounded border p-2">
          <p>{t("actingStyleMeasure.hint")}</p>
          <label><input {...help.control("line")} {...PERSON_ONLY} type="checkbox" checked={sameSpeaker}
            onChange={e => { if (byPerson(e)) setSameSpeaker(e.target.checked); }} /> {t("actingStyleMeasure.sameSpeaker")}</label>
          <button {...help.control("line")} {...PERSON_ONLY} type="button" className={reviewButton} disabled={!sameSpeaker || !language || !pronunciation}
            onClick={e => { if (byPerson(e)) void run(signal => measureStyle("neutral",signal)); }}>{t("actingStyleMeasure.neutral")}</button>
          {neutralReview && <p role="status">{t("actingStyleMeasure.neutralReady")}</p>}
          <button {...help.control("line")} {...PERSON_ONLY} type="button" className={reviewButton}
            disabled={!neutralReview || neutralReview === review.id || !sameSpeaker || !language || !pronunciation}
            onClick={e => { if (byPerson(e)) void run(signal => measureStyle("demonstrated",signal)); }}>{t("actingStyleMeasure.measure")}</button>
          {timingStyle && <div role="status">
            <p>{t("actingStyleMeasure.reuse")}</p>
            <p>{t("actingStyleMeasure.ready",{ active: Math.round(timingStyle.analysis.activePaceRatio * 100), full: Math.round(timingStyle.analysis.fullPaceRatio * 100) })}</p>
            {stylePauseClasses.map(kind => { const value = timingStyle.analysis.pauseClasses[kind]; return value && <p key={kind}>
              {t("actingStyleMeasure.pauseClass",{ kind: t(`actingStyleMeasure.${kind}`), quiet: value.withAcousticQuiet, total: value.observedBoundaries })}
            </p>; })}
            <button {...help.control("line")} {...PERSON_ONLY} type="button" className={reviewButton}
              onClick={e => { if (byPerson(e)) onMeasuredStyle(timingStyle.style); }}>{t("actingStyleMeasure.choose")}</button>
          </div>}
        </section>}
        {!dirty && review.issues.length > 0 && line.previewStyle && <button {...help.control("line")} type="button" className={reviewButton} {...trusted}
          onClick={e => { if (!scope.personOnly || byPerson(e)) void run(async signal => {
            const result = await line.previewStyle!(review.id,signal);
            if (!signal.aborted) setStyle(result.limitations);
          }); }}>{t("actingLine.separateStyle")}</button>}
        {style && <div role="status"><p>{t("actingLine.separateStyle")}</p>
          {[...new Set(style.map(item => styleDetail(t,item)))].map(detail => <p key={detail}>{detail}</p>)}
        </div>}
        {line.live && <p>{t(line.live.retained ? "actingLine.reopened" : projectConsent && line.retain ? "actingLine.retainHint" :
          line.privateAudition && sessionRecording ? "actingPrivate.session" : "actingLine.sessionOnly")}</p>}
        {line.privateAudition && sessionRecording && !dirty && canPlanLine(review) && language && pronunciation &&
          <PrivateLineAudition key={JSON.stringify([review.id, privatePlanGeneration])} review={review.id} driver={line.privateAudition} />}
        {preview && <div className="space-y-1">
          <p>{preview.plan.engine} · {preview.plan.voiceId}</p>
          {[...new Set([...preview.plan.commands,...preview.plan.losses,...preview.limitations].map(item => styleDetail(t,item)))].map(detail => <p key={detail}>{detail}</p>)}
          <p>{t("actingLine.previewOnly")}</p>
          {preview.plan.losses.length > 0 && <label><input {...help.control("losses")} type="checkbox" {...trusted} checked={accepted}
            onChange={e => { if (!scope.personOnly || byPerson(e)) setAccepted(e.target.checked); }} /> {t("styleEditor.losses")}</label>}
          {preview.canAudition && line.audition && onCompare && <button {...help.control("line")} type="button" className={reviewButton} {...PERSON_ONLY}
            disabled={writeBlocked || (preview.plan.losses.length > 0 && !accepted)} onClick={e => { if (byPerson(e)) void run(async signal => {
              const take = await line.audition!(preview.plan.id,preview.plan.losses,signal);
              if (!signal.aborted) onCompare(take);
            },false,true); }}>{t("directorReview.newCandidate")}</button>}
        </div>}
      </>}
    </>)}
    {busy && <button {...help.control("line")} type="button" className={reviewButton} onClick={() => {
      op.current?.abort(); op.current = null; setBusy(false);
    }}>{t("audioTools.cancel")}</button>}
    {issue && <p role="alert">{t(`actingLine.${issue}`)}</p>}
    {error && <p role="alert">{error}</p>}
  </div>;
}
