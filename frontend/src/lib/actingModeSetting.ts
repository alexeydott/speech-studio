import { apiFetch, getCoded } from "./api";
import { desktopSettingsCredential, inDesktopWebView } from "./settingsAuthority";

export interface ActingModeStatus {
  enabled: boolean;
  partial: boolean;
  active: boolean;
  lineActive: boolean;
  restartRequired: boolean;
  canWrite: boolean;
}

function readStatus(value: unknown): ActingModeStatus {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("acting mode status");
  const status = value as Partial<ActingModeStatus>;
  if (typeof status.enabled !== "boolean" || typeof status.partial !== "boolean" ||
      typeof status.active !== "boolean" ||
      typeof status.lineActive !== "boolean" || typeof status.restartRequired !== "boolean" ||
      typeof status.canWrite !== "boolean" || (status.lineActive && !status.active) ||
      (status.enabled && status.partial)) {
    throw new Error("acting mode status");
  }
  return {enabled: status.enabled,partial: status.partial,active: status.active,lineActive: status.lineActive,
    restartRequired: status.restartRequired, canWrite: status.canWrite && !!desktopSettingsCredential()};
}

export const actingModeSetting = {
  async get(signal?: AbortSignal) {
    if (!desktopSettingsCredential() && !inDesktopWebView()) {
      return readStatus(await getCoded<unknown>("/settings/acting", signal));
    }
    // Read the same desktop-owned server to which this window can write, regardless of VITE_API.
    const response = await apiFetch("/settings/acting", {signal, redirect:"error", credentials:"same-origin"});
    if (!response.ok) throw new Error("acting mode status");
    return readStatus(await response.json());
  },
  async set(enabled: boolean) {
    const token = desktopSettingsCredential();
    if (!token) throw new Error("acting mode requires the desktop");
    // This desktop credential must never follow a config override or redirect.
    const response = await apiFetch("/settings/acting", {
      method:"PUT", redirect:"error", credentials:"same-origin",
      headers:{"content-type":"application/json","x-speech-settings-token":token},
      body:JSON.stringify({enabled}),
    });
    if (!response.ok) throw new Error("acting mode save");
    return readStatus(await response.json());
  },
};
