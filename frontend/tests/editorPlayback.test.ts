import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ProjectEditor from "../src/components/speech/ProjectEditor";
import i18n from "../src/lib/i18n";
import { CONTINUOUS_KEY } from "../src/lib/continuousPlayback";
import { api } from "../src/lib/api";
import { speechApi, type SpeechProject } from "../src/lib/speech";
import { block, chapter, speechProject, speechSettings, take } from "./support/factories";

const ready = (id: string) => block(id, { active: 1, takes: [take(1, { file: id + ".flac" })] });
const project = speechProject({
  settings: speechSettings({ engine: "drama3" }),
  chapters: [chapter("ch", [block("intro"), ready("a"), block("gap"), ready("old"), ready("b"), block("end")])],
  status: {
    intro: { state: "pending", key: "" }, a: { state: "ready", key: "a" }, gap: { state: "pending", key: "" },
    old: { state: "stale", key: "old" }, b: { state: "ready", key: "b" }, end: { state: "pending", key: "" },
  },
});

vi.mock("../src/lib/appVersion", () => ({ appVersion: "test" }));
const edit = vi.fn<(change: (p: SpeechProject) => SpeechProject) => void>();
vi.mock("../src/lib/useSpeechProject", () => ({ useSpeechProject: () => ({ project, edit }) }));
vi.mock("../src/lib/livePlayback", () => ({ useLivePlayback: () => undefined }));
vi.mock("../src/lib/engines", async (original) => ({ ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [{ id: "drama3", name: "Drama 3", tags: [["event", ["laughs"]]], params: [], presets: [], direction: true, tag_format: "[{value}]", sentence_tags: [], glued_tags: [] }] }));
vi.mock("../src/lib/voices", async (original) => ({ ...await original<typeof import("../src/lib/voices")>(), useVoices: () => ({ listing: null }) }));

const heard: HTMLAudioElement[] = [];
let root: Root;
let host: HTMLElement;
const button = (key: string, within = "") => {
  const el = host.querySelector<HTMLButtonElement>(within + ' button[aria-label="' + i18n.t(key) + '"]');
  if (!el) throw new Error("Missing button " + key);
  return el;
};
const click = async (key: string, within?: string) => act(async () => { button(key, within).click(); });
const advance = async (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const finish = async () => act(async () => { heard.at(-1)!.dispatchEvent(new Event("ended")); });

beforeEach(async () => {
  vi.useFakeTimers();
  edit.mockClear();
  localStorage.removeItem(CONTINUOUS_KEY);
  vi.spyOn(api, "jobs").mockResolvedValue({ jobs: [], project_job: null });
  vi.spyOn(speechApi, "synth");
  vi.stubGlobal("Audio", class {
    constructor(url: string) {
      const audio = document.createElement("audio");
      audio.src = url;
      audio.play = async () => { heard.push(audio); };
      audio.pause = vi.fn();
      return audio;
    }
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => { root.render(createElement(ProjectEditor, { pid: "book", onBack: vi.fn() })); });
});

afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  heard.length = 0;
  localStorage.removeItem(CONTINUOUS_KEY);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("the editor's continuous playback switch", () => {
  it("starts at the first ready take, crosses a gap and stale take, and ends without synthesis", async () => {
    await click("transport.continuous");
    expect(localStorage.getItem(CONTINUOUS_KEY)).toBe("1");
    await click("transport.fromStart");
    await advance(0);
    expect(heard[0].src).toContain("a.flac");
    await finish();
    await advance(299);
    expect(heard).toHaveLength(1);
    await advance(1);
    expect(heard[1].src).toContain("b.flac");
    await finish();
    await advance(500);
    expect(heard).toHaveLength(2);
    expect(speechApi.synth).not.toHaveBeenCalled();
  });

  it("continues from a row unless switched off during the inter-block pause", async () => {
    await click("transport.continuous");
    await click("speech.play", "#block-a");
    await advance(0);
    await finish();
    await advance(100);
    await click("transport.continuous");
    await advance(400);
    expect(heard).toHaveLength(1);
    await click("transport.continuous");
    await click("speech.play", "#block-a");
    await advance(0);
    await finish();
    await advance(300);
    expect(heard[2].src).toContain("b.flac");
    expect(speechApi.synth).not.toHaveBeenCalled();
  });

  it("applies the switch during a row listen, including when switched off again", async () => {
    await click("speech.play", "#block-a");
    await finish();
    await advance(500);
    expect(heard).toHaveLength(1);
    await click("speech.play", "#block-a");
    await click("transport.continuous");
    await finish();
    await advance(300);
    expect(heard[2].src).toContain("b.flac");
    await finish();
    await click("speech.play", "#block-a");
    await advance(0);
    await click("transport.continuous");
    await finish();
    await advance(500);
    expect(heard).toHaveLength(4);
    expect(speechApi.synth).not.toHaveBeenCalled();
  });
});

describe("the block delivery menu", () => {
  const open = async () => {
    await act(async () => {
      host.querySelector("#block-a")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    });
    const item = [...host.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((b) => b.textContent === i18n.t("speech.deliveryMenu"));
    expect(item?.disabled).toBe(false);
    await act(async () => { item!.click(); });
  };
  const press = async (selector: string) => act(async () => {
    host.querySelector<HTMLButtonElement>('[role="dialog"] ' + selector)!.click();
  });

  it("can cancel a draft without changing a take or synthesizing", async () => {
    await open();
    await press('[title="[pause 500ms]"]');
    await act(async () => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })); });
    expect(host.querySelector('[role="dialog"]')).toBeNull();
    expect(edit).not.toHaveBeenCalled();
    expect(speechApi.synth).not.toHaveBeenCalled();
  });

  it("applies the engine cue, scoped tempo and expression only to the clicked block in one edit", async () => {
    await open();
    const text = host.querySelector<HTMLTextAreaElement>("#delivery-words")!;
    text.setSelectionRange(0, 1);
    await press('[title="[rate:0.9]"]');
    expect(text.value).toBe("[rate:0.9]a[rate:1]");
    text.setSelectionRange(0, 0);
    await press('[title="[laughs]"]');
    const warm = [...host.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')].find((b) => b.textContent === i18n.t("speech.deliveryCues.warm"));
    await act(async () => { warm!.click(); });
    await press('button[type="submit"]');
    expect(edit).toHaveBeenCalledTimes(1);
    const result = edit.mock.calls[0][0](structuredClone(project));
    expect(result.chapters[0].blocks[1]).toMatchObject({ text: "[laughs] [rate:0.9]a[rate:1]", direction: i18n.t("speech.deliveryCues.warm") });
    expect(result.chapters[0].blocks[4]).toEqual(project.chapters[0].blocks[4]);
    expect(speechApi.synth).not.toHaveBeenCalled();
  });
});
