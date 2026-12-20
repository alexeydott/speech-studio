import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import type { IpaEditorScope } from "../src/components/speech/IpaAnnotationsPanel";
import { ActingContext, type ActingScope, type StylePreview } from "../src/lib/performance/editor";
import type { LineReview, LineScope } from "../src/lib/performance/lineEditor";
import type { LanguagePlan } from "../src/lib/performance/types";
import * as apiClient from "../src/lib/api";
import type {StressAuditionScope} from "../src/components/speech/StressAudition";
import { blockInputText } from "../src/components/speech/blockRows";
import i18n from "../src/lib/i18n";
import { ipaApi, ipaFullBlock, type IpaAnnotation, type IpaPreview, type IpaSnapshot, type IpaTrial } from "../src/lib/ipaAnnotations";
import { readPage, startBridge } from "../src/lib/mcpBridge";
import * as person from "../src/lib/person";
import type { Block } from "../src/lib/speech";
import { block, idleProjectActivity, take } from "./support/factories";
import { act_ } from "./support/mount";

const screenshot=vi.hoisted(()=>vi.fn(async()=>"data:image/jpeg;base64,test"));
vi.mock("modern-screenshot",()=>({domToJpeg:screenshot}));
vi.mock("../src/lib/engines",async original=>({...await original<typeof import("../src/lib/engines")>(),
  useEngines:()=>[{id:"drama3",name:"Drama 3",tags:[],params:[],presets:[],direction:true,tag_format:"[{value}]",sentence_tags:[],glued_tags:[]}],
}));
afterEach(()=>{vi.restoreAllMocks();vi.unstubAllGlobals();});

const script="🐻 Муку рассыпали,\r\nа муку собрали.";
const rawStart=script.lastIndexOf("муку");
const scalarStart=[...script.slice(0,rawStart)].length;
const anchor={start:scalarStart,end:scalarStart+4,source:"муку"};
const dom=blockInputText(script);
const at=dom.lastIndexOf("муку");
const note:IpaAnnotation={...anchor,id:"test-note",ipa:"ˈmukʊ",state:"current",vowel:0,language:"ru",notation:"ipa",trial_eligible:true};
const preTake:IpaSnapshot={revision:9,source:script,annotations:[],capability:{status:"unsupported",manual_annotation:true},proposal:{
  available:true,language:"ru",notation:"ipa",max_selection_bytes:16_384,max_words:256,max_saved_per_block:16,
}};
const linguistic:IpaPreview={...anchor,revision:9,ipa:note.ipa,vowel:0,language:"ru",notation:"ipa",status:"linguistic_only"};
const button=(box:ParentNode,key:string)=>[...box.querySelectorAll("button")].find(b=>b.textContent===i18n.t(key));
function type(el:HTMLTextAreaElement|HTMLInputElement,value:string) {
  return act_(()=>{
    const prototype=el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(prototype,"value")!.set!.call(el,value);
    el.dispatchEvent(new Event("input",{bubbles:true}));
  });
}

async function mount(row=block("b8",{text:script}), snap=preTake, onIpaTrial?:(trial:IpaTrial)=>void, acting?:ActingScope, pinyinScope?:StressAuditionScope) {
  const opener=document.body.appendChild(document.createElement("button"));
  opener.focus();
  const box=document.body.appendChild(document.createElement("div")), root=createRoot(box);
  const get=vi.spyOn(ipaApi,"get").mockResolvedValue(snap);
  const change=vi.spyOn(ipaApi,"change").mockResolvedValue({revision:10,source:script,annotations:[note]});
  const tryAudio=vi.spyOn(ipaApi,"trial");
  const onApply=vi.fn(), onCompare=vi.fn(), onClose=vi.fn(()=>root.render(null));
  const scope:IpaEditorScope={revision:9,activity:idleProjectActivity,isCurrent:()=>true,refresh:vi.fn(),commit:req=>req()};
  const draw=(b:Block=row, current=scope)=>act_(()=>root.render(h(ActingContext.Provider,{
    value:acting ? {pid:"book",blocks:new Map([[b.id,acting]])} : null,
  },h(DeliveryDialog,{
    pid:"book",block:b,engine:"drama3",voice:"Voice",number:8,onApply,onClose,onCompare,ipaScope:pinyinScope ? undefined : current,pinyinScope,returnFocus:opener,onIpaTrial,
  }))));
  await draw();
  const text=()=>box.querySelector<HTMLTextAreaElement>("#delivery-words")!;
  const select=()=>act_(()=>{
    // happy-dom retains raw CRLF, unlike a native textarea.
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.set!.call(text(),dom);
    text().setSelectionRange(at,at+4);
  });
  return {box,opener,text,select,get,change,tryAudio,onApply,onCompare,onClose,draw,scope,
    click:(key:string)=>act_(()=>button(box,key)!.click()),close:async()=>{await act_(()=>root.unmount());box.remove();opener.remove();}};
}

it("previews and explicitly saves the second selected word from Delivery before the first take, without applying the delivery draft",async()=>{
  const prepare=vi.spyOn(ipaApi,"preview").mockResolvedValue(linguistic);
  const m=await mount();
  try{
    expect(document.activeElement).toBe(m.text());
    const ipa=m.text().closest("fieldset")!.nextElementSibling!;
    expect(button(ipa,"ipaLayer.insert")?.disabled).toBe(false);
    expect(button(ipa,"ipaSuggest.title")?.disabled).toBe(false);
    await m.select();
    await m.click("ipaLayer.insert");
    expect(prepare).not.toHaveBeenCalled();
    expect(ipa.querySelector('input[type="text"]')).toBeNull(); // generic click has no owner authority
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    const cue=m.box.querySelector<HTMLInputElement>("#delivery-cue")!;
    await type(cue,"Quietly"); // this remains an uncommitted modal draft
    expect(m.box.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(false);
    await m.select();
    await m.click("ipaLayer.insert");
    const ipaInput=ipa.querySelector<HTMLInputElement>('input[type="text"]')!;
    await type(ipaInput,note.ipa);
    const enter=new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true});
    await act_(()=>ipaInput.dispatchEvent(enter));
    expect(enter.defaultPrevented).toBe(true);
    expect(m.onApply).not.toHaveBeenCalled();
    await m.click("ipaLayer.preview");
    expect(prepare.mock.calls[0].slice(0,4)).toEqual(["book","b8",9,{...anchor,ipa:note.ipa}]);
    expect(m.change).not.toHaveBeenCalled();
    expect(m.box.textContent).toContain(i18n.t("ipaLayer.linguistic"));
    await m.click("ipaLayer.save");
    expect(m.change).toHaveBeenCalledExactlyOnceWith("book","b8",9,{op:"set",...anchor,ipa:note.ipa});
    expect(m.tryAudio).not.toHaveBeenCalled();
    expect(button(ipa,"ipaLayer.trial")).toBeUndefined();
    expect(m.onApply).not.toHaveBeenCalled();
    expect(cue.value).toBe("Quietly");
    expect(blockInputText(m.text().value)).toBe(dom);
    await act_(()=>m.box.querySelector<HTMLButtonElement>(`button[aria-label="${i18n.t("a11y.close")}"]`)!.click());
    expect(m.box.querySelector('[role="dialog"]')).toBeNull();
    expect(document.activeElement).toBe(m.opener);
  } finally {await m.close();}
});

it("offers exact selected suggestions and a separate whole-block choice in the same modal",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const suggest=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,revision,s)=>({
    revision,start:s.start,end:s.end,status:"linguistic_only",language:"ru",notation:"ipa",provider:"test",pieces:[],
  }));
  const m=await mount();
  try{
    await m.select(); await m.click("ipaSuggest.title");
    expect(suggest).not.toHaveBeenCalled();
    await m.click("ipaSuggest.generate");
    expect(suggest.mock.calls[0].slice(0,4)).toEqual(["book","b8",9,anchor]);
    const range=m.box.querySelector<HTMLSelectElement>("select")!;
    await act_(()=>{range.value="whole";range.dispatchEvent(new Event("change",{bubbles:true}));});
    await m.click("ipaSuggest.generate");
    expect(suggest.mock.calls[1].slice(0,4)).toEqual(["book","b8",9,ipaFullBlock(script)]);
    expect(m.box.querySelectorAll('[aria-modal="true"]')).toHaveLength(1);
    expect(m.onApply).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("stops using the old saved anchor as soon as the text or expression tags change",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  let deliver!:(p:IpaPreview)=>void;
  const prepare=vi.spyOn(ipaApi,"preview").mockImplementationOnce(()=>new Promise(resolve=>{deliver=resolve;}));
  const m=await mount();
  try{
    await m.select();await m.click("ipaLayer.insert");
    await type(m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!,note.ipa);
    await m.click("ipaLayer.preview");
    await type(m.text(),dom+" Дополнение.");
    expect(prepare.mock.calls[0][4].aborted).toBe(true);
    expect(button(m.box,"ipaLayer.insert")).toBeUndefined();
    expect(button(m.box,"ipaSuggest.title")).toBeUndefined();
    expect(m.box.textContent).toContain(i18n.t("ipaLayer.deliveryDraft",{apply:i18n.t("speech.deliveryApply")}));
    await act_(()=>deliver(linguistic));
    expect(button(m.box,"ipaLayer.save")).toBeUndefined();
    expect(m.change).not.toHaveBeenCalled();
    expect(m.onApply).not.toHaveBeenCalled();
    await type(m.text(),dom);
    expect(button(m.box,"ipaLayer.insert")?.disabled).toBe(true);
    expect(m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')?.value).toBe(note.ipa);
    const tag=m.box.querySelector<HTMLButtonElement>('button[title="[pause 500ms]"]')!;
    await act_(()=>tag.click());
    expect(m.text().value).toContain("[pause 500ms]");
    expect(button(m.box,"ipaLayer.insert")).toBeUndefined();
    const apply=m.box.querySelector<HTMLButtonElement>('button[type="submit"]')!;
    expect(apply.disabled).toBe(true);
    expect(m.onApply).not.toHaveBeenCalled();
    await m.click("ipaLayer.discardDrafts");
    expect(apply.disabled).toBe(false);
    await act_(()=>apply.click());
    expect(m.onApply).toHaveBeenCalledExactlyOnceWith({text:m.text().value});
    expect(m.change).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("does not prepare against a newer saved line in the same window",async()=>{
  const m=await mount();
  try{
    await m.draw(block("b8",{text:"A later edition."}),{...m.scope,revision:10});
    expect(button(m.box,"ipaLayer.insert")).toBeUndefined();
    expect(m.box.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true);
    expect(m.get).toHaveBeenCalledOnce();
    expect(m.change).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("keeps current and detached saved notes private and read-only in Delivery on a protected block",async()=>{
  const detached:IpaAnnotation={...note,id:"detached",state:"needs_reanchor",trial_eligible:false,vowel:null,ipa:"ˈmuku"};
  const locked=await mount(block("b8",{text:script,review:"approved",approved_take:2,active:2,takes:[take(2)]}),
    {...preTake,annotations:[note,detached],capability:{status:"experimental_trial",manual_annotation:true}},vi.fn());
  try{
    expect(locked.text().readOnly).toBe(true);
    expect(locked.text().closest("fieldset")?.disabled).toBe(true);
    expect(locked.box.textContent).toContain(i18n.t("ipaLayer.deliveryReadOnly"));
    expect(button(locked.box,"ipaLayer.insert")).toBeUndefined();
    expect(button(locked.box,"ipaLayer.edit")).toBeUndefined();
    expect(button(locked.box,"ipaLayer.reanchor")).toBeUndefined();
    expect(button(locked.box,"ipaLayer.remove")).toBeUndefined();
    expect(button(locked.box,"ipaLayer.trial")).toBeUndefined();
    expect(locked.get).toHaveBeenCalledOnce();
    const saved=locked.box.querySelector<HTMLElement>('[data-mcp-private] ul')!;
    expect(saved.textContent).toContain(note.ipa);
    expect(saved.textContent).toContain(detached.ipa);
    expect(saved.textContent).toContain(i18n.t("ipaLayer.readOnlyStale"));
    expect(readPage()).not.toContain(detached.ipa);
    expect(locked.change).not.toHaveBeenCalled();
    expect(locked.tryAudio).not.toHaveBeenCalled();
    expect(locked.onApply).not.toHaveBeenCalled();
  } finally {await locked.close();}
});

it("requires either saving or explicitly discarding local IPA work before handing off an existing note",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const transcript="mʊˈku";
  const snap:IpaSnapshot={...preTake,annotations:[note],capability:{status:"experimental_trial",manual_annotation:true}};
  const plan:IpaTrial={token:"synthetic-preparation",revision:9,take:2,mode:"drama_ipa",seed:17,voice:"Voice",
    current_preparation:script,wire:"synthetic wire",original_audio_origin:"saved_take",
    selection:{start:note.start,end:note.end,vowel:0,ipa:note.ipa}};
  const handoff=vi.fn();
  const m=await mount(block("b8",{text:script,active:2,takes:[take(2)]}),snap,handoff);
  m.tryAudio.mockResolvedValue(plan);
  try{
    await m.click("ipaLayer.edit");
    const field=m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!;
    await type(field,transcript);
    expect(button(m.box,"ipaLayer.trial")?.disabled).toBe(true);
    await m.click("ipaLayer.trial");
    expect(handoff).not.toHaveBeenCalled();
    expect(field.value).toBe(transcript);
    expect(m.tryAudio).not.toHaveBeenCalled();
    expect(m.change).not.toHaveBeenCalled();
    expect(m.onApply).not.toHaveBeenCalled();
    await m.click("ipaLayer.discardDrafts");
    await m.click("ipaLayer.trial");
    expect(handoff).toHaveBeenCalledExactlyOnceWith(plan);
  }finally{await m.close();}
});

it("keeps separately reviewed suggestions on an exact text revert, without sending them through handoff",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const first="Муку", start=[...script.slice(0,script.indexOf(first))].length;
  const snap:IpaSnapshot={...preTake,annotations:[note],capability:{status:"experimental_trial",manual_annotation:true}};
  const propose=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,revision,selection)=>({
    revision,start:selection.start,end:selection.end,status:"linguistic_only",language:"ru",notation:"ipa",provider:"test",
    pieces:[{start,end:start+4,source:first,status:"candidate",ipa:"ˈmuku"}],
  }));
  const handoff=vi.fn();
  const m=await mount(block("b8",{text:script,active:2,takes:[take(2)]}),snap,handoff);
  const review=()=>m.box.querySelector<HTMLOListElement>('ol[aria-label="'+i18n.t("ipaSuggest.review")+'"]')!;
  try{
    await m.click("ipaSuggest.title");
    await m.click("ipaSuggest.generate");
    const phonemes=review().querySelector<HTMLInputElement>('input[type="text"]')!;
    await type(phonemes,"mʊˈku");
    await act_(()=>review().querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    await type(m.text(),dom+" Пересмотр.");
    expect(review()).toBeNull();
    expect(button(m.box,"ipaSuggest.generate")?.disabled).toBe(true);
    expect(propose).toHaveBeenCalledOnce();
    expect(m.change).not.toHaveBeenCalled();
    await type(m.text(),dom);
    expect(review().querySelector<HTMLInputElement>('input[type="text"]')?.value).toBe("mʊˈku");
    expect(review().querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(true);
    expect(button(m.box,"ipaLayer.trial")?.disabled).toBe(true);
    await m.click("ipaLayer.trial");
    expect(m.tryAudio).not.toHaveBeenCalled();
    expect(handoff).not.toHaveBeenCalled();
    expect(m.onApply).not.toHaveBeenCalled();
  }finally{await m.close();}
});

it("keeps a freshly drafted direction on a late IPA handoff reply, then opens only the prepared trial from a clean modal",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const snapshot:IpaSnapshot={...preTake,annotations:[note],capability:{status:"experimental_trial",manual_annotation:true}};
  const plan:IpaTrial={token:"prepared-only",revision:9,take:2,mode:"drama_ipa",seed:17,voice:"Voice",current_preparation:script,
    wire:"fixture request",original_audio_origin:"saved_take",selection:{start:note.start,end:note.end,vowel:0,ipa:note.ipa}};
  const handoff=vi.fn();
  const m=await mount(block("b8",{text:script,active:2,takes:[take(2)]}),snapshot,handoff);
  let deliver!:(p:IpaTrial)=>void;
  m.tryAudio.mockImplementationOnce(()=>new Promise(resolve=>{deliver=resolve;})).mockResolvedValue(plan);
  try{
    expect(button(m.box,"ipaLayer.refresh")).toBeDefined();
    expect(button(m.box,"ipaLayer.hide")).toBeDefined();
    expect(button(m.box,"ipaLayer.edit")).toBeDefined();
    expect(button(m.box,"ipaLayer.remove")).toBeDefined();
    await m.click("ipaLayer.trial");
    expect(m.tryAudio.mock.calls[0].slice(0,5)).toEqual(["book","b8",9,note.id,2]);
    const cue=m.box.querySelector<HTMLInputElement>("#delivery-cue")!;
    await type(cue,"Quietly");
    await act_(()=>deliver(plan));
    expect(handoff).not.toHaveBeenCalled();
    expect(cue.value).toBe("Quietly");
    expect(button(m.box,"ipaLayer.trial")?.disabled).toBe(true);
    expect(m.box.textContent).toContain(i18n.t("ipaLayer.deliveryTrialDraft",{apply:i18n.t("speech.deliveryApply")}));
    await type(cue,"");
    await m.click("ipaLayer.trial");
    expect(handoff).toHaveBeenCalledExactlyOnceWith(plan);
    expect(m.change).not.toHaveBeenCalled();
    expect(m.onApply).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("keeps the ordinary Delivery textarea public but hides a focused IPA draft from read and screenshot",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(Element.prototype,"getBoundingClientRect").mockReturnValue(new DOMRect(0,0,100,20));
  class Stream {
    static active:Stream;
    constructor(){Stream.active=this;}
    onmessage:(e:{data:string})=>Promise<void>=async ()=>undefined;
    close() {/* fixture */}
  }
  vi.stubGlobal("EventSource",Stream);
  const posted=vi.fn(async()=>new Response(null,{status:204}));
  vi.stubGlobal("fetch",posted);
  startBridge();
  const send=(data:unknown)=>Stream.active.onmessage({data:JSON.stringify(data)});
  await send({window:7});
  const m=await mount();
  try {
    await m.select();await m.click("ipaLayer.insert");
    const field=m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!;
    await type(field,note.ipa);
    expect(document.activeElement).toBe(field);
    expect(readPage()).toContain("муку собрали");
    expect(readPage()).not.toContain(note.ipa);
    expect(field.hasAttribute("data-mcp-ref")).toBe(false);
    await send({id:"screen",window:7,command:"screenshot",args:{}});
    const [,init]=posted.mock.calls.at(-1) as unknown as [string,RequestInit];
    expect(JSON.parse(String(init.body)).error).toContain("private comparison");
    expect(screenshot).not.toHaveBeenCalled();
  } finally {await m.close();}
});

const actingTake = block("b8",{text:script,active:2,takes:[take(2)]});
const savedNotes:IpaSnapshot={...preTake,annotations:[note],capability:{status:"experimental_trial",manual_annotation:true}};

function actingEditors() {
  const reading={id:"b8",rev:1,digest:"a".repeat(64)};
  const lang={selected:"ru",effective:"ru",source:"block" as const};
  const languages:LanguagePlan={sourceLang:lang,textLang:lang,speechLang:lang,
    profile:{id:"ru",version:"1",rules:[],segmenter:"word",alignmentUnit:"word",metricUnit:"word",pronunciation:[]},segments:[]};
  const lineReading={reading,original:script,selected:script,prepared:script,languages};
  const snapshot={blockId:"b8",projectId:"book",revision:9,voiceFingerprint:"voice",transition:{source:"library"},
    reading:{selected:reading},languagePlan:languages};
  const style=()=>({plan:{id:"style",route:"tts_style",engine:"drama3",voiceId:"Voice",commands:[],losses:[],snapshot},
    affected:["b8"],axes:[],blocked:[],canApply:true,canAudition:true} as unknown as StylePreview);
  const transcript:LineReview={id:"review",projectId:"book",blockId:"b8",revision:9,reading,transcript:script,
    audio:{hash:"b".repeat(64),format:"pcm_s16le_mono",from:0,to:8000,sampleRate:16000},
    timings:[{id:"w",expected:{from:anchor.start,to:anchor.end,expected:"муку"},from:100,to:4900,required:true,status:"matched"}],issues:[]};
  const line:LineScope={
    reading:lineReading,voiceFingerprint:"voice",live:{retained:true,canRetain:true,sampleLang:"ru"},
    capture:{devices:vi.fn(),start:vi.fn(),pulse:vi.fn(),stop:vi.fn(),stage:vi.fn(),listen:vi.fn(),cancel:vi.fn(),saveSample:vi.fn()},
    analyze:vi.fn(async()=>transcript),recheck:vi.fn(),listen:vi.fn(),
    preview:vi.fn(async()=>({plan:{id:"line",route:"tts_line",engine:"drama3",voiceId:"Voice",commands:[],losses:[],sample:{purpose:"line"},snapshot},
      limitations:[],canAudition:true} as unknown as Awaited<ReturnType<LineScope["preview"]>>)),
    audition:vi.fn(async()=>4),
  };
  return {key:"exact",revision:9,source:"library",styles:[],analyze:vi.fn(),preview:vi.fn(async()=>style()),
    apply:vi.fn(async()=>undefined),audition:vi.fn(async()=>3),line} satisfies ActingScope;
}

it("keeps one local IPA draft and refuses unrelated note edits, removal and history while it is open",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const other:IpaAnnotation={...note,id:"other",start:2,end:6,source:"Муку",ipa:"ˈmuku"};
  const m=await mount(actingTake,{...savedNotes,annotations:[note,other]},vi.fn());
  try{
    await m.draw(actingTake,{...m.scope,receipt:{revision:9,source:script,annotations:[note,other],undo_token:"undo",redo_token:"redo"}});
    await m.click("ipaLayer.edit");
    const field=m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!;
    await type(field,"mʊˈku");
    for(const key of ["ipaLayer.insert","ipaSuggest.title","ipaLayer.edit","ipaLayer.remove","ipaLayer.undo","ipaLayer.redo","ipaLayer.trial"]) {
      for(const b of [...m.box.querySelectorAll<HTMLButtonElement>("button")].filter(b=>b.textContent===i18n.t(key))) {
        expect(b.disabled).toBe(true);
        await act_(()=>b.dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1})));
      }
    }
    expect(m.box.querySelector('[data-mcp-private] input[type="text"]')).toBe(field);
    expect(field.value).toBe("mʊˈku");
    expect(m.change).not.toHaveBeenCalled();
    expect(m.tryAudio).not.toHaveBeenCalled();
    await m.click("ipaLayer.discardDrafts");
    await m.select();await m.click("ipaSuggest.title");
    expect(button(m.box,"ipaSuggest.generate")).toBeDefined();
    expect(button(m.box,"ipaLayer.insert")?.disabled).toBe(true);
    expect(button(m.box,"ipaLayer.remove")?.disabled).toBe(true);
    await m.click("ipaLayer.discardDrafts");
    await m.click("ipaLayer.remove");
    expect(m.change).toHaveBeenCalledExactlyOnceWith("book","b8",9,{op:"remove",id:note.id});
  }finally{await m.close();}
});

it("serializes IPA against real Style apply and both Acting audition paths without replacing a staged preview",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const s=actingEditors();
  const m=await mount(actingTake,savedNotes,undefined,s);
  const area=(key:string)=>button(m.box,key)!.closest("section")!;
  const click=(box:ParentNode,key:string)=>act_(()=>button(box,key)!.click());
  try{
    await m.click("styleEditor.title");
    await m.click("actingLine.title");
    const style=area("styleEditor.title"), line=area("actingLine.title");
    const intent=[...style.querySelectorAll("label")].find(label=>label.textContent?.includes(i18n.t("styleEditor.intent")))!.querySelector("input")!;
    await type(intent,"Говори тихо");
    await click(style,"styleEditor.preview");
    await click(line,"actingLine.align");
    for(const key of ["actingLine.confirmLanguages","actingLine.confirmPronunciation"]) {
      const label=[...line.querySelectorAll("label")].find(el=>el.textContent?.includes(i18n.t(key)))!;
      await act_(()=>label.querySelector("input")!.click());
    }
    await click(line,"styleEditor.preview");
    const styleApply=button(style,"styleEditor.apply")!, styleTry=button(style,"directorReview.newCandidate")!, lineTry=button(line,"directorReview.newCandidate")!;
    for(const b of [styleApply,styleTry,lineTry]) expect(b.disabled).toBe(false);
    await m.select(); await m.click("ipaLayer.insert");
    await type(m.box.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!,note.ipa);
    for(const b of [styleApply,styleTry,lineTry]) {
      expect(b.disabled).toBe(true);
      await act_(()=>b.dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1})));
    }
    expect(s.apply).not.toHaveBeenCalled();
    expect(s.audition).not.toHaveBeenCalled();
    expect(s.line.audition).not.toHaveBeenCalled();
    expect(m.onClose).not.toHaveBeenCalled();
    expect(m.onCompare).not.toHaveBeenCalled();
    expect(intent.value).toBe("Говори тихо");
    await m.click("ipaLayer.discardDrafts");
    expect(button(style,"styleEditor.apply")).toBe(styleApply);
    expect(button(line,"directorReview.newCandidate")).toBe(lineTry);
    let finish!:(take:number)=>void;
    vi.mocked(s.line.audition!).mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
    await act_(()=>lineTry.click());
    expect(s.line.audition).toHaveBeenCalledOnce();
    expect(button(m.box,"ipaLayer.insert")).toBeUndefined();
    expect(m.box.textContent).toContain(i18n.t("ipaLayer.deliveryOtherBusy"));
    expect(button(style,"styleEditor.apply")?.disabled).toBe(true);
    await act_(()=>finish(4));
    expect(m.onCompare).toHaveBeenCalledExactlyOnceWith(4);
    expect(button(m.box,"ipaLayer.insert")?.disabled).toBe(false);
    await act_(()=>styleTry.click());
    expect(s.audition).toHaveBeenCalledOnce();
    expect(m.onCompare.mock.calls).toEqual([[4],[3]]);
    await act_(()=>styleApply.click());
    expect(s.apply).toHaveBeenCalledOnce();
    expect(m.onClose).toHaveBeenCalledOnce();
  }finally{await m.close();}
});

it.each([false,true])("selects the second 行 after CRLF and a supplementary Han without editing the source (approved: %s)",async(approved)=>{
  const source="𠮷\r\n银行行走。", rendered=source.replace("\r\n","\n");
  const opts={revision:9,take:2,source,mode:"drama_pinyin",words:[
    {text:"行",start:4,end:5,suggestion:"hang2"},{text:"行",start:5,end:6,suggestion:"xing2"}]};
  const http=vi.spyOn(apiClient,"postCoded").mockResolvedValue(opts);
  const ctx:StressAuditionScope={revision:9,take:2,activity:idleProjectActivity,isCurrent:()=>true,adopt:async()=>{}};
  const m=await mount(block("zh",{text:source,active:2,takes:[take(2)],...(approved?{review:"approved" as const,approved_take:2}:{})}),preTake,undefined,undefined,ctx);
  try{
    const panel=m.box.querySelector<HTMLElement>('section[aria-label="'+i18n.t("pinyinTrial.title")+'"]')!;
    expect(m.text().closest("fieldset")!.disabled).toBe(false);
    expect(document.activeElement).toBe(m.text());
    expect(m.text().readOnly).toBe(approved);
    await act_(()=>{
      const area=m.text();
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.set!.call(area,rendered);
      const second=rendered.lastIndexOf("行");
      area.setSelectionRange(second,second+1);
      area.dispatchEvent(approved ? new KeyboardEvent("keyup",{key:"ArrowLeft",shiftKey:true,bubbles:true}) : new MouseEvent("mouseup",{bubbles:true}));
    });
    expect(panel.querySelector<HTMLSelectElement>("select")!.value).toBe("1");
    expect(panel.querySelector<HTMLInputElement>('input[type="text"]')!.value).toBe("xing2");
    // Native textareas expose LF; happy-dom can restore the controlled CRLF value after render.
    expect(m.text().value.replace(/\r\n/g,"\n")).toBe(rendered);
    expect(m.onApply).not.toHaveBeenCalled();
    expect(http.mock.calls.every(([p])=>p.endsWith("/words"))).toBe(true);
  }finally{await m.close();}
});

it("reopens a local pinyin record without treating the request as a listening result; imported takes need no record", async()=>{
  const source="他在银行。";
  const receipt={literal:"行",start:3,end:4,source,requested_pinyin:"hang2",lexical_hint:"hang2",heard_pinyin:null,heard_tone:null,
    assessment:"not_listened",take:2};
  let isImport=false;
  const http=vi.spyOn(apiClient,"postCoded").mockImplementation(async(path)=>{
    if(path.endsWith("/pinyin-receipt"))return isImport ? null : receipt;
    if(path.endsWith("/words"))return {source,revision:9,take:2,mode:"drama_pinyin",words:[]};
    return {saved:true};
  });
  const row=block("zh",{text:source,active:2,takes:[take(2,{source:"pinyin_audition"})]});
  const ctx:StressAuditionScope={revision:9,take:2,activity:idleProjectActivity,isCurrent:()=>true,adopt:async()=>{},saveHearing:async(req)=>{await req();}};
  const local=await mount(row,preTake,undefined,undefined,ctx);
  try{
    expect(local.box.textContent).toContain(i18n.t("pinyinTrial.notHeard"));
    const area=local.box.querySelector<HTMLElement>("[data-mcp-private]")!;
    const input=area.querySelector<HTMLInputElement>("input")!;
    expect(input.value).toBe("");expect(input.disabled).toBe(true);
    const sound=area.querySelector("audio")!;
    await act_(()=>sound.dispatchEvent(new Event("ended",{bubbles:true})));
    expect(input.disabled).toBe(false);
    expect(input.value).toBe("");
    await type(input,"hang4");
    expect(http.mock.calls.some(([p])=>p.endsWith("/pinyin-heard"))).toBe(false);
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await local.click("pinyinTrial.saveHeard");
    expect(http.mock.calls.some(([p,body])=>p.endsWith("/pinyin-heard") &&
      JSON.stringify(body)===JSON.stringify({snapshot:{revision:9,take:2},heard:{kind:"reading",pinyin:"hang4"}}))).toBe(true);
    expect(local.onApply).not.toHaveBeenCalled();
  }finally{await local.close();}
  isImport=true;
  const portable=await mount(row,preTake,undefined,undefined,ctx);
  try{
    expect(portable.box.textContent).toContain(i18n.t("pinyinTrial.missing"));
    expect(portable.box.querySelector('[role="alert"]')).toBeNull();
    expect(button(portable.box,"pinyinTrial.saveHeard")).toBeUndefined();
  }finally{await portable.close();}
});
