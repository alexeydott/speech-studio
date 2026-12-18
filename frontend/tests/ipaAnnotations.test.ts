import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import IpaReadingText from "../src/components/speech/IpaReadingText";
import IpaAnnotationsPanel, { type IpaEditorScope } from "../src/components/speech/IpaAnnotationsPanel";
import StressAudition from "../src/components/speech/StressAudition";
import { ipaApi, ipaProseSelection, ipaSelectedWord, projectIpaMarks, type IpaAnnotation, type IpaPreview, type IpaSnapshot, type IpaTrial } from "../src/lib/ipaAnnotations";
import { PROJECT_CHANGED } from "../src/lib/mcpBridge";
import * as person from "../src/lib/person";
import { editableSpeech, mergeSpeechRead, type SpeechProject } from "../src/lib/speech";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key:string) => key, i18n:{language:"ru"} }),
}));
afterEach(() => vi.restoreAllMocks());

const source = "🐻 муку отдали, муку вернули.";
const from = source.lastIndexOf("муку");
const anchor = ipaSelectedWord(source, source, from, from + 4)!;
const note: IpaAnnotation = {id:"muku", ...anchor, ipa:"ˈmukʊ", vowel:0, language:"ru", notation:"ipa", trial_eligible:true, state:"current"};
const present: IpaSnapshot = {revision:9, source, annotations:[note], capability:{status:"experimental_trial", profile:"demo"}};
const preview: IpaPreview = {...anchor, ipa:note.ipa, revision:9, vowel:0, notation:"ipa", language:"ru", status:"experimental_trial", wire:"TEST-WIRE"};
const trial: IpaTrial = {revision:9, take:2, token:"p-test", mode:"drama_ipa", current_preparation:source, wire:"TEST-WIRE", seed:74017, voice:"Test voice",
  original_audio_origin:"saved_take", selection:{start:note.start, end:note.end, ipa:note.ipa, vowel:0}};
const idle = {busy:false};
const activity = {subscribe: () => () => undefined, read: () => idle, isBusy: () => false};

it("uses the exact selected occurrence and translates CRLF, UTF-16 and graphemes without replacing the original", () => {
  const book = "🐻 Муку отдали,\r\nмуку вернули.";
  const dom = book.replace("\r\n", "\n");
  const at = dom.lastIndexOf("муку");
  expect(ipaSelectedWord(book, dom, at, at + 4)).toEqual({start:at, end:at + 4, source:"муку"});
  expect(ipaSelectedWord(book, dom, at + 1, at + 4)).toBeNull();
  expect(ipaSelectedWord(book, "X" + dom, at + 1, at + 5)).toBeNull();
  expect(ipaSelectedWord("🐻мука́ муку", "🐻мука́ муку", 2, 6)).toBeNull();
  expect(ipaSelectedWord("м+уку и мука́", "м+уку и мука́", 0, 5)?.source).toBe("м+уку");
  expect(ipaSelectedWord("м+уку и мука́", "м+уку и мука́", 8, 13)?.source).toBe("мука́");
  expect(ipaSelectedWord("раз-два", "раз-два", 0, 3)).toBeNull();
});

it("projects only exact saved positions, rejecting changed editions, corrupt anchors and overlaps", () => {
  expect(projectIpaMarks(source, present)).toEqual([{from,to:from + 4,ipa:note.ipa}]);
  expect(projectIpaMarks(source.replace("отдали", "забрали"), present)).toEqual([]);
  expect(projectIpaMarks(source.replace("отдали", "забрал"), present)).toEqual([]);
  expect(projectIpaMarks(source, {...present, annotations:[{...note,state:"needs_reanchor"}]})).toEqual([]);
  expect(projectIpaMarks(source, {...present, annotations:[{...note,start:1,end:6}]})).toEqual([]);
  expect(projectIpaMarks(source, {...present, annotations:[note,{...note,id:"collision"}]})).toEqual([]);
});

it("renders only the second word as ruby; selecting and copying the paragraph returns unmarked prose", async () => {
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  try {
    await act_(() => root.render(h(IpaReadingText, {text:source, marks:projectIpaMarks(source, present)})));
    const prose = box.querySelector<HTMLDivElement>(".ipa-prose")!;
    const [ruby, ...others] = prose.querySelectorAll("ruby");
    expect(ruby.textContent).toBe("муку");
    expect(others).toEqual([]);
    expect(ruby.querySelector("rt")?.getAttribute("data-ipa")).toBe(note.ipa);
    expect(prose.textContent).toBe(source);
    const picked = window.getSelection()!;
    const all = document.createRange();
    all.selectNodeContents(prose);
    picked.removeAllRanges(); picked.addRange(all);
    expect(ipaProseSelection(prose, picked)).toEqual({from:0,to:source.length});
    const setData = vi.fn();
    const copy = new Event("copy", {bubbles:true,cancelable:true});
    Object.defineProperty(copy, "clipboardData", {value:{setData}});
    await act_(() => prose.dispatchEvent(copy));
    expect(setData.mock.calls).toEqual([["text/plain", source]]);
    expect(copy.defaultPrevented).toBe(true);
    picked.removeAllRanges();
  } finally { await act_(() => root.unmount()); box.remove(); }
});

async function panel(engine="drama3") {
  const box = document.createElement("div");
  const text = document.createElement("textarea");
  text.value = source;
  text.setSelectionRange(from, from + 4);
  document.body.append(text, box);
  const root = createRoot(box);
  const openTrial = vi.fn();
  const commit = vi.fn<IpaEditorScope["commit"]>().mockImplementation(fn => fn());
  const scope: IpaEditorScope = {revision:9, activity, isCurrent:() => true, refresh:vi.fn(), commit};
  const repaint = (p: Partial<IpaEditorScope> = {}, selectedEngine = engine) => act_(() => root.render(h(IpaAnnotationsPanel, {
    pid:"book", bid:"b", source, engine:selectedEngine, scope:{...scope,...p}, input:{current:text}, openTrial, activeTake:2,
  })));
  await repaint();
  const button = (key:string) => [...box.querySelectorAll("button")].find(el => el.textContent === `ipaLayer.${key}`);
  return {box, repaint, button, openTrial, commit, text, unmount: async () => { await act_(() => root.unmount()); text.remove(); box.remove(); }};
}

it("requires a person, exact selection, preview and explicit confirmation before a manual save", async () => {
  vi.spyOn(ipaApi,"get").mockResolvedValue({...present, annotations:[]});
  const prepare = vi.spyOn(ipaApi,"preview").mockResolvedValue(preview);
  const change = vi.spyOn(ipaApi,"change").mockResolvedValue({...present,revision:10,undo_token:"once"});
  const m = await panel();
  try {
    const button = m.button("insert")!;
    expect(button.hasAttribute("data-person-only")).toBe(true);
    await act_(() => button.click());
    expect(m.box.querySelector("input")).toBeNull();
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await act_(() => button.click());
    const field = m.box.querySelector<HTMLInputElement>("input")!;
    await act_(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(field,note.ipa);
      field.dispatchEvent(new Event("input", {bubbles:true}));
    });
    expect(m.button("save")).toBeUndefined();
    await act_(() => m.button("preview")!.click());
    expect(prepare.mock.calls[0].slice(0,4)).toEqual(["book","b",9,{...anchor,ipa:note.ipa}]);
    expect(change).not.toHaveBeenCalled();
    expect(m.box.textContent).toContain(preview.wire);
    await act_(() => m.button("save")!.click());
    expect(change).toHaveBeenCalledWith("book","b",9,{op:"set",...anchor,ipa:note.ipa});
    expect(m.text.value).toBe(source);
    await m.repaint({revision:10});
    expect(m.button("undo")).toBeDefined();
  } finally { await m.unmount(); }
});

it("on a different engine the mark remains visible, but there is no engine-ready insertion or A/B", async () => {
  const get = vi.spyOn(ipaApi,"get").mockResolvedValue(present);
  const m = await panel();
  try {
    expect(m.button("insert")?.disabled).toBe(false);
    expect(m.button("trial")).toBeDefined();
    get.mockResolvedValue({...present,revision:10,capability:{status:"unsupported"}});
    await m.repaint({revision:10},"qwen3-tts-ru");
    expect(m.button("insert")?.disabled).toBe(true);
    expect(m.button("trial")).toBeUndefined();
    expect(m.box.textContent).toContain("ipaLayer.unsupported");
    expect(m.box.querySelector("ruby")?.textContent).toBe("муку");
  } finally { await m.unmount(); }
});

it("invalidates the plan on another window's revision even while a read is in flight", async () => {
  let deliver!: (s:IpaSnapshot) => void;
  const get = vi.spyOn(ipaApi,"get").mockImplementationOnce(() => new Promise(resolve => { deliver = resolve; }));
  const m = await panel();
  try {
    await act_(() => window.dispatchEvent(new CustomEvent(PROJECT_CHANGED, {detail:{changed:"project",pid:"book",rev:10}})));
    expect(get.mock.calls[0][2].aborted).toBe(true);
    await act_(() => deliver(present));
    expect(m.button("insert")).toBeUndefined();
    expect(m.box.querySelector("ruby")).toBeNull();
    expect(m.box.textContent).toContain("ipaLayer.stale");
    expect(m.commit).not.toHaveBeenCalled();
  } finally { await m.unmount(); }
});

it("hands the chosen saved IPA to the existing audition without rendering or choosing a take", async () => {
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"get").mockResolvedValue(present);
  const request = vi.spyOn(ipaApi,"trial").mockResolvedValue(trial);
  const m = await panel();
  const box = document.createElement("div");
  const root = createRoot(box);
  try {
    await act_(() => m.button("trial")!.click());
    expect(request.mock.calls[0].slice(0,5)).toEqual(["book","b",9,note.id,2]);
    expect(m.openTrial).toHaveBeenCalledWith(trial);
    expect(m.commit).not.toHaveBeenCalled();
    const admit = vi.fn();
    const fetch = vi.spyOn(globalThis,"fetch").mockResolvedValue(new Response(JSON.stringify({revision:9,take:2,source,mode:"drama_ipa",
      words:[{start:note.start,end:note.end,text:note.source,vowels:["у","у"]}]}),{headers:{"content-type":"application/json"}}));
    await act_(() => root.render(h(StressAudition,{pid:"book",bid:"b",text:source,scope:{revision:9,take:2,activity,isCurrent:() => true,adopt:admit},engine:"drama3",initialTrial:trial})));
    expect(box.textContent).toContain("TEST-WIRE");
    expect(box.querySelector("input")?.value).toBe(note.ipa);
    expect(fetch.mock.calls).toHaveLength(1);
    expect(String(fetch.mock.calls[0][0])).toMatch(/\/stress-audition\/words$/);
    expect(admit).not.toHaveBeenCalled();
  } finally { await act_(() => root.unmount()); await m.unmount(); }
});

it("keeps IPA server-owned when a book is saved or an older window's edits are merged", () => {
  const base: SpeechProject = {kind:"speech",version:1,name:"book",created:0,settings:{engine:"drama3"} as SpeechProject["settings"],cast:{},chapters:[],dictionary:[]};
  const stored = {...base,ipa_annotations:{b:present}};
  expect(editableSpeech(stored)).toEqual(base);
  expect(mergeSpeechRead(stored,{...stored,name:"local"},{...base})).toEqual({...base,name:"local"});
  expect(mergeSpeechRead(base,{...base,name:"local"},stored)).toEqual({...stored,name:"local"});
});
