import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { FlaskConical } from "lucide-react";
import { speechApi, type DramaIpaMode, type DramaIpaPreview } from "../../lib/speech";
import { errorText } from "../../lib/voices";
import VoicePicker from "./VoicePicker";

const modes = ["plain", "ipa", "compat"] as const;
const label = "block text-[11px] text-[var(--color-muted)] space-y-1";
const field = "w-full bg-[var(--color-surface-2)] border border-[var(--color-border)] rounded-lg px-2 py-1.5 text-[12px]";
const action = "inline-flex items-center gap-2 rounded-lg border border-[var(--color-border)] px-3 py-2 text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40";

/** An explicit, local test set. Nothing in this panel modifies the author's text or settings. */
export default function DramaIpaCorpus({ initialVoice, busy, onCreate }: {
  initialVoice: string | null; busy: boolean; onCreate: (mode: DramaIpaMode, voice: string | null) => void;
}) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<DramaIpaMode>("plain");
  const [voice, setVoice] = useState(initialVoice);
  const hint = useId();
  return <section className="space-y-2 rounded-lg border border-[var(--color-border)] p-3" aria-label={t("speech.corpusSets.ru_drama_ipa")} aria-describedby={hint}>
    <p id={hint} className="text-[12px]">{t("dramaIpa.intro")}</p>
    <fieldset className="space-y-2" disabled={busy}>
      <label className={label}>{t("dramaIpa.mode")}
        <select value={mode} className={field} aria-describedby={hint} onChange={e => {
          const choice = modes.find(v => v === e.target.value);
          if (choice) setMode(choice);
        }}>{modes.map(v => <option key={v} value={v}>{t(`dramaIpa.modes.${v}`)}</option>)}</select>
      </label>
      <div className={label}>
        <span>{t("speech.voice")}</span>
        <VoicePicker value={voice} onChange={setVoice} engine="drama3" label={t("speech.voice")} className={field} />
        <p>{t("dramaIpa.voiceHint")}</p>
      </div>
    </fieldset>
    <Preview key={mode} mode={mode} busy={busy} onCreate={() => onCreate(mode, voice)} />
  </section>;
}

function Preview({ mode, busy, onCreate }: { mode: DramaIpaMode; busy: boolean; onCreate: () => void }) {
  const { t } = useTranslation();
  const [preview, setPreview] = useState<DramaIpaPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const notes = useId();
  useEffect(() => {
    const request = new AbortController();
    speechApi.dramaIpaPreview(mode, request.signal).then(data => {
      if (request.signal.aborted) return;
      if (!data || data.mode !== mode || typeof data.supported_platform !== "boolean" || data.requires_optional_export !== (mode !== "plain") || !Array.isArray(data.cases)
        || !data.cases.length || data.cases.some(row => !row || [row.id, row.source, row.engine_text, row.expected_effective_text].some(v => typeof v !== "string"))) {
        setError(""); // The old or incompatible reply is not a usable preview.
        return;
      }
      setPreview(data);
    }, e => { if (!request.signal.aborted) setError(errorText(e)); });
    return () => request.abort();
  }, [mode, attempt]);

  return <>
    {error !== null ? <div className="space-y-1">
      <p role="alert" className="text-[12px] text-[var(--color-warn)] break-words">{t("dramaIpa.failed")}{error && ` ${error}`}</p>
      <button type="button" className={action} onClick={() => { setError(null); setAttempt(n => n + 1); }}>{t("dramaIpa.retry")}</button>
    </div> : !preview ? <p role="status" className={label}>{t("dramaIpa.loading")}</p> : <>
      <p className={label}>{t("dramaIpa.previewHint")}</p>
      <div className="space-y-1">
        {preview.cases.map(row => <details key={row.id} className="rounded border border-[var(--color-border)] p-2 text-[12px]">
          <summary className="cursor-pointer break-words">{row.source}</summary>
          <dl className="mt-2 space-y-1">
            <dt className={label}>{t("dramaIpa.sent")}</dt><dd className="whitespace-pre-wrap break-words font-mono">{row.engine_text}</dd>
            {mode === "compat" && <><dt className={label}>{t("dramaIpa.expected")}</dt><dd className="whitespace-pre-wrap break-words font-mono">{row.expected_effective_text}</dd></>}
          </dl>
        </details>)}
      </div>
    </>}
    <p id={notes} className="space-y-1 text-[11px] text-[var(--color-muted)]">
      {preview?.supported_platform === false && <span className="block">{t("dramaIpa.windowsOnly")}</span>}
      {preview?.supported_platform && preview.requires_optional_export && <span className="block">{t("dramaIpa.requiresDll")}</span>}
      {mode === "compat" && <span className="block">{t("dramaIpa.scope")}</span>}
      <span className="block">{t("dramaIpa.listen")}</span>
    </p>
    <button type="button" className={action} disabled={!preview?.supported_platform || busy} onClick={onCreate} aria-describedby={notes}>
      <FlaskConical size={15} aria-hidden="true" />{t("dramaIpa.create")}
    </button>
  </>;
}
