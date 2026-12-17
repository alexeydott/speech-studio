import { useCallback, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { BASE, api, ApiError, JobCancelledError, type VoiceEntry } from "../../lib/api";
import { comparisonPosition, comparisonStart, directorApi, type AcceptedTake, type CompareMode, type Comparison } from "../../lib/directorReview";
import { followJob } from "../../lib/followJob";
import { errorText, groupReferences, referenceLanguage, referenceLanguageName, voiceLabel } from "../../lib/voices";
import { useEngines } from "../../lib/engines";
import { speechApi, type Block } from "../../lib/speech";
import Hint from "../Hint";
import { useActing, type AuditionPair } from "../../lib/performance/editor";
import { ActingSource } from "../performance/StyleEditor";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import ControlPair from "../performance/ControlPair";
import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "../performance/ActingHelp";
import JevReview from "../performance/JevReview";
import { jevComparison } from "../../lib/performance/jev";
import TakeEvidence from "../performance/TakeEvidence";
import DirectorPronunciation from "./DirectorPronunciation";
import DirectorProsody from "./DirectorProsody";
import { reviewButton } from "./directorReviewUi";

type CandidateResult = { candidate_take: number; approved_take: number | null; qc_error?: string | null };
type Side = Comparison["sides"][number];

function blindOrder(sides: Side[]): Side[] {
  const copy = [...sides];
  for (let i = copy.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [copy[i], copy[j]] = [copy[j], copy[i]];
  }
  return copy;
}

type CompareProps = {
  actingLeaseNotice?: ReactNode;
  controlPair?: AuditionPair; audition?: number; pid: string; block: Block; previous?: { block: string; take: number; text: string }; voices: VoiceEntry[]; language: string; engine: string; baselineChapter?: string; onClose: () => void;
  flush: () => Promise<void>; onAccepted: (take: AcceptedTake) => void; onRefresh: () => void;
};

export default function DirectorCompare(props: CompareProps) {
  return <CompareDialog key={JSON.stringify([props.pid, props.block.id, props.baselineChapter])} {...props} />;
}

function CompareDialog(props: CompareProps) {
  const [reviewBook, setReviewBook] = useState(false);
  if (props.controlPair && !reviewBook) return <ControlPair actingLeaseNotice={props.actingLeaseNotice} pid={props.pid} pair={props.controlPair} block={props.block}
    close={props.onClose} compare={() => setReviewBook(true)} />;
  return <Compare {...props} />;
}

function Compare({ actingLeaseNotice, controlPair, audition, pid, block, previous, voices, language, engine, baselineChapter, flush, onClose: close, onAccepted, onRefresh }: CompareProps) {
  const { t, i18n } = useTranslation();
  const help = useActingHelp("history","first","pair","approve","source");
  const jevHelp = useActingHelp("jev");
  const acting = useActing(pid, block.id);
  const caps = useEngines()?.find(item => item.id === engine);
  const references = caps?.clone === "none" ? [] : voices.filter(item => item.card.kind !== "preset" &&
    (!caps?.ref_text_required || !!item.transcript?.trim()));
  const groups = groupReferences(references, language);
  const option = (item: VoiceEntry) => <option key={item.name} value={item.name}>
    {voiceLabel(item)} · {referenceLanguage(item.card.lang).toUpperCase() || t("speech.referenceLanguageUnknown")}
  </option>;
  const [mode, setMode] = useState<CompareMode>(audition ? "neighbors" : "line");
  const [candidate, setCandidate] = useState<number | null>(audition ?? (baselineChapter ? block.active ?? null : null));
  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [restoredComparison, setRestoredComparison] = useState<Comparison | null>(null);
  const [restoring, setRestoring] = useState(false);
  const [sides, setSides] = useState<Side[]>([]);
  const [preferred, setPreferred] = useState<number | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [assist, setAssist] = useState(false);
  const [autoJev, setAutoJev] = useState(false);
  const [runAutoJev, setRunAutoJev] = useState(false);
  const [playing, setPlaying] = useState<number | null>(null);
  const [position, setPosition] = useState(0);
  const [busy, setBusy] = useState(false);
  const [job, setJob] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [qcError, setQcError] = useState("");
  const [voice, setVoice] = useState("");
  const [rate, setRate] = useState(1);
  const audio = useRef<HTMLAudioElement | null>(null);
  const discardGap = useRef<(() => void) | null>(null);
  const claimGap = useCallback((discard: () => void) => {
    discardGap.current?.();
    discardGap.current = discard;
    audio.current?.pause();
    setPlaying(null);
    return () => { if (discardGap.current === discard) discardGap.current = null; };
  }, []);
  const onClose = () => { discardGap.current?.(); close(); };
  const lastSide = useRef<Side | null>(null);
  const pendingSeek = useRef<number | null>(null);
  const operation = useRef(0);

  const acceptRequest = useRef<AbortController | null>(null);
  const scopeOwner = useRef(acting);
  // An expected legacy candidate save adds a take but leaves the comparison
  // inputs unchanged. Keep that result; never carry scoped review authority
  // across an editor lease, or any comparison across changed source inputs.
  const sourceKey = JSON.stringify([block.text, block.speaker, block.approved_take ?? block.active, engine, language,
    previous?.block, previous?.take, previous?.text]);
  const priorSource = useRef(sourceKey);
  const scopedReview = useRef(false);
  const clearRestoration = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => () => { acceptRequest.current?.abort(); clearRestoration.current?.(); operation.current++; audio.current?.pause(); }, []);

  const runJob = async <T,>(start: (current: () => boolean) => Promise<{ job_id: string } | null>, kind: "synth" | "analyze"): Promise<T | null> => {
    const run = ++operation.current;
    setBusy(true); setError(""); setJob(null);
    try {
      const started = await start(() => operation.current === run);
      if (!started || operation.current !== run) return null;
      setJob(started.job_id);
      const result = await followJob(started.job_id, kind) as T;
      return operation.current === run ? result : null;
    } catch (e) {
      if (operation.current === run && !(e instanceof JobCancelledError)) setError(errorText(e));
      return null;
    } finally {
      if (operation.current === run) { setBusy(false); setJob(null); }
    }
  };
  const cancel = () => { if (job) void api.cancelJob(job).catch((e: unknown) => setError(errorText(e))); };

  const resetComparison = useCallback(() => {
    scopedReview.current = false;
    discardGap.current?.();
    audio.current?.pause();
    lastSide.current = null;
    pendingSeek.current = null;
    clearRestoration.current?.(); clearRestoration.current = undefined;
    setComparison(null); setRestoredComparison(null); setRunAutoJev(false);
    setSides([]);
    setRevealed(false);
    setPreferred(null);
    setPlaying(null);
    setPosition(0);
  }, []);

  useLayoutEffect(() => {
    const sameSource = priorSource.current === sourceKey;
    const sameOwner = scopeOwner.current === acting;
    priorSource.current = sourceKey;
    scopeOwner.current = acting;
    if (sameSource && (sameOwner || (!scopedReview.current && !acceptRequest.current))) return;
    operation.current++;
    acceptRequest.current?.abort(); acceptRequest.current = null;
    resetComparison();
    setBusy(false); setRestoring(false); setJob(null);
    setAssist(false); setAutoJev(false);
  }, [acting, resetComparison, sourceKey]);

  const createCandidate = async (match = false) => {
    resetComparison();
    setQcError("");
    const result = await runJob<CandidateResult>(async current => {
      await flush();
      if (!current()) return null;
      return match && previous
        ? directorApi.candidate(pid, block.id, true, undefined, undefined, { block: previous.block, take: previous.take })
        : directorApi.candidate(pid, block.id, true, voice || undefined, rate === 1 ? undefined : rate);
    }, "synth");
    if (!result) return;
    setCandidate(result.candidate_take);
    setQcError(result.qc_error ?? "");
    onRefresh();
    if (match) {
      setMode("neighbors");
      await compare(result.candidate_take, "neighbors");
    }
  };
  const compare = async (take = candidate, context = assist ? "neighbors" : mode) => {
    if (take == null) return;
    const automatic = assisted && autoJev;
    setAutoJev(false);
    resetComparison();
    scopedReview.current = managed(take);
    const result = await runJob<Comparison>(async current => {
      await flush();
      return current() ? directorApi.compare(pid, block.id, take, context, baselineChapter) : null;
    }, "analyze");
    if (!result) return;
    setPosition(comparisonStart(result.sides));
    setComparison(result); setRunAutoJev(automatic); setSides(assisted ? result.sides : blindOrder(result.sides));
  };
  async function compareRestored() {
    if (!pair?.reattestCompare || !hasReference || baselineChapter || acceptRequest.current) return;
    const automatic = assisted && autoJev;
    setAutoJev(false);
    resetComparison();
    const op = new AbortController();
    acceptRequest.current = op;
    scopedReview.current = true;
    clearRestoration.current = pair.clearReattestation;
    setBusy(true); setRestoring(true); setError("");
    try {
      await flush();
      if (op.signal.aborted) return;
      const result = await pair.reattestCompare(op.signal);
      if (op.signal.aborted) return;
      setMode("neighbors");
      setPosition(comparisonStart(result.sides));
      setRestoredComparison(result); setComparison(result); setRunAutoJev(automatic); setSides(assisted ? result.sides : blindOrder(result.sides));
    } catch (e) {
      if (!op.signal.aborted && !(e instanceof JobCancelledError)) setError(errorText(e));
    } finally {
      if (acceptRequest.current === op) { acceptRequest.current = null; setBusy(false); setRestoring(false); }
    }
  }
  const playSide = (side: Side, sideIndex: number) => {
    discardGap.current?.();
    const player = audio.current;
    if (!player) return;
    if (playing === sideIndex) { player.pause(); setPlaying(null); return; }
    const previous = lastSide.current;
    const finished = previous && (player.ended || player.currentTime >= previous.playback_duration - 0.01);
    pendingSeek.current = finished ? side.anchor + comparisonStart(sides)
      : previous ? comparisonPosition(previous, side, pendingSeek.current ?? player.currentTime) : side.anchor + position;
    lastSide.current = side;
    if (player.src !== new URL(BASE + side.audio_url, window.location.href).href) player.src = BASE + side.audio_url;
    else if (player.readyState >= 1 && pendingSeek.current != null) { player.currentTime = pendingSeek.current; pendingSeek.current = null; }
    setPlaying(sideIndex);
    void player.play().catch((e: unknown) => { setPlaying(null); setError(errorText(e)); });
  };
  const pair = candidate == null ? undefined : acting?.pairs?.get(candidate);
  const isNeutral = candidate != null && controlPair?.mode !== "reused" && candidate === controlPair?.neutral;
  const managed = (number: number) => {
    const source = block.takes.find(take => take.n === number)?.source;
    return acting?.pairs?.has(number) || number === audition || number === controlPair?.neutral ||
      source === "acting_candidate" || source === "acting";
  };
  const needsPlan = candidate != null && !!managed(candidate);
  const canAssist = !!pair?.advisory && !isNeutral && !baselineChapter && (block.approved_take ?? block.active) != null;
  const assisted = assist && canAssist;
  const prosodyPair = !!acting?.checkProsody && comparison?.prosody_ready === true &&
    !comparison.text_changed && !comparison.baseline_chapter;
  const blind = (needsPlan || prosodyPair) && !!comparison && !revealed && !assisted;
  const personOnlyReveal = canAssist || prosodyPair;
  const showIdentity = revealed || assisted;
  const allowAccept = !assisted && !isNeutral && comparison?.can_accept === true && candidate === comparison.candidate_take &&
    (!needsPlan || (!!pair?.approve && (pair.reattestCompare ? comparison === restoredComparison : !pair.reason) && comparison.mode === mode && !comparison.text_changed && preferred === candidate));
  const accept = async () => {
    if (!comparison || !candidate || !revealed || !allowAccept || acceptRequest.current) return;
    discardGap.current?.();
    const op = new AbortController();
    acceptRequest.current = op;
    setBusy(true); setError("");
    try {
      if (needsPlan) {
        if (!pair?.approve) return;
        await pair.approve(comparison, op.signal);
        if (!op.signal.aborted) { onRefresh(); onClose(); }
        return;
      }
      const accepted = await directorApi.accept(pid, block.id, comparison);
      if (!op.signal.aborted) { onAccepted(accepted); onRefresh(); onClose(); }
    } catch (e) {
      if (op.signal.aborted) return;
      if (e instanceof ApiError && e.code === "director_review_changed") {
        setError(t("directorReview.conflict")); resetComparison(); setCandidate(null); onRefresh();
      } else setError(errorText(e));
    } finally { if (acceptRequest.current === op) { acceptRequest.current = null; setBusy(false); } }
  };
  const number = (value: number) => new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 }).format(value);
  const reference = block.approved_take ?? block.active;
  const hasReference = reference != null;
  const first = !hasReference && !baselineChapter ? acting?.first : undefined;
  const firstTake = block.takes.find(item => item.n === first?.take);
  const activateFirst = async () => {
    if (!first?.use || !firstTake || first.reason || acceptRequest.current) return;
    const op = new AbortController();
    acceptRequest.current = op;
    setBusy(true); setError("");
    try {
      await first.use(op.signal);
      if (!op.signal.aborted) { onRefresh(); onClose(); }
    } catch (e) {
      if (!op.signal.aborted) setError(errorText(e));
    } finally {
      if (acceptRequest.current === op) { acceptRequest.current = null; setBusy(false); }
    }
  };
  const savedCandidates = block.takes.filter((take) => (baselineChapter || take.n !== reference) && (controlPair?.mode === "reused" || take.n !== controlPair?.neutral));
  const seekStart = comparisonStart(sides);
  const alignment = block.takes.find(take => take.n === candidate)?.alignment;
  const seekEnd = Math.min(...sides.map(side => side.playback_duration - side.anchor));
  const seekLabel = t("transport.position");

  return <div role="dialog" aria-modal="true" aria-labelledby="director-compare-title" className="fixed inset-0 z-50 grid place-items-center bg-black/50 p-3" onMouseDown={(e) => { if (e.target === e.currentTarget && !busy) onClose(); }}>
    <section className="w-full max-w-3xl max-h-[90vh] overflow-y-auto rounded-xl border border-[var(--color-border)] bg-[var(--color-surface)] p-4 space-y-3 shadow-2xl">
      <header className="flex items-start gap-3">
        <div className="min-w-0 flex-1"><h2 id="director-compare-title" className="font-semibold">{t("directorReview.compareTitle")}</h2><p className="text-xs text-[var(--color-muted)] truncate">{block.speaker} · {block.text}</p></div>
        <button title={t("a11y.close")} className={reviewButton} onClick={onClose} disabled={busy}>{t("a11y.close")}</button>
      </header>
      {actingLeaseNotice}
      {acting && <ActingHelpNotes help={help} visible={assisted ? undefined : first ? "first" : pair?.reattestCompare ? "history" : "approve"} />}
      {acting && !blind && <ActingSource source={acting.source} previous={acting.previous} masked={!!block.match_previous && !!block.own_ref?.file} reason={acting.unavailable} />}
      {previous && !blind && !assisted && !baselineChapter && <section className="space-y-1 rounded border border-[var(--color-border)] p-2 text-xs">
        <p className="truncate" title={previous.text}>{previous.text}</p>
        <button title={t("directorReview.matchHint")} {...(acting ? help.control("source") : {})} className={reviewButton} disabled={busy || !block.text.trim() || !!acting?.unavailable} onClick={() => void createCandidate(true)}>{t("directorReview.matchPrevious")}</button>
        <p className="text-[var(--color-muted)]">{t("directorReview.matchHint")}</p>
      </section>}
      {first && firstTake && <section className="space-y-2">
        <p>{t("directorReview.candidate")} #{firstTake.n}</p>
        <audio controls preload="none" src={speechApi.takeUrl(pid, firstTake.file)} />
        {first.reason && <p role="status">{first.reason}</p>}
        <button type="button" {...help.control("first")} disabled={busy || !first.use || !!first.reason} className={reviewButton} {...(acting?.personOnly ? PERSON_ONLY : {})} onClick={e => { if (!acting?.personOnly || byPerson(e)) void activateFirst(); }}>{t("styleEditor.useFirst")}</button>
      </section>}
      {!block.approved_take && <p role="status" className="text-xs text-[var(--color-muted)]">{t(hasReference ? "directorReview.currentReference" : "directorReview.noApprovedTake")}</p>}
      {canAssist && !blind && <section className="space-y-1">
        <ActingHelpNotes help={jevHelp} visible="jev" />
        <button type="button" {...jevHelp.control("jev")} {...PERSON_ONLY} className={reviewButton} disabled={busy}
          onClick={e => {
            if (!byPerson(e)) return;
            setAutoJev(false);
            if (assisted) { resetComparison(); setMode("neighbors"); }
            else if (comparison && candidate != null && !jevComparison(comparison,candidate,reference ?? undefined)) resetComparison();
            setAssist(!assisted);
          }}>{t(assisted ? "actingJev.back" : "actingJev.open")}</button>
        {assisted && !comparison && <button type="button" {...jevHelp.control("jev")} {...PERSON_ONLY} className={reviewButton}
          disabled={busy} aria-pressed={autoJev} onClick={e => { if (byPerson(e)) setAutoJev(!autoJev); }}>{t("actingJev.auto")}</button>}
      </section>}
      {!blind && <div className="flex flex-wrap items-center gap-2">
        {!assisted && hasReference && references.length > 0 && <label className="text-xs">{t("directorReview.candidateVoice")} <Hint text={t("hint.directorVoice")} /> <select title={t("hint.directorVoice")} className={reviewButton} value={voice} onChange={e => setVoice(e.target.value)} disabled={busy}>
          <option value="">{t("directorReview.sameVoice")}</option>
          {groups.matching.length > 0 && <optgroup label={t("speech.referenceMatches", { language: referenceLanguageName(language, i18n.language) })}>{groups.matching.map(option)}</optgroup>}
          {groups.other.length > 0 && <optgroup label={t(language ? "speech.referenceAlternates" : "speech.libraryClone")}>{groups.other.map(option)}</optgroup>}
        </select></label>}
        {!assisted && hasReference && <label className="text-xs">{t("directorReview.candidateRate")} <select title={t("hint.directorRate")} className={reviewButton} value={rate} onChange={e => setRate(Number(e.target.value))} disabled={busy}>
          {[0.7, 0.8, 0.85, 0.9, 0.95, 1, 1.05, 1.1, 1.2, 1.3].map(value => <option key={value} value={value}>{number(value)}×</option>)}
        </select></label>}
        {!assisted && <button title={t("hint.directorNewTake")} className={reviewButton} onClick={() => void createCandidate()}
          disabled={busy || !block.text.trim() || !hasReference || (!!voice && !references.some(item => item.name === voice))}>{t("directorReview.newCandidate")}</button>}
        {savedCandidates.length > 0 && <label className="text-xs">{t("speech.takes")}
          <select {...(acting ? help.control("history") : {})} title={t("hint.directorCompareTakes")} className={`${reviewButton} ml-1`} value={candidate ?? ""} onChange={(e) => { const n = e.target.value ? Number(e.target.value) : null; setQcError(""); setCandidate(n); setAssist(false); setAutoJev(false); if (n != null && acting?.pairs?.has(n)) setMode("neighbors"); resetComparison(); }} disabled={busy || !hasReference}>
            <option value="">—</option>{savedCandidates.map((take) => <option key={take.n} value={take.n}>#{take.n} · {number(take.duration)}{t("settings.sec")}</option>)}
          </select>
        </label>}
        {candidate != null && (hasReference || baselineChapter) && !pair?.reattestCompare && !assisted && <label className="text-xs">{t("directorReview.mode")}
          <select title={t("hint.directorCompareMode")} className={`${reviewButton} ml-1`} value={mode} onChange={(e) => { setMode(e.target.value as CompareMode); resetComparison(); }} disabled={busy}>
            <option value="line">{t("directorReview.modeLine")}</option><option value="neighbors">{t("directorReview.modeNeighbors")}</option>
          </select>
        </label>}
        {candidate != null && (hasReference || baselineChapter) && (!pair?.reattestCompare || baselineChapter
          ? <button title={t("hint.directorCompareTakes")} {...(acting ? help.control("approve") : {})} className={reviewButton} {...(assisted ? PERSON_ONLY : {})} onClick={e => { if (!assisted || byPerson(e)) void compare(); }} disabled={busy}>{t("directorReview.compareCandidates")}</button>
          : <button type="button" {...help.control("history")} {...PERSON_ONLY} className={reviewButton} disabled={busy}
            onClick={e => { if (byPerson(e)) void compareRestored(); }}>{t("actingReattest.compare")}</button>)}
        {restoring && <button type="button" className={reviewButton} onClick={() => {
          acceptRequest.current?.abort(); acceptRequest.current = null; resetComparison(); setBusy(false); setRestoring(false);
        }}>{t("audioTools.cancel")}</button>}
        {job && <button title={t("hint.cancelWork")} className={reviewButton} onClick={cancel}>{t("audioTools.cancel")}</button>}
      </div>}
      {error && <p role="alert" className="text-xs text-[var(--color-warn)]">{error}</p>}
      {qcError && !blind && <p role="status" className="text-xs text-[var(--color-muted)]">{t("directorReview.qcUnavailable")} {qcError}</p>}
      {pair && !blind && <p className="text-xs">{pair.planId} {pair.reattestCompare ? t("actingReattest.hint") : pair.reason}</p>}
      {alignment && !blind && <p className="text-xs">{t("directorReview.matchRate", { rate: number(alignment.rate) })}</p>}
      {comparison && <>
        {!blind && comparison.identical_audio && <p role="status" className="text-sm">{t("directorReview.identicalAudio")}</p>}
        {!blind && <p className="text-xs text-[var(--color-muted)]">{t("directorReview.durationDelta", { value: number(comparison.duration_delta) })}{comparison.text_changed ? ` · ${t("directorReview.textChanged")}` : ""}{!allowAccept ? ` · ${t("directorReview.listenOnly")}` : ""}</p>}
        <div className="grid gap-2 sm:grid-cols-2">
          {sides.map((side, index) => <section key={`${side.take}-${index}`} className="rounded border border-[var(--color-border)] p-2 space-y-2">
            <div className="flex items-center gap-2"><strong>{t(index === 0 ? "directorReview.sideA" : "directorReview.sideB")}</strong>
              <button title={t(playing === index ? "hint.stopPreview" : "hint.directorPlaySide")} className={reviewButton} onClick={() => playSide(side, index)}>{playing === index ? t("audioTools.cancel") : t("directorReview.playSide")}</button>
              {showIdentity && <span className="text-xs text-[var(--color-muted)]">{t(side.reference ? (comparison.approved_take ? "directorReview.approved" : "directorReview.currentTake") : "directorReview.candidate")}</span>}
            </div>
            {!blind && side.qc && <p className="text-xs text-[var(--color-muted)]">{t("directorReview.qcSummary", { wer: Math.round(side.qc.wer * 100), passed: side.qc.passed ? t("directorReview.qcPassed") : t("directorReview.qcFailed") })}</p>}
            {revealed && !assisted && !(side.reference && (comparison.baseline_chapter || comparison.text_changed)) && <>
              <DirectorPronunciation pid={pid} bid={block.id} take={side.take} flush={flush} />
              {acting?.checkProsody && prosodyPair && (() => {
                const takeFile = block.takes.find(take => take.n === side.take)?.file;
                const makeCopy = acting.previewProsody;
                return <DirectorProsody key={JSON.stringify([acting.key,acting.revision,comparison.comparison,takeFile])}
                  pid={pid} bid={block.id} take={side.take} revision={acting.revision} sourceText={block.text} flush={flush}
                  inspect={signal => acting.checkProsody!(side.take,comparison,signal)}
                  gapAudition={takeFile && makeCopy && !acting.protectedBlock && comparison.approved_take !== side.take &&
                      comparison.mode === "line" && !comparison.text_changed && !comparison.baseline_chapter ? {
                    originalUrl:speechApi.takeUrl(pid,takeFile),claim:claimGap,
                    makeCopy:(after,key,signal) => makeCopy(side.take,comparison,after,key,signal),
                  } : undefined} />;
              })()}
            </>}
          </section>)}
        </div>
        {seekStart < seekEnd && <label className="flex items-center gap-2 text-xs">
          {seekLabel}
          <input type="range" className="flex-1" title={seekLabel} min={seekStart} max={seekEnd} step={0.01}
            value={Math.min(seekEnd, Math.max(seekStart, position))} onChange={event => {
              discardGap.current?.();
              const offset = Number(event.target.value);
              setPosition(offset);
              if (audio.current && lastSide.current) {
                const at = lastSide.current.anchor + offset;
                if (pendingSeek.current != null) pendingSeek.current = at;
                else audio.current.currentTime = at;
              }
            }} />
          <span>{number(position)} {t("settings.sec")}</span>
        </label>}
        <audio ref={audio} className="hidden" onLoadedMetadata={() => {
          if (audio.current && pendingSeek.current != null) {
            audio.current.currentTime = pendingSeek.current;
            pendingSeek.current = null;
          }
        }} onTimeUpdate={() => {
          const side = lastSide.current;
          if (!audio.current || !side || pendingSeek.current != null) return;
          setPosition(audio.current.currentTime - side.anchor);
          if (audio.current.currentTime >= side.playback_duration) { audio.current.pause(); setPlaying(null); }
        }} onEnded={() => setPlaying(null)} />
        {revealed && allowAccept && preferred === candidate && comparison.mode === "neighbors" && pair?.evidence &&
          <TakeEvidence key={comparison.comparison} comparison={comparison} inspect={pair.evidence} />}
        {assisted && <p className="text-xs">{t("actingJev.noAdoption")}</p>}
        {assisted && !busy && candidate != null && pair?.advisory &&
          ((!pair.reattestCompare || comparison === restoredComparison) && jevComparison(comparison,candidate,reference ?? undefined)
            ? <JevReview key={comparison.comparison} comparison={comparison} inspect={pair.advisory} automatic={runAutoJev} />
            : <p role="status">{t("actingJev.needComparison")}</p>)}
        <div className="flex flex-wrap items-center gap-2">
          {blind && <>
            {sides.map((side,index) => <button key={index} {...help.control("pair")} className={reviewButton} {...(personOnlyReveal ? PERSON_ONLY : {})} onClick={e => {
              if (personOnlyReveal && !byPerson(e)) return;
              setPreferred(side.take); setRevealed(true); audio.current?.pause(); setPlaying(null);
            }}>{t("styleEditor.prefer", { side: t(index === 0 ? "directorReview.sideA" : "directorReview.sideB") })}</button>)}
            <button {...(acting ? help.control("pair") : {})} className={reviewButton} {...(personOnlyReveal ? PERSON_ONLY : {})} onClick={e => { if (personOnlyReveal && !byPerson(e)) return; setRevealed(true); audio.current?.pause(); setPlaying(null); }}>{t("directorReview.equivalent")}</button>
            <button {...(acting ? help.control("pair") : {})} className={reviewButton} {...(personOnlyReveal ? PERSON_ONLY : {})} onClick={e => { if (personOnlyReveal && !byPerson(e)) return; setRevealed(true); audio.current?.pause(); setPlaying(null); }}>{t("styleEditor.bothBad")}</button>
          </>}
          {!assisted && !blind && (!revealed ? <button title={t("hint.directorReveal")} className={reviewButton} onClick={() => { setRevealed(true); audio.current?.pause(); setPlaying(null); }}>{t("directorReview.reveal")}</button> : <>
            <button title={t("hint.directorKeep")} {...(acting ? help.control("pair") : {})} className={reviewButton} onClick={() => { audio.current?.pause(); setPlaying(null); onClose(); }}>{t(comparison.approved_take ? "directorReview.keepApproved" : "directorReview.keepCurrent")}</button>
            <button title={t("hint.directorTie")} className={reviewButton} onClick={() => { audio.current?.pause(); setPlaying(null); onClose(); }}>{t("directorReview.equivalent")}</button>
            <button title={t("hint.directorAcceptTake")} {...(acting ? help.control("approve") : {})} className={`${reviewButton} border-[var(--color-accent)]`} {...(needsPlan && (acting?.personOnly || pair?.reattestCompare) ? PERSON_ONLY : {})} onClick={e => { if (!needsPlan || (!pair?.reattestCompare && !acting?.personOnly) || byPerson(e)) void accept(); }} disabled={busy || !allowAccept}>{t("directorReview.acceptCandidate")}</button>
          </>)}
        </div>
      </>}
    </section>
  </div>;
}
