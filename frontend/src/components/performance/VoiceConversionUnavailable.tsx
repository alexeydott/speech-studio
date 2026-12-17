import { useActingHelp } from "../../lib/performance/actingHelp";
import { useTranslation } from "react-i18next";

// U06 negative path: intentionally no callbacks, transport or fallback.
// A separate native route would require its own approved capability contract.
export default function VoiceConversionUnavailable() {
  const help = useActingHelp("conversion");
  const { t } = useTranslation();
  return <aside aria-describedby={help.notes[0].id} role="note" aria-label={t("actingLine.voiceConversionTitle")}
    className="space-y-1 rounded border border-[var(--color-border)] p-2 text-xs text-[var(--color-muted)]">
    <p className="font-medium">{t("actingLine.voiceConversionTitle")}</p>
    <p>{t("actingLine.voiceConversionUnavailable")}</p>
    <p id={help.notes[0].id}>{help.notes[0].text}</p>
  </aside>;
}
