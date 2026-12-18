import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ProjectEditor from "../src/components/speech/ProjectEditor";
import { blockInputText } from "../src/components/speech/blockRows";
import i18n from "../src/lib/i18n";
import type { IpaAnnotation } from "../src/lib/ipaAnnotations";
import { PROJECT_CHANGED, readPage } from "../src/lib/mcpBridge";
import * as person from "../src/lib/person";
import type { SpeechProject } from "../src/lib/speech";
import { block, chapter, speechProject, speechSettings, take } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("../src/lib/appVersion",()=>({appVersion:"test"}));
vi.mock("../src/lib/livePlayback",()=>({useLivePlayback:()=>undefined}));
vi.mock("../src/lib/performance/session",()=>({useActingSession:()=>({value:null})}));
vi.mock("../src/components/voices/RefTrim",()=>({default:()=>null}));
vi.mock("../src/lib/engines",async original=>({...await original<typeof import("../src/lib/engines")>(),
  useEngines:()=>[{id:"drama3",name:"Drama 3",tags:[],params:[],presets:[],direction:true,tag_format:"[{value}]",sentence_tags:[],glued_tags:[]}],
}));
vi.mock("../src/lib/voices",async original=>({...await original<typeof import("../src/lib/voices")>(),useVoices:()=>({listing:null})}));
afterEach(()=>{vi.restoreAllMocks();vi.unstubAllGlobals();});

const text="🐻 Муку рассыпали,\r\nа муку собрали в мешок.";
const source=blockInputText(text);
const last=text.lastIndexOf("муку");
const anchor={start:[...text.slice(0,last)].length,end:[...text.slice(0,last+4)].length,source:"муку"};
const note:IpaAnnotation={...anchor,id:"saved-one",ipa:"ˈmukʊ",state:"current",language:"ru",notation:"ipa",vowel:0,trial_eligible:true};
const pid="ipaBookFlow1", bid="r7";
const apiPath=`/projects/${pid}`;
const annotationPath=`${apiPath}/blocks/${bid}/ipa-annotations`;
const button=(p:ParentNode,key:string)=>[...p.querySelectorAll("button")].find(b=>b.textContent===i18n.t(key))!;
const named=(p:ParentNode,key:string)=>p.querySelector<HTMLButtonElement>(`button[aria-label="${i18n.t(key)}"]`)!;

it("stores a note from Delivery with one explicit save and installs live ruby in a selected unvoiced row whose properties stay open",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(Element.prototype,"getBoundingClientRect").mockReturnValue(new DOMRect(0,0,100,20));
  let revision=801;
  let persisted:SpeechProject=speechProject({settings:speechSettings({lang:"ru",engine:"drama3"}),chapters:[chapter("ch",[block(bid,{text})])],
    status:{[bid]:{state:"pending",key:""}}});
  const transactions:Array<{path:string;method:string;body:unknown}>=[];
  const reply=(data:unknown,status=200)=>new Response(JSON.stringify(data),{status,headers:{"content-type":"application/json","x-project-rev":String(revision)}});
  const fetch=vi.fn(async (url:string,init?:RequestInit)=>{
    const path=new URL(url,"http://speech.test").pathname.replace(/^\/api(?=\/)/u,"");
    const method=init?.method ?? "GET", body=init?.body ? JSON.parse(String(init.body)) : undefined;
    transactions.push({path,method,body});
    if(path===apiPath && method==="GET") return reply(persisted);
    if(path===annotationPath && method==="GET") return reply({revision,source:text,annotations:persisted.ipa_annotations?.[bid]?.annotations ?? [],
      capability:{status:persisted.chapters[0].blocks[0].active === 2 ? "experimental_trial" : "unsupported",manual_annotation:true},proposal:{available:true,language:"ru",notation:"ipa",
        max_selection_bytes:16_384,max_words:256,max_saved_per_block:16}});
    if(path===`${annotationPath}/change` && method==="POST") {
      if(body?.revision!==revision) return reply({code:"ipa_annotations_changed"},409);
      persisted={...persisted,ipa_annotations:{[bid]:{source:text,annotations:[note]}}};
      revision++;
      return reply({revision,source:text,annotations:[note],undo_token:"annotation-only"});
    }
    if(path===`${annotationPath}/trial` && method==="POST") {
      if (body?.revision !== revision || body?.id !== note.id || body?.take !== 2) return reply({code:"ipa_annotations_changed"},409);
      return reply({revision,take:2,mode:"drama_ipa",token:"local-preview-only",seed:17,voice:"Voice",original_audio_origin:"saved_take",
        wire:"exact audition input from fixture",current_preparation:text,selection:{start:anchor.start,end:anchor.end,vowel:0,ipa:note.ipa}});
    }
    if(path===`${apiPath}/blocks/${bid}/stress-audition/words`) return reply({revision,take:2,source:text,mode:"drama_ipa",
      words:[{start:anchor.start,end:anchor.end,text:anchor.source,vowels:["у","у"]}]});
    if(path.startsWith("/jobs")) return reply({jobs:[],project_job:null});
    return reply({code:"unexpected_fixture_route"},404);
  });
  vi.stubGlobal("fetch",fetch);
  const host=document.body.appendChild(document.createElement("div")), root=createRoot(host);
  try{
    await act_(()=>root.render(h(ProjectEditor,{pid,onBack:vi.fn()})));
    const row=()=>host.querySelector<HTMLElement>(`#block-${bid}`)!;
    expect(row()).not.toBeNull();
    expect(row().querySelector("ruby")).toBeNull();
    const panel=named(row(),"speech.blockPanel");
    await act_(()=>row().querySelector<HTMLInputElement>('input[type="checkbox"]')!.click());
    await act_(()=>panel.click());
    expect(panel.getAttribute("aria-expanded")).toBe("true");
    expect(row().querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(true);
    const fromProperties=button(host,"speech.deliveryMenu");
    await act_(()=>{fromProperties.focus();fromProperties.click();});
    const modal=host.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
    const input=modal.querySelector<HTMLTextAreaElement>("#delivery-words")!;
    const found=source.lastIndexOf("муку");
    await act_(()=>{
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.set!.call(input,source);
      input.setSelectionRange(found,found+4);
      button(modal,"ipaLayer.insert").click();
    });
    const ipa=modal.querySelector<HTMLInputElement>('[data-mcp-private] input[type="text"]')!;
    await act_(()=>{
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(ipa,note.ipa);
      ipa.dispatchEvent(new Event("input",{bubbles:true}));
    });
    expect(transactions.filter(r=>r.method!=="GET")).toEqual([]);
    const save=button(modal,"ipaLayer.save");
    expect(save.disabled).toBe(false);
    await act_(()=>save.click());
    expect(transactions.filter(r=>r.method!=="GET")).toEqual([
      {path:`${annotationPath}/change`,method:"POST",body:{revision:801,change:{op:"set",...anchor,ipa:note.ipa}}},
    ]);
    expect(transactions.filter(r=>r.path===apiPath).length).toBe(2); // initial open plus existing acknowledgement
    expect(row().querySelector<HTMLTextAreaElement>("textarea[data-block-source]")?.hidden).toBe(true);
    const prose=row().querySelector<HTMLElement>(".ipa-prose")!;
    expect(prose.textContent).toBe(text);
    expect([...prose.querySelectorAll("ruby")].map(r=>r.textContent)).toEqual(["муку"]);
    expect(prose.querySelector("rt")?.getAttribute("data-ipa")).toBe(note.ipa);
    expect(persisted.chapters[0].blocks[0]).toMatchObject({text,active:null,takes:[]});
    await act_(()=>named(modal,"a11y.close").click());
    expect(panel.getAttribute("aria-expanded")).toBe("true");
    expect(row().querySelector("ruby")).not.toBeNull();
    const range=document.createRange();range.selectNodeContents(prose);
    const selection=window.getSelection()!;
    selection.removeAllRanges();selection.addRange(range);
    const setData=vi.fn(), copy=new Event("copy",{bubbles:true,cancelable:true});
    Object.defineProperty(copy,"clipboardData",{value:{setData}});
    await act_(()=>prose.dispatchEvent(copy));
    expect(setData).toHaveBeenCalledExactlyOnceWith("text/plain",text);
    expect(prose.classList.contains("whitespace-pre-wrap")).toBe(true);
    expect(readPage()).toContain("муку собрали");
    expect(readPage()).not.toContain(note.ipa);
    selection.removeAllRanges();
    const pen=named(row(),"ipaLayer.editSource");
    await act_(()=>pen.click());
    expect(row().querySelector("ruby")).toBeNull();
    expect(row().querySelector<HTMLTextAreaElement>("textarea[data-block-source]")?.hidden).toBe(false);
    await act_(()=>named(row(),"ipaLayer.show").click());
    expect(row().querySelector("ruby")).not.toBeNull();
    persisted={...persisted,chapters:[chapter("ch",[block(bid,{text,active:2,takes:[take(2)]})])]};
    revision++;
    await act_(()=>window.dispatchEvent(new CustomEvent(PROJECT_CHANGED,{detail:{changed:"project",pid,rev:revision}})));
    await act_(()=>row().dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,button:2,clientX:40,clientY:40})));
    await act_(()=>[...host.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]')].find(b=>b.textContent===i18n.t("speech.deliveryMenu"))!.click());
    const beforeHandoff=host.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
    await act_(()=>button(beforeHandoff,"ipaLayer.trial").click());
    expect(host.querySelector('[role="dialog"][aria-modal="true"]')).toBeNull();
    expect(document.activeElement?.textContent).toContain(i18n.t("speech.howRead"));
    expect(host.textContent).toContain("exact audition input from fixture");
    expect(host.querySelector('[data-mcp-private] input[type="text"]')).not.toBeNull();
    expect(transactions.filter(r=>r.path===`${annotationPath}/trial`)).toEqual([
      {path:`${annotationPath}/trial`,method:"POST",body:{revision,take:2,id:note.id}},
    ]);
    expect(transactions.some(r=>/\/(?:render|adopt|synth|synthesize)(?:\/|$)/u.test(r.path))).toBe(false);
    expect(row().querySelector("ruby")).not.toBeNull();
  } finally {await act_(()=>root.unmount());host.remove();}
});

it("opens the protected block's saved IPA notes through the book without acquiring edit or audition controls",async()=>{
  vi.spyOn(Element.prototype,"getBoundingClientRect").mockReturnValue(new DOMRect(0,0,100,20));
  const stale:IpaAnnotation={...note,id:"old",state:"needs_reanchor",trial_eligible:false,vowel:null,ipa:"ˈmuku"};
  const persisted=speechProject({settings:speechSettings({lang:"ru",engine:"drama3"}),
    chapters:[chapter("ch",[block(bid,{text,review:"approved",approved_take:2,active:2,takes:[take(2)]})])],
    ipa_annotations:{[bid]:{source:text,annotations:[stale]}},
  });
  const reply=(data:unknown,status=200)=>new Response(JSON.stringify(data),{status,headers:{"content-type":"application/json","x-project-rev":"53"}});
  const fetch=vi.fn(async (url:string,init?:RequestInit)=>{
    const path=new URL(url,"http://speech.test").pathname.replace(/^\/api(?=\/)/u,"");
    if(init?.method && init.method !== "GET") return reply({code:"unexpected_fixture_write"},409);
    if(path===apiPath) return reply(persisted);
    if(path===annotationPath) return reply({revision:53,source:text,annotations:[stale],capability:{status:"unsupported",manual_annotation:true}});
    if(path.startsWith("/jobs")) return reply({jobs:[],project_job:null});
    return reply({code:"unexpected_fixture_route"},404);
  });
  vi.stubGlobal("fetch",fetch);
  const host=document.body.appendChild(document.createElement("div")), root=createRoot(host);
  try{
    await act_(()=>root.render(h(ProjectEditor,{pid,onBack:vi.fn()})));
    const row=host.querySelector<HTMLElement>(`#block-${bid}`)!;
    await act_(()=>named(row,"speech.blockPanel").click());
    const entry=button(host,"speech.deliveryMenu");
    expect(entry.disabled).toBe(false);
    await act_(()=>entry.click());
    const modal=host.querySelector<HTMLElement>('[role="dialog"][aria-modal="true"]')!;
    expect(modal.querySelector<HTMLTextAreaElement>("#delivery-words")?.readOnly).toBe(true);
    expect(modal.querySelector('[data-mcp-private] ul')?.textContent).toContain(stale.ipa);
    for (const key of ["ipaLayer.insert","ipaSuggest.title","ipaLayer.reanchor","ipaLayer.remove","ipaLayer.trial"])
      expect(button(modal,key)).toBeUndefined();
    expect(readPage()).not.toContain(stale.ipa);
    await act_(()=>named(modal,"a11y.close").click());
    await act_(()=>row.dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true,button:2,clientX:40,clientY:40})));
    const menu=[...host.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]')].find(b=>b.textContent===i18n.t("speech.deliveryMenu"))!;
    expect(menu.disabled).toBe(false);
    await act_(()=>menu.click());
    expect(host.querySelector('[role="dialog"][aria-modal="true"] [data-mcp-private] ul')?.textContent).toContain(stale.ipa);
    expect(fetch.mock.calls.some(([,req])=>!!req?.method && req.method!=="GET")).toBe(false);
  }finally{await act_(()=>root.unmount());host.remove();}
});

it("uses a literal book boundary when the actual Pen textarea reports a CRLF-normalized split caret",async()=>{
  const src="🐻 Они купили муку.\r\nПотом вернули муку, и ушли.";
  const point=src.lastIndexOf(",")+1;
  const start=[...src.slice(0,src.lastIndexOf("муку"))].length;
  const mark:IpaAnnotation={...note,start,end:start+4};
  const persisted=speechProject({settings:speechSettings({lang:"ru",engine:"drama3"}),chapters:[chapter("ch",[block(bid,{text:src})])],
    ipa_annotations:{[bid]:{source:src,annotations:[mark]}},
  });
  const reply=(data:unknown,status=200)=>new Response(JSON.stringify(data),{status,headers:{"content-type":"application/json","x-project-rev":"72"}});
  vi.stubGlobal("fetch",vi.fn(async(url:string)=>{
    const path=new URL(url,"http://speech.test").pathname.replace(/^\/api(?=\/)/u,"");
    if(path===apiPath) return reply(persisted);
    if(path.startsWith("/jobs")) return reply({jobs:[],project_job:null});
    return reply({code:"unexpected_fixture_route"},404);
  }));
  const native=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.get!;
  vi.spyOn(HTMLTextAreaElement.prototype,"value","get").mockImplementation(function(this:HTMLTextAreaElement){return blockInputText(native.call(this));});
  const host=document.body.appendChild(document.createElement("div")), root=createRoot(host);
  try{
    await act_(()=>root.render(h(ProjectEditor,{pid,onBack:vi.fn()})));
    const row=host.querySelector<HTMLElement>(`#block-${bid}`)!;
    await act_(()=>named(row,"speech.blockPanel").click());
    await act_(()=>named(row,"ipaLayer.editSource").click());
    const area=row.querySelector<HTMLTextAreaElement>("textarea[data-block-source]")!;
    expect(area.hidden).toBe(false);
    expect(area.value).toBe(blockInputText(src));
    await act_(()=>area.setSelectionRange(point-1,point-1));
    await act_(()=>button(host,"speech.split").click());
    expect([...host.querySelectorAll<HTMLTextAreaElement>("textarea[data-block-source]")].map(f=>f.value)).toEqual([
      blockInputText(src.slice(0,point)), "и ушли.",
    ]);
  }finally{await act_(()=>root.unmount());host.remove();}
});
