import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import VoiceTransfer from "../src/components/voices/VoiceTransfer";
import { api, JobCancelledError, type VoiceEntry } from "../src/lib/api";
import { act_, settle } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, args?: { letter?: string; seconds?: string }) =>
      args?.letter ? key + args.letter : key === "voices.transferElapsed" ? key + args?.seconds : key,
    i18n: { language: "en" },
  }),
}));
vi.mock("../src/lib/sfx", () => ({ playSfx: vi.fn() }));

const source = { name: "Sample", card: { lang: "fr" }, audio_revision: "v1" } as VoiceEntry;
const common = { max_reference_secs: 12, unavailable: null, max_chars: 240, languages: ["en", "zh", "ru"] };
const reference = {
  ruaccent: true, id: "clip", transcript: "Bonjour.", base: "Base", start: 0, end: 9, duration: 10, limit: 12, audio_revision: "v1",
  engines: [
    { ...common, id: "qwen3-tts", name: "Qwen", requires_text: false },
    { ...common, id: "qwen3-tts-ru", name: "Qwen RU", max_reference_secs: 10, languages: ["ru"], requires_text: false },
    { ...common, id: "fish-audio", name: "Fish", requires_text: true, languages: [] },
  ],
};
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  localStorage.removeItem("speech.voiceTransfer.recipient.v1");
});

async function mount(external = false, revision = "r1", recording = expect.getState().currentTestName) {
  vi.useFakeTimers();
  const prepare = vi.spyOn(api, "voiceTransferReference").mockResolvedValue({
    ...reference, assistant: { label: "Assistant", external, revision },
  });
  const post = vi.spyOn(api, "voiceTransfer").mockResolvedValue({ job_id: "job" });
  const result = vi.spyOn(api, "watchJob");
  const keep = vi.spyOn(api, "voiceTransferKeep").mockResolvedValue({ voice: source });
  const node = document.createElement("div");
  const root = createRoot(node);
  const close = () => act_(() => root.unmount());
  const onClose = vi.fn();
  await act_(() => root.render(h(VoiceTransfer, { source: { ...source, audio_revision: recording }, onClose, onKept: vi.fn() })));
  await settle();
  const button = (name: string) => [...node.querySelectorAll("button")].find(b => b.textContent === "voices." + name);
  const click = (name: string) => act_(() => button(name)!.click());
  return { node, prepare, post, result, keep, button, click, close, onClose };
}

it("keeps the transfer open on backdrop click and Escape until explicitly closed", async () => {
  const m = await mount();
  try {
    const dialog = m.node.querySelector<HTMLElement>('[role="dialog"]')!;
    await act_(() => dialog.parentElement!.click());
    await act_(() => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })); });
    expect(m.onClose).not.toHaveBeenCalled();
    await act_(() => dialog.querySelector<HTMLButtonElement>('button[aria-label="a11y.close"]')!.click());
    expect(m.onClose).toHaveBeenCalledTimes(1);
  } finally { await m.close(); }
});

it("asks only once per external recipient, never applies the draft or sends audio implicitly", async () => {
  for (const [revision, ask] of [["r1", true], ["r1", false], ["r2", true]] as const) {
    const m = await mount(true, revision);
    try {
      m.result.mockResolvedValue({ draft: "Hello." });
      const sample = m.node.querySelectorAll("textarea")[1];
      const before = sample.value;
      await m.click("transferDraft");
      if (ask) {
        expect(m.post).not.toHaveBeenCalled();
        await m.click("transferAllow");
      }
      expect(m.post).toHaveBeenCalledWith("Sample", "en", "", expect.objectContaining({
        reference_text: "Bonjour.", action: "draft", assistant_revision: revision, confirm_send: true,
      }));
      expect(sample.value).toBe(before);
      await m.click("transferApply");
      expect(sample.value).toBe("Hello.");
      expect(m.keep).not.toHaveBeenCalled();
      await m.click("transferPhrase");
      expect(m.post).toHaveBeenLastCalledWith("Sample", "en", "Hello.", expect.objectContaining({
        action: "phrase", reference_text: undefined, confirm_send: true,
      }));
      expect(m.button("transferAllow")).toBeUndefined();
    } finally {
      await m.close();
      vi.restoreAllMocks();
    }
  }
});

it("keeps takes across engines with the same seed, requires selection and sends the selected id", async () => {
  const m = await mount();
  try {
    m.result.mockResolvedValueOnce({ id: "a", engine: "qwen3-tts", reference_mode: "audio_only", seed: 13 })
      .mockResolvedValueOnce({ id: "b", engine: "fish-audio", reference_mode: "with_transcript", seed: 13 });
    await m.click("transferAudioOnly");
    const engine = m.node.querySelector("select")!;
    await act_(() => { engine.value = "fish-audio"; engine.dispatchEvent(new Event("change", { bubbles: true })); });
    expect(m.button("transferAudioOnly")).toBeUndefined();
    await m.click("transferWithText");
    expect(m.post.mock.calls[1][3]).toMatchObject({ engine: "fish-audio", seed: 13, reference_id: "clip", reference_text: "Bonjour." });
    expect(m.button("designKeep")?.disabled).toBe(true);
    const radios = m.node.querySelectorAll<HTMLInputElement>("input[type=radio]");
    expect(radios).toHaveLength(2);
    await act_(() => radios[1].click());
    await m.click("designKeep");
    expect(m.keep).toHaveBeenCalledWith("a", "Sample EN", "English");
  } finally { await m.close(); }
});

it("local suggestions need no confirmation and editing the transcript discards stale takes", async () => {
  const m = await mount();
  try {
    m.result.mockResolvedValueOnce({ draft: "Hello." })
      .mockResolvedValueOnce({ id: "a", engine: "qwen3-tts", reference_mode: "audio_only", seed: 7 });
    await m.click("transferDraft");
    expect(m.post).toHaveBeenCalledTimes(1);
    await m.click("transferAudioOnly");
    expect(m.node.querySelector("input[type=radio]")).toBeTruthy();
    const input = m.node.querySelector("textarea")!;
    await act_(() => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, "Salut.");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(m.node.querySelector("input[type=radio]")).toBeNull();
    expect(m.button("transferApply")).toBeUndefined();
  } finally { await m.close(); }
});

function choose(select: HTMLSelectElement, value: string) {
  return act_(() => {
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

it("compares the reference with anonymous takes and keeps the actual selected id only on explicit save", async () => {
  const m = await mount();
  try {
    expect(m.button("transferBlind")?.disabled).toBe(true);
    m.result.mockResolvedValueOnce({ id: "one", engine: "qwen3-tts", reference_mode: "audio_only", seed: 13 })
      .mockResolvedValueOnce({ id: "two", engine: "fish-audio", reference_mode: "with_transcript", seed: 13, metrics: { similarity: 0.76 } });
    await m.click("transferAudioOnly");
    expect(m.button("transferBlind")?.disabled).toBe(false);
    await choose(m.node.querySelector("select")!, "fish-audio");
    await m.click("transferWithText");
    await m.click("transferBlind");
    expect(m.node.querySelector("#blind-title")).toBeTruthy();
    const players = [...m.node.querySelectorAll("audio")];
    expect(players.map(a => a.getAttribute("aria-label"))).toEqual([
      "voices.transferBlindSource", "voices.transferBlindTakeA", "voices.transferBlindTakeB",
    ]);
    expect(players[0].src).toContain("id=clip");
    const chosen = new URL(players[1].src, "http://localhost").searchParams.get("id");
    expect(["one", "two"]).toContain(chosen);
    expect(m.node.textContent).not.toMatch(/Qwen|Fish|transferScore|speech.seed/);
    expect(m.button("transferBlindChoose")?.disabled).toBe(true);
    const first = m.node.querySelector<HTMLInputElement>("input[type=radio]")!;
    await act_(() => first.click());
    await m.click("transferBlindShow");
    expect(m.node.textContent).toContain("Fish");
    expect(m.node.textContent).toContain("Qwen");
    expect(m.node.textContent).toContain("voices.transferScore");
    await m.click("transferBlindHide");
    expect(m.node.textContent).not.toContain("Fish");
    expect(first.checked).toBe(true);
    await m.click("transferBlindChoose");
    expect(m.keep).not.toHaveBeenCalled();
    expect(m.node.querySelector("#blind-title")).toBeNull();
    await m.click("transferBlind");
    const dialog = m.node.querySelector<HTMLElement>('[role="dialog"]')!;
    await act_(() => dialog.parentElement!.click());
    await act_(() => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })); });
    expect(m.node.querySelector("#blind-title")).toBeTruthy();
    expect(m.onClose).not.toHaveBeenCalled();
    await act_(() => dialog.querySelector<HTMLButtonElement>('button[aria-label="a11y.close"]')!.click());
    expect(m.node.querySelector("#voice-transfer-title")).toBeTruthy();
    await m.click("designKeep");
    expect(m.keep).toHaveBeenCalledWith(chosen, "Sample EN", "English");
  } finally { await m.close(); }
});

function writeSample(input: HTMLTextAreaElement, value: string) {
  return act_(() => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

it("keeps text without a language change through assistant replies, cancellation, failed and successful synthesis and reopening", async () => {
  const m = await mount();
  const line = "My own text, with a pause.";
  try {
    const input = m.node.querySelectorAll("textarea")[1];
    expect(input.parentElement!.textContent).toContain("voices.transferText");
    expect(m.node.querySelectorAll("select")[1].parentElement!.textContent).toContain("voices.transferLanguage");
    await writeSample(input, line);
    m.result.mockResolvedValueOnce({ draft: "New draft." })
      .mockRejectedValueOnce(new JobCancelledError())
      .mockRejectedValueOnce(new Error("Timeout"))
      .mockResolvedValueOnce({ id: "a", engine: "qwen3-tts", reference_mode: "audio_only", seed: 42 });
    for (const action of ["transferDraft", "transferPhrase", "transferWithText", "transferAudioOnly"]) {
      await m.click(action);
      expect(m.node.querySelectorAll("textarea")[1].value).toBe(line);
    }
    expect(m.post).toHaveBeenCalledTimes(4);
    await m.click("transferBlind");
    await act_(() => m.node.querySelector<HTMLButtonElement>('button[aria-label="a11y.close"]')!.click());
    expect(m.node.querySelectorAll("textarea")[1].value).toBe(line);
  } finally { await m.close(); vi.restoreAllMocks(); }
  const reopened = await mount();
  try {
    expect(reopened.node.querySelectorAll("textarea")[1].value).toBe(line);
    expect(reopened.node.querySelector("input[type=radio]")).toBeNull();
  } finally { await reopened.close(); vi.restoreAllMocks(); }
  const replaced = await mount(false, "r1", "new-recording");
  try {
    expect(replaced.node.querySelectorAll("textarea")[1].value).not.toBe(line);
  } finally { await replaced.close(); }
});

it("explains both modes on focus and shows why transcript-only engines need the words", async () => {
  const m = await mount();
  try {
    const help = m.node.querySelector("#transfer-mode-help")!;
    expect(help.textContent).toBe("voices.transferModeHint");
    for (const name of ["transferWithText", "transferAudioOnly", "transferDraft", "transferPhrase"]) {
      const button = m.button(name)!;
      await act_(() => { button.dispatchEvent(new FocusEvent("focusin", { bubbles: true })); });
      expect(document.querySelector('[role="tooltip"]')?.textContent).toBe("voices." + name + "Hint");
      await act_(() => { button.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); });
    }
    await choose(m.node.querySelector("select")!, "fish-audio");
    expect(help.textContent).toBe("voices.transferModeRequired");
    expect(m.button("transferAudioOnly")).toBeUndefined();
    expect(m.post).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("restores the last target language on reopen even when no text was edited", async () => {
  const m = await mount();
  try {
    await choose(m.node.querySelectorAll("select")[1], "zh");
    await act_(() => m.node.querySelector<HTMLButtonElement>('button[aria-label="a11y.close"]')!.click());
    expect(m.onClose).toHaveBeenCalledOnce();
  } finally { await m.close(); vi.restoreAllMocks(); }
  const reopened = await mount();
  try {
    expect(reopened.node.querySelectorAll("select")[1].value).toBe("zh");
    expect(reopened.node.querySelectorAll("textarea")[1].lang).toBe("zh");
    expect(reopened.post).not.toHaveBeenCalled();
  } finally { await reopened.close(); }
});

it("remembers applied drafts and intentionally empty fields separately for each target language", async () => {
  const m = await mount();
  try {
    const language = m.node.querySelectorAll("select")[1];
    const input = m.node.querySelectorAll("textarea")[1];
    await writeSample(input, "");
    await choose(language, "ru");
    m.result.mockResolvedValueOnce({ draft: "Проверим интонацию." });
    await m.click("transferDraft");
    await m.click("transferApply");
    await choose(language, "en");
    expect(input.value).toBe("");
    await choose(language, "ru");
    expect(input.value).toBe("Проверим интонацию.");
  } finally { await m.close(); vi.restoreAllMocks(); }
  const reopened = await mount();
  try {
    expect(reopened.node.querySelectorAll("select")[1].value).toBe("ru");
    expect(reopened.node.querySelectorAll("textarea")[1].value).toBe("Проверим интонацию.");
  } finally { await reopened.close(); }
});

it("shows assistant loading and elapsed time, prevents duplicate requests and handles cancellation", async () => {
  const m = await mount();
  try {
    let reject!: (reason: Error) => void;
    m.result.mockImplementationOnce((_id, notify) => {
      notify({ type: "progress", stage: "voice_transfer", msg: "Loading local model" });
      return new Promise((_resolve, fail) => { reject = fail; });
    });
    const cancel = vi.spyOn(api, "cancelJob").mockResolvedValue({ id: "job", status: "cancelling" });
    await act_(() => { m.button("transferDraft")!.click(); m.button("transferPhrase")!.click(); });
    expect(m.post).toHaveBeenCalledTimes(1);
    expect(m.button("transferDraft")?.disabled).toBe(true);
    expect(m.node.textContent).toContain("Loading local model");
    await settle(75000);
    expect(m.node.textContent).toContain("voices.transferElapsed75");
    const stop = [...m.node.querySelectorAll("button")].find(b => b.textContent === "jobs.cancel")!;
    await act_(() => stop.click());
    expect(cancel).toHaveBeenCalledWith("job");
    expect(m.node.textContent).toContain("jobs.cancelling");
    await act_(() => reject(new JobCancelledError()));
    expect(m.node.textContent).not.toContain("voices.transferElapsed");
    expect(m.button("transferApply")).toBeUndefined();
    expect(m.button("transferDraft")?.disabled).toBe(false);
    expect(m.keep).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("keeps manually selected Russian Qwen for English, blocks synthesis and resumes on Russian", async () => {
  const m = await mount();
  try {
    const [engine, language] = m.node.querySelectorAll("select");
    await choose(language, "zh");
    await choose(engine, "qwen3-tts-ru");
    await choose(language, "en");
    expect(engine.value).toBe("qwen3-tts-ru");
    expect(language.value).toBe("en");
    expect(m.node.textContent).toContain("voices.transferUnsupported");
    expect(m.node.textContent).not.toContain("voices.transferAutoStress");
    for (const action of ["transferWithText", "transferAudioOnly", "transferDraft", "transferPhrase"]) {
      expect(m.button(action)?.disabled).toBe(true);
    }
    expect(m.post).not.toHaveBeenCalled();
    await choose(language, "ru");
    expect(engine.value).toBe("qwen3-tts-ru");
    expect(m.node.textContent).not.toContain("voices.transferUnsupported");
    expect(m.node.textContent).toContain("voices.transferAutoStress");
    expect(m.button("transferWithText")?.disabled).toBe(false);
    m.result.mockResolvedValueOnce({ id: "ru", engine: engine.value, reference_mode: "with_transcript", seed: 4 });
    await m.click("transferWithText");
    expect(m.post).toHaveBeenCalledWith("Sample", "ru", expect.any(String), expect.objectContaining({ engine: "qwen3-tts-ru" }));
    await choose(language, "en");
    expect(engine.value).toBe("qwen3-tts-ru");
    expect(m.node.querySelector("input[type=radio]")).toBeNull();
  } finally { await m.close(); }
});

it.each(["qwen3-tts", "fish-audio"])("retains manual %s across language changes and uses it for synthesis", async id => {
  const m = await mount();
  try {
    const [engine, language] = m.node.querySelectorAll("select");
    await choose(language, "ru");
    expect(engine.value).toBe("qwen3-tts-ru");
    await choose(engine, id);
    for (const lang of ["zh", "en", "ru"]) {
      await choose(language, lang);
      expect(engine.value).toBe(id);
    }
    m.result.mockResolvedValueOnce({ id: "take", engine: id, reference_mode: "with_transcript", seed: 7 });
    await m.click("transferWithText");
    expect(m.post).toHaveBeenCalledWith("Sample", "ru", expect.any(String), expect.objectContaining({ engine: id }));
  } finally { await m.close(); }
});

it("chooses the Russian stress adapter automatically until a manual selection and shows the actual payload", async () => {
  const m = await mount();
  try {
    const [engine, language] = m.node.querySelectorAll("select");
    await choose(language, "ru");
    expect(engine.value).toBe("qwen3-tts-ru");
    m.result.mockResolvedValueOnce({ id: "s", engine: engine.value, reference_mode: "audio_only", seed: 4,
      engine_text: "Мука́.", auto_stress: true });
    await m.click("transferAudioOnly");
    expect(m.post.mock.calls[0][3]).toMatchObject({ engine: "qwen3-tts-ru" });
    expect(m.node.textContent).toContain("Мука́.");
    await choose(language, "en");
    expect(engine.value).toBe("qwen3-tts");
    expect(m.node.textContent).not.toContain("Мука́.");
  } finally { await m.close(); }
});
