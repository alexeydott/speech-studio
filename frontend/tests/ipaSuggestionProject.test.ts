import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ProjectEditor from "../src/components/speech/ProjectEditor";
import { api } from "../src/lib/api";
import i18n from "../src/lib/i18n";
import { ipaApi, type IpaProposalCapability } from "../src/lib/ipaAnnotations";
import * as person from "../src/lib/person";
import type { SpeechProject } from "../src/lib/speech";
import { act_ } from "./support/mount";
import { block, chapter, idleProjectActivity, speechProject, speechSettings } from "./support/factories";

let project:SpeechProject;
const undo=vi.fn(), redo=vi.fn();
const limits:IpaProposalCapability = {available:true,language:"ru",notation:"ipa",max_selection_bytes:16_384,max_words:256,max_saved_per_block:16};
vi.mock("../src/lib/useSpeechProject",()=>({useSpeechProject:()=>({project,undo,redo,revision:9,isAcknowledged:()=>true,snapshotActivity:idleProjectActivity})}));
vi.mock("../src/lib/appVersion",()=>({appVersion:"test"}));
vi.mock("../src/lib/livePlayback",()=>({useLivePlayback:()=>undefined}));
vi.mock("../src/lib/engines",async original=>({...await original<typeof import("../src/lib/engines")>(),
  useEngines:()=>[{id:"drama3",name:"Drama 3",tags:[],params:[],presets:[],direction:true,tag_format:"[{value}]",sentence_tags:[],glued_tags:[]}],
}));
vi.mock("../src/lib/voices",async original=>({...await original<typeof import("../src/lib/voices")>(),useVoices:()=>({listing:null})}));
afterEach(()=>{vi.restoreAllMocks();vi.unstubAllGlobals();});

const findButton=(box:ParentNode,key:string)=>[...box.querySelectorAll("button")].find(b=>b.textContent===i18n.t(key))!;
const keypress=async (el:HTMLElement,key:string,extra:KeyboardEventInit={})=>{
  const event=new KeyboardEvent("keydown",{key,bubbles:true,cancelable:true,...extra});
  await act_(()=>el.dispatchEvent(event));
  return event;
};

async function mountBook() {
  undo.mockClear(); redo.mockClear();
  project=speechProject({settings:speechSettings({lang:"ru",engine:"drama3"}),ipa_proposal:limits,chapters:[chapter("one",
    Array.from({length:9},(_,i)=>block(`B${i}`,{text:`Текст ${i}.`})))]});
  vi.stubGlobal("fetch",vi.fn().mockRejectedValue(new Error("This fixture has no native server")));
  vi.spyOn(api,"jobs").mockResolvedValue({jobs:[],project_job:null});
  const propose=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,revision,s)=>({
    revision,start:s.start,end:s.end,language:"ru",notation:"ipa",status:"linguistic_only",provider:"test",pieces:[
      {start:0,end:5,source:"Текст",status:"candidate",ipa:"tʲekst",vowel:0},
    ],
  }));
  const box=document.body.appendChild(document.createElement("div"));
  const root=createRoot(box);
  await act_(()=>root.render(h(ProjectEditor,{pid:"book",onBack:vi.fn()})));
  return {box,propose,pick:(i:number)=>act_(()=>box.querySelector<HTMLInputElement>(`#block-B${i} input[type=checkbox]`)!.click()),
    opener:()=>findButton(box,"ipaSuggest.title"),dialog:()=>box.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]'),
    close:async()=>{await act_(()=>root.unmount());box.remove();}};
}

it("isolates the pronunciation dialog's keyboard and restores focus and book shortcuts on closing",async()=>{
  const m=await mountBook();
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  try {
    await m.pick(0);
    const opener=m.opener();
    await act_(()=>{opener.focus();opener.click();});
    const dialog=m.dialog()!, close=findButton(dialog,"a11y.close");
    expect(document.activeElement).toBe(close);
    const generate=findButton(dialog,"ipaSuggest.generate");
    expect((await keypress(close,"Tab",{shiftKey:true})).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(generate);
    expect((await keypress(generate,"Tab")).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(close);
    await keypress(close,"z",{code:"KeyZ",ctrlKey:true});
    await keypress(close,"Z",{code:"KeyZ",ctrlKey:true,shiftKey:true});
    await keypress(close,"y",{code:"KeyY",ctrlKey:true});
    expect((await keypress(close,"f",{code:"KeyF",ctrlKey:true})).defaultPrevented).toBe(true);
    expect(undo).not.toHaveBeenCalled();
    expect(redo).not.toHaveBeenCalled();
    expect(m.box.querySelector('[role="search"]')).toBeNull();
    await act_(()=>generate.click());
    const edit=dialog.querySelector<HTMLInputElement>('input[type="text"]')!;
    await act_(()=>edit.focus());
    expect((await keypress(edit,"z",{code:"KeyZ",ctrlKey:true})).defaultPrevented).toBe(false);
    expect(undo).not.toHaveBeenCalled();
    await keypress(edit,"Escape");
    expect(m.dialog()).toBeNull();
    expect(document.activeElement).toBe(opener);
    await keypress(opener,"z",{code:"KeyZ",ctrlKey:true});
    await keypress(opener,"y",{code:"KeyY",ctrlKey:true});
    await keypress(opener,"f",{code:"KeyF",ctrlKey:true});
    expect(undo).toHaveBeenCalledOnce();
    expect(redo).toHaveBeenCalledOnce();
    expect(m.box.querySelector('[role="search"]')).not.toBeNull();
  } finally {await m.close();}
});

it("opens and sends the capped batch only for a trusted action on at most eight selected blocks",async()=>{
  const m=await mountBook();
  try {
    for (let i=0;i<8;i++) await m.pick(i);
    await act_(()=>m.opener().click());
    expect(m.dialog()).toBeNull();
    await m.pick(8);
    expect(m.opener().disabled).toBe(true);
    await m.pick(8);
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await act_(()=>m.opener().click());
    await act_(()=>findButton(m.dialog()!,"ipaSuggest.generate").click());
    expect(m.propose.mock.calls.map(([,bid])=>bid)).toEqual(Array.from({length:8},(_,i)=>`B${i}`));
  } finally {await m.close();}
});

it("shows both IPA controls just below the source in the real Delivery menu route and keeps its shortcuts local",async()=>{
  const get=vi.spyOn(ipaApi,"get").mockResolvedValue({revision:9,source:"Текст 0.",annotations:[],
    capability:{status:"unsupported",manual_annotation:true},proposal:limits});
  const m=await mountBook();
  try {
    const row=m.box.querySelector<HTMLElement>("#block-B0")!;
    const opener=row.querySelector<HTMLTextAreaElement>("textarea")!;
    await act_(()=>{opener.focus();row.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,button:2,clientX:50,clientY:50}));});
    const entry=findButton(m.box,"speech.deliveryMenu");
    expect(entry).toBeDefined();
    await act_(()=>entry.click());
    const dialog=m.dialog()!;
    const text=dialog.querySelector<HTMLTextAreaElement>("#delivery-words")!;
    const ipa=text.closest("fieldset")!.nextElementSibling!;
    expect(document.activeElement).toBe(text);
    expect(findButton(ipa,"ipaLayer.insert").disabled).toBe(false);
    expect(findButton(ipa,"ipaSuggest.title").disabled).toBe(false);
    expect(get.mock.calls[0].slice(0,2)).toEqual(["book","B0"]);
    const close=dialog.querySelector<HTMLButtonElement>("button")!;
    await keypress(close,"z",{code:"KeyZ",ctrlKey:true});
    await keypress(close,"y",{code:"KeyY",ctrlKey:true});
    expect((await keypress(close,"f",{code:"KeyF",ctrlKey:true})).defaultPrevented).toBe(true);
    expect(undo).not.toHaveBeenCalled();
    expect(redo).not.toHaveBeenCalled();
    expect(m.box.querySelector('[role="search"]')).toBeNull();
    expect((await keypress(text,"z",{code:"KeyZ",ctrlKey:true})).defaultPrevented).toBe(false);
    await keypress(text,"Escape");
    expect(m.dialog()).toBeNull();
    expect(document.activeElement).toBe(opener);
    await keypress(opener,"f",{code:"KeyF",ctrlKey:true});
    expect(m.box.querySelector('[role="search"]')).not.toBeNull();
  } finally {await m.close();}
});
