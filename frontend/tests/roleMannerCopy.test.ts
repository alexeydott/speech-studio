import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { ActingContext, type ActingScope, type StylePreview } from "../src/lib/performance/editor";
import type { SavedRoleManners } from "../src/lib/performance/roleStyles";
import type { StyleRevision } from "../src/lib/performance/types";
import { block } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, opts?: { mood?: string }) => opts?.mood ? key + ":" + opts.mood : key,
    i18n: { language: "en" },
  }),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));

const destination = block("line", { speaker: "Destination", text: "Synthetic words only." });
const saved = (id: string, rev: number, purpose: StyleRevision["purpose"] = "style"): StyleRevision => ({
  id, rev, name: id, purpose, sampleLang: "ru", analyzerVersion: "test", features: {},
});
const styles = [saved("default", 1), saved("mood", 3), saved("recipient", 1), saved("line-reading", 1, "line")];
const roles: SavedRoleManners[] = [
  { id: "origin", speaker: "Source role", defaultStyleRev: "default@1",
    moods: { urgent: "mood@3", broken: "absent@4", line: "line-reading@1" } },
  { id: "another", speaker: "Second source", defaultStyleRev: "mood@3", moods: {} },
  { id: "recipient", speaker: destination.speaker, defaultStyleRev: "recipient@1", moods: {} },
];
const planned: StylePreview = {
  plan: { manual: true, id: "copy-plan", losses: [], projectId: "demo", blockId: "line", revision: 12 },
  affected: ["line", "recipient-next"], axes: [], blocked: [], canApply: true, canAudition: false,
};
const unmount: (() => Promise<void>)[] = [];
afterEach(async () => { for (const remove of unmount.splice(0)) await remove(); });

async function mount(protectedBlock = false) {
  const div = document.createElement("div");
  const root = createRoot(div);
  const preview = vi.fn<ActingScope["preview"]>(async () => planned);
  const apply = vi.fn<ActingScope["apply"]>(async () => {});
  const audition = vi.fn<ActingScope["audition"]>();
  const onClose = vi.fn(), onVoiceOrTextChange = vi.fn(), onCompare = vi.fn();
  const scope: ActingScope = {
    key: "12:line", revision: 12, source: "library", protectedBlock,
    styles, characterStyle: "recipient@1", analyze: vi.fn(), preview, apply, audition,
  };
  const view = h(ActingContext.Provider, { value: { pid: "demo", blocks: new Map([[destination.id, scope]]) } },
    h(DeliveryDialog, { pid: "demo", block: destination, roleManners: roles, engine: "local", voice: "Destination voice",
      number: 1, proposal: { pane: "delivery", bid: destination.id, section: "style", goal: "role" },
      onCompare, onApply: onVoiceOrTextChange, onClose }));
  await act_(() => root.render(view));
  unmount.push(() => act_(() => root.unmount()));
  const field = <T extends HTMLInputElement | HTMLSelectElement>(caption: string, selector: string) => {
    const label = [...div.querySelectorAll("label")].find(el => el.firstChild?.textContent?.trim() === caption);
    const control = label?.querySelector<T>(selector);
    if (!control) throw new Error("missing control " + caption);
    return control;
  };
  const button = (caption: string) => [...div.querySelectorAll("button")].find(el => el.textContent?.trim() === caption)!;
  const choose = (caption: string, value: string) => act_(() => {
    const select = field<HTMLSelectElement>(caption, "select");
    select.value = value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  return { div, preview, apply, audition, onClose, onVoiceOrTextChange, onCompare, field, button, choose,
    click: (caption: string) => act_(() => button(caption).click()) };
}

it("requires a saved source and mood and previews only the selected style into the existing destination draft", async () => {
  const m = await mount();
  const snapshot = structuredClone(roles);
  expect(m.button("styleEditor.copyRoleDraft").disabled).toBe(true);
  expect(m.field("styleEditor.copyRoleSlot", "select").disabled).toBe(true);
  const source = m.field<HTMLSelectElement>("styleEditor.copyRoleSource", "select");
  expect([...source.options].map(option => option.value)).toEqual(["", "origin", "another"]);
  await m.choose("styleEditor.copyRoleSource", "origin");
  expect(m.button("styleEditor.copyRoleDraft").disabled).toBe(true);
  const choice = m.field<HTMLSelectElement>("styleEditor.copyRoleSlot", "select");
  expect([...choice.options].map(option => option.value)).toEqual(["", "default", "mood:urgent"]);
  await m.choose("styleEditor.copyRoleSlot", "mood:urgent");

  const mood = m.field<HTMLInputElement>("styleEditor.mood", "input");
  await act_(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(mood, "destination mood");
    mood.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await m.click("styleEditor.copyRoleDraft");
  expect(m.div.querySelector<HTMLSelectElement>('select[aria-label="styleEditor.explicit"]')?.value).toBe("mood@3");
  expect(mood.value).toBe("destination mood");
  expect(m.preview).not.toHaveBeenCalled();
  expect(m.apply).not.toHaveBeenCalled();
  expect(m.audition).not.toHaveBeenCalled();

  await m.click("styleEditor.preview");
  expect(m.preview).toHaveBeenCalledExactlyOnceWith({
    target: "character", mode: "explicit", mood: "destination mood",
    styleRev: "mood@3", unlink: false, axesOff: undefined,
  }, expect.any(AbortSignal));
  expect(m.div.textContent).toContain("styleEditor.affected: line, recipient-next");
  expect(m.apply).not.toHaveBeenCalled();
  await m.click("styleEditor.apply");
  expect(m.apply).toHaveBeenCalledExactlyOnceWith("copy-plan", [], expect.any(AbortSignal));
  expect(m.onVoiceOrTextChange).not.toHaveBeenCalled();
  expect(m.onCompare).not.toHaveBeenCalled();
  expect(roles).toEqual(snapshot);
});

it("does not carry selection between sources or save a canceled default copy", async () => {
  const m = await mount();
  await m.choose("styleEditor.copyRoleSource", "origin");
  await m.choose("styleEditor.copyRoleSlot", "mood:urgent");
  await m.choose("styleEditor.copyRoleSource", "another");
  expect(m.button("styleEditor.copyRoleDraft").disabled).toBe(true);
  await m.choose("styleEditor.copyRoleSource", "origin");
  await m.choose("styleEditor.copyRoleSlot", "default");
  await m.click("styleEditor.copyRoleDraft");
  await m.click("styleEditor.preview");
  expect(m.preview).toHaveBeenCalledWith(expect.objectContaining({ target: "character", styleRev: "default@1" }), expect.anything());
  await m.click("common.cancel");
  expect(m.onClose).toHaveBeenCalledOnce();
  expect(m.apply).not.toHaveBeenCalled();
  expect(m.onVoiceOrTextChange).not.toHaveBeenCalled();
  expect(m.audition).not.toHaveBeenCalled();
});

it("does not offer the copy control from a protected anchor", async () => {
  const m = await mount(true);
  expect(m.button("styleEditor.copyRoleDraft")).toBeUndefined();
  expect(m.apply).not.toHaveBeenCalled();
});
