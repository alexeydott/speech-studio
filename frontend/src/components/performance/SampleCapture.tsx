import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import type { BeginEditorWrite } from "../../lib/performance/editor";
import type { AudioSlice, Storage, TextRevision } from "../../lib/performance/types";

type Intent = {
  sampleLang: string;
  storage: Storage;
  consent: true;
} & ({ purpose: "style" } | { purpose: "line"; reading: TextRevision });

interface Preview {
  assetId: string;
  audio: AudioSlice;
  expiresInSeconds: number;
  peaks: number[];
  quality: ("silence" | "clipping" | "check_edges")[];
}

/** A12 binds all operations to one project + owner + revision. Errors must be localized. */
export interface CaptureDriver {
  devices(): Promise<string[]>;
  start(intent: Intent, device: string): Promise<string>;
  pulse(session: string): Promise<number>;
  stop(session: string): Promise<Preview>;
  stage(intent: Intent, source: File | { block: string; take: number }): Promise<Preview>;
  listen(asset: string): Promise<Blob>;
  cancel(token: string): Promise<void>;
  saveSample(asset: string, trim: [number, number], consent: true): Promise<void>;
}

interface Props {
  driver: CaptureDriver;
  personOnly?: boolean;
  /** Includes the open editor instance, project, revision, source take and reading revision. */
  scopeKey: string;
  reading?: TextRevision;
  fixedSampleLang?: string;
  allowProject?: boolean;
  take?: { block: string; take: number };
  onConfirmed: (storage: Storage) => void; beginWrite?:BeginEditorWrite; writeBlocked?:boolean;
}

export default function SampleCapture(props: Props) {
  return <Editor key={props.scopeKey} {...props} />;
}

function Editor({ driver, reading, take, personOnly, onConfirmed, fixedSampleLang, allowProject, beginWrite, writeBlocked }: Props) {
  const help = useActingHelp("storage", "recording", "trim");
  const { t } = useTranslation();
  const [devices, setDevices] = useState<string[]>([]);
  const [device, setDevice] = useState("");
  const [sampleLang, setSampleLang] = useState(fixedSampleLang ?? "");
  const [storage, setStorage] = useState<Storage>(reading ? "session" : "parameters");
  const line = reading !== undefined;
  const [consent, setConsent] = useState(false);
  const [mic, setMic] = useState("");
  const [level, setLevel] = useState(0);
  const [preview, setPreview] = useState<Preview>();
  const [trim, setTrim] = useState<[number, number]>([0, 0]);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const active = useRef<{ token?: string; driver: CaptureDriver; url?: string } | null>(null);
  const audio = useRef<HTMLAudioElement>(null);

  useEffect(() => {
    let mounted = true;
    driver.devices().then((list) => {
      if (mounted) { setDevices(list); setDevice(list[0] ?? ""); }
    }, (e: unknown) => { if (mounted) setError(errorText(e)); });
    return () => { mounted = false; };
  }, [driver]);

  useEffect(() => {
    function abandon() {
      const op = active.current;
      active.current = null;
      if (op?.url) URL.revokeObjectURL(op.url);
      if (op?.token) void op.driver.cancel(op.token).catch((e: unknown) => setError(errorText(e)));
    }
    window.addEventListener("pagehide", abandon);
    return () => { window.removeEventListener("pagehide", abandon); abandon(); };
  }, []);

  function discard() {
    const op = active.current;
    active.current = null;
    if (op?.url) URL.revokeObjectURL(op.url);
    if (op?.token) void op.driver.cancel(op.token).catch((e: unknown) => setError(errorText(e)));
    setBusy(false);
    setSaving(false);
    setConsent(false);
    setPreview(undefined);
    setUrl("");
    setMic("");
    setLevel(0);
  }

  useEffect(() => {
    if (!mic || busy) return;
    const op = active.current;
    if (!op) return;
    let running = false;
    let stopped = false;
    const timer = window.setInterval(async () => {
      if (running || active.current !== op) return;
      running = true;
      try {
        const peak = await op.driver.pulse(mic);
        if (!stopped) setLevel(peak);
      } catch (e) {
        if (!stopped && active.current === op) { discard(); setError(errorText(e)); }
      } finally { running = false; }
    }, 350);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [mic, busy]);

  useEffect(() => {
    if (!preview || saving) return;
    const timer = window.setTimeout(() => {
      discard();
      setError(t("actingCapture.expired"));
    }, preview.expiresInSeconds * 1000);
    return () => window.clearTimeout(timer);
  }, [preview, saving, t]);

  const allowed = !!sampleLang.trim() && consent;
  async function run(source: File | { block: string; take: number } | "mic" | "stop") {
    if (!allowed || busy || (source !== "stop" && active.current)) return;
    let op: NonNullable<typeof active.current> = active.current ?? { driver };
    active.current = op;
    setBusy(true);
    setError("");
    const intent: Intent = { sampleLang: sampleLang.trim(), consent: true, storage,
      ...(line && reading ? { purpose: "line", reading } : { purpose: "style" }) };
    try {
      if (source === "mic") {
        const session = await op.driver.start(intent, device);
        if (op !== active.current) { await op.driver.cancel(session); return; }
        op = { ...op, token: session };
        active.current = op;
        setMic(session);
        return;
      }
      const next = source === "stop" ? await op.driver.stop(mic) : await op.driver.stage(intent, source);
      if (op !== active.current) {
        if (next.assetId !== op.token) await op.driver.cancel(next.assetId);
        return;
      }
      op = { ...op, token: next.assetId };
      active.current = op;
      setMic("");
      const blob = await op.driver.listen(next.assetId);
      if (op !== active.current) return;
      const url = URL.createObjectURL(blob);
      op = { ...op, url };
      active.current = op;
      setUrl(url);
      setTrim([next.audio.from, next.audio.to]);
      setPreview(next);
    } catch (e) {
      if (op === active.current) { discard(); setError(errorText(e)); }
    } finally { if (op === active.current) setBusy(false); }
  }

  async function commitSample() {
    const op = active.current;
    if (!op || !preview || saving || !allowed || !(trim[0] < trim[1])) return;
    const release=beginWrite?.();
    if (beginWrite && !release) return;
    setSaving(true);
    try {
      await op.driver.saveSample(preview.assetId, trim, true);
      if (op === active.current) { active.current = { ...op, token: undefined }; discard(); onConfirmed(storage); }
    } catch (e) {
      if (op === active.current) { discard(); setError(errorText(e)); }
    } finally { release?.(); }
  }

  return <section className="space-y-3 text-sm">
    <ActingHelpNotes help={help} visible="storage" />
    <h3 className="font-semibold">{t(line ? "actingCapture.line" : "actingCapture.style")}</h3>
    <p>{t("actingCapture.limits")}</p>
    <fieldset className="grid gap-2" disabled={busy || !!mic || !!preview}>
      <label>{t("actingCapture.language")} <input {...help.control("recording")} readOnly={!!fixedSampleLang} maxLength={63} value={sampleLang} onChange={(e) => setSampleLang(e.target.value)} /></label>
      <label>{t("actingCapture.storage")} <select {...help.control("storage")} value={storage} onChange={(e) => { setStorage(e.target.value as Storage); setConsent(false); }}>
        {!line && <option value="parameters">{t("actingCapture.parameters")}</option>}
        <option value="session">{t("actingCapture.session")}</option>
        {allowProject !== false && <option value="project">{t("actingCapture.project")}</option>}
      </select></label>
      <label><input {...help.control("storage")} type="checkbox" {...(personOnly ? PERSON_ONLY : {})} checked={consent} onChange={e => { if (!personOnly || byPerson(e)) setConsent(e.target.checked); }} /> {t("actingCapture.consent")}</label>
      <label>{t("voices.device")} <select {...help.control("recording")} value={device} onChange={(e) => setDevice(e.target.value)}>
        {devices.length === 0 && <option value="">{t("voices.noDevices")}</option>}
        {devices.map((name) => <option key={name} value={name}>{name}</option>)}
      </select></label>
      <button {...help.control("recording")} type="button" {...PERSON_ONLY} disabled={!allowed || !device}
        onClick={(e) => { if (byPerson(e)) void run("mic"); }}>{t("voices.recordStart")}</button>
      <label>{t("actingCapture.upload")} <input {...help.control("recording")} type="file" accept=".wav,audio/wav" disabled={!allowed}
        onChange={(e) => { const file = e.target.files?.[0]; if (file) void run(file); e.target.value = ""; }} /></label>
      {take && <button {...help.control("recording")} type="button" disabled={!allowed} onClick={() => void run(take)}>{t("actingCapture.take")}</button>}
    </fieldset>
    {mic && <div>
      <meter aria-label={t("voices.level")} value={level} min={0} max={1} />
      <button {...help.control("recording")} type="button" disabled={busy} onClick={() => void run("stop")}>{t("voices.recordStop")}</button>
    </div>}
    {preview && <fieldset disabled={saving} className="grid gap-2">
      <div aria-hidden className="flex h-14 items-center gap-px">
        {preview.peaks.map((peak, i) => <span key={i} className="flex-1 bg-current"
          style={{ height: Math.max(1, peak * 100) + "%", opacity: i * preview.audio.to / preview.peaks.length < trim[0] || i * preview.audio.to / preview.peaks.length >= trim[1] ? 0.2 : 1 }} />)}
      </div>
      {preview.quality.map((q) => <p key={q}>{t(`actingCapture.${q}` as const)}</p>)}
      <audio {...help.control("trim")} ref={audio} controls src={url} onTimeUpdate={(e) => {
        if (e.currentTarget.currentTime * preview.audio.sampleRate >= trim[1]) e.currentTarget.pause();
      }} />
      <label>{t("actingCapture.from")} <input {...help.control("trim")} type="range" min={0} max={trim[1] - 1} value={trim[0]}
        onChange={(e) => setTrim([e.target.valueAsNumber, trim[1]])} /></label>
      <label>{t("actingCapture.to")} <input {...help.control("trim")} type="range" min={trim[0] + 1} max={preview.audio.to} value={trim[1]}
        onChange={(e) => setTrim([trim[0], e.target.valueAsNumber])} /></label>
      <button {...help.control("trim")} type="button" onClick={() => {
        if (audio.current) {
          audio.current.currentTime = trim[0] / preview.audio.sampleRate;
          void audio.current.play().catch((e: unknown) => setError(errorText(e)));
        }
      }}>{t("actingCapture.listen")}</button>
      <button {...help.control("trim")} type="button" disabled={writeBlocked || preview.quality.includes("silence")} {...(personOnly ? PERSON_ONLY : {})} onClick={e => { if (!personOnly || byPerson(e)) void commitSample(); }}>{t("actingCapture.confirm")}</button>
    </fieldset>}
    {(preview || busy || mic) && <button {...help.control("trim")} type="button" disabled={saving} onClick={discard}>{t("actingCapture.discard")}</button>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
