import { getCoded, sendCoded } from "./api";

export interface ActingModeStatus {
  enabled: boolean;
  active: boolean;
  lineActive: boolean;
  restartRequired: boolean;
  canWrite: boolean;
}

function appToken() {
  const token = (window as Window & { __SPEECH_ACTING_SETTINGS_TOKEN__?: unknown }).__SPEECH_ACTING_SETTINGS_TOKEN__;
  return typeof token === "string" && /^[0-9a-f]{64}$/u.test(token) ? token : undefined;
}

function readStatus(value: unknown): ActingModeStatus {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("acting mode status");
  const status = value as Partial<ActingModeStatus>;
  if (typeof status.enabled !== "boolean" || typeof status.active !== "boolean" ||
      typeof status.lineActive !== "boolean" || typeof status.restartRequired !== "boolean" ||
      typeof status.canWrite !== "boolean" || (status.lineActive && !status.active)) {
    throw new Error("acting mode status");
  }
  return {enabled: status.enabled,active: status.active,lineActive: status.lineActive,
    restartRequired: status.restartRequired, canWrite: status.canWrite && !!appToken()};
}

export const actingModeSetting = {
  get: (signal?: AbortSignal) => getCoded<unknown>("/settings/acting",signal).then(readStatus),
  async set(enabled: boolean) {
    const token = appToken();
    if (!token) throw new Error("acting mode requires the desktop");
    return readStatus(await sendCoded<unknown>("PUT","/settings/acting",{enabled},{"X-Speech-Settings-Token":token}));
  },
};