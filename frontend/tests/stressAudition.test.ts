import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import StressAudition, { type StressAuditionScope } from "../src/components/speech/StressAudition";
import HistoryDialog from "../src/components/speech/HistoryDialog";
import { SETTINGS_CHANGED, VOICES_CHANGED } from "../src/lib/mcpBridge";
import { speechApi, type HistoryTake } from "../src/lib/speech";
import { act_ } from "./support/mount";

const wire = vi.hoisted(() => ({
  post: vi.fn(),
  audio: vi.fn(),
  cancel: vi.fn(),
  follow: vi.fn(),
  person: {trusted: true},
}));

vi.mock("react-i18next", async actual => ({
  ...await actual<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("../src/lib/api", async actual => ({
  ...await actual<typeof import("../src/lib/api")>(), postCoded: wire.post, apiFetch: wire.audio,
  api: { cancelJob: wire.cancel }, BASE: "",
}));
vi.mock("../src/lib/followJob", () => ({ followJob: wire.follow }));
vi.mock("../src/lib/person", async actual => ({
  ...await actual<typeof import("../src/lib/person")>(),
  byPerson: () => wire.person.trusted,
}));

const source = "Сначала замок, потом замок.";
const options = {
  revision: 4, take: 1, mode: "stress", source,
  words: [{ start: 8, end: 13, text: "замок", vowels: ["а", "о"] }, { start: 21, end: 26, text: "замок", vowels: ["а", "о"] }],
};
const cleanup: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const close of cleanup.splice(0)) await close();
  vi.resetAllMocks();
  vi.restoreAllMocks();
  wire.person.trusted = true;
});

function endpoints() {
  return wire.post.mock.calls.map(([url]) => (url as string).split("/").at(-1));
}

async function mount(engine?: string, zh?: { text:string; position:number }) {
  const host = document.createElement("div");
  const root = createRoot(host);
  const reload = vi.fn(async () => undefined);
  const idle = { busy: false };
  const scope: StressAuditionScope = {
    revision: 4, take: 1, activity: { read: () => idle, subscribe: () => () => undefined, isBusy: () => false },
    isCurrent: () => true, adopt: async (request) => { await request(); await reload(); },
  };
  const show = (next?: StressAuditionScope) => act_(() => root.render(h(StressAudition, { pid: "test", bid: "line", text: zh?.text ?? source, scope: next ?? scope, engine, mandarin:!!zh,selectedHan:zh?.position })));
  await show();
  cleanup.push(() => act_(() => root.unmount()));
  const button = (label: string) => [...host.querySelectorAll("button")].find(x => x.textContent === "stressAudition." + label);
  const click = (label: string) => act_(() => button(label)!.click());
  const select = (at: number, value: string) => act_(() => {
    const input = host.querySelectorAll("select")[at];
    input.value = value;
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  return { host, show, scope, button, click, select, reload };
}

function responseFor(url: string) {
  switch (url.split("/").at(-1)) {
    case "words": return options;
    case "preview": return {
      token: "result", wire: "Сначала замок, потом замо́к.", current_preparation: source, original_audio_origin: "saved_take",
      mode: "stress", revision: 4, take: 1, voice: "F1", seed: 23,
    };
    case "render": return {job_id: "sound"};
    case "adopt": return {take: 2};
    default: throw new Error("Unexpected path " + url);
  }
}

const playable = (a: HTMLAudioElement) => act_(() => {
  Object.defineProperty(a, "duration", {value: 1, configurable: true});
  a.dispatchEvent(new Event("canplay"));
});

async function readyComparison(response: (url: string) => unknown = responseFor) {
  wire.post.mockImplementation(async (url: string) => response(url));
  wire.audio.mockImplementation(async () => new Response(new Blob(["fLaC"]), {headers: {"content-type": "audio/flac"}}));
  wire.follow.mockResolvedValue({ready: true});
  wire.cancel.mockResolvedValue(undefined);
  const m = await mount();
  await m.click("title");
  await m.select(0, "1");
  await m.select(1, "1");
  await m.click("preview");
  await m.click("render");
  for (const audio of m.host.querySelectorAll("audio")) await playable(audio);
  return m;
}

const twoSides = {
  original: {issue: null, stress: "different", heard_syllable: 1, prominence: "clear", clarity: "clear", surroundings: "clear"},
  candidate: {issue: null, stress: "unsure", heard_syllable: null, prominence: "weak", clarity: "unclear", surroundings: "concern"},
};

it("shows the exact selected occurrence, makes a separate A/B and only saves on explicit use", async () => {
  wire.post.mockImplementation(async (url: string) => responseFor(url));
  wire.audio.mockImplementation(async () => new Response(new Blob(["fLaC"]), {headers: {"content-type": "audio/flac"}}));
  wire.follow.mockResolvedValue({ ready: true });
  const m = await mount();
  expect(endpoints()).toEqual([]);
  await m.click("title");
  await m.select(0, "1");
  await m.select(1, "1");
  await m.click("preview");
  expect(wire.post.mock.calls[1][1]).toEqual({snapshot: {revision: 4, take: 1}, selection: {start: 21, end: 26, vowel: 1}});
  expect(m.host.textContent).toContain("Сначала замок, потом замо́к.");
  expect(wire.follow).not.toHaveBeenCalled();
  await m.click("render");
  expect(endpoints()).toEqual(["words", "preview", "render"]);
  expect(m.host.querySelectorAll("audio").length).toBe(2);
  expect(m.reload).not.toHaveBeenCalled();
  const [a, b] = [...m.host.querySelectorAll("audio")];
  expect(m.button("adopt")?.disabled).toBe(true);
  await playable(a);
  expect(m.button("adopt")?.disabled).toBe(true);
  await playable(b);
  expect(m.button("adopt")?.disabled).toBe(false);
  await m.click("adopt");
  expect(endpoints().at(-1)).toBe("adopt");
  expect(m.reload).toHaveBeenCalledOnce();
});

it("Drama hints lead to an available audition and show the selected stress in written Russian", async () => {
  wire.post.mockResolvedValue({...options,mode:"drama_ipa"});
  const m = await mount("drama3");
  expect(wire.post.mock.calls[0][1]).toEqual({revision:4,take:1,verify_available:true});
  expect(m.host.textContent).toContain("stressAudition.dramaNext");
  expect(m.button("title")?.hasAttribute("aria-describedby")).toBe(true);
  await m.click("title");
  await m.select(0, "1");
  await m.select(1, "1");
  const selected = m.host.querySelectorAll("select")[1].selectedOptions[0];
  expect(selected.textContent).toContain("замо́к");
  expect(m.host.textContent).toContain("stressAudition.vowelShows");
  expect(endpoints()).toEqual(["words"]);
  expect(m.host.querySelector("input")?.closest("[data-mcp-private]")).not.toBeNull();

  wire.post.mockRejectedValueOnce(new Error("C:/synthetic/private/voice-card.json could not open"));
  await act_(() => window.dispatchEvent(new CustomEvent(VOICES_CHANGED)));
  expect(m.button("title")).toBeUndefined();
  expect(m.host.textContent).not.toContain("stressAudition.dramaNext");
  expect(m.host.textContent).toContain("stressAudition.dramaUnavailable");
  expect(m.host.textContent).not.toContain("voice-card.json");
  expect(m.host.querySelector("[data-mcp-private]")).toBeNull();
});

it("a failed decoder never enables adoption and voice or settings changes reset an audition", async () => {
  wire.post.mockImplementation(async (url: string) => responseFor(url));
  wire.audio.mockImplementation(async () => new Response(new Blob(["fLaC"]), {headers: {"content-type": "audio/flac"}}));
  wire.follow.mockResolvedValue({ready:true});
  const m = await mount();
  await m.click("title");
  await m.select(0,"1");
  await m.select(1,"1");
  await m.click("preview");
  await m.click("render");
  const [a, b] = [...m.host.querySelectorAll("audio")];
  await playable(a);
  await playable(b);
  await act_(() => b.dispatchEvent(new Event("error")));
  expect(m.button("adopt")?.disabled).toBe(true);
  expect(m.host.textContent).toContain("stressAudition.decodeError");
  for (const event of [VOICES_CHANGED, SETTINGS_CHANGED]) {
    const oldReads = endpoints().filter(x => x === "words").length;
    await act_(() => window.dispatchEvent(new CustomEvent(event)));
    expect(endpoints().filter(x => x === "words").length).toBe(oldReads + 1);
    expect(m.button("adopt")).toBeUndefined();
  }
  expect(endpoints()).not.toContain("adopt");
});

it("a revised editor closes a pending probe and never shows or adopts its late audio", async () => {
  let finish!: (result: unknown) => void;
  const pending = new Promise<unknown>((resolve) => { finish = resolve; });
  wire.follow.mockImplementation(() => pending);
  wire.post.mockImplementation(async (url: string) => responseFor(url));
  wire.cancel.mockResolvedValue(undefined);
  const m = await mount();
  await m.click("title");
  await m.select(0, "1");
  await m.select(1, "1");
  await m.click("preview");
  await m.click("render");
  expect(m.button("adopt")).toBeUndefined();
  await m.show({...m.scope, isCurrent: () => false});
  await act_(() => finish({ready: true}));
  expect(wire.cancel).toHaveBeenCalledWith("sound");
  expect(wire.audio).not.toHaveBeenCalled();
  expect(m.button("adopt")).toBeUndefined();
  expect(endpoints()).toEqual(["words", "preview", "render"]);
});

it("shows independent whole-line Jev advice, but only a manually heard regression asks for confirmation", async () => {
  const m = await readyComparison(url => {
    if (url.endsWith("/jev")) return {status:"queued", job_id:"listening", run:"review"};
    if (url.endsWith("/jev/result")) return {token:"result",run:"review",revision:4,take:1,report:twoSides};
    return responseFor(url);
  });
  expect(m.host.querySelector("strong")?.parentElement?.textContent).toBe(source);
  expect(m.host.textContent).toContain("stressAudition.listen");
  expect(endpoints()).not.toContain("jev");
  await m.click("jevStart");
  expect(wire.post.mock.calls.at(-1)?.[1]).toEqual({token:"result",run:"review"});
  expect(wire.follow).toHaveBeenLastCalledWith("listening", "analyze");
  const advice = m.host.querySelector("[aria-label='stressAudition.jevResults']");
  expect(advice?.textContent).toContain("stressAudition.jevStress_different");
  expect(advice?.textContent).toContain("stressAudition.heard_clear");
  expect(advice?.textContent).toContain("stressAudition.jevStress_unsure");
  expect(advice?.textContent).toContain("stressAudition.heard_weak");
  expect(advice?.textContent).toContain("stressAudition.heard_unclear");
  expect(advice?.textContent).toContain("stressAudition.jevCheckOthers");
  expect(advice?.closest("[data-mcp-private]")).not.toBeNull();
  expect(endpoints()).not.toContain("adopt");
  expect(m.button("adopt")?.disabled).toBe(false);

  await m.select(2, "unsure");
  expect(m.host.textContent).toContain("stressAudition.restUnsure");
  expect(m.button("adopt")?.disabled).toBe(false);
  expect(m.host.querySelectorAll("select")[2].hasAttribute("data-person-only")).toBe(true);
  wire.person.trusted = false;
  await m.select(2, "worse");
  expect(m.host.textContent).not.toContain("stressAudition.restWarning");
  await m.select(2, "unsure");
  wire.person.trusted = true;
  await m.select(2, "worse");
  expect(m.host.querySelector("[role='alert']")?.textContent).toBe("stressAudition.restWarning");
  expect(m.button("adopt")?.disabled).toBe(true);
  expect(endpoints()).not.toContain("adopt");
  expect(m.host.querySelector("input[type=checkbox]")?.hasAttribute("data-person-only")).toBe(true);
  wire.person.trusted = false;
  await act_(() => m.host.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
  expect(m.button("adopt")?.disabled).toBe(true);
  wire.person.trusted = true;
  await act_(() => m.host.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
  expect(m.button("adopt")?.disabled).toBe(false);
  await m.click("adopt");
  expect(wire.post.mock.calls.at(-1)?.[1]).toEqual({token:"result"});
  expect(m.reload).toHaveBeenCalledOnce();
});

it("retains the exact revocation control when the approval response and its first revoke are lost", async () => {
  const grant = {token:"result",public_id:"32eaf413-f2b4-4389-9a1a-3283140e25ac"};
  let revocations = 0;
  wire.post.mockImplementation(async (url:string) => {
    if (url.endsWith("/agent/pending")) return {requests:[{public_id:grant.public_id,display_code:"32eaf413"}]};
    if (url.endsWith("/agent/allow")) throw new Error("approval acknowledgement lost");
    if (url.endsWith("/agent/revoke")) {
      if (++revocations === 1) throw new Error("temporary transport failure");
      return {revoked:true};
    }
    return responseFor(url);
  });
  const m = await mount();
  await m.click("title");
  await m.select(0,"1");
  await m.select(1,"1");
  await m.click("preview");
  await m.click("agentFind");
  await m.click("agentAllow");
  expect(endpoints().slice(-2)).toEqual(["allow","revoke"]);
  expect(wire.post.mock.calls.at(-1)?.slice(1)).toEqual([grant,undefined,true]);
  expect(m.host.textContent).toContain("stressAudition.agentUnconfirmed");
  expect(m.host.textContent).toContain("stressAudition.agentRevokeFailed");
  expect(m.button("agentLoad")).toBeUndefined();
  expect(m.button("render")?.disabled).toBe(true);
  wire.person.trusted = false;
  await m.click("agentRevoke");
  expect(revocations).toBe(1);
  wire.person.trusted = true;
  await m.click("agentRevoke");
  expect(wire.post.mock.calls.at(-1)?.slice(1)).toEqual([grant,undefined,true]);
  expect(revocations).toBe(2);
  expect(m.button("agentRevoke")).toBeUndefined();
  expect(m.button("agentAllow")).toBeUndefined();
  expect(m.host.textContent).toContain("stressAudition.agentRevoked");
  expect(m.button("render")?.disabled).toBe(false);
});

it("missing local advice leaves the same A/B and manual acceptance available", async () => {
  const m = await readyComparison(url => url.endsWith("/jev") ? {status:"unavailable"} : responseFor(url));
  const oldClips = [...m.host.querySelectorAll("audio")].map(a => a.src);
  await m.click("jevStart");
  expect(m.host.textContent).toContain("stressAudition.jevUnavailable");
  expect([...m.host.querySelectorAll("audio")].map(a => a.src)).toEqual(oldClips);
  expect(wire.follow).toHaveBeenCalledTimes(1);
  expect(m.button("adopt")?.disabled).toBe(false);
  expect(endpoints()).not.toContain("result");
  expect(endpoints()).not.toContain("adopt");
});

it("UI automation cannot inspect, approve an agent request, or approve a trial", async () => {
  const publicId = "307bcd0f-30ac-4318-a8e1-716536f26209";
  wire.post.mockImplementation(async (url: string) => {
    if (url.endsWith("/agent/pending")) return {requests:[{public_id:publicId,display_code:"307bcd0f"}]};
    if (url.endsWith("/agent/allow")) return {approved:true};
    if (url.endsWith("/agent/revoke")) return {revoked:true};
    if (url.endsWith("/agent/owner-state")) return {ready:true};
    return responseFor(url);
  });
  wire.audio.mockImplementation(async () => new Response(new Blob(["fLaC"]), {headers:{"content-type":"audio/flac"}}));
  const m = await mount();
  await m.click("title");
  await m.select(0, "1");
  await m.select(1, "1");
  await m.click("preview");

  expect(m.button("agentFind")?.hasAttribute("data-person-only")).toBe(true);
  wire.person.trusted = false;
  await m.click("agentFind");
  expect(endpoints()).not.toContain("pending");
  wire.person.trusted = true;
  await m.click("agentFind");
  expect(endpoints()).toContain("pending");
  expect(m.host.outerHTML).not.toContain(publicId);
  expect(m.button("agentAllow")?.hasAttribute("data-person-only")).toBe(true);
  wire.person.trusted = false;
  await m.click("agentAllow");
  expect(endpoints()).not.toContain("allow");
  wire.person.trusted = true;
  await m.click("agentAllow");
  expect(wire.post.mock.calls.at(-1)?.[1]).toEqual({token:"result", public_id:publicId});

  await m.click("agentLoad");
  for (const audio of m.host.querySelectorAll("audio")) await playable(audio);
  expect(m.button("adopt")?.disabled).toBe(false);
  expect(m.button("adopt")?.hasAttribute("data-person-only")).toBe(true);
  wire.person.trusted = false;
  await m.click("adopt");
  expect(endpoints()).not.toContain("adopt");
  wire.person.trusted = true;
  await m.click("adopt");
  expect(wire.post.mock.calls.find(([url]) => String(url).endsWith("/adopt"))?.[1]).toEqual({token:"result"});
  expect(m.reload).toHaveBeenCalledOnce();
});

it("stops even when Jev has not acknowledged its queued job yet", async () => {
  let queued!: (result: unknown) => void;
  const pending = new Promise<unknown>(r => { queued = r; });
  const m = await readyComparison(url => url.endsWith("/jev") ? pending : responseFor(url));
  await m.click("jevStart");
  await m.click("jevStop");
  expect(m.host.textContent).toContain("stressAudition.jevStopped");
  await act_(() => queued({status:"queued",job_id:"unused",run:"never-reviewed"}));
  expect(wire.cancel).toHaveBeenCalledWith("unused");
  expect(wire.follow).toHaveBeenCalledTimes(1);
  expect(endpoints()).not.toContain("result");
  expect(m.button("adopt")?.disabled).toBe(false);
});

it("voice changes cancel Jev and neither late nor mismatched reports are displayed", async () => {
  let finish!: (result: unknown) => void;
  const pending = new Promise<unknown>(r => { finish = r; });
  const m = await readyComparison(url => {
    if (url.endsWith("/jev")) return {status:"queued", job_id:"listening", run:"review"};
    if (url.endsWith("/jev/result")) return {token:"result",run:"review",revision:5,take:1,report:twoSides};
    return responseFor(url);
  });
  await m.click("jevStart");
  expect(m.host.textContent).toContain("stressAudition.jevUnavailable");
  expect(m.host.textContent).not.toContain("stressAudition.jevStress_different");
  wire.follow.mockReturnValueOnce(pending);
  await m.click("jevStart");
  expect(m.host.textContent).toContain("stressAudition.jevPending");
  await act_(() => window.dispatchEvent(new CustomEvent(VOICES_CHANGED)));
  await act_(() => finish({ready:true}));
  expect(wire.cancel).toHaveBeenCalledWith("listening");
  expect(m.host.textContent).not.toContain("stressAudition.jevResults");
  expect(endpoints().filter(x => x === "result")).toHaveLength(1);
  expect(endpoints()).not.toContain("adopt");
});

it("history cannot use ordinary Repeat for an adopted pronunciation take", async () => {
  const common: HistoryTake = {
    pid: "test", project: "book", block: "line", speaker: "reader", text: source, n: 1,
    file: "line-1.flac", created: 0, duration: 1, synth_secs: 1, rtf: 1, seed: 9,
    temperature: 1, top_k: 30, top_p: 0.9, max_tokens: 80, voice: "F1", engine: "supertonic:int8",
    source: "synth", wer: null, active: false, first_ms: null,
  };
  vi.spyOn(speechApi, "history").mockResolvedValue({takes: [
    common, {...common, n: 2, file: "line-2.flac", source: "stress_audition", active: true},
  ]});
  const host = document.createElement("div");
  const root = createRoot(host);
  const onRepeat = vi.fn();
  await act_(() => root.render(h(HistoryDialog, {pid:"test", level:"video", onClose:vi.fn(), onRepeat})));
  cleanup.push(() => act_(() => root.unmount()));
  expect(host.textContent).toContain("stressAudition.historyNoRepeat");
  const buttons = host.querySelectorAll<HTMLButtonElement>("button[aria-label='history.repeat']");
  expect(buttons.length).toBe(1);
  await act_(() => buttons[0].click());
  expect(onRepeat).toHaveBeenCalledExactlyOnceWith("line", 9);
});

it("preselects one Han occurrence from the modal, previews and renders only on demand; the Russian Jev tone judge is not used", async () => {
  const text = "𠮷银行行走。";
  const exact = "𠮷银行<|phoneme_start|>xing2<|phoneme_end|>走。";
  wire.post.mockImplementation(async (url:string) => {
    if (url.endsWith("/words")) return {mode:"drama_pinyin",revision:4,take:1,source:text,words:[
      {start:2,end:3,text:"行",suggestion:"hang2"},{start:3,end:4,text:"行",suggestion:"xing2"}]};
    if (url.endsWith("/preview")) return {...responseFor("/preview"),mode:"drama_pinyin",wire:exact,current_preparation:text};
    return responseFor(url);
  });
  wire.follow.mockResolvedValue({ready:true});
  wire.audio.mockImplementation(async()=>new Response(new Blob(["fLaC"]),{headers:{"content-type":"audio/flac"}}));
  const m=await mount("drama3",{text,position:3});
  expect(m.host.querySelector("select")?.value).toBe("1");
  expect(m.host.querySelector("input")?.value).toBe("xing2");
  expect(endpoints()).toEqual(["words"]);
  await m.click("preview");
  expect(wire.post.mock.calls.find(([u])=>u.endsWith("/preview"))?.[1]).toEqual({
    snapshot:{revision:4,take:1},selection:{start:3,end:4,literal:"行",pinyin:"xing2"}
  });
  expect(m.host.textContent).toContain(exact);
  expect(endpoints()).not.toContain("render");
  await m.click("render");
  expect(m.host.querySelectorAll("audio")).toHaveLength(2);
  expect(m.button("jevStart")).toBeUndefined();
  expect(endpoints()).not.toContain("adopt");
  expect(m.reload).not.toHaveBeenCalled();
});
