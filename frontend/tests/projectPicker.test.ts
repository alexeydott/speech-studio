import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ProjectsHome from "../src/components/speech/ProjectsHome";
import ListeningHome from "../src/components/listening/ListeningHome";
import * as appApi from "../src/lib/api";
import { PROJECTS_CHANGED } from "../src/lib/mcpBridge";
import { speechApi, type DramaIpaMode, type DramaIpaPreview, type ProjectCard } from "../src/lib/speech";
import { act_ } from "./support/mount";
import { speechProject } from "./support/factories";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string, args?:Record<string, number | string>) => {
    if (key === "speech.readyOf") return `${args?.ready} of ${args?.total}`;
    if (key === "speech.corpusMandarinAsrHint") return `${key} ${args?.settings} → ${args?.models} → ${args?.asr}`;
    return key;
  }, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [
    {id:"higgs",name:"Higgs"}, {id:"qwen3-tts",name:"Qwen3"},
  ],
}));
vi.mock("../src/components/speech/VoicePicker", () => ({
  default: ({onChange}: {onChange: (voice: string) => void}) =>
    h("button", {onClick: () => onChange("Explicit reference")}, "Pick reference"),
}));
afterEach(() => {
  vi.restoreAllMocks();
  localStorage.removeItem("speech.start.way");
});

const cards: ProjectCard[] = [
  {pid:"one",name:"One",kind:"speech",mtime:3},
  {pid:"two",name:"Two",kind:"speech",mtime:2},
];

async function mount(Screen = ProjectsHome) {
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  const onOpen = vi.fn();
  await act_(() => root.render(h(Screen,{onOpen})));
  return {
    box,onOpen,
    card: (name:string) => [...box.querySelectorAll("button")].find(b => b.textContent?.startsWith(name)),
    close: async () => { await act_(() => root.unmount()); box.remove(); },
  };
}

it("opens a shallow card without requesting detailed readiness before or after clicking", async () => {
  const quick = vi.spyOn(speechApi,"picker").mockResolvedValue({view:"picker",projects:cards});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    expect(quick).toHaveBeenCalledOnce();
    expect(m.card("One")).toBeDefined();
    expect(m.box.textContent).not.toContain("0 of 0");
    await act_(() => m.card("One")!.click());
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("one");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("keeps the existing hard-phrases action as the default without creating on selection", async () => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  const create = vi.spyOn(speechApi, "create").mockResolvedValue({project_id:"test",project:speechProject()});
  const m = await mount();
  try {
    expect(m.card("speech.create")).toBeDefined();
    expect(m.card("speech.corpus")).toBeUndefined();
    await act_(() => m.card("speech.way_more")!.click());
    const set = [...m.box.querySelectorAll("select")].find((el) => el.labels?.[0]?.textContent?.includes("speech.corpusSet"))!;
    expect(set.value).toBe("ru_hard");
    expect([...set.options].map(({value}) => value)).toEqual(["ru_hard", "ru_acting", "zh_acting", "ru_prosody", "ru_drama_ipa"]);
    expect(m.box.textContent).not.toContain("speech.corpusProsodyHint");
    expect(m.box.textContent).not.toContain("speech.corpusMandarinAsrHint");
    expect(document.getElementById(set.getAttribute("aria-describedby")!)?.textContent).toContain("speech.corpusCheckHint");
    expect(m.card("speech.openPack")).toBeDefined();
    expect(create).not.toHaveBeenCalled();
    await act_(() => m.card("speech.corpus")!.click());
    expect(create).toHaveBeenCalledExactlyOnceWith({text:"",corpus:"ru_hard",voice:null,engine:"higgs"});
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("test");
  } finally { await m.close(); }
});

function switchSelect(el: HTMLSelectElement, value: string) {
  el.value = value; el.dispatchEvent(new Event("change", {bubbles: true}));
}
const previewFixture = (mode: DramaIpaMode): DramaIpaPreview => ({
  mode, supported_platform: true, requires_optional_export: mode !== "plain",
  cases:[{id:"one", source:"И вечер.", engine_text:mode === "plain" ? "И вечер." : "И <|phoneme_start|>X Y<|phoneme_end|>.",
    expected_effective_text:mode === "compat" ? "И <|phoneme_start|>X Z<|phoneme_end|>." : "И вечер."}],
});

it("explains that the Drama test cannot be created on a non-Windows server", async () => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  vi.spyOn(speechApi, "dramaIpaPreview").mockImplementation(async mode => ({ ...previewFixture(mode), supported_platform: false }));
  const create = vi.spyOn(speechApi, "create");
  const m = await mount();
  try {
    await act_(() => m.card("speech.way_more")!.click());
    await act_(() => switchSelect(m.box.querySelector("select")!, "ru_drama_ipa"));
    expect(m.box.textContent).toContain("dramaIpa.windowsOnly");
    expect(m.box.querySelector("details")).not.toBeNull();
    expect(m.card("dramaIpa.create")?.disabled).toBe(true);
    await act_(() => switchSelect(m.box.querySelectorAll("select")[1], "compat"));
    expect(m.card("dramaIpa.create")?.disabled).toBe(true);
    expect(m.box.textContent).not.toContain("dramaIpa.requiresDll");
    await act_(() => m.card("dramaIpa.create")!.click());
    expect(create).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("opts in explicitly, shows the server's exact input and prediction, and creates only a separate Drama project", async () => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  const preview = vi.spyOn(speechApi, "dramaIpaPreview").mockImplementation(async mode => previewFixture(mode));
  const create = vi.spyOn(speechApi, "create").mockResolvedValue({project_id:"probe",project:speechProject()});
  const synth = vi.spyOn(speechApi, "synth");
  const m = await mount();
  try {
    await act_(() => m.card("speech.way_more")!.click());
    const set = m.box.querySelector("select")!;
    expect(preview).not.toHaveBeenCalled();
    await act_(() => switchSelect(set, "ru_drama_ipa"));
    const mode = m.box.querySelectorAll("select")[1];
    expect(mode.value).toBe("plain");
    expect(m.box.textContent).not.toContain("dramaIpa.requiresDll");
    await act_(() => switchSelect(mode, "ipa"));
    expect(m.box.querySelector("dd")?.textContent).toBe(previewFixture("ipa").cases[0].engine_text);
    expect(m.box.textContent).toContain("dramaIpa.requiresDll");
    expect(m.box.textContent).not.toContain("dramaIpa.expected");
    await act_(() => switchSelect(mode, "compat"));
    expect([...m.box.querySelectorAll("dd")].map(el => el.textContent)).toEqual([
      previewFixture("compat").cases[0].engine_text, previewFixture("compat").cases[0].expected_effective_text,
    ]);
    expect(m.box.textContent).toContain("dramaIpa.listen");
    expect(create).not.toHaveBeenCalled();
    await act_(() => m.card("Pick reference")!.click());
    await act_(() => {m.card("dramaIpa.create")!.click(); m.card("dramaIpa.create")!.click();});
    expect(create).toHaveBeenCalledExactlyOnceWith({
      text:"", corpus:"ru_drama_ipa", engine:"drama3", lang:"ru", voice:"Explicit reference",
      drama_ipa_mode:"compat", name:"speech.corpusSets.ru_drama_ipa · dramaIpa.modes.compat",
    });
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("probe");
    expect(synth).not.toHaveBeenCalled();
    await act_(() => switchSelect(set,"ru_hard"));
    await act_(() => m.card("speech.corpus")!.click());
    expect(create).toHaveBeenLastCalledWith({text:"",corpus:"ru_hard",engine:"higgs",voice:null});
    await act_(() => switchSelect(set,"ru_drama_ipa"));
    expect(m.box.querySelectorAll("select")[1].value).toBe("plain");
  } finally { await m.close(); }
});

it("never creates with a failed, stale or mismatched preview; allows retry with the current mode", async () => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  const create = vi.spyOn(speechApi, "create");
  let resolve!: (value: DramaIpaPreview) => void;
  const preview = vi.spyOn(speechApi, "dramaIpaPreview")
    .mockImplementationOnce(() => new Promise(done => {resolve=done;}))
    .mockRejectedValueOnce(new Error("404"))
    .mockResolvedValueOnce(previewFixture("plain"))
    .mockResolvedValueOnce(previewFixture("compat"));
  const m = await mount();
  try {
    await act_(() => m.card("speech.way_more")!.click());
    await act_(() => switchSelect(m.box.querySelector("select")!,"ru_drama_ipa"));
    expect(m.card("dramaIpa.create")?.disabled).toBe(true);
    await act_(() => switchSelect(m.box.querySelectorAll("select")[1],"compat"));
    expect(preview.mock.calls[0][1].aborted).toBe(true);
    await act_(() => resolve(previewFixture("plain")));
    expect(m.box.querySelector("details")).toBeNull();
    expect(m.box.querySelector('[role="alert"]')?.textContent).toContain("dramaIpa.failed");
    await act_(() => m.card("dramaIpa.retry")!.click());
    expect(m.card("dramaIpa.create")?.disabled).toBe(true);
    expect(m.box.querySelector("details")).toBeNull();
    await act_(() => m.card("dramaIpa.retry")!.click());
    expect(m.card("dramaIpa.create")?.disabled).toBe(false);
    expect(preview.mock.calls.map(([value]) => value)).toEqual(["plain","compat","compat","compat"]);
    expect(create).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it.each(["ru_acting", "zh_acting"] as const)("only submits %s on click and suppresses duplicate and stale opens", async (corpus) => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  let resolve!: (value: Awaited<ReturnType<typeof speechApi.create>>) => void;
  const create = vi.spyOn(speechApi, "create").mockImplementation(() => new Promise((done) => { resolve = done; }));
  const m = await mount();
  try {
    const engine = [...m.box.querySelectorAll("select")].find((el) =>
      [...el.options].some((option) => option.value === "qwen3-tts"))!;
    await act_(() => {
      engine.value = "qwen3-tts";
      engine.dispatchEvent(new Event("change", {bubbles:true}));
    });
    await act_(() => m.card("Pick reference")!.click());
    await act_(() => m.card("speech.way_more")!.click());
    const set = m.box.querySelector("select")!;
    await act_(() => {
      set.value = corpus;
      set.dispatchEvent(new Event("change", {bubbles:true}));
    });
    expect(create).not.toHaveBeenCalled();
    const button = m.card("speech.corpus")!;
    await act_(() => { button.click(); button.click(); });
    expect(create).toHaveBeenCalledExactlyOnceWith({
      text:"", corpus, name:`speech.corpusSets.${corpus}`, voice:"Explicit reference", engine:"qwen3-tts",
    });
    expect(set.disabled).toBe(true);
  } finally { await m.close(); }
  await act_(() => resolve({project_id:"stale",project:speechProject()}));
  expect(m.onOpen).not.toHaveBeenCalled();
});

it("uses a separate Mandarin acceptance split only on explicit creation", async () => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  const create = vi.spyOn(speechApi, "create").mockResolvedValue({project_id:"holdout",project:speechProject()});
  const m = await mount();
  try {
    await act_(() => m.card("speech.way_more")!.click());
    const set = m.box.querySelector("select")!;
    const option = () => [...m.box.querySelectorAll<HTMLInputElement>("input[type=checkbox]")]
      .find(el => el.labels?.[0]?.textContent?.includes("speech.corpusMandarinHoldout"));
    expect(option()).toBeUndefined();
    await act_(() => switchSelect(set, "zh_acting"));
    expect(option()?.checked).toBe(false);
    await act_(() => option()!.click());
    await act_(() => switchSelect(set, "ru_acting"));
    expect(option()).toBeUndefined();
    await act_(() => switchSelect(set, "zh_acting"));
    expect(option()?.checked).toBe(false);
    await act_(() => option()!.click());
    expect(document.getElementById(set.getAttribute("aria-describedby")!)?.textContent).toContain("speech.corpusMandarinHoldoutHint");
    expect(create).not.toHaveBeenCalled();
    await act_(() => m.card("speech.corpus")!.click());
    expect(create).toHaveBeenCalledExactlyOnceWith({text:"",corpus:"zh_acting_holdout",name:"speech.corpusMandarinHoldout",voice:null,engine:"higgs"});
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("holdout");
  } finally { await m.close(); }
});

it.each(["ru_acting", "zh_acting", "ru_prosody"] as const)("opens %s after a successful retry with the same set", async (corpus) => {
  vi.spyOn(speechApi, "picker").mockResolvedValue({view:"picker",projects:cards});
  const create = vi.spyOn(speechApi, "create")
    .mockRejectedValueOnce(new Error("request failed"))
    .mockResolvedValueOnce({project_id:"test-corpus",project:speechProject()});
  const m = await mount();
  try {
    await act_(() => m.card("speech.way_more")!.click());
    const set = m.box.querySelector("select")!;
    await act_(() => {
      set.value = corpus;
      set.dispatchEvent(new Event("change", {bubbles:true}));
    });
    const hint = document.getElementById(set.getAttribute("aria-describedby")!)?.textContent;
    expect(hint).toContain("speech.corpusCheckHint");
    expect(hint?.includes("speech.corpusProsodyHint")).toBe(corpus === "ru_prosody");
    expect(hint?.includes("speech.corpusMandarinHint")).toBe(corpus === "zh_acting");
    expect(hint?.includes("speech.corpusMandarinAsrHint")).toBe(corpus === "zh_acting");
    if (corpus === "zh_acting") expect(hint).toContain("prefs.title → prefs.sections.models → settings.roleAsr");
    const action = m.card("speech.corpus")!;
    await act_(() => action.click());
    expect(m.box.querySelector('[role="alert"]')?.textContent).toBe("request failed");
    expect(m.onOpen).not.toHaveBeenCalled();
    expect(set.value).toBe(corpus);
    expect(action.disabled).toBe(false);
    await act_(() => action.click());
    expect(create.mock.calls.map(([body]) => body)).toEqual(
      Array.from({length:2}, () => ({text:"", corpus, name:`speech.corpusSets.${corpus}`, voice:null, engine:"higgs"})),
    );
    expect(m.box.querySelector('[role="alert"]')).toBeNull();
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("test-corpus");
  } finally { await m.close(); }
});

it("offers retry after initial failure without falling back to detailed cards, and cancels on unmount", async () => {
  let fail!: (e:Error) => void;
  const quick = vi.spyOn(speechApi,"picker").mockImplementationOnce(() => new Promise((_resolve,reject) => {fail = reject;}))
    .mockResolvedValueOnce({view:"picker",projects:cards})
    .mockImplementationOnce(() => new Promise(() => {}));
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    await act_(() => fail(new Error("list offline")));
    expect(m.box.querySelector('[role="alert"]')?.textContent).toBe("list offline");
    expect(m.box.querySelector(".animate-spin")).toBeNull();
    await act_(() => m.card("speech.retryProjects")!.click());
    expect(m.box.textContent).not.toContain("list offline");
    expect(m.card("One")).toBeDefined();
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
  const pending = await mount();
  await pending.close();
  expect(quick.mock.calls[2][0].aborted).toBe(true);
  await act_(() => window.dispatchEvent(new CustomEvent(PROJECTS_CHANGED, { detail: { changed: "projects" } })));
  expect(quick).toHaveBeenCalledTimes(3);
});

it("never displays status totals or repeats fetches if the server responds with legacy detail", async () => {
  vi.spyOn(speechApi,"picker").mockResolvedValue({projects:[{...cards[0],ready:2,blocks:4}]});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    expect(m.card("One")!.textContent).not.toContain("2 of 4");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});
it("ignores an older Listening refresh after delete and recovers if the new list fetch fails", async () => {
  const item = {pid:"recording",kind:"listening",name:"Recording",mtime:3,created:3,duration:1,lines:0,speakers:0,transcribed:false};
  const page = {projects:[item]};
  let stale!: (result: typeof page) => void;
  const list = vi.spyOn(appApi,"getCoded")
    .mockResolvedValueOnce(page)
    .mockImplementationOnce(() => new Promise(resolve => { stale = resolve; }))
    .mockRejectedValueOnce(new Error("refresh failed"))
    .mockResolvedValueOnce({projects:[]});
  const remove = vi.spyOn(speechApi,"remove").mockResolvedValue({deleted:"recording"});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount(ListeningHome);
  try {
    expect(m.card("Recording")).toBeDefined();
    await act_(() => window.dispatchEvent(new CustomEvent(PROJECTS_CHANGED, {detail:{changed:"projects"}})));
    const deleteAction = m.box.querySelector<HTMLButtonElement>('button[aria-label="listen.remove"]');
    expect(deleteAction).not.toBeNull();
    await act_(() => deleteAction!.click());
    expect(remove).toHaveBeenCalledExactlyOnceWith("recording");
    expect(list.mock.calls[1][1]?.aborted).toBe(true);
    expect(m.card("Recording")).toBeUndefined();
    expect(m.box.querySelector('[role="alert"]')?.textContent).toBe("refresh failed");
    await act_(() => stale(page)); // Transport can complete after abort.
    expect(m.card("Recording")).toBeUndefined();
    await act_(() => m.card("speech.retryProjects")!.click());
    expect(m.box.querySelector('[role="alert"]')).toBeNull();
    expect(m.card("Recording")).toBeUndefined();
    expect(list.mock.calls.map(([url]) => url)).toEqual(Array(4).fill("/projects?view=listening"));
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});
