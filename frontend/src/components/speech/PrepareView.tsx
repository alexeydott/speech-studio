import { useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import { speechApi, type DramaIpaMode, type PrepLayer, type TextPreview } from "../../lib/speech";
import { DICTIONARY_CHANGED, PROJECT_CHANGED, useChanged } from "../../lib/mcpBridge";
import type { ProjectSnapshotActivity } from "../../lib/useSpeechProject";
import { errorText } from "../../lib/voices";
import StressAudition, { type StressAuditionScope } from "./StressAudition";
import type { IpaTrial } from "../../lib/ipaAnnotations";

const LAYER_TINT: Record<PrepLayer, string> = {
  ssml: "text-[#8fc8ff] border-[#8fc8ff]/40",
  dictionary: "text-[#b8a4ff] border-[#b8a4ff]/40",
  normalizer: "text-[#7ee0c3] border-[#7ee0c3]/40",
  stress: "text-[#ffc46b] border-[#ffc46b]/40",
  engine: "text-[var(--color-muted)] border-[var(--color-border)]",
};

type Input = { pid: string; block: string; text: string; engine?: string };

export type DramaIpaBlockScope = {
  mode: DramaIpaMode;
  revision?: number;
  activity: ProjectSnapshotActivity;
  isCurrent: () => boolean;
  reload: () => unknown;
};

export default function PrepareView({ trial, stressAudition, initialIpaTrial, ...input }: Input & {
  trial?: DramaIpaBlockScope; stressAudition?: StressAuditionScope; initialIpaTrial?: IpaTrial;
}) {
  return trial ? <SavedTrialView key={input.pid} input={input} trial={trial} /> : <>
    <PlainView {...input} />
    {stressAudition && <StressAudition key={initialIpaTrial?.token ?? "manual"} pid={input.pid} bid={input.block} text={input.text}
      scope={stressAudition} engine={input.engine} initialTrial={initialIpaTrial} />}
  </>;
}

function SavedTrialView({ input, trial }: { input: Input; trial: DramaIpaBlockScope }) {
  const { t } = useTranslation();
  const { revision, mode, activity } = trial;
  const { busy } = useSyncExternalStore(activity.subscribe, activity.read, activity.read);
  const [request, setRequest] = useState(0);
  const [latestRevision, setLatestRevision] = useState<number>();
  useChanged(DICTIONARY_CHANGED, () => setRequest(n => n + 1));
  useChanged(PROJECT_CHANGED, n => {
    if (n.changed === "everything") {
      setLatestRevision(undefined);
      setRequest(r => r + 1);
    } else if (n.pid === input.pid && n.rev !== undefined) {
      const fresh = n.rev;
      setLatestRevision(old => Math.max(old ?? fresh, fresh));
    }
  });
  const retry = () => { setRequest(n => n + 1); void trial.reload(); };
  const current = revision !== undefined && (latestRevision === undefined || revision >= latestRevision) && !busy && trial.isCurrent();
  return <>
    {current ? <SavedTrialRequest key={JSON.stringify([input.block, input.text, input.engine, mode, revision, request])}
      input={input} revision={revision} mode={mode} /> :
      <p className="text-[11px] text-[var(--color-muted)]" role="status">{t("dramaIpa.savedBlockNeeded")}</p>}
    <button type="button" className="mt-1 text-[11px] text-[var(--color-accent)] underline" onClick={retry}>{t("dramaIpa.refreshBlock")}</button>
  </>;
}

function SavedTrialRequest({ input: { pid, block, text, engine }, mode, revision }: { input: Input; mode: DramaIpaMode; revision: number }) {
  const { t } = useTranslation();
  const [result, setResult] = useState<TextPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const request = new AbortController();
    speechApi.prepare(text, pid, block, engine, revision, request.signal).then(r => {
      if (request.signal.aborted) return;
      const trial = r?.drama_ipa;
      if (!trial || trial.revision !== revision || trial.mode !== mode || trial.source !== text ||
          typeof trial.expected_effective_text !== "string" || trial.requires_optional_export !== (mode !== "plain") ||
          !r.prepared?.engine_text || typeof r.prepared.engine_text !== "string") {
        setError("");
      } else {
        setResult(r);
      }
    }, (e: unknown) => { if (!request.signal.aborted) setError(errorText(e)); });
    return () => request.abort();
  }, [pid, block, text, engine, revision, mode]);
  if (error !== null) return <p role="alert" className="text-[11px] text-[var(--color-warn)] break-words">{error || t("dramaIpa.savedBlockNeeded")}</p>;
  if (!result?.drama_ipa) return <p className="text-[11px] text-[var(--color-muted)]" role="status">{t("dramaIpa.loading")}</p>;
  const trial = result.drama_ipa;
  return <div className="space-y-1.5 text-[12px]">
    <p className="text-[11px] text-[var(--color-muted)]">{t("dramaIpa.savedPreviewHint")}</p>
    <dl className="space-y-1">
      <dt>{t("dramaIpa.savedSource")}</dt><dd className="whitespace-pre-wrap break-words">{trial.source}</dd>
      <dt>{t("dramaIpa.sent")}</dt><dd className="whitespace-pre-wrap break-words font-mono">{result.prepared.engine_text}</dd>
      {trial.mode === "compat" && <><dt>{t("dramaIpa.expected")}</dt><dd className="whitespace-pre-wrap break-words font-mono">{trial.expected_effective_text}</dd></>}
    </dl>
    {trial.requires_optional_export && <p className="text-[11px] text-[var(--color-muted)]">{t("dramaIpa.requiresDll")}</p>}
    {trial.mode === "compat" && <p className="text-[11px] text-[var(--color-muted)]">{t("dramaIpa.scope")}</p>}
    <p className="text-[11px] text-[var(--color-muted)]">{t("dramaIpa.listen")}</p>
  </div>;
}

/** Ordinary projects still preview editable drafts, with each layer's changes. */
function PlainView({ pid, block, text, engine }: Input) {
  const { t } = useTranslation();
  const [result, setResult] = useState<TextPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  useEffect(() => {
    let live = true;
    const timer = window.setTimeout(() => {
      setBusy(true);
      speechApi.prepare(text, pid, block, engine).then(
        (r) => { if (live) { setResult(r); setError(null); } },
        (e: unknown) => { if (live) setError(errorText(e)); },
      ).finally(() => { if (live) setBusy(false); });
    }, 400);
    return () => { live = false; window.clearTimeout(timer); };
  }, [pid, block, text, engine]);

  if (error) return <p role="alert" className="text-[11px] text-[var(--color-warn)]">{error}</p>;
  if (!result) return <Loader2 size={13} className="animate-spin text-[var(--color-muted)]" />;
  const p = result.prepared;
  const notes = [
    p.ignored.stress && t("prep.ignoredStress"),
    p.ignored.accent && t("prep.ignoredAccent"),
    p.ignored.phonemes && t("prep.ignoredPhonemes"),
    p.ignored.unknown_tags.length > 0 && t("prep.ignoredTags", { tags: p.ignored.unknown_tags.join(" ") }),
    p.ignored_phonemes.length > 0 && t("prep.ignoredDictPhonemes", { words: p.ignored_phonemes.join(", ") }),
    result.stress_missing && t("prep.stressMissing"),
  ].filter(Boolean) as string[];
  return (
    <div className={`space-y-1.5 text-[12px] ${busy ? "opacity-70" : ""}`}>
      <p className="mono text-[12px] leading-relaxed text-[var(--color-text)] break-words">{p.engine_text || "—"}</p>
      {p.steps.length > 0 && (
        <ul className="flex flex-wrap gap-1">
          {p.steps.map((s, i) => (
            <li key={i} title={`${t(`prep.layer_${s.layer}`)} · ${s.rule}`} className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded border text-[11px] ${LAYER_TINT[s.layer]}`}>
              <span className="text-[var(--color-muted)] line-through decoration-1">{s.from}</span>→<span>{s.to}</span>
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-x-3 text-[10px] text-[var(--color-muted)]">
        {(["dictionary", "normalizer", "stress"] as const).map((l) => <span key={l} className={LAYER_TINT[l].split(" ")[0]}>● {t(`prep.layer_${l}`)}</span>)}
      </div>
      {p.unknown.length > 0 && <p className="text-[11px] text-[var(--color-warn)]">{t("prep.unknown", { words: [...new Set(p.unknown)].join(", ") })}</p>}
      {p.broken.length > 0 && <p className="text-[11px] text-[var(--color-warn)]">{t("prep.broken", { n: p.broken.length })}</p>}
      {notes.map((n) => <p key={n} className="text-[11px] text-[var(--color-muted)]">{n}</p>)}
    </div>
  );
}
