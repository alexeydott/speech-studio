import { createElement as h, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import QualityReport from "../src/components/speech/QualityReport";
import { speechApi, type Block, type QcCheck, type QualityReport as Report, type SpeechProject } from "../src/lib/speech";
import { block, take } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async (original) => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, args?: Record<string, number>) => key === "quality.recognitionAdvisoryJump" ? `${key} ${args?.block}/${args?.take}` : key,
  }),
}));

afterEach(() => vi.restoreAllMocks());

const GREEN: Report = { total: 1, ready: 1, checked: 1, passed: 1, failed: 0, light: "green", green: .9, amber: .8, unchecked: [], worst: [] };

function heard(over: Partial<QcCheck> = {}): QcCheck {
  return { text_checked: true, wer: .2, words: 5, inserted: 0, deleted: 0, substituted: 1, heard: "FULL-RAW-TRANSCRIPT",
    passed: true, similarity: null, similar: null, issues: [], off: [{ op: "substituted", expected: "卖", heard: "买" }], ...over };
}

const sample = (id: string, qc = heard(), overrides: Partial<Block> = {}) => block(id, {
  text: "是买，不是卖。", active: 1, takes: [take(1, { text: "是买，不是卖。", qc })], ...overrides,
});

const saved = (entries: Block[]): NonNullable<SpeechProject["status"]> => Object.fromEntries(entries.map((b) => [b.id, { state: "ready", key: "key1" }]));

type Modal = ComponentProps<typeof QualityReport>;

async function mounted(entries: Block[], props: Partial<Modal> = {}) {
  const quality = vi.spyOn(speechApi, "quality").mockResolvedValue(GREEN);
  const check = vi.spyOn(speechApi, "check").mockRejectedValue(Error("unexpected check"));
  const synth = vi.spyOn(speechApi, "synth").mockRejectedValue(Error("unexpected synthesis"));
  const fix = vi.spyOn(speechApi, "fix").mockRejectedValue(Error("unexpected repair"));
  const get = vi.spyOn(speechApi, "getWithRev").mockRejectedValue(Error("unexpected project read"));
  const jump = vi.fn(), close = vi.fn(), changed = vi.fn();
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  let model: Modal = { pid: "test", blocks: entries, diagnosticStatus: saved(entries), onJump: jump, onClose: close, onChanged: changed, ...props };
  const render = async (patch: Partial<Modal> = {}) => {
    model = { ...model, ...patch };
    await act_(() => root.render(h(QualityReport, { ...model, key: model.pid })));
  };
  const button = () => host.querySelector<HTMLButtonElement>("button[aria-controls][aria-expanded]")!;
  const area = () => document.getElementById(button().getAttribute("aria-controls")!)!;
  await render();
  return { host, button, area, quality, check, synth, fix, get, jump, close, changed, render,
    toggle: () => act_(() => button().click()),
    unmount: async () => { await act_(() => root.unmount()); host.remove(); } };
}

it("shows the saved Mandarin substitution only on request, without changing the green verdict or doing work", async () => {
  const m = await mounted([sample("tone")]);
  try {
    expect(m.host.textContent).toContain("quality.allPassed");
    expect(m.button().getAttribute("aria-expanded")).toBe("false");
    expect(m.area().hidden).toBe(true);
    expect(m.host.textContent).not.toContain("卖 → 买");
    await m.toggle();
    expect(m.button().getAttribute("aria-expanded")).toBe("true");
    expect(m.area().hidden).toBe(false);
    expect(m.area().textContent).toContain("卖 → 买");
    expect(m.host.textContent).toContain("quality.allPassed");
    expect(m.host.textContent).not.toContain("FULL-RAW-TRANSCRIPT");
    expect(m.quality).toHaveBeenCalledExactlyOnceWith("test");
    for (const spy of [m.check, m.synth, m.fix, m.get, m.changed]) expect(spy).not.toHaveBeenCalled();
    await act_(() => m.area().querySelector("li button")!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(m.jump).toHaveBeenCalledExactlyOnceWith("tone");
    expect(m.close).toHaveBeenCalledOnce();
    for (const spy of [m.check, m.synth, m.fix, m.get, m.changed]) expect(spy).not.toHaveBeenCalled();
  } finally { await m.unmount(); }
});

it("keeps only the active current take that the word and acoustic checks passed", async () => {
  const entries = [
    sample("good", heard({ wer: 1 / 9, words: 9, off: [{ op: "substituted", expected: "свет", heard: "след" }] })),
    sample("stale-status"), sample("wrong-key"), sample("edited-text", heard(), { text: "edited text" }),
    sample("hidden", heard(), { hidden: true }), sample("unchecked", heard({ text_checked: false })),
    sample("failed-words", heard({ passed: false })), sample("failed-audio", heard({ issues: ["tail"] })),
    sample("failed-voice", heard({ similar: false })), sample("no-substitutions", heard({ substituted: 0, off: [] })),
    sample("old-take", heard(), { active: 2, takes: [take(1, { text: "是买，不是卖。", qc: heard() }), take(2)] }),
  ];
  const status = { ...saved(entries), "stale-status": { state: "stale", key: "key1" }, "wrong-key": { state: "ready", key: "new-key" } } as const;
  const m = await mounted(entries, { diagnosticStatus: status });
  try {
    await m.toggle();
    expect(m.area().querySelectorAll("li")).toHaveLength(1);
    expect(m.area().textContent).toContain("свет → след");
    expect(m.area().textContent).not.toContain("卖 → 买");
  } finally { await m.unmount(); }
});

it("hides old evidence while saving or when the project or active take changes", async () => {
  const m = await mounted([sample("tone")]);
  try {
    await m.toggle();
    expect(m.area().textContent).toContain("卖 → 买");
    await m.render({ diagnosticStatus: undefined });
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryUnavailable");
    expect(m.area().textContent).not.toContain("卖 → 买");
    const current = sample("tone", heard(), { active: 2, takes: [take(1, { text: "是买，不是卖。", qc: heard() }), take(2, { text: "是买，不是卖。" })] });
    await m.render({ blocks: [current], diagnosticStatus: { tone: { state: "ready", key: "key2" } } });
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryNone");
    expect(m.area().textContent).not.toContain("卖 → 买");
    await m.render({ pid: "other" });
    expect(m.button().getAttribute("aria-expanded")).toBe("false");
  } finally { await m.unmount(); }
});

it("caps rows, examples and text while showing old checks without invented words", async () => {
  const long = "𠮷".repeat(60);
  const entries = [sample("legacy", heard({ off: undefined })),
    sample("oversize", heard({ substituted: 70, off: Array.from({ length: 70 }, (_, i) => ({
      op: "substituted", expected: `例${i}`, heard: i === 0 ? long : i === 1 ? "\u202E词<svg>" : `词${i}`,
    })) })), ...Array.from({ length: 23 }, (_, i) => sample(`r${i}`))];
  const m = await mounted(entries);
  try {
    await m.toggle();
    const shown = [...m.area().querySelectorAll("li")];
    expect(shown).toHaveLength(20);
    expect(shown[0].textContent).toContain("quality.recognitionAdvisoryNoExamples");
    expect(shown[0].textContent).not.toContain("→");
    expect(shown[1].textContent).toContain("例0 → " + "𠮷".repeat(48) + "…");
    expect(shown[1].textContent).not.toContain(long);
    expect(shown[1].textContent).not.toContain("例3");
    expect(shown[1].textContent).toContain("例1 → 词<svg>");
    expect(shown[1].textContent).not.toContain("\u202E");
    expect(shown[1].querySelector("svg")).toBeNull();
    expect(shown[1].textContent).toContain("quality.recognitionAdvisoryPartial");
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryLimit");
  } finally { await m.unmount(); }
});

it("does not infer a substitution from identical homograph spelling or differences in unscored delivery", async () => {
  const text = "Старинный замок стоял на холме.";
  const b = sample("homograph", heard({ substituted: 0, wer: 0, off: [] }), { text });
  b.takes[0].text = text;
  const m = await mounted([b]);
  try {
    await m.toggle();
    expect(m.area().querySelectorAll("li")).toHaveLength(0);
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryNone");
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryHint");
    expect(m.check).not.toHaveBeenCalled();
  } finally { await m.unmount(); }
});
