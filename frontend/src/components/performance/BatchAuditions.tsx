import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { type BatchActions, type BatchPreview, type BatchRun, type BatchStatus, exactBatchSelection, MAX_BATCH_BLOCKS } from "../../lib/performance/batch";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { speechApi, type SpeechProject } from "../../lib/speech";
import { errorText } from "../../lib/voices";
import { actingError } from "../../lib/performance/errors";
import { reviewButton } from "../speech/directorReviewUi";

const reasons = ["hidden","outside_scene","no_accepted_binding","manual","protected","before_resume","needs_fresh_recipe","broken_link","unsupported_route"] as const;

export default function BatchAuditions({ pid, project, actions, visible, onJump, entry }: {
  entry?: {chapter:string; serial:number; selectedIds:readonly string[]}; pid: string; project: SpeechProject; actions?: BatchActions; visible: boolean; onJump: (block: string) => void;
}) {
  const help = useActingHelp("batch", "resume", "losses");
  const { t } = useTranslation();
  const [seenEntry, setSeenEntry] = useState(entry);
  const [chapter, setChapter] = useState(entry?.chapter ?? project.chapters[0]?.id ?? "");
  const [selected, setSelected] = useState<string[]>(() => [...(entry?.selectedIds ?? [])]);
  const [approved, setApproved] = useState<string[]>([]);
  const [prepared, setPrepared] = useState<{ owner: BatchActions; value: BatchPreview }>();
  const [running, setRunning] = useState<BatchRun>();
  const [status, setStatus] = useState<BatchStatus>();
  const [resume, setResume] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [poll, setPoll] = useState(0);
  const [error, setError] = useState("");
  const [filter, setFilter] = useState("");
  const pending = useRef<AbortController | null>(null);
  const action = useRef(false);
  const currentStatus = useRef<BatchStatus | undefined>(undefined);
  const lines = project.chapters.find(c => c.id === chapter)?.blocks ?? [];
  const matching = lines.filter(b => !filter || b.text.toLocaleLowerCase().includes(filter.toLocaleLowerCase()) || b.id.includes(filter));
  const proposed = new Set(entry?.chapter === chapter ? entry.selectedIds : []);
  // Keep the exact proposed rows visible even beyond the ordinary 100-row window.
  const rows = (proposed.size
    ? [...matching.filter(b => proposed.has(b.id)), ...matching.filter(b => !proposed.has(b.id))]
    : matching).slice(0,100);
  const chosen = selected.filter(id => lines.some(b => b.id === id && !b.hidden));
  const preview = prepared?.owner === actions ? prepared?.value : undefined;
  const terminal = status?.outcome;
  const frozen = !!running && !terminal;
  if (entry !== seenEntry && !frozen && !busy) {
    setSeenEntry(entry);
    if (entry) {
      setChapter(entry.chapter); setSelected([...entry.selectedIds]); setApproved([]); setPrepared(undefined); setResume(undefined); setFilter("");
    }
  }

  const showStatus = useCallback((next: BatchStatus) => {
    if (currentStatus.current?.outcome && next.running) return;
    const cancel_requested = next.cancel_requested || !!currentStatus.current?.cancel_requested;
    currentStatus.current = { ...next,cancel_requested };
    setStatus(currentStatus.current);
  }, []);

  useEffect(() => () => { pending.current?.abort(); }, []);
  useEffect(() => {
    if (!running) return;
    const abandon = () => { if (!currentStatus.current?.outcome) running.abandon(); };
    window.addEventListener("pagehide",abandon);
    return () => { window.removeEventListener("pagehide",abandon); abandon(); };
  }, [running]);
  useEffect(() => {
    if (!running || terminal) return;
    const op = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const next = await running!.status(op.signal);
        if (op.signal.aborted) return;
        showStatus(next); setError("");
        if (next.running && !currentStatus.current?.outcome) timer = setTimeout(() => { void read(); },1000);
      } catch (e) {
        if (!op.signal.aborted) setError(errorText(e));
      }
    }
    void read();
    return () => { op.abort(); clearTimeout(timer); };
  }, [running,terminal,poll,showStatus]);

  function clearPreview() {
    setPrepared(undefined); setApproved([]); setError("");
  }

  async function previewBatch() {
    if (!actions || !chosen.length || action.current) return;
    const op = new AbortController();
    pending.current = op; action.current = true; setBusy(true); clearPreview();
    try {
      const value = await actions.preview(chapter,chosen,resume,op.signal);
      if (!op.signal.aborted) setPrepared({owner:actions,value});
    } catch (e) { if (!op.signal.aborted) setError(errorText(e)); }
    finally { pending.current = null; action.current = false; if (!op.signal.aborted) setBusy(false); }
  }

  async function start() {
    if (!preview || !actions || action.current || !approved.length) return;
    const op = new AbortController();
    pending.current = op; action.current = true; setBusy(true); setError("");
    try {
      const run = await actions.start(preview,exactBatchSelection(preview,approved));
      if (!op.signal.aborted) {
        setPrepared(undefined); setApproved([]);
        setStatus(undefined); currentStatus.current = undefined; setRunning(run);
      } else run.abandon();
    } catch (e) { if (!op.signal.aborted) setError(errorText(e)); }
    finally { pending.current = null; action.current = false; if (!op.signal.aborted) setBusy(false); }
  }

  async function cancel() {
    if (!running || action.current || terminal) return;
    const op = new AbortController();
    pending.current = op; action.current = true; setBusy(true); setError("");
    try {
      const next = await running.cancel(op.signal);
      if (!op.signal.aborted) { showStatus(next); setPoll(n => n + 1); }
    } catch (e) { if (!op.signal.aborted) setError(errorText(e)); }
    finally { pending.current = null; action.current = false; if (!op.signal.aborted) setBusy(false); }
  }

  if ((!actions && !running) || (!visible && !frozen)) return null;
  return <section id="acting-chapter-batch" tabIndex={-1} className="mx-5 my-2 space-y-2 rounded border border-[var(--color-border)] p-2 text-xs">
    <h3 className="font-medium">{t("actingBatch.title")}</h3>
    <ActingHelpNotes help={help} visible="batch" />
    <p>{t("actingBatch.listenOnly")}</p>
    <p>{t("actingBatch.timeLimit")}</p>
    {frozen && <p role="status">{t(status?.cancel_requested ? "actingBatch.cancelPending" : "actingBatch.running")}</p>}
    {frozen && <>
      <button {...help.control("resume")} type="button" className={reviewButton} {...PERSON_ONLY} disabled={busy || status?.cancel_requested}
        onClick={e => { if (byPerson(e)) void cancel(); }}>{t("actingBatch.cancel")}</button>
      {error && <button {...help.control("batch")} type="button" className={reviewButton} onClick={() => setPoll(n => n + 1)}>{t("actingBatch.retryStatus")}</button>}
    </>}
    {terminal && <>
      <p role="status">{t(`actingBatch.${terminal.stop}`)}</p>
      <ul>{terminal.published.map(row => {
        const file = project.chapters.flatMap(c => c.blocks).find(b => b.id === row.blockId)?.takes.find(take => take.n === row.take)?.file;
        return <li key={row.blockId}>
          <button {...help.control("batch")} type="button" className="underline" onClick={() => onJump(row.blockId)}>{row.blockId}</button> · #{row.take} · {t("directorReview.listenOnly")}
          {file && <audio {...help.control("batch")} controls preload="none" aria-label={t("directorReview.candidate")} src={speechApi.takeUrl(pid,file)} />}
        </li>;
      })}</ul>
      {!!terminal.alreadyCurrent.length && <p>{t("actingBatch.current")}: {terminal.alreadyCurrent.join(", ")}</p>}
      {terminal.nextBlock && lines.some(line => line.id === terminal.nextBlock && !line.hidden) && <button {...help.control("resume")} type="button" className={reviewButton}
        onClick={() => { clearPreview(); setResume(terminal.nextBlock ?? undefined); }}>{t("actingBatch.prepareResume")}</button>}
    </>}
    {actions && !frozen && <details open={entry ? true : undefined}>
      <summary {...help.control("batch")}>{t("actingBatch.configure")}</summary>
      <fieldset className="space-y-2" disabled={busy}>
        <label>{t("actingScenes.chapter")} <select {...help.control("batch")} value={chapter} onChange={e => { setChapter(e.target.value); setSelected([]); setResume(undefined); setFilter(""); clearPreview(); }}>
          {project.chapters.map((c,i) => <option key={c.id} value={c.id}>{c.title || i + 1}</option>)}
        </select></label>
        <p>{t("actingBatch.selected", { count: chosen.length, max: MAX_BATCH_BLOCKS })}</p>
        <label>{t("actingBatch.filter")} <input {...help.control("batch")} value={filter} onChange={e => setFilter(e.target.value)} /></label>
        <ul className="max-h-40 overflow-auto">{rows.map(b => <li key={b.id}>
          <label><input {...help.control("batch")} type="checkbox" checked={chosen.includes(b.id)} disabled={b.hidden || (!chosen.includes(b.id) && chosen.length >= MAX_BATCH_BLOCKS)}
            onChange={e => { setSelected(e.target.checked ? [...chosen,b.id] : chosen.filter(id => id !== b.id)); clearPreview(); }} /> {b.speaker}: {b.text.slice(0,72)}</label>
          {b.hidden && ` · ${t("actingBatch.hidden")}`}
          {(b.review === "approved" || b.approved_take != null) && ` · ${t("actingBatch.protected")}`}
        </li>)}</ul>
        {lines.length > 100 && <p>{t("actingBatch.filterHint")}</p>}
        {resume && <p>{t("actingBatch.resume")} {resume} <button {...help.control("batch")} type="button" className={reviewButton}
          onClick={() => { setResume(undefined); clearPreview(); }}>{t("common.cancel")}</button></p>}
        <button {...help.control("batch")} type="button" className={reviewButton} disabled={!chosen.length} onClick={() => void previewBatch()}>{t("actingBatch.preview")}</button>
        {preview && <section className="space-y-1">
          <ul>{preview.rows.map(row => {
            const out = row.outcome;
            const batchReason = out.status === "blocked" ? reasons.find(r => r === out.reason) : undefined;
            const reason = batchReason ? t(`actingBatch.${batchReason}`)
              : out.status === "blocked" ? actingError(out.reason) : undefined;
            return <li key={row.blockId} className="border rounded p-1">
              <p>{row.blockId} · {t(`actingBatch.${out.status}`)}{row.staleHistory && ` · ${t("actingBatch.historyStale")}`}
                {out.status === "current" && ` · #${out.take}`}
                {reason && ` · ${reason}`}</p>
              {out.status === "ready" && <>
                <ul>{out.losses.map((loss,i) => <li key={i}>{loss}</li>)}</ul>
                <label><input {...help.control("losses")} type="checkbox" checked={approved.includes(row.blockId)} onChange={e =>
                  setApproved(e.target.checked ? [...approved,row.blockId] : approved.filter(id => id !== row.blockId))} /> {t("actingBatch.acceptRow")}</label>
              </>}
            </li>;
          })}</ul>
          <button {...help.control("batch")} type="button" className={reviewButton} {...PERSON_ONLY} disabled={!approved.length}
            onClick={e => { if (byPerson(e)) void start(); }}>{t("actingBatch.start", { count: approved.length })}</button>
        </section>}
      </fieldset>
    </details>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
