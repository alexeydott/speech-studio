import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import IpaReadingText from "../src/components/speech/IpaReadingText";
import IpaAnnotationsPanel, { type IpaEditorScope } from "../src/components/speech/IpaAnnotationsPanel";
import StressAudition from "../src/components/speech/StressAudition";
import BlockRow from "../src/components/speech/BlockRow";
import { blockInputText, putBlockCaret, showBlockRow } from "../src/components/speech/blockRows";
import { ipaApi, ipaFullBlock, ipaProseSelection, ipaSelectedWord, projectIpaMarks, type IpaAnnotation, type IpaPreview, type IpaSnapshot, type IpaTrial } from "../src/lib/ipaAnnotations";
import { PROJECT_CHANGED, readPage } from "../src/lib/mcpBridge";
import { ApiError } from "../src/lib/api";
import * as person from "../src/lib/person";
import { editableSpeech, mergeSpeechRead, type SpeechProject } from "../src/lib/speech";
import { act_ } from "./support/mount";
import { speechProject } from "./support/factories";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key:string) => key, i18n:{language:"ru"} }),
}));
vi.mock("../src/lib/voices",async original=>({...await original<typeof import("../src/lib/voices")>(),useVoices:()=>({listing:null})}));
vi.mock("../src/lib/engines",async original=>({...await original<typeof import("../src/lib/engines")>(),
  useEngines:()=>[{id:"drama3",name:"Drama 3",tags:[],params:[],presets:[],direction:true,tag_format:"[{value}]",sentence_tags:[],glued_tags:[]}],
}));
afterEach(() => vi.restoreAllMocks());

const source = "🐻 муку отдали, муку вернули.";
const projectParams = speechProject().settings.params;
const from = source.lastIndexOf("муку");
const anchor = ipaSelectedWord(source, source, from, from + 4)!;
const note: IpaAnnotation = {id:"muku", ...anchor, ipa:"ˈmukʊ", vowel:0, language:"ru", notation:"ipa", trial_eligible:true, state:"current"};
const present: IpaSnapshot = {revision:9, source, annotations:[note], capability:{status:"experimental_trial", manual_annotation:true, profile:"demo"}};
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

it.each(["_", "'", "’", "\u00ad"])("will not select a piece of a token joined by %j", join => {
  const book=`мука${join}муку`;
  expect(ipaSelectedWord(book,book,0,4)).toBeNull();
  expect(ipaSelectedWord(book,book,4+join.length,book.length)).toBeNull();
  expect(ipaSelectedWord("мука, муку", "мука, муку", 6,10)?.source).toBe("муку");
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

async function panel(engine="drama3", script=source, activeTake:number|null=2) {
  const box = document.createElement("div");
  const text = document.createElement("textarea");
  text.value = script;
  const selected = script.lastIndexOf("муку");
  if (selected >= 0) text.setSelectionRange(selected, selected + 4);
  document.body.append(text, box);
  const root = createRoot(box);
  const openTrial = vi.fn();
  let receipt:IpaEditorScope["receipt"];
  const commit = vi.fn<IpaEditorScope["commit"]>().mockImplementation(async fn => {receipt=await fn(); return receipt;});
  const scope: IpaEditorScope = {revision:9, activity, isCurrent:() => true, refresh:vi.fn(), commit};
  const repaint = (p: Partial<IpaEditorScope> = {}, selectedEngine = engine) => act_(() => root.render(h(IpaAnnotationsPanel, {
    pid:"book", bid:"b", source:script, engine:selectedEngine, scope:{...scope,receipt,...p}, input:{current:text}, openTrial, activeTake,
  })));
  await repaint();
  const button = (key:string) => [...box.querySelectorAll("button")].find(el => el.textContent === `ipaLayer.${key}`);
  return {box, repaint, button, openTrial, commit, text, hide:()=>act_(()=>root.render(null)),
    unmount: async () => { await act_(() => root.unmount()); text.remove(); box.remove(); }};
}

it("requires a person and exact selection before manual save, while the optional preview still shows the eligible wire", async () => {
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
    expect(m.button("save")?.disabled).toBe(false);
    expect(prepare).not.toHaveBeenCalled();
    await act_(() => m.button("preview")!.click());
    expect(prepare.mock.calls[0].slice(0,4)).toEqual(["book","b",9,{...anchor,ipa:note.ipa}]);
    expect(change).not.toHaveBeenCalled();
    expect(m.box.textContent).toContain(preview.wire);
    await act_(() => m.button("save")!.click());
    expect(change).toHaveBeenCalledWith("book","b",9,{op:"set",...anchor,ipa:note.ipa});
    expect(m.text.value).toBe(source);
    await m.repaint({revision:10});
    expect(m.button("undo")).toBeDefined();
    await m.hide();
    await m.repaint({revision:10});
    expect(m.button("undo")).toBeDefined();
    await m.repaint({revision:11});
    expect(m.button("undo")).toBeUndefined();
  } finally { await m.unmount(); }
});

it("lets an author save a linguistic-only note on verified Drama without a take or call to audition",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const setup:IpaSnapshot={...present,annotations:[],capability:{status:"unsupported",manual_annotation:true,profile:"verified"}};
  const get=vi.spyOn(ipaApi,"get").mockResolvedValue(setup);
  const prepare=vi.spyOn(ipaApi,"preview").mockResolvedValue({...preview,status:"linguistic_only",wire:undefined});
  const change=vi.spyOn(ipaApi,"change").mockResolvedValue({revision:10,source,annotations:[note],undo_token:"one"});
  const tryAudio=vi.spyOn(ipaApi,"trial");
  const m=await panel("drama3",source,null);
  try {
    expect(m.box.textContent).toContain("ipaLayer.manualOnly");
    expect(m.button("insert")?.disabled).toBe(false);
    expect(m.button("trial")).toBeUndefined();
    await act_(()=>m.button("insert")!.click());
    const field=m.box.querySelector<HTMLInputElement>("input")!;
    await act_(()=>{
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(field,note.ipa);
      field.dispatchEvent(new Event("input",{bubbles:true}));
    });
    expect(change).not.toHaveBeenCalled();
    await act_(()=>m.button("preview")!.click());
    expect(prepare.mock.calls[0].slice(0,4)).toEqual(["book","b",9,{...anchor,ipa:note.ipa}]);
    expect(m.box.textContent).toContain("ipaLayer.linguistic");
    expect(m.box.textContent).not.toContain("TEST-WIRE");
    expect(change).not.toHaveBeenCalled();
    await act_(()=>m.button("save")!.click());
    expect(change).toHaveBeenCalledExactlyOnceWith("book","b",9,{op:"set",...anchor,ipa:note.ipa});
    get.mockResolvedValue({...setup,revision:10,annotations:[note]});
    await m.repaint({revision:10});
    expect(m.box.querySelector("ruby")?.textContent).toBe("муку");
    expect(m.button("trial")).toBeUndefined();
    expect(tryAudio).not.toHaveBeenCalled();
    expect(m.openTrial).not.toHaveBeenCalled();
    expect(m.text.value).toBe(source);
  } finally {await m.unmount();}
});

it("does not infer new insertion from an older server's per-take audition flag",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"get").mockResolvedValue({...present,capability:{status:"experimental_trial",profile:"legacy"}});
  const m=await panel();
  try {
    expect(m.button("insert")?.disabled).toBe(true);
    expect(m.button("trial")).toBeDefined();
    await act_(()=>m.button("insert")!.click());
    expect(m.box.querySelector("input")).toBeNull();
    expect(m.commit).not.toHaveBeenCalled();
  } finally {await m.unmount();}
});

it("does not open an audition without an active take if the lookup reports an obsolete audition status",async()=>{
  vi.spyOn(ipaApi,"get").mockResolvedValue(present);
  const m=await panel("drama3",source,null);
  try {
    expect(m.button("insert")?.disabled).toBe(false);
    expect(m.button("trial")).toBeUndefined();
    expect(m.box.textContent).toContain("ipaLayer.manualOnly");
  } finally {await m.unmount();}
});

it("keeps an entered IPA after a rejected write at the same revision, but never transfers it to a new revision", async () => {
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const get=vi.spyOn(ipaApi,"get").mockResolvedValue({...present,annotations:[]});
  vi.spyOn(ipaApi,"preview").mockResolvedValue(preview);
  const change=vi.spyOn(ipaApi,"change").mockRejectedValue(new ApiError("ipa_annotations_selection","validation test"));
  const m=await panel();
  try {
    await act_(()=>m.button("insert")!.click());
    const field=m.box.querySelector<HTMLInputElement>("input")!;
    await act_(()=>{
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(field,note.ipa);
      field.dispatchEvent(new Event("input",{bubbles:true}));
    });
    await act_(()=>m.button("preview")!.click());
    await act_(()=>m.button("save")!.click());
    expect(change).toHaveBeenCalledOnce();
    expect(m.box.textContent).toContain("ipaLayer.changeFailed");
    expect(m.box.querySelector<HTMLInputElement>("input")?.value).toBe(note.ipa);
    expect(m.button("save")?.disabled).toBe(false); // A retry is explicit; the old optional preview is gone.
    expect(m.box.textContent).not.toContain(preview.wire);
    get.mockResolvedValue({...present,revision:10,annotations:[]});
    await m.repaint({revision:10});
    expect(m.box.querySelector("input")).toBeNull();
  } finally { await m.unmount(); }
});

it("reveals the actual source editor from outside an annotated row and safely places the reading caret", async () => {
  const box=document.createElement("ul");
  document.body.append(box);
  const root=createRoot(box);
  const a = new Proxy({}, {get:()=>vi.fn()}) as Parameters<typeof BlockRow>[0]["a"];
  const block={id:"focused-ipa",speaker:"Reader",text:source,voice:null,direction:"",pause_ms:null,hidden:false,takes:[],active:null,
    pinned:null,error:null,note:"",marker:"" as const,start:null,end:null};
  const frames:FrameRequestCallback[]=[];
  vi.stubGlobal("requestAnimationFrame",(fn:FrameRequestCallback)=>{frames.push(fn); return frames.length;});
  vi.stubGlobal("cancelAnimationFrame",()=>undefined);
  try {
    await act_(()=>root.render(h(BlockRow,{pid:"book",engine:"drama3",projectEngine:"drama3",projectLang:"ru",speakerEngine:null,voice:null,block,
      index:1,state:"pending",rendering:false,playing:false,playingTake:null,simple:false,variants:null,inheritedParams:projectParams,projectParams,oneVoice:false,
      tint:"blue",stressing:false,doubts:[],selected:false,selecting:false,open:false,side:null,ipaProjection:present,a})));
    const input=box.querySelector("textarea[data-block-source]") as HTMLTextAreaElement;
    expect(input.hidden).toBe(true);
    showBlockRow(block.id,{smooth:true,focus:true,selection:{from,to:from+4,expected:source}});
    await act_(()=>{for(const cb of frames.splice(0)) cb(0);});
    expect(input.hidden).toBe(false);
    expect(document.activeElement).toBe(input);
    expect(input.value.slice(input.selectionStart,input.selectionEnd)).toBe("муку");
    expect(box.querySelector("ruby")).toBeNull();
  } finally { await act_(()=>root.unmount()); box.remove(); vi.unstubAllGlobals(); }
});

it("keeps normal word and tag controls at the selected reading range with properties open",async()=>{
  const box=document.body.appendChild(document.createElement("ul")), root=createRoot(box);
  const save=vi.fn(), split=vi.fn();
  const a=new Proxy({}, {get:(_o,k)=>k === "setText" ? save : k === "split" ? split : vi.fn()}) as Parameters<typeof BlockRow>[0]["a"];
  const block={id:"reading-actions",speaker:"Reader",text:source,voice:null,direction:"",pause_ms:null,hidden:false,takes:[],active:null,
    pinned:null,error:null,note:"",marker:"" as const,start:null,end:null};
  try{
    await act_(()=>root.render(h(BlockRow,{pid:"book",engine:"drama3",projectEngine:"drama3",projectLang:"ru",speakerEngine:null,voice:null,block,
      index:7,state:"pending",rendering:false,playing:false,playingTake:null,simple:false,variants:null,inheritedParams:projectParams,projectParams,oneVoice:false,
      tint:"blue",stressing:false,doubts:[],selected:true,selecting:true,open:true,side:null,ipaProjection:present,a})));
    expect(box.querySelector('input[aria-label="speech.seedValue"]')).not.toBeNull();
    const ruby=box.querySelector("ruby")!;
    expect(ruby.textContent).toBe("муку");
    const text=box.querySelector<HTMLTextAreaElement>("textarea[data-block-source]")!;
    expect(text.hidden).toBe(true);
    const action=(label:string)=>[...box.querySelectorAll("button")].find(el=>el.textContent===label)!;
    await act_(()=>action("speech.split").click());
    expect(split).not.toHaveBeenCalled(); // No silent use of the hidden textarea's last position.
    const selection=window.getSelection()!, range=document.createRange();
    range.selectNodeContents(ruby);selection.removeAllRanges();selection.addRange(range);
    await act_(()=>action("speech.wordNoteTake").click());
    expect(box.querySelector<HTMLInputElement>('input[aria-label="speech.wordNoteQuote"]')?.value).toBe("муку");
    await act_(()=>action("speech.split").click());
    expect(split).toHaveBeenCalledExactlyOnceWith(from);
    await act_(()=>box.querySelector<HTMLButtonElement>('button[title="[rate:0.9]"]')!.click());
    expect(save).toHaveBeenCalledExactlyOnceWith(source.slice(0,from)+"[rate:0.9]муку[rate:1]"+source.slice(from+4));
    expect(text.hidden).toBe(false);
    selection.removeAllRanges();
  } finally {await act_(()=>root.unmount());box.remove();}
});

it("normalizes raw CRLF offsets only at the text field boundary, leaving copying and source identity intact", async () => {
  const sentence="Они нашли муку.\r\nПотом отдали муку.";
  const at=sentence.lastIndexOf("муку");
  const textarea=document.createElement("textarea");
  textarea.value=sentence.replaceAll("\r\n","\n");
  putBlockCaret(textarea,{selection:{from:at,to:at+4,expected:sentence}});
  expect(textarea.value.slice(textarea.selectionStart,textarea.selectionEnd)).toBe("муку");
  textarea.setSelectionRange(1,2);
  putBlockCaret(textarea,{selection:{from:at,to:at+4,expected:"Different edition"}});
  expect([textarea.selectionStart,textarea.selectionEnd]).toEqual([1,2]);
});

it.each([false,true])("opening/closing CRLF source does not autosave (approved=%s), even when typing returns to the same text", async locked => {
  vi.useFakeTimers();
  const box=document.body.appendChild(document.createElement("ul"));
  const root=createRoot(box);
  const text="Первая муку.\r\nВторая муку.";
  const last=text.lastIndexOf("муку");
  const exact=ipaSelectedWord(text,blockInputText(text),blockInputText(text.slice(0,last)).length,blockInputText(text.slice(0,last+4)).length)!;
  const save=vi.fn();
  const a=new Proxy({}, {get:(_target,key)=>key === "setText" ? save : vi.fn()}) as Parameters<typeof BlockRow>[0]["a"];
  const block={id:"crlf-ipa",speaker:"Reader",text,voice:null,direction:"",pause_ms:null,hidden:false,takes:[],active:null,
    pinned:null,error:null,note:"",marker:"" as const,start:null,end:null,review:locked ? "approved" as const : undefined};
  try {
    await act_(()=>root.render(h(BlockRow,{pid:"book",engine:"drama3",projectEngine:"drama3",projectLang:"ru",speakerEngine:null,voice:null,block,
      index:1,state:"pending",rendering:false,playing:false,playingTake:null,simple:false,variants:null,inheritedParams:projectParams,projectParams,oneVoice:false,
      tint:"blue",stressing:false,doubts:[],selected:false,selecting:false,open:false,side:null,ipaProjection:{source:text,annotations:[{...note,...exact}]},a})));
    const input=box.querySelector("textarea[data-block-source]") as HTMLTextAreaElement;
    const native=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!;
    const tracker=Object.getOwnPropertyDescriptor(input,"value");
    // happy-dom preserves CRLF in the property; the real HTML textarea presents LF.
    Object.defineProperty(input,"value",{configurable:true,get:()=>blockInputText(native.get!.call(input)),
      set:v=> (tracker?.set ?? native.set)!.call(input,v)});
    const edit=box.querySelector<HTMLButtonElement>('button[aria-label="ipaLayer.editSource"]')!;
    await act_(()=>edit.click());
    expect(input.hidden).toBe(false);
    expect(document.activeElement).toBe(input);
    await act_(()=>input.blur());
    expect(save).not.toHaveBeenCalled();
    const inputValue=(s:string)=>act_(()=>{native.set!.call(input,s);input.dispatchEvent(new Event("input",{bubbles:true}));});
    const normalized=blockInputText(text);
    await inputValue(normalized+"!");
    await inputValue(normalized);
    await act_(()=>vi.advanceTimersByTimeAsync(720));
    expect(save).not.toHaveBeenCalled();
    await inputValue(normalized+"!");
    await act_(()=>vi.advanceTimersByTimeAsync(720));
    if(locked) expect(save).not.toHaveBeenCalled();
    else expect(save).toHaveBeenCalledExactlyOnceWith(normalized+"!");
  } finally { await act_(()=>root.unmount()); box.remove(); vi.useRealTimers(); }
});

it("keeps the same ordinary prose excerpt in bridge read while leaving the IPA private", async () => {
  const box=document.createElement("li");
  document.body.append(box);
  const line="Тестировать каждое русское слово на длинной предварительно сохранённой строке: потом вернули муку, а не сахар.";
  const offset=line.indexOf("муку");
  box.setAttribute("data-mcp-row",line.slice(0,60));
  const root=createRoot(box);
  vi.spyOn(Element.prototype,"getBoundingClientRect").mockImplementation(function(this:Element){
    return this.hasAttribute("hidden") ? new DOMRect() : new DOMRect(0,0,100,20);
  });
  try {
    await act_(()=>root.render(h("div",{},h("button",{},"Edit source"),h(IpaReadingText,{text:line,marks:[{from:offset,to:offset+4,ipa:note.ipa}],shareSource:true}))));
    const result=readPage();
    expect(result).toContain(line);
    expect(result).toContain("Edit source");
    expect(result).not.toContain(note.ipa);
    expect(box.querySelector(".ipa-prose")?.hasAttribute("data-mcp-ref")).toBe(false);
  } finally { await act_(()=>root.unmount()); box.remove(); }
});

it("on a different engine the mark remains visible, but there is no engine-ready insertion or A/B", async () => {
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const get = vi.spyOn(ipaApi,"get").mockResolvedValue(present);
  const m = await panel();
  try {
    expect(m.button("insert")?.disabled).toBe(false);
    expect(m.button("trial")).toBeDefined();
    get.mockResolvedValue({...present,revision:10,capability:{status:"unsupported",manual_annotation:false}});
    await m.repaint({revision:10},"qwen3-tts-ru");
    expect(m.button("insert")?.disabled).toBe(true);
    expect(m.button("trial")).toBeUndefined();
    expect(m.box.textContent).toContain("ipaLayer.unsupported");
    expect(m.box.querySelector("ruby")?.textContent).toBe("муку");
    await act_(()=>m.button("edit")!.click());
    expect(m.box.querySelector<HTMLInputElement>("input")?.value).toBe(note.ipa);
    expect(m.commit).not.toHaveBeenCalled();
  } finally { await m.unmount(); }
});

it("offers a linguistic proposal independently of engine admission and captures only the highlighted word",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"get").mockResolvedValue({...present,capability:{status:"unsupported"},proposal:{
    available:true,language:"ru",notation:"ipa",max_selection_bytes:16384,max_words:256,max_saved_per_block:16,
  }});
  const generate=vi.spyOn(ipaApi,"suggest").mockResolvedValue({revision:9,start:anchor.start,end:anchor.end,language:"ru",notation:"ipa",
    status:"linguistic_only",provider:"test",pieces:[{...anchor,status:"preserved"}]});
  const m=await panel("qwen3-tts-ru");
  try{
    const suggestion=(key:string)=>[...m.box.querySelectorAll("button")].find(el=>el.textContent===`ipaSuggest.${key}`)!;
    expect(m.button("insert")?.disabled).toBe(true);
    expect(m.button("trial")).toBeUndefined();
    await act_(()=>suggestion("title").click());
    expect(generate).not.toHaveBeenCalled();
    await act_(()=>suggestion("generate").click());
    expect(generate.mock.calls[0].slice(0,4)).toEqual(["book","b",9,anchor]);
    expect(m.box.textContent).toContain("ipaSuggest.linguistic");
    expect(m.box.textContent).toContain("ipaSuggest.preserved");
    expect(m.commit).not.toHaveBeenCalled();
  }finally{await m.unmount();}
});

it("keeps a nonempty selection inside a grapheme invalid until the author explicitly chooses the whole block",async()=>{
  const script="🐻 Мука\u0301 рассыпалась, мы собрали муку.";
  const whole=ipaFullBlock(script);
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"get").mockResolvedValue({...present,source:script,annotations:[],capability:{status:"unsupported"},proposal:{
    available:true,language:"ru",notation:"ipa",max_selection_bytes:16384,max_words:256,max_saved_per_block:16,
  }});
  const suggest=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,revision,s)=>({
    revision,start:s.start,end:s.end,language:"ru",notation:"ipa",status:"linguistic_only",provider:"test",pieces:[],
  }));
  const m=await panel("qwen3-tts-ru",script);
  try {
    const action=(key:string)=>[...m.box.querySelectorAll("button")].find(el=>el.textContent===`ipaSuggest.${key}`)!;
    const inside=script.indexOf("\u0301");
    m.text.setSelectionRange(inside,inside+1);
    await act_(()=>action("title").click());
    const scope=m.box.querySelector<HTMLSelectElement>("select")!;
    expect(scope.value).toBe("invalid");
    expect(m.box.textContent).toContain("ipaSuggest.selectionInvalidHint");
    expect(action("generate").disabled).toBe(true);
    await act_(()=>action("generate").click());
    expect(suggest).not.toHaveBeenCalled();
    await act_(()=>{scope.value="whole";scope.dispatchEvent(new Event("change",{bubbles:true}));});
    expect(action("generate").disabled).toBe(false);
    await act_(()=>action("generate").click());
    expect(suggest.mock.calls[0].slice(0,4)).toEqual(["book","b",9,whole]);
    expect(m.text.value).toBe(script);
    expect(m.commit).not.toHaveBeenCalled();
  } finally {await m.unmount();}
});

it("retains selected, edited suggestions on a same-revision atomic rejection",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"get").mockResolvedValue({...present,annotations:[],capability:{status:"unsupported"},proposal:{
    available:true,language:"ru",notation:"ipa",max_selection_bytes:16384,max_words:256,max_saved_per_block:16,
  }});
  vi.spyOn(ipaApi,"suggest").mockResolvedValue({revision:9,start:anchor.start,end:anchor.end,language:"ru",notation:"ipa",
    status:"linguistic_only",provider:"test",pieces:[{...anchor,status:"candidate",ipa:note.ipa,vowel:0}]});
  const change=vi.spyOn(ipaApi,"change").mockRejectedValue(new ApiError("ipa_annotations_selection","reject"));
  const m=await panel("qwen3-tts-ru");
  try{
    const action=(key:string)=>[...m.box.querySelectorAll("button")].find(el=>el.textContent===`ipaSuggest.${key}`)!;
    await act_(()=>action("title").click());
    await act_(()=>action("generate").click());
    await act_(()=>m.box.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
    const field=m.box.querySelector<HTMLInputElement>("input[type=text]")!;
    await act_(()=>{
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(field,"mʊˈku");
      field.dispatchEvent(new Event("input",{bubbles:true}));
    });
    await act_(()=>action("confirm").click());
    expect(change).toHaveBeenCalledExactlyOnceWith("book","b",9,{op:"set_batch",marks:[{...anchor,ipa:"mʊˈku"}]});
    expect(m.box.querySelector<HTMLInputElement>("input[type=text]")?.value).toBe("mʊˈku");
    expect(m.box.querySelector<HTMLInputElement>("input[type=checkbox]")?.checked).toBe(true);
    expect(m.box.textContent).toContain("ipaLayer.changeFailed");
  }finally{await m.unmount();}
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
