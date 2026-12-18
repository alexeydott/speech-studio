import { apiFetch, SetupError, type DownloadJob } from "./api";
import { desktopSettingsCredential } from "./settingsAuthority";

export const IPA_DICTIONARY_SETTINGS_PART = "ipa-dictionaries";
export const IPA_DICTIONARY_SETTINGS_TARGET = `models:${IPA_DICTIONARY_SETTINGS_PART}`;

const PATH = "/setup/ipa-dictionaries";
const statuses = ["missing", "installed", "blocked", "unavailable"] as const;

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

function dictionary(value: unknown): value is DownloadableIpaDictionary {
  return isObject(value) && nonempty(value.id) && nonempty(value.name) && typeof value.size === "number" &&
    Number.isSafeInteger(value.size) && value.size > 0 && typeof value.sha256 === "string" &&
    /^[a-f\d]{64}$/iu.test(value.sha256) && nonempty(value.source) && nonempty(value.sourceUrl) &&
    nonempty(value.license) && nonempty(value.licenseUrl) && statuses.some(status => status === value.status);
}

function job(value: unknown): value is DownloadJob {
  return isObject(value) && nonempty(value.id) && Array.isArray(value.ids) && value.ids.length === 1 &&
    nonempty(value.ids[0]) && ["downloading", "completed", "paused", "interrupted", "failed"].includes(String(value.status)) &&
    typeof value.downloaded === "number" && Number.isSafeInteger(value.downloaded) && value.downloaded >= 0 &&
    typeof value.total === "number" && Number.isSafeInteger(value.total) && value.total >= 0;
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
        !data.components.every(dictionary) || (data.active !== null && !job(data.active))) {
      throw new Error("invalid dictionary status");
    }
    const ids = new Set(data.components.map(c => c.id));
    if (ids.size !== data.components.length || (data.active && !ids.has(data.active.ids[0]))) throw new Error("invalid dictionary state");
    return { canDownload: data.canDownload && !!desktopSettingsCredential(), components: data.components, active: data.active };
  },
  async start(id: string): Promise<DownloadJob> {
    const data = await post(`${PATH}/download`, id);
    if (!isObject(data) || !job(data.download) || data.download.ids[0] !== id) throw new Error("invalid download receipt");
    return data.download;
  },
  async cancel(id: string): Promise<boolean> {
    const data = await post(`${PATH}/cancel`, id);
    if (!isObject(data) || typeof data.paused !== "boolean") throw new Error("invalid cancel receipt");
    return data.paused;
  },
};
