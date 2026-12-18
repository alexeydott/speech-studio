import { useTranslation } from "react-i18next";
import type { DramaIpaEvidence, DramaIpaMode } from "../../lib/speech";

export function DramaIpaProjectNote({ mode }: { mode?: DramaIpaMode | null }) {
  const { t } = useTranslation();
  if (!mode) return null;
  return <p role="note" className="mb-3 rounded-lg border border-[var(--color-border)] px-3 py-2 text-[12px] text-[var(--color-muted)]">{t("dramaIpa.fixedProject")}</p>;
}

export function DramaIpaBlockNote({ evidence }: { evidence?: DramaIpaEvidence }) {
  const { t } = useTranslation();
  if (evidence !== "unverified_audio") return null;
  return <p role="note" className="mt-0.5 text-[11px] text-[var(--color-warn)]">{t("dramaIpa.unverifiedAudio")}</p>;
}
