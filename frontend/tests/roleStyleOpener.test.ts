import { createElement as h } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ProjectEditor from "../src/components/speech/ProjectEditor";
import { api, type VoiceEntry } from "../src/lib/api";
import i18n from "../src/lib/i18n";
import { roleStyleAnchors } from "../src/lib/performance/roleStyles";
import type { ActingScope, StylePreview } from "../src/lib/performance/editor";
import { speechApi, type SpeechProject } from "../src/lib/speech";
import { block, chapter, idleProjectActivity, speechProject, speechSettings, take } from "./support/factories";
import { act_ } from "./support/mount";

const shared = "Shared voice";
const replacement = "Replacement voice";
const role = "Anna";
const otherRole = "Misha";
const edit = vi.fn<(change: (p: SpeechProject) => SpeechProject) => void>();
const ready = block("spoken", { speaker: role, text: "An ordinary line.", takes: [take(1)], active: 1 });
const pinned = block("pinned", { speaker: otherRole, pinned: 1, takes: [take(1)], active: 1 });
const project = speechProject({
  settings: speechSettings({ engine: "drama3", voice: shared }),
  cast: { [role]: shared, [otherRole]: shared },
  chapters: [chapter("ch", [
    block("approved", { speaker: role, review: "approved", approved_take: 1, takes: [take(1)], active: 1 }),
    ready,
    pinned,
  ])],
});

const preview = vi.fn<ActingScope["preview"]>(async (): Promise<StylePreview> => ({
  plan: { manual: true, id: "plan", losses: [], projectId: "book", blockId: "spoken", revision: 4 },
  affected: ["spoken"], axes: [], blocked: [], canApply: false, canAudition: false,
}));
const apply = vi.fn<ActingScope["apply"]>();
const scope: ActingScope = {
  key: "4", revision: 4, source: "library", characterStyle: "reading@1",
  styles: [{ id: "reading", rev: 1, sampleLang: "en", purpose: "style", name: "Reading", analyzerVersion: "v1", features: {} }],
  analyze: vi.fn(), preview, apply, audition: vi.fn(),
};
const session = { pid: "book", blocks: new Map([
  ["approved", { ...scope, protectedBlock: true }], ["spoken", scope], ["pinned", scope],
]) };
let actingEnabled: boolean;
let editorPid: string;

function libraryVoice(name: string): VoiceEntry {
  return { name, audio: "wav", size: 10, transcript: null, photo: null, original: false,
    card: { gender: "", age: "", lang: "", tags: [], source: "", consent: "", favorite: false, kind: "clone",
      transcript_auto: false, cleaned: false, variant_of: "", variant: "", license: "", rotate: false } };
}
const listing = { voices: [libraryVoice(shared), libraryVoice(replacement)], broken: [] };
const rememberVoice = vi.fn();

vi.mock("../src/lib/useSpeechProject", () => ({ useSpeechProject: () => ({project,edit,snapshotActivity:idleProjectActivity,isAcknowledged:()=>false}) }));
vi.mock("../src/lib/performance/session", () => ({
  useActingSession: () => ({ value: actingEnabled ? { ...session, pid: editorPid } : null }),
}));
vi.mock("../src/lib/livePlayback", () => ({ useLivePlayback: () => undefined }));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(),
  useEngines: () => [{ id: "drama3", name: "Drama 3", tags: [], params: [], presets: [], direction: true, sentence_tags: [], glued_tags: [] }],
}));
vi.mock("../src/lib/voices", async original => ({
  ...await original<typeof import("../src/lib/voices")>(),
  useVoices: () => ({ listing, reload: vi.fn() }), rememberVoice: (name: string) => rememberVoice(name),
  recentVoices: () => [],
}));
vi.mock("../src/lib/appVersion", () => ({ appVersion: "test" }));
// The mounted block panel includes an unrelated audio decoder and text fetch.
// The opener fixture exercises the actual picker/Delivery but no media or HTTP.
vi.mock("../src/components/voices/RefTrim", () => ({ default: () => null }));
vi.mock("../src/components/speech/PrepareView", () => ({ default: () => null }));


let host: HTMLElement | undefined;
let root: Root | undefined;

beforeEach(async () => {
  actingEnabled = true;
  editorPid = "book";
  vi.clearAllMocks();
  await i18n.changeLanguage("en");
  vi.spyOn(api, "jobs").mockResolvedValue({ jobs: [], project_job: null });
  vi.spyOn(speechApi, "synth").mockRejectedValue(new Error("Unexpected synthesis in the role opener fixture"));
});

afterEach(async () => {
  if (root) await act_(() => root?.unmount());
  host?.remove();
  root = undefined;
  host = undefined;
  vi.restoreAllMocks();
});

async function mount() {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act_(() => root?.render(h(ProjectEditor, { pid: "book", onBack: vi.fn() })));
}

function byLabel(scope: ParentNode, label: string) {
  const element = [...scope.querySelectorAll<HTMLInputElement>('input[role="combobox"]')]
    .find(input => input.getAttribute("aria-label") === label);
  if (!element) throw new Error("missing combobox: " + label);
  return element;
}

const rolePicker = (speaker = role) => byLabel(host!, i18n.t("speech.voiceFor", { speaker }));
const styleOption = () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
  .find(el => el.textContent?.includes(i18n.t("styleEditor.roleOpen")));
const dialog = (id: string) => host!.querySelector<HTMLElement>(`[role="dialog"][aria-labelledby="${id}"]`);
function button(container: HTMLElement, label: string) {
  const result = [...container.querySelectorAll<HTMLButtonElement>("button")]
    .find(el => el.textContent?.trim() === label || el.getAttribute("aria-label") === label);
  if (!result) throw new Error("missing button: " + label);
  return result;
}
const fallbackVoice = (input: HTMLInputElement) =>
  act_(() => input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
const closeDelivery = () => act_(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));

function expectRoleSheet() {
  const sheet = dialog("delivery-heading");
  expect(sheet).not.toBeNull();
  expect(sheet!.querySelector<HTMLTextAreaElement>("textarea")?.value).toBe(ready.text);
  const choice = [...sheet!.querySelectorAll("label")].find(el => el.textContent?.includes(i18n.t("styleEditor.character")));
  expect(choice?.textContent).toContain(role);
  expect(choice?.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(true);
  return sheet!;
}

it("opens the exact role from the cast VoicePicker without choosing a voice or applying a style", async () => {
  await mount();
  const input = rolePicker();
  expect(input.value).toBe(shared);
  await act_(() => input.click());
  const open = styleOption();
  expect(open?.textContent).toContain(i18n.t("styleEditor.roleVoiceHint", { speaker: role }));
  await act_(() => open!.click());

  const sheet = expectRoleSheet();
  expect(input.value).toBe(shared);
  expect(edit).not.toHaveBeenCalled();
  expect(rememberVoice).not.toHaveBeenCalled();
  expect(preview).not.toHaveBeenCalled();
  await act_(() => button(sheet, i18n.t("styleEditor.preview")).click());
  expect(preview).toHaveBeenCalledOnce();
  expect(preview.mock.calls[0][0]).toMatchObject({ target: "character", styleRev: "reading@1" });
  expect(sheet.textContent).toContain(i18n.t("styleEditor.affected") + ": spoken");
  expect(apply).not.toHaveBeenCalled();
});

it("keeps the pending recast unchanged while the role style sheet is open", async () => {
  await mount();
  await act_(() => rolePicker().click());
  const voice = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(el => el.textContent === replacement);
  expect(voice).toBeDefined();
  await act_(() => voice!.click());

  const recast = dialog("recast-title")!;
  expect(recast?.textContent).toContain(shared + " → " + replacement);
  expect(recast?.textContent).toContain(i18n.t("styleEditor.roleRecastHint"));
  await act_(() => button(recast, i18n.t("styleEditor.roleOpen")).click());
  expectRoleSheet();
  expect(recast.parentElement?.hasAttribute("inert")).toBe(true);
  expect(recast.parentElement?.getAttribute("aria-hidden")).toBe("true");
  expect(edit).not.toHaveBeenCalled();
  expect(speechApi.synth).not.toHaveBeenCalled();

  await closeDelivery();
  expect(dialog("delivery-heading")).toBeNull();
  expect(dialog("recast-title")).toBe(recast);
  expect(recast.parentElement?.hasAttribute("inert")).toBe(false);
  expect(recast.textContent).toContain(shared + " → " + replacement);
  expect(document.activeElement).toBe(button(recast, i18n.t("styleEditor.roleOpen")));
  expect(edit).not.toHaveBeenCalled();
  await act_(() => button(recast, i18n.t("recast.apply")).click());
  expect(edit).toHaveBeenCalledOnce();
  expect(edit.mock.calls[0][0](structuredClone(project)).cast).toEqual({ [role]: replacement, [otherRole]: shared });
});

it("offers the same character editor from a block VoicePicker with a proven role", async () => {
  await mount();
  const row = host!.querySelector<HTMLElement>("#block-spoken")!;
  await act_(() => button(row, i18n.t("speech.blockPanel")).click());
  const input = byLabel(document.body, i18n.t("speech.blockVoice"));
  await act_(() => input.click());
  expect(styleOption()).toBeDefined();
  await act_(() => styleOption()!.click());
  expectRoleSheet();
  expect(edit).not.toHaveBeenCalled();
});

it("does not infer a role from a shared, generic, or unavailable voice", async () => {
  await mount();
  const generic = byLabel(host!, i18n.t("speech.projectVoice"));
  await act_(() => generic.click());
  expect(styleOption()).toBeUndefined();
  await fallbackVoice(generic);
  const protectedRole = rolePicker(otherRole);
  await act_(() => protectedRole.click());
  expect(styleOption()).toBeUndefined();
  await fallbackVoice(protectedRole);
  editorPid = "other-project";
  await act_(() => root!.render(h(ProjectEditor, { pid: "book", onBack: vi.fn() })));
  const mismatched = rolePicker();
  await act_(() => mismatched.click());
  expect(styleOption()).toBeUndefined();
  await fallbackVoice(mismatched);
  actingEnabled = false;
  await act_(() => root!.render(h(ProjectEditor, { pid: "book", onBack: vi.fn() })));
  await act_(() => rolePicker().click());
  expect(styleOption()).toBeUndefined();
  const voice = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(el => el.textContent === replacement);
  await act_(() => voice!.click());
  const recast = dialog("recast-title")!;
  expect(recast.textContent).toContain(shared + " → " + replacement);
  expect(recast.textContent).not.toContain(i18n.t("styleEditor.roleOpen"));
  expect(button(recast, i18n.t("recast.apply"))).toBeDefined();
});

it("indexes only actionable, explicit role anchors in project order", () => {
  const candidates = [
    block("hidden", { speaker: role, hidden: true }), block("blank", { speaker: role, text: " " }),
    block("unscoped", { speaker: role }), block("otherEditor", { speaker: role }),
    block("skipped", { speaker: role }), block("protected", { speaker: role, approved_take: 1 }),
    block("different", { speaker: otherRole, voice: shared }), ready, block("later", { speaker: role }),
  ];
  const scopes = new Map(candidates.filter(b => b.id !== "unscoped")
    .map(b => [b.id, b.id === "otherEditor" ? { protectedBlock: true } : {}]));
  expect([...roleStyleAnchors(candidates, scopes, { skipped: { state: "skipped", key: "" } })])
    .toEqual([[otherRole, "different"], [role, ready.id]]);
  expect(roleStyleAnchors(candidates).size).toBe(0);
});
