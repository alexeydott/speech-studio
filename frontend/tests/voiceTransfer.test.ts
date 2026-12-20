import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import VoiceTransfer from "../src/components/voices/VoiceTransfer";
import { api, type VoiceEntry } from "../src/lib/api";
import { act_, settle } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("../src/lib/sfx", () => ({ playSfx: vi.fn() }));

const source = { name: "Sample", card: { lang: "fr" }, audio_revision: "v1" } as VoiceEntry;
const common = { max_reference_secs: 12, unavailable: null, max_chars: 240, languages: ["en", "zh"] };
const reference = {
  ruaccent: true, id: "clip", transcript: "Bonjour.", base: "Base", start: 0, end: 9, duration: 10, limit: 12, audio_revision: "v1",
  engines: [
    { ...common, id: "qwen3-tts", name: "Qwen", requires_text: false },
    { ...common, id: "qwen3-tts-ru", name: "Qwen RU", max_reference_secs: 10, languages: ["ru"], requires_text: false },
    { ...common, id: "fish-audio", name: "Fish", requires_text: true },
  ],
};
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  localStorage.removeItem("speech.voiceTransfer.recipient.v1");
});

async function mount(external = false, revision = "r1") {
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
  await act_(() => root.render(h(VoiceTransfer, { source, onClose: vi.fn(), onKept: vi.fn() })));
  await settle();
  const button = (name: string) => [...node.querySelectorAll("button")].find(b => b.textContent === "voices." + name);
  const click = (name: string) => act_(() => button(name)!.click());
  return { node, prepare, post, result, keep, button, click, close };
}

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

it("chooses the Russian stress adapter only for Russian and shows the actual payload", async () => {
  const m = await mount();
  try {
    const [engine, language] = m.node.querySelectorAll("select");
    const select = (lang: string) => act_(() => {
      language.value = lang;
      language.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await select("ru");
    expect(engine.value).toBe("qwen3-tts-ru");
    m.result.mockResolvedValueOnce({ id: "s", engine: engine.value, reference_mode: "audio_only", seed: 4,
      engine_text: "Мука́.", auto_stress: true });
    await m.click("transferAudioOnly");
    expect(m.post.mock.calls[0][3]).toMatchObject({ engine: "qwen3-tts-ru" });
    expect(m.node.textContent).toContain("Мука́.");
    await select("en");
    expect(engine.value).toBe("qwen3-tts");
    expect(m.node.textContent).not.toContain("Мука́.");
  } finally { await m.close(); }
});
