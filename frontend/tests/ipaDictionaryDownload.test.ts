import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import TopBar from "../src/components/shell/TopBar";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { ipaApi } from "../src/lib/ipaAnnotations";
import { ipaDictionaryDownload, type DownloadableIpaDictionary, type IpaDictionaryDownloadStatus } from "../src/lib/ipaDictionaryDownload";
import i18n from "../src/lib/i18n";
import { readPage, startBridge } from "../src/lib/mcpBridge";
import type { DownloadJob } from "../src/lib/api";
import * as authority from "../src/lib/settingsAuthority";
import { block, idleProjectActivity } from "./support/factories";
import { act_, settle } from "./support/mount";

vi.mock("../src/lib/person", async load => ({
  ...await load<typeof import("../src/lib/person")>(),
  byPerson: (event: MouseEvent) => event.detail === 1,
}));
vi.mock("../src/lib/engines", async load => ({
  ...await load<typeof import("../src/lib/engines")>(),
  useEngines: () => [],
}));
vi.mock("../src/lib/appVersion", () => ({ appVersion: "0.6.1-preview.9" }));
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const token = "b".repeat(64);
const PATH = "/setup/ipa-dictionaries";
const asset: DownloadableIpaDictionary = {
  id: "ipa-stress-ru", name: "stress-ru", size: 5523390, source: "alexeydott/uccharan",
  sha256: "20eb24d983ce75ffe6bef09a872d777ae74a4f3ec5987ae241e750e512530daa",
  sourceUrl: "https://raw.githubusercontent.com/alexeydott/uccharan/115092916e32e6c039ed80592dc710311d0654f0/data/packs/stress-ru.ucd",
  license: "CC-BY-SA-4.0",
  licenseUrl: "https://github.com/alexeydott/uccharan/blob/115092916e32e6c039ed80592dc710311d0654f0/DATA_LICENSES.md#russian-and-ukrainian-stress-packs",
  status: "missing",
};
const RUACCENT_COMMIT = "ef1bd1f75824c6073b7e65e200464e51a1fb8e65";
const homographs: DownloadableIpaDictionary = {
  ...asset, id: "ipa-ruaccent-homographs", name: "RUAccent homographs", size: 219047,
  sha256: "04a9e81c68d65f65ba493fe0110f99e79087548c2beeec3032e2b66e28706f36",
  sourceUrl: `https://raw.githubusercontent.com/alexeydott/uccharan/${RUACCENT_COMMIT}/data/ruaccent-dictionaries/omographs.json.gz`,
  license: "MIT", licenseUrl: `https://github.com/alexeydott/uccharan/blob/${RUACCENT_COMMIT}/data/ruaccent-dictionaries/LICENSE.ruaccent`,
};
const yo: DownloadableIpaDictionary = {
  ...homographs, id: "ipa-ruaccent-yo-homographs", name: "RUAccent ё spellings", size: 5747,
  sha256: "c4ee777bbbab87f9eac838f370ad92974e079d02b21903e480c54b5f0c8c60d1",
  sourceUrl: `https://raw.githubusercontent.com/alexeydott/uccharan/${RUACCENT_COMMIT}/data/ruaccent-dictionaries/yo_homographs.json.gz`,
};
const job = (status: DownloadJob["status"], phase: DownloadJob["phase"] = "", downloaded = 0,
  component = asset, jobId = "job-1"): DownloadJob => ({
  id: jobId, ids: [component.id], status, phase, downloaded, total: component.size, speedBps: 123, waitingS: 0,
  parts: [{ id: component.id, done: downloaded, total: component.size }], startedAt: 0, updatedAt: 0,
});
const install = () => i18n.t("ipaDictionary.install", { name: asset.name });
const findButton = (root: ParentNode, text: string) => [...root.querySelectorAll("button")].find(b => b.textContent === text);
const personClick = (button: HTMLButtonElement) => act_(() => {
  expect(button.disabled).toBe(false);
  button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
});
const escape = () => act_(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })));
const openModels = (box: HTMLElement) => act_(() => box.querySelector<HTMLButtonElement>(`button[aria-label="${i18n.t("prefs.title")}"]`)!.click());

function server(initial: DownloadableIpaDictionary = asset, desktop = true) {
  vi.spyOn(authority, "desktopSettingsCredential").mockReturnValue(desktop ? token : undefined);
  const requests: [string, RequestInit | undefined][] = [];
  const writes: unknown[] = [];
  const bridgeReplies: {error?: string}[] = [];
  const state: IpaDictionaryDownloadStatus = { canDownload: true, components: [initial], active: null };
  let started = 0;
  let loseAcknowledgment = false;
  let failRead = false;
  let rawActive: unknown;
  let heldStop = false;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = input instanceof Request ? input.url : String(input);
    const path = new URL(url, window.location.href).pathname;
    requests.push([url, init]);
    if (path === PATH) {
      if (failRead) throw new TypeError("status unavailable");
      return Response.json({ ...state, active: rawActive === undefined ? state.active : rawActive });
    }
    if (path === `${PATH}/download` && init?.method === "POST") {
      const args = JSON.parse(String(init.body));
      writes.push(args);
      const selected = state.components.find(c => c.id === args.id);
      if (!selected) return Response.json({ code: "unknown_component" }, { status: 404 });
      state.active = job("downloading", "waiting", 0, selected, `job-${++started}`);
      if (loseAcknowledgment) throw new TypeError("response lost");
      return Response.json({ download: state.active });
    }
    if (path === `${PATH}/cancel` && init?.method === "POST") {
      const args = JSON.parse(String(init.body));
      writes.push(args);
      if (state.active?.id !== args.id || state.active?.status !== "downloading") return Response.json({ paused: false });
      state.active = { ...state.active, speedBps: 0, status: heldStop ? "downloading" : "paused", phase: heldStop ? "stopping" : "" };
      return Response.json({ paused: true });
    }
    if (path === "/mcp/window/result") {
      bridgeReplies.push(JSON.parse(String(init?.body)));
      return new Response(null, { status: 204 });
    }
    if (path === "/engine/capabilities") return Response.json({ selection: { tts_provider: "local" } });
    if (path === "/engine/presets") return Response.json({ presets: [] });
    if (path === "/setup/status") return Response.json({
      components: [{id:"ruaccent",name:"RUAccent",purpose:"",requirement:"optional",delivery:"download",size:1,installed:true,bytesOnDisk:1,spaceNeeded:0,missing:[]}],
      active: null, gpu: { cards: [], cudaBuild: null, cuda13Ok: false }, updates: [],
    });
    return Response.json({});
  }));
  return {
    requests, writes, state, bridgeReplies, loseAck: () => { loseAcknowledgment = true; }, failRead: () => { failRead = true; },
    overrideActive: (value: unknown) => { rawActive = value; }, holdStop: () => { heldStop = true; },
  };
}

async function mount(extra?: React.ReactNode) {
  const box = document.body.appendChild(document.createElement("div")), root = createRoot(box);
  await act_(() => root.render(h("div", null, h(TopBar), extra)));
  return { box, close: async () => { await act_(() => root.unmount()); box.remove(); } };
}

it("starts only on a direct author click under Text preparation and verifies/retries without auto-enabling anything", async () => {
  vi.useFakeTimers();
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(() => new DOMRect(0, 0, 50, 20));
  const s = server(), m = await mount();
  class Stream {
    static current: Stream;
    onmessage: (e: { data: string }) => Promise<void> = async () => undefined;
    constructor() { Stream.current = this; }
    close() { /* fixture */ }
  }
  vi.stubGlobal("EventSource", Stream);
  startBridge();
  const send = (payload: unknown) => Stream.current.onmessage({ data: JSON.stringify(payload) });
  await send({ window: 1 });
  try {
    expect(s.requests.some(([url]) => url.includes(PATH))).toBe(false);
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    expect(card.parentElement?.previousElementSibling?.textContent).toBe(i18n.t("settings.roleText"));
    expect(card.parentElement?.querySelector('[data-model="ruaccent"]')).not.toBeNull();
    for (const value of [asset.name, "5,523,390", asset.source, asset.license, asset.sha256, asset.sourceUrl, asset.licenseUrl]) {
      expect(card.textContent).toContain(value);
    }
    expect(card.querySelector("a[href]")).toBeNull();
    expect(s.writes).toEqual([]);

    const start = findButton(card, install())!;
    expect(start.hasAttribute("data-person-only")).toBe(true);
    await act_(() => { start.focus(); start.click(); });
    readPage();
    await send({ id: "no-install", command: "click", args: { ref: start.getAttribute("data-mcp-ref") }, window: 1 });
    expect(s.bridgeReplies.at(-1)?.error).toMatch(/Only the person/u);
    await send({ id: "no-install-key", command: "press_key", args: { key: "Enter" }, window: 1 });
    expect(s.bridgeReplies.at(-1)?.error).toMatch(/Only the person/u);
    expect(s.writes).toEqual([]);
    expect(card.querySelector('[role="alertdialog"]')).toBeNull();

    await act_(() => {
      start.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
      start.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    });
    expect(s.writes).toEqual([{ id: asset.id }]);
    expect(card.querySelector('[role="alertdialog"]')).toBeNull();
    const posted = s.requests.find(([url]) => url === `${PATH}/download`)?.[1];
    expect(posted).toMatchObject({ method: "POST", redirect: "error", credentials: "same-origin", cache: "no-store" });
    expect(new Headers(posted?.headers).get("x-speech-settings-token")).toBe(token);

    s.state.active = job("downloading", "verify", asset.size);
    await settle(1000);
    expect(card.textContent).toContain(i18n.t("downloads.phaseVerify"));
    expect(card.querySelector('[role="progressbar"]')?.getAttribute("aria-valuenow")).toBe("100");
    const stop = findButton(card, i18n.t("ipaDictionary.stop"))!;
    await act_(() => stop.click());
    expect(s.writes).toHaveLength(1);
    await personClick(stop);
    expect(s.writes).toEqual([{ id: asset.id }, { id: "job-1" }]);
    expect(card.textContent).toContain(i18n.t("ipaDictionary.stopped"));
    expect(card.textContent).not.toContain(i18n.t("downloads.paused"));
    expect(card.querySelector('[role="progressbar"]')).toBeNull();

    const retry = findButton(card, i18n.t("ipaDictionary.retry", { name: asset.name }))!;
    expect(retry.hasAttribute("data-person-only")).toBe(true);
    readPage();
    await send({ id: "no-retry", command: "click", args: { ref: retry.getAttribute("data-mcp-ref") }, window: 1 });
    expect(s.bridgeReplies.at(-1)?.error).toMatch(/Only the person/u);
    await act_(() => retry.click());
    expect(s.writes).toHaveLength(2);
    await personClick(retry);
    expect(s.writes).toEqual([{ id: asset.id }, { id: "job-1" }, { id: asset.id }]);
    expect(card.querySelector('[role="alertdialog"]')).toBeNull();
    s.state.active = job("completed", "", asset.size);
    s.state.components = [{ ...asset, status: "installed" }];
    await settle(1000);
    expect(card.textContent).toContain(i18n.t("downloads.completed"));
    expect(card.textContent).toContain(i18n.t("ipaDictionary.installed"));
    expect(findButton(card, install())).toBeUndefined();
    expect(s.requests.filter(([url, req]) => req?.method === "POST" && /\/(projects|engine\/select|setup\/download)(?:\/|$)/u.test(url))).toEqual([]);
  } finally { await m.close(); }
});

it("shows all three pinned rows and limits progress, errors and stop to the selected dictionary", async () => {
  vi.useFakeTimers();
  const s = server();
  s.state.components = [asset, homographs, yo];
  const m = await mount();
  try {
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    const row = (c: DownloadableIpaDictionary) => card.querySelector<HTMLElement>(`[data-dictionary-component="${c.id}"]`)!;
    const installHomo = i18n.t("ipaDictionary.install", { name: i18n.t("ipaDictionary.ruaccentHomographs") });
    const installYo = i18n.t("ipaDictionary.install", { name: i18n.t("ipaDictionary.ruaccentYo") });
    expect(card.querySelectorAll("[data-dictionary-component]")).toHaveLength(3);
    for (const c of [asset, homographs, yo]) {
      expect(row(c).textContent).toContain(c.license);
      expect(row(c).textContent).toContain(c.sourceUrl);
      expect(row(c).textContent).toContain(c.licenseUrl);
      expect(row(c).textContent).toContain(c.size.toLocaleString("en"));
      expect(row(c).textContent).toContain(c.sha256);
    }
    await act_(() => {
      findButton(row(homographs), installHomo)!.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
      findButton(row(yo), installYo)!.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    });
    expect(s.writes).toEqual([{ id: homographs.id }]);
    expect(card.textContent).toContain(i18n.t("ipaDictionary.oneAtATime"));
    expect(row(homographs).querySelector('[role="progressbar"]')).not.toBeNull();
    expect(row(asset).querySelector('[role="progressbar"]')).toBeNull();
    expect(row(yo).querySelector('[role="progressbar"]')).toBeNull();
    expect(findButton(row(asset), install())?.disabled).toBe(true);
    expect(findButton(row(yo), installYo)?.disabled).toBe(true);

    s.state.active = { ...job("failed", "", 0, homographs), errorCode: "hash_mismatch" };
    await settle(1000);
    expect(row(homographs).textContent).toContain(i18n.t("downloads.errHash"));
    expect(row(yo).textContent).not.toContain(i18n.t("downloads.errHash"));
    await personClick(findButton(row(yo), installYo)!);
    expect(findButton(row(homographs), i18n.t("ipaDictionary.stop"))).toBeUndefined();
    s.holdStop();
    await personClick(findButton(row(yo), i18n.t("ipaDictionary.stop"))!);
    expect(s.writes).toEqual([{ id: homographs.id }, { id: yo.id }, { id: "job-2" }]);
    const reads = s.requests.filter(([url]) => url === PATH).length;
    const retryYo = i18n.t("ipaDictionary.retry", { name: i18n.t("ipaDictionary.ruaccentYo") });
    expect(row(yo).textContent).toContain(i18n.t("ipaDictionary.stopping"));
    expect(row(yo).textContent).not.toContain(i18n.t("ipaDictionary.stopped"));
    expect(row(yo).querySelector('[role="progressbar"]')).toBeNull();
    expect(findButton(row(yo), i18n.t("ipaDictionary.stop"))?.disabled).toBe(true);
    expect(findButton(row(asset), install())?.disabled).toBe(true);
    expect(findButton(row(yo), retryYo)).toBeUndefined();
    await settle(2000);
    expect(s.requests.filter(([url]) => url === PATH)).toHaveLength(reads + 2);
    expect(s.writes).toHaveLength(3);
    expect(row(yo).textContent).toContain(i18n.t("ipaDictionary.stopping"));

    s.state.active = { ...job("paused", "", 0, yo, "job-2"), speedBps: 0 };
    await settle(1000);
    expect(row(yo).textContent).toContain(i18n.t("ipaDictionary.stopped"));
    expect(row(homographs).textContent).not.toContain(i18n.t("ipaDictionary.stopped"));
    expect(findButton(row(asset), install())?.disabled).toBe(false);
    expect(findButton(row(yo), retryYo)?.disabled).toBe(false);
    expect(s.requests.some(([url, req]) => url.endsWith("/setup/download") && req?.method === "POST")).toBe(false);
  } finally { await m.close(); }
});

it("shows checksum and read errors honestly and reconciles a lost acknowledgment without repeating the write", async () => {
  vi.useFakeTimers();
  const s = server(), m = await mount();
  try {
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    s.loseAck();
    await personClick(findButton(card, install())!);
    expect(s.writes).toEqual([{ id: asset.id }]);
    expect(card.textContent).toContain(i18n.t("ipaDictionary.startUnknown"));
    expect(findButton(card, i18n.t("ipaDictionary.stop"))).toBeDefined();
    s.state.active = { ...job("failed"), errorCode: "hash_mismatch" };
    await settle(1000);
    expect(card.textContent).toContain(i18n.t("downloads.errHash"));
    s.failRead();
    await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
    expect(card.textContent).toContain(i18n.t("ipaDictionary.statusFailed"));
    expect(findButton(card, i18n.t("ipaDictionary.retry", { name: asset.name }))?.disabled).toBe(true);
    expect(s.writes).toHaveLength(1);
  } finally { await m.close(); }
});

it("does not offer mutation for a blocked local file or expose authority to a browser-only window", async () => {
  const s = server({ ...asset, status: "blocked" }, false), m = await mount();
  try {
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    expect(card.textContent).toContain(i18n.t("ipaDictionary.desktopOnly"));
    expect(card.textContent).toContain(i18n.t("ipaDictionary.blocked"));
    expect(findButton(card, install())).toBeUndefined();
    expect(new Headers(s.requests.find(([url]) => url === PATH)?.[1]?.headers).has("x-speech-settings-token")).toBe(false);
    await expect(ipaDictionaryDownload.start(asset)).rejects.toMatchObject({ code: "forbidden" });
    expect(s.writes).toEqual([]);
  } finally { await m.close(); }
});

it("lets the author refresh a temporarily unavailable dictionary without implying it was rejected by the build", async () => {
  const s = server({ ...asset, status: "unavailable" }), m = await mount();
  try {
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    expect(card.textContent).toContain(i18n.t("ipaDictionary.unavailable"));
    expect(card.textContent).not.toContain(i18n.t("ipaDictionary.unsupported"));
    expect(findButton(card, install())).toBeUndefined();
    s.state.components = [asset];
    await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
    expect(findButton(card, install())?.disabled).toBe(false);
    expect(s.writes).toEqual([]);
  } finally { await m.close(); }
});

it("does not authorize a direct download against untyped status, phase, progress or part data", async () => {
  const s = server(), m = await mount();
  try {
    await openModels(m.box);
    const card = m.box.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    expect(findButton(card, install())?.disabled).toBe(false);
    const base = job("downloading", "download");
    for (const patch of [
      { status: ["downloading"] }, { phase: ["download"] }, { phase: "extract" }, { downloaded: asset.size + 1 },
      { downloaded: 0.5 }, { speedBps: "123" }, { waitingS: -1 }, { total: asset.size - 1 },
      { parts: [{ id: "another-component", done: 0, total: asset.size }] }, { updatedAt: "now" },
      { status: "paused", phase: "stopping", speedBps: 0 }, { phase: "stopping", speedBps: 20 },
    ]) {
      s.overrideActive({ ...base, ...patch });
      await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
      expect(card.textContent).toContain(i18n.t("ipaDictionary.statusFailed"));
      const start = findButton(card, install())!;
      expect(start.disabled).toBe(true);
      await act_(() => start.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 })));
      expect(card.querySelector('[role="progressbar"]')).toBeNull();
      expect(s.writes).toEqual([]);
    }
  } finally { await m.close(); }
});

it("opens the dictionary card over the real Delivery editor and leaves the selected IPA draft and opt-in untouched", async () => {
  const script = "муку", row = block("b1", { text: script }), anchor = { start: 0, end: 4, source: script };
  const proposal = { available: true, language: "ru", notation: "ipa", max_selection_bytes: 16384, max_words: 256,
    max_saved_per_block: 16, local_stress_hints: true } as const;
  const read = vi.spyOn(ipaApi, "get").mockResolvedValue({
    revision: 9, source: script, annotations: [], capability: { status: "unsupported" }, proposal,
  });
  const propose = vi.spyOn(ipaApi, "suggest").mockResolvedValue({
    revision: 9, start: 0, end: 4, language: "ru", notation: "ipa", status: "linguistic_only", provider: "test",
    pieces: [{ ...anchor, status: "candidate", ipa: "ˈmuku", vowel: 0 }],
  });
  const onApply = vi.fn(), onClose = vi.fn(), commit = vi.fn();
  const s = server(), m = await mount(h(DeliveryDialog, {
    pid: "book", block: row, engine: "drama3", voice: "Voice", number: 1, onApply, onClose, onCompare: vi.fn(),
    ipaScope: { revision: 9, activity: idleProjectActivity, isCurrent: () => true, refresh: vi.fn(), commit },
  }));
  try {
    expect(read).toHaveBeenCalled();
    await act_(() => m.box.querySelector<HTMLTextAreaElement>("#delivery-words")!.setSelectionRange(0, 4));
    await personClick(findButton(m.box, i18n.t("ipaSuggest.title"))!);
    await personClick(findButton(m.box, i18n.t("ipaSuggest.generate"))!);
    const shortcut = findButton(m.box, i18n.t("ipaDictionary.open"))!;
    const optIn = shortcut.parentElement!.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    expect(optIn.checked).toBe(false);
    expect(propose.mock.calls[0].at(-1)).toBe(false);
    const draft = m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!;
    expect(draft.value).toBe("ˈmuku");
    await act_(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(draft, "ˈmukʊ");
      draft.dispatchEvent(new Event("input", { bubbles: true }));
      shortcut.focus();
      shortcut.click();
    });
    const card = document.body.querySelector<HTMLElement>('[data-settings-part="ipa-dictionaries"]')!;
    const settings = card.closest('[role="dialog"]')!;
    expect(settings.parentElement?.parentElement).toBe(document.body);
    expect(settings.parentElement?.classList.contains("z-[90]")).toBe(true);
    expect(document.activeElement?.textContent).toBe(i18n.t("ipaDictionary.title"));
    expect(s.writes).toEqual([]);
    expect(readPage()).not.toContain("ˈmukʊ");

    await personClick(findButton(card, install())!);
    expect(card.querySelector('[role="alertdialog"]')).toBeNull();
    const privatePath = "C:\\Users\\SampleUser\\private-model-data\\stress-ru.ucd";
    for (const raw of [privatePath, { path: privatePath }]) {
      s.overrideActive({ ...job("failed"), errorCode: "hash_mismatch", error: raw, other_detail: { path: privatePath } });
      await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
      expect(card.textContent).toContain(i18n.t("downloads.errHash"));
      expect(card.textContent).not.toContain(privatePath);
      expect(readPage()).not.toContain(privatePath);
    }
    s.overrideActive({ ...job("failed"), errorCode: privatePath, error: { path: privatePath } });
    await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
    expect(card.textContent).toContain(i18n.t("downloads.errGeneric"));
    expect(card.textContent).not.toContain(privatePath);
    s.overrideActive(undefined);
    s.state.active = job("completed", "", asset.size);
    s.state.components = [{ ...asset, status: "installed" }];
    await act_(() => findButton(card, i18n.t("ipaDictionary.refresh"))!.click());
    expect(card.textContent).toContain(i18n.t("ipaDictionary.installed"));
    expect(s.writes).toEqual([{ id: asset.id }]);

    await escape();
    expect(settings.isConnected).toBe(false);
    expect(document.activeElement).toBe(shortcut);
    expect(draft.isConnected).toBe(true);
    expect(draft.value).toBe("ˈmukʊ");
    expect(optIn.checked).toBe(false);
    expect(propose).toHaveBeenCalledTimes(1);
    expect(commit).not.toHaveBeenCalled();
    expect(onApply).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("refuses to write on non-loopback browser origins even if the page holds a token-looking value", async () => {
  vi.stubGlobal("window", {
    location: { origin: "https://example.invalid", href: "https://example.invalid/" },
    __SPEECH_ACTING_SETTINGS_TOKEN__: token,
  });
  const network = vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
    Response.json({ canDownload: true, components: [asset], active: null }));
  expect((await ipaDictionaryDownload.status()).canDownload).toBe(false);
  expect(network.mock.calls[0]?.[0]).toBe(PATH);
  expect(new Headers(network.mock.calls[0]?.[1]?.headers).has("x-speech-settings-token")).toBe(false);
  await expect(ipaDictionaryDownload.start(asset)).rejects.toMatchObject({ code: "forbidden" });
  await expect(ipaDictionaryDownload.cancel("job-1")).rejects.toMatchObject({ code: "forbidden" });
  expect(network).toHaveBeenCalledTimes(1);
});
