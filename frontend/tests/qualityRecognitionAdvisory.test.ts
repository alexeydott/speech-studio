import { createElement as h, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import QualityReport from "../src/components/speech/QualityReport";
import { PROJECT_CHANGED } from "../src/lib/mcpBridge";
import { speechApi, type Block, type QcCheck, type QualityReport as Report, type SpeechProject } from "../src/lib/speech";
import { useSpeechProject } from "../src/lib/useSpeechProject";
import { block, chapter, speechProject, take } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async (original) => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, args?: Record<string, number>) => key === "quality.recognitionAdvisoryJump" ? `${key} ${args?.block}/${args?.take}` : key,
  }),
}));
vi.mock("../src/lib/followJob", () => ({ followJob: async () => ({ passed: true }) }));
vi.mock("../src/lib/speech", async (original) => {
  const actual = await original<typeof import("../src/lib/speech")>();
  // useSpeechProject captures these methods at module load, so keep their mock identities stable.
  return { ...actual, speechApi: { ...actual.speechApi, getWithRev: vi.fn(), putWithRev: vi.fn() } };
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.mocked(speechApi.getWithRev).mockReset();
  vi.mocked(speechApi.putWithRev).mockReset();
});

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
  const get = vi.mocked(speechApi.getWithRev).mockRejectedValue(Error("unexpected project read"));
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
    const pair = [...shown[1].querySelectorAll("span")].find((s) => s.textContent?.includes("例0 →"));
    expect(pair?.classList.contains("[overflow-wrap:anywhere]")).toBe(true);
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

it("does not show a meaningless pair when different long tokens have identical excerpts", async () => {
  const prefix = "词".repeat(48);
  const m = await mounted([sample("tone", heard({ off: [{ op: "substituted", expected: prefix + "甲", heard: prefix + "乙" }] }))]);
  try {
    await m.toggle();
    expect(m.area().textContent).not.toContain("→");
    expect(m.area().textContent).toContain("quality.recognitionAdvisoryNoExamples");
  } finally { await m.unmount(); }
});

const deferred = <T,>() => {
  let resolve!: (result: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
};

function projectSnapshot(expected = "卖", observed = "买", n = 1) {
  const qc = heard({ off: [{ op: "substituted", expected, heard: observed }] });
  const b = sample("tone", qc, { active: n, takes: [take(n, { text: "是买，不是卖。", qc })] });
  return { project: speechProject({ chapters: [chapter("chapter", [b])], status: { tone: { state: "ready", key: `key${n}` } } }), rev: n };
}

async function mountedWithEditor() {
  function Editor({ pid }: { pid: string }) {
    const { project, error, saving, pending, conflict, reload, snapshotActivity, isAcknowledged } = useSpeechProject(pid);
    if (!project) return null;
    return h(QualityReport, { key: pid, pid, blocks: project.chapters.flatMap((c) => c.blocks),
      diagnosticStatus: saving || pending() || error || conflict ? undefined : project.status,
      diagnosticActivity: snapshotActivity, isDiagnosticCurrent: () => isAcknowledged(project),
      onJump: () => {}, onChanged: reload, onClose: () => {} });
  }
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const render = (pid: string) => act_(() => root.render(h(Editor, { key: pid, pid })));
  const button = () => host.querySelector<HTMLButtonElement>("button[aria-controls][aria-expanded]")!;
  await render("test");
  return { host, button, render, toggle: () => act_(() => button().click()),
    unmount: async () => { await act_(() => root.unmount()); host.remove(); } };
}

it("keeps saved substitutions hidden after an existing recheck has finished until the project reload completes", async () => {
  const refreshed = deferred<ReturnType<typeof projectSnapshot>>();
  const get = vi.mocked(speechApi.getWithRev).mockResolvedValueOnce(projectSnapshot()).mockReturnValueOnce(refreshed.promise);
  vi.mocked(speechApi.putWithRev).mockResolvedValue(projectSnapshot());
  const quality = vi.spyOn(speechApi, "quality").mockResolvedValueOnce({ ...GREEN, unchecked: ["other"] }).mockResolvedValue(GREEN);
  const check = vi.spyOn(speechApi, "check").mockResolvedValue({ job_id: "existing-check" });
  const m = await mountedWithEditor();
  try {
    await m.toggle();
    expect(m.host.textContent).toContain("卖 → 买");
    const existingCheck = [...m.host.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.includes("quality.check"))!;
    await act_(() => existingCheck.click());
    expect(check).toHaveBeenCalledExactlyOnceWith("test");
    expect(quality).toHaveBeenCalledTimes(2);
    expect(get).toHaveBeenCalledTimes(2);
    expect(m.host.textContent).toContain("quality.allPassed"); // The report request returned before the project request.
    expect(m.host.textContent).toContain("quality.recognitionAdvisoryUnavailable");
    expect(m.host.textContent).not.toContain("卖 → 买");
    await act_(() => refreshed.resolve(projectSnapshot("信", "心", 2)));
    expect(m.host.textContent).toContain("信 → 心");
    expect(m.host.textContent).not.toContain("卖 → 买");
    expect(get).toHaveBeenCalledTimes(2);
  } finally { await m.unmount(); }
});

it("stops showing a saved difference during an external change and never shows it in a different project", async () => {
  const old = deferred<ReturnType<typeof projectSnapshot>>();
  const newer = deferred<ReturnType<typeof projectSnapshot>>();
  const get = vi.mocked(speechApi.getWithRev).mockResolvedValueOnce(projectSnapshot())
    .mockReturnValueOnce(old.promise).mockReturnValueOnce(newer.promise);
  vi.mocked(speechApi.putWithRev).mockResolvedValue(projectSnapshot());
  vi.spyOn(speechApi, "quality").mockResolvedValue(GREEN);
  const m = await mountedWithEditor();
  try {
    await m.toggle();
    expect(m.host.textContent).toContain("卖 → 买");
    await act_(() => window.dispatchEvent(new CustomEvent(PROJECT_CHANGED, { detail: { changed: "project", pid: "test", by: "agent" } })));
    expect(m.host.textContent).toContain("quality.recognitionAdvisoryUnavailable");
    expect(m.host.textContent).not.toContain("卖 → 买");
    await m.render("different");
    expect(m.button()).toBeNull();
    expect(m.host.textContent).not.toContain("卖 → 买");
    await act_(() => newer.resolve(projectSnapshot("甲", "乙", 3)));
    await m.toggle();
    expect(m.host.textContent).toContain("甲 → 乙");
    await act_(() => old.resolve(projectSnapshot("信", "心", 2)));
    expect(m.host.textContent).toContain("甲 → 乙");
    expect(m.host.textContent).not.toContain("信 → 心");
    expect(get.mock.calls).toEqual([["test"], ["test"], ["different"]]);
  } finally { await m.unmount(); }
});

it("withholds evidence after a known connection gap, even if a read started before the gap answers later", async () => {
  const earlier = deferred<ReturnType<typeof projectSnapshot>>();
  const fresh = deferred<ReturnType<typeof projectSnapshot>>();
  const get = vi.mocked(speechApi.getWithRev).mockResolvedValueOnce(projectSnapshot())
    .mockReturnValueOnce(earlier.promise).mockReturnValueOnce(fresh.promise);
  vi.mocked(speechApi.putWithRev).mockResolvedValue(projectSnapshot());
  vi.spyOn(speechApi, "quality").mockResolvedValue(GREEN);
  const m = await mountedWithEditor();
  const reconnect = () => act_(() => window.dispatchEvent(new CustomEvent(PROJECT_CHANGED, { detail: { changed: "everything" } })));
  const changed = () => act_(() => window.dispatchEvent(new CustomEvent(PROJECT_CHANGED, { detail: { changed: "project", pid: "test", by: "agent" } })));
  try {
    await m.toggle();
    expect(m.host.textContent).toContain("卖 → 买");
    await reconnect();
    expect(m.host.textContent).toContain("quality.recognitionAdvisoryUnavailable");
    expect(m.host.textContent).not.toContain("卖 → 买");
    expect(get).toHaveBeenCalledTimes(1); // The diagnostic does not fetch on reconnect.
    await changed();
    expect(get).toHaveBeenCalledTimes(2);
    await reconnect();
    await act_(() => earlier.resolve(projectSnapshot("信", "心", 2)));
    expect(m.host.textContent).toContain("quality.recognitionAdvisoryUnavailable");
    expect(m.host.textContent).not.toContain("信 → 心");
    expect(get).toHaveBeenCalledTimes(2);
    await changed();
    await act_(() => fresh.resolve(projectSnapshot("甲", "乙", 3)));
    expect(m.host.textContent).toContain("甲 → 乙");
    expect(get).toHaveBeenCalledTimes(3);
  } finally { await m.unmount(); }
});
