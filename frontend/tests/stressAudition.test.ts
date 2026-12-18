import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import StressAudition, { type StressAuditionScope } from "../src/components/speech/StressAudition";
import { act_ } from "./support/mount";

const wire = vi.hoisted(() => ({
  post: vi.fn(),
  audio: vi.fn(),
  cancel: vi.fn(),
  follow: vi.fn(),
}));

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }) }));
vi.mock("../src/lib/api", async actual => ({
  ...await actual<typeof import("../src/lib/api")>(), postCoded: wire.post, apiFetch: wire.audio,
  api: { cancelJob: wire.cancel }, BASE: "",
}));
vi.mock("../src/lib/followJob", () => ({ followJob: wire.follow }));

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
});

function endpoints() {
  return wire.post.mock.calls.map(([url]) => (url as string).split("/").at(-1));
}

async function mount() {
  const host = document.createElement("div");
  const root = createRoot(host);
  const reload = vi.fn(async () => undefined);
  const idle = { busy: false };
  const scope: StressAuditionScope = {
    revision: 4, take: 1, activity: { read: () => idle, subscribe: () => () => undefined } as StressAuditionScope["activity"],
    isCurrent: () => true, adopt: async (request) => { await request(); await reload(); },
  };
  const show = (next?: StressAuditionScope) => act_(() => root.render(h(StressAudition, { pid: "test", bid: "line", text: source, scope: next ?? scope })));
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
      token: "result", wire: "Сначала замок, потом замо́к.", baseline: source,
      mode: "stress", revision: 4, take: 1, voice: "F1", seed: 23,
    };
    case "render": return {job_id: "sound"};
    case "adopt": return {take: 2};
    default: throw new Error("Unexpected path " + url);
  }
}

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
  await m.click("adopt");
  expect(endpoints().at(-1)).toBe("adopt");
  expect(m.reload).toHaveBeenCalledOnce();
});

it("a revised editor closes a pending probe and never shows or adopts its late audio", async () => {
  const finish = Promise.withResolvers<unknown>();
  wire.follow.mockImplementation(() => finish.promise);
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
  await act_(() => finish.resolve({ready: true}));
  expect(wire.cancel).toHaveBeenCalledWith("sound");
  expect(wire.audio).not.toHaveBeenCalled();
  expect(m.button("adopt")).toBeUndefined();
  expect(endpoints()).toEqual(["words", "preview", "render"]);
});
