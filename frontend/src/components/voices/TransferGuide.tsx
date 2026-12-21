import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../../lib/api";

/** This is the same offline guide exposed to agents. Author-controlled open; remote content and HTML are never executed. */
export default function TransferGuide() {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const [result, setResult] = useState<{ requested: string; lang: string; text: string | null } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const lang = i18n.resolvedLanguage ?? i18n.language;
  useEffect(() => {
    if (!open) return;
    const ctrl = new AbortController();
    api.voiceTransferGuide(lang, ctrl.signal).then(r => {
      if (!ctrl.signal.aborted) setResult({ requested: lang, lang: r.lang, text: r.text });
    }, () => {
      if (!ctrl.signal.aborted) setResult({ requested: lang, lang, text: null });
    });
    return () => ctrl.abort();
  }, [lang, open, attempt]);
  return <details className="space-y-2 text-xs" onToggle={e => setOpen(e.currentTarget.open)}>
    <summary className="cursor-pointer font-medium">{t("voices.transferGuide")}</summary>
    {open && (result?.requested !== lang ? <p role="status">{t("voices.transferWorking")}</p>
      : result.text === null ? <p role="alert">{t("voices.transferGuideError")} <button type="button" className="underline" onClick={() => { setResult(null); setAttempt(n => n + 1); }}>{t("voices.transferRetry")}</button></p>
      : <div lang={result.lang} className="max-h-64 overflow-auto whitespace-pre-wrap break-words text-[var(--color-muted)]" tabIndex={0}>{result.text}</div>)}
  </details>;
}
