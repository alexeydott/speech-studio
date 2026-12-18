import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import PrepareView, { type DramaIpaBlockScope } from "../src/components/speech/PrepareView";
import { DramaIpaBlockNote, DramaIpaProjectNote } from "../src/components/speech/DramaIpaNotes";
import { ApiError } from "../src/lib/api";
import { DICTIONARY_CHANGED, PROJECT_CHANGED } from "../src/lib/mcpBridge";
import { speechApi, type TextPreview } from "../src/lib/speech";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string) => key}),
}));
afterEach(() => vi.restoreAllMocks());

const input = { pid: "ipa1", block: "b1", text: "В этот тёплый вечер.", engine: "drama3" };
const draft = { text: input.text, engine_text: input.text, steps: [], unknown: [], ignored_phonemes: [], broken: [],
  ignored: {stress: false, accent: false, phonemes: false, unknown_tags: []} };
const tagged = "В этот тёплый <|phoneme_start|>ˈvʲet͡ɕɪr<|phoneme_end|>.";
const expected = "В этот тёплый <|phoneme_start|>ˈvʲetʃʲɪr<|phoneme_end|>.";
const reply = (revision: number): TextPreview => ({
  prepared: { ...draft, engine_text: tagged }, stress_applied: false, stress_missing: false,
  drama_ipa: { source: input.text, case_id: "evening", revision, mode: "compat", requires_optional_export: true,
    expected_effective_text: expected, wire_sha256: "a".repeat(64) },
});
const notice = (event: string, detail: unknown) =>
  window.dispatchEvent(new CustomEvent(event, { detail }));
const readings = (box: HTMLElement) => [...box.querySelectorAll("dd")].map(el => el.textContent);

it("explains fixed text and shows playable but unverified audio only when the server says so", async () => {
  const box = document.createElement("div");
  const root = createRoot(box);
  const render = (props: [Parameters<typeof DramaIpaProjectNote>[0], Parameters<typeof DramaIpaBlockNote>[0]]) =>
    act_(() => root.render(h("section", {}, h(DramaIpaProjectNote, props[0]), h(DramaIpaBlockNote, props[1]))));
  try {
    await render([{}, {}]);
    expect(box.textContent).toBe("");
    await render([{mode: "plain"}, {evidence:"no_take"}]);
    expect(box.textContent).toBe("dramaIpa.fixedProject");
    await render([{mode: "compat"}, {evidence:"unverified_audio"}]);
    expect([...box.querySelectorAll('[role="note"]')].map(el => el.textContent)).toEqual(["dramaIpa.fixedProject","dramaIpa.unverifiedAudio"]);
    await render([{mode: "ipa"}, {evidence:"recorded_input"}]);
    expect(box.textContent).toBe("dramaIpa.fixedProject");
  } finally { await act_(() => root.unmount()); }
});

async function fixture() {
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  const idle = { busy: false };
  const activity = { subscribe: () => () => undefined, read: () => idle, isBusy: () => false };
  const reload = vi.fn();
  const render = async (revision: number | undefined, isCurrent = true) => act_(() => root.render(h(PrepareView, {
    ...input, trial: { revision, mode: "compat", isCurrent: () => isCurrent, reload, activity } satisfies DramaIpaBlockScope,
  })));
  return { box, render, reload, close: async () => { await act_(() => root.unmount()); box.remove(); } };
}

it("shows exact input and separate prediction for a saved block, never a late result or a draft", async () => {
  let finish!: (value: TextPreview) => void;
  const prepare = vi.spyOn(speechApi, "prepare").mockResolvedValueOnce(reply(7))
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; })).mockResolvedValueOnce(reply(8));
  const m = await fixture();
  try {
    await m.render(undefined, false);
    expect(prepare).not.toHaveBeenCalled();
    expect(m.box.textContent).toContain("dramaIpa.savedBlockNeeded");
    await m.render(7);
    expect(prepare.mock.calls[0].slice(0, 5)).toEqual([input.text, input.pid, input.block, input.engine, 7]);
    expect(readings(m.box)).toEqual([input.text, tagged, expected]);
    expect(m.box.textContent).toContain("dramaIpa.expected");
    expect(m.box.textContent).toContain("dramaIpa.listen");
    expect(m.box.querySelectorAll("dd *")).toHaveLength(0);
    await act_(() => notice(DICTIONARY_CHANGED, { changed: "dictionary" }));
    expect(readings(m.box)).toEqual([]);
    await act_(() => notice(PROJECT_CHANGED, { changed: "project", pid: input.pid, rev: 8 }));
    expect(prepare.mock.calls[1][5]?.aborted).toBe(true);
    await act_(() => finish(reply(7)));
    expect(readings(m.box)).toEqual([]);
    await m.render(8);
    expect(readings(m.box)).toEqual([input.text, tagged, expected]);
    await m.render(8, false);
    expect(readings(m.box)).toEqual([]);
    await act_(() => m.box.querySelector("button")!.click());
    expect(m.reload).toHaveBeenCalledOnce();
  } finally { await m.close(); }
});

it("shows a refusal instead of reusing an earlier input after the shared dictionary changes", async () => {
  const rules = "A dictionary rule changed the test phrase";
  const prepare = vi.spyOn(speechApi, "prepare").mockResolvedValueOnce(reply(4))
    .mockRejectedValueOnce(new ApiError("prepare-failed", rules))
    .mockResolvedValueOnce({ ...reply(4), drama_ipa: undefined });
  const m = await fixture();
  try {
    await m.render(4);
    expect(readings(m.box)).toContain(tagged);
    await act_(() => notice(DICTIONARY_CHANGED, { changed: "dictionary" }));
    expect(prepare.mock.calls[1][4]).toBe(4);
    expect(m.box.querySelector('[role="alert"]')?.textContent).toContain(rules);
    expect(readings(m.box)).toEqual([]);
    await act_(() => m.box.querySelector("button")!.click());
    expect(readings(m.box)).toEqual([]);
    expect(m.box.querySelector('[role="alert"]')?.textContent).toContain("dramaIpa.savedBlockNeeded");
  } finally { await m.close(); }
});
