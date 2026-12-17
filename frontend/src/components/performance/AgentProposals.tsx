import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useTranslation } from "react-i18next";
import { PERFORMANCE_REQUESTS_CHANGED, useChanged } from "../../lib/mcpBridge";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { proposalDestination, type ActingProposal, type ProposalActions, type ProposalDecision, type ProposalDestination } from "../../lib/performance/proposals";
import type { SpeechProject } from "../../lib/speech";
import Hint from "../Hint";
import { reviewButton } from "../speech/directorReviewUi";

type Notice = "unavailable" | "stale" | "opened" | "declined";
type Props = { pid: string; project: SpeechProject; actions?: ProposalActions; canOpen?: (destination: ProposalDestination) => boolean; open: (destination: ProposalDestination) => boolean };

export default function AgentProposals({ pid, project, actions, canOpen, open }: Props) {
  const { t } = useTranslation();
  const declineHint = useId();
  const [listed, setListed] = useState<{ owner: ProposalActions; rows: ActingProposal[] }>();
  const [notice, setNotice] = useState<{owner: ProposalActions; value: Notice}>();
  const [busy, setBusy] = useState<ProposalActions>();
  const [wake, setWake] = useState(0);
  const task = useRef<AbortController | null>(null);
  const current = useRef({actions,project,canOpen,open});
  useLayoutEffect(() => { current.current = {actions,project,canOpen,open}; }, [actions,project,canOpen,open]);
  useChanged(PERFORMANCE_REQUESTS_CHANGED, (event) => { if (actions && event.pid === pid) setWake(n => n + 1); });

  useEffect(() => () => { task.current?.abort(); task.current = null; }, [actions]);
  useEffect(() => {
    if (!actions) return;
    const scope = new AbortController();
    let polling = false;
    let missing = false;
    async function poll() {
      if (scope.signal.aborted || polling || missing || task.current ||
        document.visibilityState !== "visible" || !document.hasFocus()) return;
      polling = true;
      try {
        const rows = await actions!.list(scope.signal);
        if (scope.signal.aborted || task.current || current.current.actions !== actions) return;
        missing = rows === null;
        setListed({owner:actions!,rows:rows ?? []});
        setNotice(prior => prior && prior.owner === actions && prior.value === "unavailable" ? undefined : prior);
      } catch {
        if (!scope.signal.aborted && current.current.actions === actions) {
          setListed(undefined); setNotice({owner:actions!,value:"unavailable"});
        }
      } finally { polling = false; }
    }
    window.addEventListener("focus",poll);
    document.addEventListener("visibilitychange",poll);
    void poll();
    return () => {
      scope.abort();
      window.removeEventListener("focus",poll);
      document.removeEventListener("visibilitychange",poll);
    };
  }, [actions,wake]);

  const rows = listed?.owner === actions ? listed?.rows ?? [] : [];
  const status = notice?.owner === actions ? notice?.value : undefined;

  async function respond(row: ActingProposal, choice: ProposalDecision) {
    if (!actions || task.current || current.current.actions !== actions) return;
    const before = choice === "open" && proposalDestination(current.current.project,row);
    if (choice === "open" && (!before || current.current.canOpen?.(before) === false)) { setNotice({owner:actions,value:"stale"}); return; }
    const operation = new AbortController();
    task.current = operation;
    setBusy(actions); setNotice(undefined);
    try {
      const replied = await actions.respond(row,choice,operation.signal);
      if (operation.signal.aborted || current.current.actions !== actions) return;
      if (choice === "open" && replied) {
        const destination = proposalDestination(current.current.project,replied);
        if (!destination || current.current.canOpen?.(destination) === false ||
          !flushSync(() => current.current.open(destination))) {
          setNotice({owner:actions,value:"stale"});
          return;
        }
        if (operation.signal.aborted || current.current.actions !== actions) return;
        await actions.acknowledgeOpen(replied,operation.signal);
        if (operation.signal.aborted || current.current.actions !== actions) return;
        setNotice({owner:actions,value:"opened"});
      } else if (choice === "decline" && replied === null) setNotice({owner:actions,value:"declined"});
      else setNotice({owner:actions,value:"stale"});
    } catch {
      if (!operation.signal.aborted && current.current.actions === actions) setNotice({owner:actions,value:"stale"});
    } finally {
      if (task.current === operation) {
        task.current = null; setBusy(undefined);
        if (!operation.signal.aborted && current.current.actions === actions) {
          setListed(prior => prior?.owner === actions ? {...prior,rows:prior.rows.filter(candidate => candidate.proposal_id !== row.proposal_id)} : prior);
          setWake(n => n + 1);
        }
      }
    }
  }

  if (!actions || (!rows.length && !status)) return null;
  return <section aria-label={t("actingProposal.title")} className="mx-5 my-2 space-y-2 rounded border border-[var(--color-border)] p-2 text-xs">
    <h3 className="font-medium">{t("actingProposal.title")} <Hint text={t("actingProposal.safe")} /></h3>
    <p>{t("actingProposal.safe")}</p>
    <span className="sr-only" id={declineHint}>{t("actingProposal.declineHint")}</span>
    {status && <p role="status">{t(`actingProposal.${status}`)}</p>}
    <ul className="space-y-1">{rows.map(row => {
      const target = proposalDestination(project,row);
      const chapter = project.chapters.find(c => c.id === row.chapter || c.blocks.some(b => b.id === row.bid));
      const index = chapter?.blocks.findIndex(b => b.id === row.bid) ?? -1;
      return <li key={row.proposal_id} className="space-x-2">
        <strong>{t(`actingProposal.${row.mode}`)}</strong>
        {chapter && <span>{t("actingScenes.chapter")} {project.chapters.indexOf(chapter) + 1}</span>}
        {index >= 0 && <span>{t("actingProposal.block", { number: index + 1 })}</span>}
        {row.take != null && <span>{t("actingProposal.take", { number: row.take })}</span>}
        {row.profile && <span>{row.profile}</span>}
        {!!row.selected_ids?.length && <span>{t("actingProposal.count", { number: row.selected_ids.length })}</span>}
        <button type="button" className={reviewButton} title={t("actingProposal.safe")} {...PERSON_ONLY} disabled={!target || canOpen?.(target) === false || busy === actions}
          onClick={e => { if (byPerson(e)) void respond(row,"open"); }}>{t("actingProposal.open")}</button>
        <button type="button" className={reviewButton} title={t("actingProposal.declineHint")} aria-describedby={declineHint} {...PERSON_ONLY} disabled={busy === actions}
          onClick={e => { if (byPerson(e)) void respond(row,"decline"); }}>{t("actingProposal.decline")}</button>
      </li>;
    })}</ul>
  </section>;
}
