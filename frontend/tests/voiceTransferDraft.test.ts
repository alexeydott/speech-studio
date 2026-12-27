import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import VoiceTransfer from "../src/components/voices/VoiceTransfer";
import { api, JobCancelledError, type VoiceEntry } from "../src/lib/api";
import { dropTransferDraft, readTransferDraft, transferKey, writeTransferDraft } from "../src/components/voices/transferDraft";
import { act_ } from "./support/mount";
import { useStore } from "../src/store";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("../src/lib/sfx", () => ({ playSfx: vi.fn() }));

const source = { name: "Sample", card: { lang: "fr" }, audio_revision: "v1" } as VoiceEntry;
beforeEach(() => {
  vi.spyOn(api, "voiceTransferReference").mockImplementation(async (name, revision) => ({
    id: "reference", base: name, transcript: "Original text.", audio_revision: revision ?? "v1",
    origin_revision: "origin-" + revision, start: 0, end: 3, duration: 3, limit: 12, ruaccent: false,
    engines: [{id:"qwen3-tts",name:"Qwen3-TTS",max_reference_secs:12,languages:["en","ru","zh"],max_chars:240,requires_text:false,unavailable:null}, {id:"qwen3-tts-ru",name:"Qwen Russian",max_reference_secs:10,languages:["ru"],max_chars:240,requires_text:false,unavailable:null}],
    assistant: {label:"Test provider",external:true,revision:"r1",ready:true},
  }));
  vi.spyOn(api, "voiceTransferSampleExists").mockResolvedValue(true);
});
afterEach(() => {
  dropTransferDraft(transferKey(source));
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function mount(voice = source) {
  const node = document.createElement("div");
  document.body.append(node);
  const root = createRoot(node);
  const onClose = vi.fn();
  const render = (source: VoiceEntry) => act_(() => root.render(h(VoiceTransfer, { source, onClose, onKept: vi.fn() })));
  await render(voice);
  const changeLang = (value: string) => act_(() => {
    const select = node.querySelectorAll("select")[1]!;
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  const edit = (value: string) => act_(() => {
    const input = node.querySelectorAll("textarea")[1]!;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  const close = async () => {
    await act_(() => root.unmount());
    node.remove();
  };
  return { node, changeLang, edit, onClose, close, render };
}

it("retains the chosen language and custom text independently per language across reopening", async () => {
  const first = await mount();
  try {
    await first.changeLang("en");
    await first.edit("My own English text.");
    await first.changeLang("ru");
    await first.edit("My own Russian-language sample.");
    await first.changeLang("en");
    expect(first.node.querySelectorAll("textarea")[1]!.value).toBe("My own English text.");
    await first.changeLang("ru");
    expect(first.node.querySelectorAll("textarea")[1]!.value).toBe("My own Russian-language sample.");
  } finally { await first.close(); }
  const second = await mount();
  try {
    expect(second.node.querySelectorAll("select")[1]!.value).toBe("ru");
    expect(second.node.querySelectorAll("textarea")[1]!.value).toBe("My own Russian-language sample.");
    await second.changeLang("en");
    expect(second.node.querySelectorAll("textarea")[1]!.value).toBe("My own English text.");
  } finally { await second.close(); }
});

it("does not dismiss the draft after clicking outside or closing a native control with Escape", async () => {
  const m = await mount();
  try {
    const dialog = m.node.querySelector<HTMLElement>('[role="dialog"]')!;
    await act_(() => dialog.parentElement!.click());
    await act_(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(m.onClose).not.toHaveBeenCalled();
    await act_(() => dialog.querySelector<HTMLButtonElement>('button[aria-label="a11y.close"]')!.click());
    expect(m.onClose).toHaveBeenCalledTimes(1);
  } finally { await m.close(); }
});

it("restores a live reviewed preview handle across dialogs", async () => {
  vi.spyOn(api, "voiceTransfer").mockResolvedValue({ job_id: "job" });
  vi.spyOn(api, "watchJob").mockResolvedValue({ id: "preview", engine: "qwen3-tts", reference_mode: "audio_only", seed: 7 });
  const first = await mount();
  try {
    await act_(() => [...first.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.click());
    expect(first.node.querySelectorAll("audio").length).toBe(2);
  } finally { await first.close(); }
  const second = await mount();
  try {
    expect(second.node.querySelectorAll("audio").length).toBe(2);
    expect(second.node.textContent).toContain("voices.designKeep");
  } finally { await second.close(); }
});

it("isolates drafts by source revision, expires them and bounds the number held in memory", () => {
  vi.useFakeTimers();
  const key = transferKey(source);
  const draft = { lang: "en", texts: { en: "Draft" }, name: "Sample EN" };
  writeTransferDraft(key, draft);
  expect(readTransferDraft(transferKey({ ...source, audio_revision: "v2" }))).toBeUndefined();
  expect(readTransferDraft(key)).toEqual(draft);
  for (let i = 0; i < 8; i++) writeTransferDraft("draft-" + i, draft);
  expect(readTransferDraft(key)).toBeUndefined();
  vi.advanceTimersByTime(3600000);
  expect(readTransferDraft("draft-7")).toBeUndefined();
});

it("switches mounted voices without overwriting either draft", async () => {
  const other = { ...source, name: "Other", audio_revision: "v2" };
  writeTransferDraft(transferKey(other), { lang: "ru", texts: { ru: "Other draft" }, name: "Other RU" });
  const m = await mount();
  try {
    await m.changeLang("en");
    await m.edit("First draft");
    await m.render(other);
    expect(m.node.querySelectorAll("select")[1]!.value).toBe("ru");
    expect(m.node.querySelectorAll("textarea")[1]!.value).toBe("Other draft");
    await m.render(source);
    expect(m.node.querySelectorAll("textarea")[1]!.value).toBe("First draft");
    expect(readTransferDraft(transferKey(other))?.texts.ru).toBe("Other draft");
  } finally {
    await m.close();
    dropTransferDraft(transferKey(other));
  }
});

it("cancels a job admitted after its source session was replaced", async () => {
  let admit!: (value: { job_id: string }) => void;
  vi.spyOn(api, "voiceTransfer").mockImplementation(() => new Promise(resolve => { admit = resolve; }));
  const cancel = vi.spyOn(api, "cancelJob").mockResolvedValue(undefined as never);
  const watch = vi.spyOn(api, "watchJob").mockRejectedValue(new JobCancelledError());
  const other = { ...source, audio_revision: "v3" };
  const m = await mount();
  try {
    await act_(() => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.click());
    await m.render(other);
    await act_(() => admit({ job_id: "old-job" }));
    expect(cancel).toHaveBeenCalledWith("old-job");
    expect(watch).toHaveBeenCalledWith("old-job", expect.any(Function));
    expect(m.node.querySelectorAll("audio").length).toBe(1);
  } finally {
    await m.close();
    dropTransferDraft(transferKey(other));
  }
});

it.each(["cancel", "success", "failure", "newer"] as const)("settles abandoned admitted job progress: %s", async outcome => {
  let finish!: (value: unknown) => void;
  let fail!: (error: Error) => void;
  vi.spyOn(api, "voiceTransfer").mockResolvedValue({ job_id: "old-job" });
  vi.spyOn(api, "watchJob").mockImplementation(() => new Promise((resolve, reject) => { finish = resolve; fail = reject; }));
  const cancel = vi.spyOn(api, "cancelJob").mockResolvedValue(undefined as never);
  const other = { ...source, audio_revision: "v4" };
  const m = await mount();
  try {
    await act_(() => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.click());
    expect(useStore.getState().progress.jobId).toBe("old-job");
    await m.render(other);
    expect(cancel).toHaveBeenCalledWith("old-job");
    if (outcome === "newer") useStore.getState().setProgress("working", "new", 5, "new-job");
    await act_(() => {
      if (outcome === "success") finish({ id: "old-preview" });
      else fail(outcome === "failure" ? new Error("failed") : new JobCancelledError());
    });
    expect(useStore.getState().progress.jobId).toBe(outcome === "newer" ? "new-job" : "old-job");
    expect(useStore.getState().progress.stage).toBe(outcome === "newer" ? "working" : outcome === "failure" ? "error" : "done");
    expect(m.node.querySelectorAll("audio").length).toBe(1);
    expect(m.node.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await m.close();
    dropTransferDraft(transferKey(other));
    useStore.getState().setProgress("", "", null);
  }
});

it("journals late-admission cancellation failure and watches the abandoned job", async () => {
  let admit!: (value: { job_id: string }) => void;
  let fail!: (error: Error) => void;
  vi.spyOn(api, "voiceTransfer").mockImplementation(() => new Promise(resolve => { admit = resolve; }));
  vi.spyOn(api, "cancelJob").mockRejectedValue(new Error("offline"));
  const watch = vi.spyOn(api, "watchJob").mockImplementation(() => new Promise((_, reject) => { fail = reject; }));
  const activity = vi.spyOn(useStore.getState(), "pushActivity");
  const other = { ...source, audio_revision: "v5" };
  const m = await mount();
  try {
    useStore.getState().setProgress("working", "new", 5, "new-job");
    await act_(() => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.click());
    await m.render(other);
    await act_(() => admit({ job_id: "late-job" }));
    expect(watch).toHaveBeenCalledWith("late-job", expect.any(Function));
    expect(activity).toHaveBeenCalledWith(expect.stringContaining("late-job"), "error");
    await act_(() => fail(new Error("stream lost")));
    expect(activity).toHaveBeenCalledWith("bridge.jobFailed", "error");
    expect(useStore.getState().progress.jobId).toBe("new-job");
    expect(m.node.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await m.close();
    dropTransferDraft(transferKey(other));
    useStore.getState().setProgress("", "", null);
  }
});

it("reacquires shared progress when an active queued transfer starts running", async () => {
  let receive!: (event: import("../src/lib/api").JobEvent) => void;
  let finish!: (value: unknown) => void;
  vi.spyOn(api, "voiceTransfer").mockResolvedValue({ job_id: "transfer-job" });
  vi.spyOn(api, "watchJob").mockImplementation((_, callback) => new Promise(resolve => {
    receive = callback;
    finish = resolve;
  }));
  const m = await mount();
  try {
    useStore.getState().setProgress("transcript", "old", 6, "old-job");
    await act_(() => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.click());
    expect(useStore.getState().progress.jobId).toBe("old-job");
    await act_(() => receive({ type: "queued" }));
    expect(useStore.getState().progress.jobId).toBe("old-job");
    await act_(() => receive({ type: "running", stage: "voice_transfer" }));
    expect(useStore.getState().progress.jobId).toBe("transfer-job");
    await act_(() => finish({ id: "preview", engine: "qwen3-tts", reference_mode: "audio_only", seed: 7 }));
    expect(useStore.getState().progress.stage).toBe("done");
  } finally {
    await m.close();
    useStore.getState().setProgress("", "", null);
  }
});

it("compares the same clip and seed in two modes without exposing their labels until reveal", async () => {
  const post = vi.spyOn(api, "voiceTransfer").mockResolvedValue({ job_id: "job" });
  const watch = vi.spyOn(api, "watchJob");
  watch.mockResolvedValueOnce({id:"a",engine:"qwen3-tts",reference_mode:"audio_only",seed:13,config_revision:"same"});
  watch.mockResolvedValueOnce({id:"b",engine:"qwen3-tts",reference_mode:"with_transcript",seed:13,config_revision:"same"});
  const m = await mount();
  const button = (key: string) => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices." + key)!;
  try {
    await act_(() => button("transferAudioOnly").click());
    await act_(() => button("transferWithText").click());
    expect(post.mock.calls[0][3]).toMatchObject({reference_id:"reference",reference_mode:"audio_only"});
    expect(post.mock.calls[1][3]).toMatchObject({reference_id:"reference",reference_mode:"with_transcript",reference_text:"Original text.",seed:13});
    await act_(() => button("transferBlind").click());
    expect(m.node.querySelectorAll("audio")).toHaveLength(3);
    expect(m.node.textContent).not.toMatch(/speech.seed|transferWithText|transferAudioOnly/);
    expect(button("transferBlindChoose").disabled).toBe(true);
    await act_(() => button("transferBlindShow").click());
    expect(m.node.textContent).toContain("speech.seed");
    await act_(() => button("transferBlindHide").click());
    expect(m.node.textContent).not.toContain("speech.seed");
    await act_(() => m.node.querySelector<HTMLInputElement>('input[name="blind-take"]')!.click());
    await act_(() => button("transferBlindChoose").click());
    expect(button("designKeep").disabled).toBe(false);
  } finally { await m.close(); }
});


it("keeps a manually selected stress engine when the target language changes and on reopen", async () => {
  const m = await mount();
  try {
    await m.changeLang("ru");
    await act_(() => { const e = m.node.querySelector("select")!; e.value = "qwen3-tts-ru"; e.dispatchEvent(new Event("change", {bubbles:true})); });
    await m.changeLang("en");
    expect(m.node.querySelector("select")!.value).toBe("qwen3-tts-ru");
    expect(m.node.textContent).toContain("voices.transferUnsupported");
    expect([...m.node.querySelectorAll("button")].find(b => b.textContent === "voices.transferAudioOnly")!.disabled).toBe(true);
  } finally { await m.close(); }
  const again = await mount();
  try {
    expect(again.node.querySelector("select")!.value).toBe("qwen3-tts-ru");
    expect(again.node.querySelectorAll("select")[1]!.value).toBe("en");
  } finally { await again.close(); }
});

it("requires fresh consent for the exact helper text and displays the returned draft without applying it", async () => {
  const post = vi.spyOn(api, "voiceTransfer").mockResolvedValue({job_id:"helper"});
  let resolve!: (x: unknown) => void;
  let receive!: (e: import("../src/lib/api").JobEvent) => void;
  vi.spyOn(api, "watchJob").mockImplementation((_, cb) => new Promise(r => { receive=cb; resolve=r; }));
  const m = await mount();
  const button = (key: string) => [...m.node.querySelectorAll("button")].find(b => b.textContent === "voices."+key)!;
  try {
    await m.changeLang("en"); await m.edit("Original sample");
    await act_(() => button("transferPhrase").click());
    expect(post).not.toHaveBeenCalled();
    expect(m.node.textContent).toContain("Original sample");
    await m.edit("Changed sample");
    expect(button("transferAllow")).toBeUndefined();
    await act_(() => button("transferPhrase").click());
    await act_(() => button("transferAllow").click());
    expect(post.mock.calls[0][2]).toBe("Changed sample");
    expect(post.mock.calls[0][3]).toMatchObject({action:"phrase",assistant_revision:"r1",confirm_send:true});
    await act_(() => receive({type:"progress",msg:"Loading helper"}));
    expect(m.node.textContent).toContain("Loading helper");
    await act_(() => resolve({draft:"Changed sample."}));
    expect(m.node.querySelectorAll("textarea")[1]!.value).toBe("Changed sample");
    await act_(() => button("transferApply").click());
    expect(m.node.querySelectorAll("textarea")[1]!.value).toBe("Changed sample.");
  } finally { await m.close(); }
});
