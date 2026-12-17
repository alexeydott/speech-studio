import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Comparison } from "../../lib/directorReview";
import type { TakeEvidence as Evidence } from "../../lib/performance/editor";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import { reviewButton } from "../speech/directorReviewUi";

export default function TakeEvidence({ comparison, inspect }: {
  comparison: Comparison;
  inspect(comparison: Comparison, signal: AbortSignal): Promise<Evidence>;
}) {
  const help = useActingHelp("evidence");
  const { t, i18n } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [value, setValue] = useState<Evidence>();
  const op = useRef<AbortController | null>(null);
  useEffect(() => () => { op.current?.abort(); }, []);
  const fmt = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 });
  async function run() {
    if (op.current) return;
    const request = new AbortController();
    op.current = request;
    setBusy(true);
    setValue(undefined);
    setError("");
    try {
      const result = await inspect(comparison, request.signal);
      if (!request.signal.aborted) setValue(result);
    } catch (e) {
      if (!request.signal.aborted) setError(errorText(e));
    } finally {
      if (op.current === request) { op.current = null; if (!request.signal.aborted) setBusy(false); }
    }
  }
  return <section className="space-y-1 border rounded p-2">
    <ActingHelpNotes help={help} visible="evidence" />
    <button {...help.control("evidence")} type="button" {...PERSON_ONLY} className={reviewButton} disabled={busy}
      onClick={e => { if (byPerson(e)) void run(); }}>{t("actingEvidence.inspect")}</button>
    {error && <p role="alert">{error}</p>}
    {value && <div role="status">
      <p>{t(`actingEvidence.${value.status}`)}</p>
      <ul>{value.sides.map(s => <li key={s.take}>#{s.take}: {t(`actingEvidence.${s.audioStatus}`)}
        {s.contrastDb != null && ` · ${t("actingEvidence.dynamic", { value: fmt.format(s.contrastDb) })}`}
        {s.spanSt != null && ` · ${t("actingEvidence.pitch", { value: fmt.format(s.spanSt) })}`}
        {s.measuredQuiet && <p>{t("actingEvidence.measuredPause", {
          base:fmt.format(s.measuredQuiet.baselineQuietMs), target:fmt.format(s.measuredQuiet.requestedQuietMs),
          dry:fmt.format(s.measuredQuiet.dryQuietMs), final:fmt.format(s.measuredQuiet.finalQuietMs),
        })}</p>}
      </li>)}</ul>
      <p>{t("actingEvidence.noApproval")}</p>
    </div>}
  </section>;
}
