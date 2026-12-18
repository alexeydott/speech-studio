import { apiFetch, SetupError, type DownloadJob } from "./api";
import { desktopSettingsCredential } from "./settingsAuthority";

export const IPA_DICTIONARY_SETTINGS_PART = "ipa-dictionaries";
export const IPA_DICTIONARY_SETTINGS_TARGET = `models:${IPA_DICTIONARY_SETTINGS_PART}`;

const PATH = "/setup/ipa-dictionaries";
const statuses = ["missing", "installed", "blocked", "unavailable"] as const;
const jobStatuses = ["downloading", "completed", "paused", "interrupted", "failed"] as const;
const phases = ["", "waiting", "download", "verify", "stopping"] as const;
const errorCodes = ["busy", "unsafe_destination", "conflict", "redirect_refused", "http_status", "network", "size_mismatch", "hash_mismatch", "io"] as const;

export type DownloadableIpaDictionary = {
  id: string;
  name: string;
  size: number;
  sha256: string;
  source: string;
  sourceUrl: string;
  license: string;
  licenseUrl: string;
  status: typeof statuses[number];
};

export type IpaDictionaryDownloadStatus = {
  canDownload: boolean;
  components: DownloadableIpaDictionary[];
  active: DownloadJob | null;
};

const isObject = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === "object" && !Array.isArray(value);
const nonempty = (value: unknown): value is string => typeof value === "string" && value.length > 0;
const bounded = (value: unknown, max = Number.MAX_SAFE_INTEGER): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0 && value <= max;

function dictionary(value: unknown): value is DownloadableIpaDictionary {
  return isObject(value) && nonempty(value.id) && nonempty(value.name) && typeof value.size === "number" &&
    Number.isSafeInteger(value.size) && value.size > 0 && typeof value.sha256 === "string" &&
    /^[a-f\d]{64}$/iu.test(value.sha256) && nonempty(value.source) && nonempty(value.sourceUrl) &&
    nonempty(value.license) && nonempty(value.licenseUrl) && statuses.some(status => status === value.status);
}

function job(value: unknown, assets: readonly Pick<DownloadableIpaDictionary, "id" | "size">[]): DownloadJob | undefined {
  if (!isObject(value) || !nonempty(value.id) || !Array.isArray(value.ids) || value.ids.length !== 1) return;
  const id: unknown = value.ids[0];
  const asset = assets.find(a => a.id === id);
  const status = jobStatuses.find(known => known === value.status);
  const phase = phases.find(known => known === value.phase);
  if (!asset || !status || phase === undefined || value.total !== asset.size || !bounded(value.downloaded, asset.size) ||
      !bounded(value.speedBps) || !bounded(value.waitingS) || !bounded(value.startedAt) || !bounded(value.updatedAt) ||
      (status === "completed" && value.downloaded !== asset.size) ||
      (phase === "stopping" && (status !== "downloading" || value.speedBps !== 0)) ||
      !Array.isArray(value.parts) || value.parts.length !== 1) return;
  const part: unknown = value.parts[0];
  if (!isObject(part) || part.id !== asset.id || part.done !== value.downloaded || part.total !== asset.size) return;
  // Optional dictionary progress is public metadata only. Never forward arbitrary failure detail from the server.
  return {
    id: value.id, ids: [asset.id], status, phase, downloaded: value.downloaded, total: asset.size,
    speedBps: value.speedBps, waitingS: value.waitingS, startedAt: value.startedAt, updatedAt: value.updatedAt,
    parts: [{ id: asset.id, done: value.downloaded, total: asset.size }],
    errorCode: errorCodes.find(code => code === value.errorCode),
  };
}

async function call(path: string, init: RequestInit = {}) {
  const token = desktopSettingsCredential();
  const headers = new Headers(init.headers);
  if (token) headers.set("x-speech-settings-token", token);
  else if (init.method === "POST") throw new SetupError("forbidden", "");
  // The desktop credential must never follow a redirect or a VITE_API override.
  const response = await apiFetch(path, { ...init, headers, redirect: "error", credentials: "same-origin", cache: "no-store" });
  if (!response.ok) {
    const data: unknown = await response.json().catch(() => undefined);
    if (isObject(data) && nonempty(data.code)) throw new SetupError(data.code, "");
    throw new Error("dictionary status not confirmed");
  }
  return await response.json() as unknown;
}

const post = (path: string, id: string) => call(path, {
  method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id }),
});

export const ipaDictionaryDownload = {
  async status(signal?: AbortSignal): Promise<IpaDictionaryDownloadStatus> {
    const data = await call(PATH, { signal });
    if (!isObject(data) || typeof data.canDownload !== "boolean" || !Array.isArray(data.components) ||
        !data.components.every(dictionary)) {
      throw new Error("invalid dictionary status");
    }
    const components = data.components.map(({ id, name, size, sha256, source, sourceUrl, license, licenseUrl, status }) =>
      ({ id, name, size, sha256, source, sourceUrl, license, licenseUrl, status }));
    const active = data.active === null ? null : job(data.active, components);
    if (active === undefined || new Set(components.map(c => c.id)).size !== components.length) throw new Error("invalid dictionary state");
    return { canDownload: data.canDownload && !!desktopSettingsCredential(), components, active };
  },
  async start(asset: Pick<DownloadableIpaDictionary, "id" | "size">): Promise<DownloadJob> {
    const data = await post(`${PATH}/download`, asset.id);
    const active = isObject(data) ? job(data.download, [asset]) : undefined;
    if (!active) throw new Error("invalid download receipt");
    return active;
  },
  async cancel(id: string): Promise<boolean> {
    const data = await post(`${PATH}/cancel`, id);
    if (!isObject(data) || typeof data.paused !== "boolean") throw new Error("invalid cancel receipt");
    return data.paused;
  },
};
