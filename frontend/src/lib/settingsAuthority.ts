type DesktopWindow = Window & { __SPEECH_ACTING_SETTINGS_TOKEN__?: unknown; __TAURI_INTERNALS__?: unknown };

export function desktopSettingsCredential() {
  if (!/^http:\/\/127\.0\.0\.1(?::\d+)?$/u.test(window.location.origin)) return undefined;
  const token = (window as DesktopWindow).__SPEECH_ACTING_SETTINGS_TOKEN__;
  return typeof token === "string" && /^[0-9a-f]{64}$/u.test(token) ? token : undefined;
}

export function inDesktopWebView() {
  return !!(window as DesktopWindow).__TAURI_INTERNALS__;
}
