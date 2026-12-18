import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Download, RefreshCw } from "lucide-react";
import { SetupError } from "../../lib/api";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import {
  IPA_DICTIONARY_SETTINGS_PART, ipaDictionaryDownload,
  type DownloadableIpaDictionary, type IpaDictionaryDownloadStatus,
} from "../../lib/ipaDictionaryDownload";
import ConfirmDialog from "../ConfirmDialog";
import DownloadProgress from "../DownloadProgress";

const button = "inline-flex items-center gap-1 rounded-md border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
const statuses = {
  missing: "ipaDictionary.missing", installed: "ipaDictionary.installed", blocked: "ipaDictionary.blocked",
  unavailable: "ipaDictionary.unavailable",
} as const;
const errors = {
  forbidden: "ipaDictionary.desktopOnly", unsupported: "ipaDictionary.unsupported", unknown_component: "ipaDictionary.changed",
  busy: "ipaDictionary.busy", unsafe_destination: "ipaDictionary.unsafeDestination", conflict: "ipaDictionary.existingFile",
} as const;
const unknown = { start: "ipaDictionary.startUnknown", stop: "ipaDictionary.stopUnknown" } as const;
type ControlError = typeof errors[keyof typeof errors] | typeof unknown[keyof typeof unknown];
const sameAsset = (a: DownloadableIpaDictionary, b: DownloadableIpaDictionary) =>
  a.id === b.id && a.name === b.name && a.size === b.size && a.sha256 === b.sha256 && a.source === b.source &&
  a.sourceUrl === b.sourceUrl && a.license === b.license && a.licenseUrl === b.licenseUrl;

export default function IpaDictionariesSection() {
  const { t, i18n } = useTranslation();
  const title = useId();
  const [status, setStatus] = useState<IpaDictionaryDownloadStatus>();
  const [pending, setPending] = useState<DownloadableIpaDictionary>();
  const [loading, setLoading] = useState(true);
  const [readFailed, setReadFailed] = useState(false);
  const [working, setWorking] = useState<string>();
  const [error, setError] = useState<{ id: string; reason: ControlError }>();
  const mounted = useRef(false);
  const reading = useRef<AbortController | null>(null);
  const writing = useRef(false);

  const refresh = useCallback(async () => {
    if (!mounted.current || reading.current) return;
    const request = new AbortController();
    reading.current = request;
    setLoading(true);
    try {
      const next = await ipaDictionaryDownload.status(request.signal);
      if (!request.signal.aborted) { setStatus(next); setReadFailed(false); }
    } catch {
      if (!request.signal.aborted) setReadFailed(true);
    } finally {
      if (reading.current === request) {
        reading.current = null;
        if (!request.signal.aborted) setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    let open = true;
    queueMicrotask(() => { if (open) void refresh(); });
    return () => {
      open = false;
      mounted.current = false;
      reading.current?.abort();
      reading.current = null;
    };
  }, [refresh]);

  const running = status?.active?.status === "downloading";
  useEffect(() => {
    if (!running) return;
    const tick = window.setInterval(() => { if (!writing.current) void refresh(); }, 1000);
    return () => window.clearInterval(tick);
  }, [refresh, running]);

  const available = (c: DownloadableIpaDictionary) => status?.canDownload === true && c.status === "missing" &&
    !running && !working && !readFailed && !loading;
  const transaction = async (id: string, action: () => Promise<void>, uncertain: ControlError) => {
    if (writing.current || !mounted.current) return;
    writing.current = true;
    reading.current?.abort();
    reading.current = null;
    setWorking(id);
    setError(undefined);
    try {
      await action();
    } catch (e) {
      if (mounted.current) setError({ id, reason: e instanceof SetupError && Object.hasOwn(errors, e.code)
        ? errors[e.code as keyof typeof errors] : uncertain });
    } finally {
      await refresh();
      writing.current = false;
      if (mounted.current) setWorking(undefined);
    }
  };

  const confirmed = async (asset: DownloadableIpaDictionary) => {
    const current = status?.components.find(c => c.id === asset.id);
    if (!current || !sameAsset(asset, current) || !available(current)) {
      setPending(undefined);
      setError({ id: asset.id, reason: errors.unknown_component });
      return;
    }
    setPending(undefined);
    await transaction(asset.id, async () => {
      const active = await ipaDictionaryDownload.start(asset);
      if (mounted.current) setStatus(s => s && { ...s, active });
    }, unknown.start);
  };

  const stop = (componentId: string, jobId: string) => {
    if (!status?.canDownload || !running || status.active?.id !== jobId || status.active.ids[0] !== componentId ||
        status.active.phase === "stopping") return;
    void transaction(componentId, async () => {
      if (!await ipaDictionaryDownload.cancel(jobId) && mounted.current) setError({ id: componentId, reason: unknown.stop });
    }, unknown.stop);
  };

  const byteCount = (n: number) => new Intl.NumberFormat(i18n.resolvedLanguage ?? i18n.language).format(n);
  const nameOf = (component: DownloadableIpaDictionary) => component.id === "ipa-ruaccent-homographs" ? t("ipaDictionary.ruaccentHomographs") :
    component.id === "ipa-ruaccent-yo-homographs" ? t("ipaDictionary.ruaccentYo") : component.name;
  const pendingCurrent = pending && status?.components.find(c => c.id === pending.id);

  return <section aria-labelledby={title} data-settings-part={IPA_DICTIONARY_SETTINGS_PART}
    className="space-y-2 rounded-lg border border-[var(--color-border)] bg-[var(--color-surface-2)] px-2.5 py-2 text-[11px]">
    <div className="flex items-start justify-between gap-2">
      <div>
        <h4 id={title} tabIndex={-1} data-settings-focus="" className="text-[12px] font-medium">{t("ipaDictionary.title")}</h4>
        <p className="text-[var(--color-muted)]">{t("ipaDictionary.optional")}</p>
      </div>
      <button type="button" className={button} onClick={() => { if (!writing.current) { setError(undefined); void refresh(); } }}
        disabled={!!working || loading} title={t("ipaDictionary.refreshHint")}>
        <RefreshCw size={12} />{t("ipaDictionary.refresh")}
      </button>
    </div>
    {readFailed && <p role="alert" className="text-[var(--color-warn)]">{t("ipaDictionary.statusFailed")}</p>}
    {error && !status?.components.some(c => c.id === error.id) && <p role="alert" className="text-[var(--color-warn)]">{t(error.reason)}</p>}
    {loading && !status && <p role="status">{t("ipaDictionary.loading")}</p>}
    {running && (status?.components.length ?? 0) > 1 &&
      <p role="status" className="text-[var(--color-muted)]">{t("ipaDictionary.oneAtATime")}</p>}
    {status?.components.length === 0 && <p>{t("ipaDictionary.unsupported")}</p>}
    {!!status?.components.length && !status.canDownload && <p>{t("ipaDictionary.desktopOnly")}</p>}
    {status?.components.map(component => {
      const job = status.active?.ids.includes(component.id) ? status.active : null;
      const name = nameOf(component);
      return <div key={component.id} data-dictionary-component={component.id} aria-busy={working === component.id}
        className="space-y-1 border-t border-[var(--color-border)] pt-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div><strong>{name}</strong> · {t(statuses[component.status])}</div>
          {component.status === "missing" && status.canDownload && (!job || job.status === "completed") &&
            <button type="button" {...PERSON_ONLY} className={button} disabled={!available(component)}
              onClick={e => { if (byPerson(e) && !writing.current && available(component)) setPending(component); }}>
              <Download size={12} />{t("ipaDictionary.install", { name })}
            </button>}
        </div>
        <p className="text-[var(--color-muted)]">{t("ipaDictionary.details", {
          size: byteCount(component.size), source: component.source, license: component.license,
        })}</p>
        <details className="break-all text-[var(--color-muted)]">
          <summary className="cursor-pointer">{t("ipaDictionary.integrity")}</summary>
          <div>{t("ipaDictionary.checksum", { sha256: component.sha256 })}</div>
          <div>{t("ipaDictionary.sourceUrl", { url: component.sourceUrl })}</div>
          <div>{t("ipaDictionary.licenseUrl", { url: component.licenseUrl })}</div>
        </details>
        {error?.id === component.id && <p role="alert" className="text-[var(--color-warn)]">{t(error.reason)}</p>}
        {job && (job.status !== "completed" || component.status === "installed") &&
          <DownloadProgress job={job} onPause={() => stop(component.id, job.id)}
            onResume={() => { if (!writing.current && available(component)) setPending(component); }}
            authorActions={{
              stop: t("ipaDictionary.stop"), stopping: t("ipaDictionary.stopping"), stopped: t("ipaDictionary.stopped"),
              retry: t("ipaDictionary.retry", { name }),
              disabled: job.status === "downloading" ? !status.canDownload || !!working : !available(component),
            }} />}
      </div>;
    })}
    {pending && <ConfirmDialog confirmByPerson title={t("ipaDictionary.confirmTitle", { name: nameOf(pending) })}
      message={t("ipaDictionary.confirmMessage", { source: pending.source, size: byteCount(pending.size), license: pending.license })}
      confirmLabel={t("ipaDictionary.install", { name: nameOf(pending) })}
      disabled={!pendingCurrent || !sameAsset(pending, pendingCurrent) || !available(pendingCurrent)}
      onConfirm={() => confirmed(pending)} onCancel={() => setPending(undefined)} />}
  </section>;
}
