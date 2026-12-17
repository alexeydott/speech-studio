import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import type { Comparison } from "../../lib/directorReview";
import type { JevMode, JevReport } from "../../lib/performance/jev";
import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { reviewButton } from "../speech/directorReviewUi";

export default function JevReview({ comparison, automatic, inspect }: {
  comparison: Comparison;
  automatic: boolean;
  inspect(comparison: Comparison, mode: JevMode, signal: AbortSignal): Promise<JevReport>;
}) {
  const { t, i18n } = useTranslation();
  const help = useActingHelp("jev");
  const [report, setReport] = useState<JevReport>();
  const [state, setState] = useState<"idle" | "running" | "failed" | "done">("idle");
  const request = useRef<AbortController | null>(null);
  const run = useCallback(async () => {
    if (request.current) return;
    const op = new AbortController();
    request.current = op;
    setState("running");
    try {
      const result = await inspect(comparison, automatic ? "automatic" : "manual", op.signal);
      if (!op.signal.aborted) { setReport(result); setState("done"); }
    } catch {
      if (!op.signal.aborted) setState("failed");
    } finally {
      if (request.current === op) request.current = null;
    }
  }, [automatic, comparison, inspect]);
  useEffect(() => {
    // Only mounted after the explicitly requested comparison, in Assisted with opt-in.
    const start = automatic ? window.setTimeout(() => void run(),0) : undefined;
    return () => { window.clearTimeout(start); request.current?.abort(); request.current = null; };
  }, [automatic,run]);
  const fmt = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 3 });
  const p = report?.pronunciation;
  return <section aria-label={t("actingJev.open")} className="space-y-2 rounded border border-[var(--color-border)] p-2 text-xs">
    <ActingHelpNotes help={help} visible="jev" />
    {((!automatic && state === "idle") || state === "failed") &&
      <button type="button" {...help.control("jev")} {...PERSON_ONLY} className={reviewButton}
        onClick={e => { if (byPerson(e)) void run(); }}>{t(state === "failed" ? "actingJev.retry" : "actingJev.run")}</button>}
    {state === "running" && <p role="status">{t("actingJev.running")}</p>}
    {state === "failed" && <p role="alert">{t("actingJev.failed")}</p>}
    {report && <div role="status" className="space-y-1">
      <p>{t(`actingJev.${report.status}`)}</p>
      {report.shortlist && <p className="font-semibold">{t(`actingJev.${report.shortlist}`)}</p>}
      {p && <>
        <p>{t("actingJev.clip", { take: p.take, language: p.language, start: fmt.format(p.start), end: fmt.format(p.end) })}</p>
        <ul><li>{t("actingJev.accent")}: {t(`actingJev.${p.accent}`)}</li><li>{t("actingJev.clarity")}: {t(`actingJev.${p.clarity}`)}</li></ul>
      </>}
      {report.joins.length > 0 && <ul className="space-y-1">{report.joins.map(j =>
        <li key={j.candidateSide}>{t(j.candidateSide === "left" ? "actingJev.joinAfter" : "actingJev.joinBefore", {
          left: j.leftTake, right: j.rightTake, start: fmt.format(j.start), end: fmt.format(j.end), boundary: fmt.format(j.boundary),
        })}: <strong>{t(`actingJev.${j.answer}`)}</strong></li>)}</ul>}
    </div>}
  </section>;
}
