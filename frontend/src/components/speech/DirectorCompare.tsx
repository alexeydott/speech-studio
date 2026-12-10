import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { BASE, api, ApiError, JobCancelledError } from "../../lib/api";
import { comparisonPosition, directorApi, type AcceptedTake, type CompareMode, type Comparison } from "../../lib/directorReview";
import { followJob } from "../../lib/followJob";
import { errorText } from "../../lib/voices";
import type { Block } from "../../lib/speech";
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

export default function DirectorCompare({ pid, block, baselineChapter, flush, onClose, onAccepted, onRefresh }: {
  pid: string; block: Block; baselineChapter?: string; onClose: () => void;
  flush: () => Promise<void>; onAccepted: (take: AcceptedTake) => void; onRefresh: () => void;
}) {
  const { t, i18n } = useTranslation();
  const [mode, setMode] = useState<CompareMode>("line");
  const [candidate, setCandidate] = useState<number | null>(null);
  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [sides, setSides] = useState<Side[]>([]);
  const [revealed, setRevealed] = useState(false);
  const [playing, setPlaying] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [job, setJob] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [qcError, setQcError] = useState("");
  const audio = useRef<HTMLAudioElement | null>(null);
  const lastSide = useRef<Side | null>(null);
  const pendingSeek = useRef<number | null>(null);
  const operation = useRef(0);

  useEffect(() => () => { operation.current++; audio.current?.pause(); }, []);

  const runJob = async <T,>(start: () => Promise<{ job_id: string }>, kind: "synth" | "analyze"): Promise<T | null> => {
    const run = ++operation.current;
    setBusy(true); setError(""); setJob(null);
    try {
      const started = await start();
      if (operation.current !== run) return null;
      setJob(started.job_id);
      const result = await followJob(started.job_id, kind) as T;
      return operation.current === run ? result : null;
    } catch (e) {
      if (!(e instanceof JobCancelledError)) setError(errorText(e));
      return null;
    } finally {
      if (operation.current === run) { setBusy(false); setJob(null); }
    }
  };
  const cancel = () => { if (job) void api.cancelJob(job).catch((e: unknown) => setError(errorText(e))); };

  const createCandidate = async () => {
    const result = await runJob<CandidateResult>(async () => { await flush(); return directorApi.candidate(pid, block.id, true); }, "synth");
    if (!result) return;
    setCandidate(result.candidate_take);
    setQcError(result.qc_error ?? "");
    setComparison(null); setSides([]); setRevealed(false);
    onRefresh();
  };
  const compare = async () => {
    if (candidate == null) return;
    const result = await runJob<Comparison>(async () => { await flush(); return directorApi.compare(pid, block.id, candidate, mode, baselineChapter); }, "analyze");
    if (!result) return;
    setComparison(result); setSides(blindOrder(result.sides)); setRevealed(false); lastSide.current = null;
    audio.current?.pause(); setPlaying(null);
  };
  const playSide = (side: Side, sideIndex: number) => {
    const player = audio.current;
    if (!player) return;
    if (playing === sideIndex) { player.pause(); setPlaying(null); return; }
    const previous = lastSide.current;
    pendingSeek.current = previous === side
      ? player.currentTime >= side.playback_duration ? side.anchor : player.currentTime
      : previous ? comparisonPosition(previous, side, player.currentTime) : side.anchor;
    lastSide.current = side;
    if (player.src !== new URL(BASE + side.audio_url, window.location.href).href) player.src = BASE + side.audio_url;
    else if (player.readyState >= 1 && pendingSeek.current != null) { player.currentTime = pendingSeek.current; pendingSeek.current = null; }
    setPlaying(sideIndex);
    void player.play().catch((e: unknown) => { setPlaying(null); setError(errorText(e)); });
  };
  const accept = async () => {
    if (!comparison || !candidate || !revealed || comparison.can_accept === false) return;
    setBusy(true); setError("");
    try {
      const accepted = await directorApi.accept(pid, block.id, comparison);
      onAccepted(accepted); onRefresh(); onClose();
    } catch (e) {
      if (e instanceof ApiError && e.code === "director_review_changed") {
        setError(t("directorReview.conflict")); setComparison(null); setSides([]); setCandidate(null); setRevealed(false); onRefresh();
      } else setError(errorText(e));
    } finally { setBusy(false); }
  };
  const number = (value: number) => new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 }).format(value);
  const candidateReady = candidate != null && comparison?.candidate_take === candidate;
  const hasReference = block.approved_take != null || (block.review === "approved" && block.active != null);
  const savedCandidates = block.takes.filter((take) => take.source === "director_candidate" && take.n !== block.approved_take);

  return <div role="dialog" aria-modal="true" aria-labelledby="director-compare-title" className="fixed inset-0 z-50 grid place-items-center bg-black/50 p-3" onMouseDown={(e) => { if (e.target === e.currentTarget && !busy) onClose(); }}>
    <section className="w-full max-w-3xl max-h-[90vh] overflow-y-auto rounded-xl border border-[var(--color-border)] bg-[var(--color-surface)] p-4 space-y-3 shadow-2xl">
      <header className="flex items-start gap-3">
        <div className="min-w-0 flex-1"><h2 id="director-compare-title" className="font-semibold">{t("directorReview.compareTitle")}</h2><p className="text-xs text-[var(--color-muted)] truncate">{block.speaker} · {block.text}</p></div>
        <button className={reviewButton} onClick={onClose} disabled={busy}>{t("a11y.close")}</button>
      </header>
      {!block.approved_take && <p role="status" className="text-xs text-[var(--color-muted)]">{t("directorReview.noApprovedTake")}</p>}
      <div className="flex flex-wrap items-center gap-2">
        <button className={reviewButton} onClick={() => void createCandidate()} disabled={busy || !block.text.trim() || !hasReference}>{t("directorReview.newCandidate")}</button>
        {savedCandidates.length > 0 && <label className="text-xs">{t("speech.takes")}
          <select className={`${reviewButton} ml-1`} value={candidate ?? ""} onChange={(e) => { setCandidate(e.target.value ? Number(e.target.value) : null); setComparison(null); setSides([]); setRevealed(false); }} disabled={busy || !hasReference}>
            <option value="">—</option>{savedCandidates.map((take) => <option key={take.n} value={take.n}>#{take.n} · {take.duration.toFixed(1)}{t("settings.sec")}</option>)}
          </select>
        </label>}
        {candidate != null && <label className="text-xs">{t("directorReview.mode")}
          <select className={`${reviewButton} ml-1`} value={mode} onChange={(e) => setMode(e.target.value as CompareMode)} disabled={busy}>
            <option value="line">{t("directorReview.modeLine")}</option><option value="neighbors">{t("directorReview.modeNeighbors")}</option>
          </select>
        </label>}
        {candidate != null && <button className={reviewButton} onClick={() => void compare()} disabled={busy}>{t("directorReview.compareCandidates")}</button>}
        {job && <button className={reviewButton} onClick={cancel}>{t("audioTools.cancel")}</button>}
      </div>
      {error && <p role="alert" className="text-xs text-[var(--color-warn)]">{error}</p>}
      {qcError && <p role="status" className="text-xs text-[var(--color-muted)]">{t("directorReview.qcUnavailable")} {qcError}</p>}
      {comparison && <>
        <p className="text-xs text-[var(--color-muted)]">{t("directorReview.durationDelta", { value: number(comparison.duration_delta) })}{comparison.text_changed ? ` · ${t("directorReview.textChanged")}` : ""}{comparison.can_accept === false ? ` · ${t("directorReview.listenOnly")}` : ""}</p>
        <div className="grid gap-2 sm:grid-cols-2">
          {sides.map((side, index) => <section key={`${side.take}-${index}`} className="rounded border border-[var(--color-border)] p-2 space-y-2">
            <div className="flex items-center gap-2"><strong>{t(index === 0 ? "directorReview.sideA" : "directorReview.sideB")}</strong>
              <button className={reviewButton} onClick={() => playSide(side, index)}>{playing === index ? t("audioTools.cancel") : t("directorReview.playSide")}</button>
              {revealed && <span className="text-xs text-[var(--color-muted)]">{t(side.reference ? "directorReview.approved" : "directorReview.candidate")}</span>}
            </div>
            {side.qc && <p className="text-xs text-[var(--color-muted)]">{t("directorReview.qcSummary", { wer: Math.round(side.qc.wer * 100), passed: side.qc.passed ? t("directorReview.qcPassed") : t("directorReview.qcFailed") })}</p>}
          </section>)}
        </div>
        <audio ref={audio} className="hidden" onLoadedMetadata={() => { if (audio.current && pendingSeek.current != null) { audio.current.currentTime = pendingSeek.current; pendingSeek.current = null; void audio.current.play().catch((e: unknown) => { setPlaying(null); setError(errorText(e)); }); } }} onTimeUpdate={() => { const side = playing == null ? undefined : sides[playing]; if (audio.current && side && audio.current.currentTime >= side.playback_duration) { audio.current.pause(); setPlaying(null); } }} onEnded={() => setPlaying(null)} />
        <div className="flex flex-wrap items-center gap-2">
          {!revealed ? <button className={reviewButton} onClick={() => { setRevealed(true); audio.current?.pause(); setPlaying(null); }}>{t("directorReview.reveal")}</button> : <>
            <button className={reviewButton} onClick={() => { audio.current?.pause(); setPlaying(null); onClose(); }}>{t("directorReview.keepApproved")}</button>
            <button className={reviewButton} onClick={() => { audio.current?.pause(); setPlaying(null); onClose(); }}>{t("directorReview.equivalent")}</button>
            <button className={`${reviewButton} border-[var(--color-accent)]`} onClick={() => void accept()} disabled={busy || !candidateReady || comparison.can_accept === false}>{t("directorReview.acceptCandidate")}</button>
          </>}
        </div>
      </>}
    </section>
  </div>;
}
