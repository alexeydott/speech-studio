import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import IpaSuggestionAccess from "../src/components/speech/IpaSuggestionAccess";
import IpaSuggestions, { type IpaSuggestionTarget } from "../src/components/speech/IpaSuggestions";
import { ipaApi, ipaFullBlock, ipaSelectedRange, validateIpaSuggestions, type IpaAnnotation, type IpaProposalCapability,
  type IpaStressChoice, type IpaSuggestionPiece, type IpaSuggestions as Proposal } from "../src/lib/ipaAnnotations";
import * as person from "../src/lib/person";
import { readPage } from "../src/lib/mcpBridge";
import { act_ } from "./support/mount";

vi.mock("react-i18next",async original=>({
  ...await original<typeof import("react-i18next")>(),
  useTranslation:()=>({t:(key:string,values?:{code?:string})=>values?.code ? `${key} ${values.code}` : key}),
}));
afterEach(()=>vi.restoreAllMocks());

const limits:IpaProposalCapability={available:true,language:"ru",notation:"ipa",max_selection_bytes:16384,max_words:256,max_saved_per_block:16};
const source="🐻 муку и муку";
const selection=ipaFullBlock(source);
const first={start:2,end:6,source:"муку"};
const second={start:9,end:13,source:"муку"};
const note:IpaAnnotation={...first,id:"manual",ipa:"ˈmukʊ",vowel:0,language:"ru",notation:"ipa",trial_eligible:true,state:"current"};
const target:IpaSuggestionTarget={bid:"b1",n:1,source,selection,saved:{source,annotations:[note]}};
const candidate:IpaSuggestionPiece={...second,status:"lexical_option",ipa:"mʊˈku",vowel:1};
const result = (s=selection,pieces:IpaSuggestionPiece[]=[{...first,status:"preserved"},candidate]):Proposal => ({
  revision:6,start:s.start,end:s.end,language:"ru",notation:"ipa",status:"linguistic_only",provider:"test",pieces,
});

it("validates bound partial selections and rejects reordered, wrong or overlapping suggestion pieces",()=>{
  const cut=ipaSelectedRange(source,source,source.lastIndexOf("муку"),source.length)!;
  expect(cut).toEqual(second);
  const ok=result(cut,[candidate]);
  expect(validateIpaSuggestions(ok,source,cut,6)).toBe(true);
  expect(validateIpaSuggestions(ok,source,cut,7)).toBe(false);
  expect(validateIpaSuggestions({...ok,pieces:[{...candidate,source:"кот"}]},source,cut,6)).toBe(false);
  expect(validateIpaSuggestions({...ok,pieces:[candidate,candidate]},source,cut,6)).toBe(false);
});

function button(box:HTMLElement,key:string) {return Array.from(box.querySelectorAll("button")).find(el=>el.textContent === `ipaSuggest.${key}`);}
const toggle=(el:HTMLInputElement)=>act_(()=>el.click());
const set=(el:HTMLInputElement,value:string)=>act_(()=>{
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(el,value);
  el.dispatchEvent(new Event("input",{bubbles:true}));
});
const select=(el:HTMLSelectElement,value:string)=>act_(()=>{
  el.value=value;el.dispatchEvent(new Event("change",{bubbles:true}));
});

async function mount(targets:readonly IpaSuggestionTarget[]=[target], cap=limits) {
  const box=document.body.appendChild(document.createElement("div"));
  const root=createRoot(box);
  const confirm=vi.fn(async()=>undefined);
  const draw=(revision=6,isCurrent=()=>true)=>act_(()=>root.render(h(IpaSuggestions,{pid:"book",revision,limits:cap,targets,isCurrent,commitSelection:confirm})));
  await draw();
  return {box,confirm,draw,click:(key:string)=>act_(()=>button(box,key)?.click()),close:async()=>{await act_(()=>root.unmount());box.remove();}};
}

it("keeps the manual first occurrence, proposes only editable alternatives and confirms only selected notes",async()=>{
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValue(result());
  const m=await mount();
  try {
    await m.click("generate");
    expect(ask).not.toHaveBeenCalled(); // plain generic click cannot propose on someone's private selection
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await m.click("generate");
    expect(ask.mock.calls[0].slice(0,4)).toEqual(["book","b1",6,selection]);
    expect(m.box.textContent).toContain("ipaSuggest.linguistic");
    expect(m.box.textContent).toContain("ipaSuggest.preserved");
    expect(m.box.querySelectorAll("input[type=text]")).toHaveLength(1);
    expect(m.box.querySelector("ruby")).toBeNull();
    expect(m.confirm).not.toHaveBeenCalled();
    expect(button(m.box,"confirm")?.disabled).toBe(true);
    const checks=Array.from(m.box.querySelectorAll<HTMLInputElement>("input[type=checkbox]"));
    await set(m.box.querySelector<HTMLInputElement>("input[type=text]")!,"ˈmukʊ");
    await toggle(checks[0]); // select a suggestion explicitly
    await toggle(checks[1]); // opt in to showing the provisional line with notes over their words
    expect([...m.box.querySelectorAll("ruby")].map(el=>el.textContent)).toEqual(["муку","муку"]);
    expect(m.box.querySelector(".ipa-prose")?.textContent).toBe(source);
    expect(m.confirm).not.toHaveBeenCalled();
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledExactlyOnceWith("b1",6,{op:"set_batch",marks:[{...second,ipa:"ˈmukʊ"}]});
  }finally{await m.close();}
});

it("sends an explicit vowel decision back for the exact word, without trying to save an unknown reading",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValueOnce(result(selection,[{...second,status:"needs_stress",choices:[0,1]}])).mockResolvedValue(result());
  const m=await mount();
  try{
    await m.click("generate");
    expect(m.box.querySelector("input[type=text]")).toBeNull();
    const list=m.box.querySelector<HTMLSelectElement>("select")!;
    await select(list,"0");
    await m.click("recheck");
    expect(ask.mock.calls[1][5]).toEqual([{...second,vowel:0}]);
    expect(m.confirm).not.toHaveBeenCalled();
    expect(m.box.querySelector<HTMLInputElement>("input[type=text]")?.value).toBe("mʊˈku");
  }finally{await m.close();}
});

const ambiguous = "Тёплый замок и замок.";
const firstCastle = {start:7,end:12,source:"замок"};
const secondCastle = {start:15,end:20,source:"замок"};
const warm = {start:0,end:6,source:"Тёплый"};
const ambiguousTarget:IpaSuggestionTarget = {bid:"stress",n:1,source:ambiguous,selection:ipaFullBlock(ambiguous)};

/** Stateless fixture with repeated words: a decision not present in this request is unresolved again. */
function reviewWords(revision:number, choices:IpaStressChoice[] = [], changed=false):Proposal {
  const castle = (anchor:typeof firstCastle):IpaSuggestionPiece => {
    const choice = choices.find(c=>c.start === anchor.start && c.end === anchor.end && c.source === anchor.source);
    return choice ? {...anchor,status:"candidate",ipa:choice.vowel === 0 ? "ˈzamək" : "zɐˈmok",vowel:choice.vowel} :
      {...anchor,status:"needs_stress",choices:[0,1]};
  };
  return {...result(ambiguousTarget.selection),revision,pieces:[
    {...warm,status:"candidate",ipa:changed ? "ˈtʲɵpɫɨj" : "ˈtʲɵplɨj",vowel:0},castle(firstCastle),castle(secondCastle),
  ]};
}
const reviewRows = (box:HTMLElement) => [...box.querySelectorAll("ol li")];
const reviewField = (box:HTMLElement, i:number) => reviewRows(box)[i].querySelector<HTMLInputElement>('input[type="text"]');
const reviewCheck = (box:HTMLElement, i:number) => reviewRows(box)[i].querySelector<HTMLInputElement>('input[type="checkbox"]');

it("sends both explicit occurrence choices and retains the unchanged reviewed IPA after each stateless recheck",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,rev,_sel,_signal,choices)=>reviewWords(rev,choices));
  const m=await mount([ambiguousTarget]);
  try {
    await m.click("generate");
    await set(reviewField(m.box,0)!,"ˈtʲɵpɫɨj");
    await toggle(reviewCheck(m.box,0)!);
    await select(reviewRows(m.box)[1].querySelector("select")!,"0");
    await m.click("recheck");
    expect(reviewField(m.box,1)?.value).toBe("ˈzamək");
    await toggle(reviewCheck(m.box,1)!);
    await select(reviewRows(m.box)[2].querySelector("select")!,"1");
    await m.click("recheck");
    expect(ask.mock.calls.map(args=>args[5])).toEqual([
      undefined,[{...firstCastle,vowel:0}],[{...firstCastle,vowel:0},{...secondCastle,vowel:1}],
    ]);
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵpɫɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(true);
    expect(reviewField(m.box,1)?.value).toBe("ˈzamək");
    expect(reviewCheck(m.box,1)?.checked).toBe(true);
    expect(reviewField(m.box,2)?.value).toBe("zɐˈmok");
    expect(reviewCheck(m.box,2)?.checked).toBe(false);
    expect(m.confirm).not.toHaveBeenCalled();
    await m.draw(7);
    expect(button(m.box,"confirm")).toBeUndefined();
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.[5]).toBeUndefined();
    expect(reviewCheck(m.box,0)?.checked).toBe(false);
  } finally {await m.close();}
});

it("requires reconfirmation for a changed reading and never drops earlier vowel choices to fit the backend cap",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,rev,_sel,_signal,choices)=>reviewWords(rev,choices,!!choices?.length));
  const m=await mount([ambiguousTarget],{...limits,max_saved_per_block:1});
  try {
    await m.click("generate");
    await set(reviewField(m.box,0)!,"ˈtʲɵpləj");
    await toggle(reviewCheck(m.box,0)!);
    await select(reviewRows(m.box)[1].querySelector("select")!,"0");
    await m.click("recheck");
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵpɫɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(false);
    expect(m.box.textContent).toContain("ipaSuggest.recheckChanged");
    await select(reviewRows(m.box)[2].querySelector("select")!,"1");
    expect(m.box.textContent).toContain("ipaSuggest.choiceLimit");
    expect(button(m.box,"recheck")?.disabled).toBe(true);
    await m.click("recheck");
    expect(ask).toHaveBeenCalledTimes(2);
    expect(reviewField(m.box,1)?.value).toBe("ˈzamək");
    expect(m.confirm).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("does not report zero writes or retry automatically after the save acknowledgement is lost",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"suggest").mockResolvedValue(result());
  const m=await mount();
  m.confirm.mockRejectedValueOnce(new Error("lost write reply"));
  try {
    await m.click("generate");
    await toggle(reviewCheck(m.box,1)!);
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledOnce();
    expect(m.box.textContent).toContain("ipaSuggest.saveUnknown");
    expect(m.box.textContent).not.toContain("ipaSuggest.saveFailed");
    await m.draw(7);
    expect(button(m.box,"confirm")).toBeUndefined();
    expect(m.confirm).toHaveBeenCalledOnce();
  } finally {await m.close();}
});

it("resolves a shown conflict by explicit choice, not by an endless recheck or a hidden overwrite",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValue(result(selection,[{...second,status:"conflict",options:[
    {vowel:0,ipa:"ˈmukʊ",origin:"written_acute"},{vowel:1,ipa:"mʊˈku",origin:"author_choice"},
  ]}]));
  const m=await mount();
  try{
    await m.click("generate");
    await select(m.box.querySelector<HTMLSelectElement>("select")!,"1");
    const field=m.box.querySelector<HTMLInputElement>("input[type=text]")!;
    expect(field.value).toBe("mʊˈku");
    expect(ask).toHaveBeenCalledOnce();
    expect(m.confirm).not.toHaveBeenCalled();
    await toggle(m.box.querySelector<HTMLInputElement>("input[type=checkbox]")!);
    await set(field,"");
    expect(button(m.box,"confirm")?.disabled).toBe(true);
    await set(field,"mʊˈku");
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledExactlyOnceWith("b1",6,{op:"set_batch",marks:[{...second,ipa:"mʊˈku"}]});
    expect(ask).toHaveBeenCalledOnce();
  }finally{await m.close();}
});

it("one project request previews selected blocks in order, but confirmation stays one block and stale previews cannot write",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValue(result());
  const m=await mount([target,{...target,bid:"b2",n:2}]);
  try{
    await m.click("generate");
    expect(ask.mock.calls.map(([id,bid,rev])=>[id,bid,rev])).toEqual([["book","b1",6],["book","b2",6]]);
    const first=m.box.querySelector<HTMLInputElement>("input[type=text]")!;
    await set(first,"ˈmukʊ");
    const which=m.box.querySelector<HTMLSelectElement>("select")!;
    await select(which,"b2");
    expect(m.box.querySelector<HTMLInputElement>("input[type=text]")?.value).toBe("mʊˈku");
    await select(which,"b1");
    expect(m.box.querySelector<HTMLInputElement>("input[type=text]")?.value).toBe("ˈmukʊ");
    await toggle(m.box.querySelector<HTMLInputElement>("input[type=checkbox]")!);
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledExactlyOnceWith("b1",6,{op:"set_batch",marks:[{...second,ipa:"ˈmukʊ"}]});
    await m.draw(7);
    expect(m.box.textContent).toContain("ipaSuggest.stale");
    expect(button(m.box,"confirm")).toBeUndefined();
    expect(m.confirm).toHaveBeenCalledOnce();
  }finally{await m.close();}
});

it("does not send oversized selections or make suggestions attach if trusted server bounds disagree",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValue(result(selection,[{...candidate,start:10,end:14}]));
  const small=await mount([target],{...limits,max_selection_bytes:2});
  try{await small.click("generate");expect(ask).not.toHaveBeenCalled();expect(small.box.textContent).toContain("ipaSuggest.limit");}
  finally{await small.close();}
  const m=await mount();
  try{await m.click("generate");expect(m.box.textContent).toContain("ipaSuggest.stale");expect(m.confirm).not.toHaveBeenCalled();}
  finally{await m.close();}
});

it("only a trusted exact request can be granted, and a lost grant acknowledgement still revokes",async()=>{
  const pending=vi.spyOn(ipaApi,"pending").mockResolvedValue({requests:[{public_id:"author-id",display_code:"ee445566",state:"pending"}]});
  const allow=vi.spyOn(ipaApi,"allow").mockRejectedValue(new Error("lost receipt"));
  const revoke=vi.spyOn(ipaApi,"revoke").mockResolvedValue({revoked:true});
  const box=document.body.appendChild(document.createElement("div")), root=createRoot(box);
  try{
    await act_(()=>root.render(h(IpaSuggestionAccess,{pid:"book",bid:"b1",revision:6,selection:second,isCurrent:()=>true})));
    await act_(()=>button(box,"agentFind")!.click());
    expect(pending).not.toHaveBeenCalled();
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await act_(()=>button(box,"agentFind")!.click());
    expect(pending.mock.calls[0].slice(0,4)).toEqual(["book","b1",6,second]);
    const approve=[...box.querySelectorAll("button")].find(b=>b.textContent?.endsWith("ee445566"))!;
    expect(approve.hasAttribute("data-person-only")).toBe(true);
    expect(readPage()).not.toContain("ee445566");
    expect(box.textContent).not.toContain("author-id");
    await act_(()=>approve.click());
    expect(allow).toHaveBeenCalledExactlyOnceWith("book","b1",6,second,"author-id");
    expect(revoke).toHaveBeenCalledExactlyOnceWith("book","b1",6,second,"author-id");
    expect(box.textContent).toContain("ipaSuggest.agentAllowFailed");
  }finally{await act_(()=>root.unmount());box.remove();}
});

it("recovers an approved request owned by this window without another grant and revokes on leaving",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  vi.spyOn(ipaApi,"pending").mockResolvedValue({requests:[{public_id:"one",display_code:"2c445566",state:"approved"}]});
  const allow=vi.spyOn(ipaApi,"allow");
  const revoke=vi.spyOn(ipaApi,"revoke").mockResolvedValue({revoked:true});
  const box=document.body.appendChild(document.createElement("div")), root=createRoot(box);
  try{
    await act_(()=>root.render(h(IpaSuggestionAccess,{pid:"book",bid:"b1",revision:6,selection:second,isCurrent:()=>true})));
    await act_(()=>button(box,"agentFind")!.click());
    expect(box.textContent).toContain("ipaSuggest.agentAllowed");
    expect(allow).not.toHaveBeenCalled();
  }finally{await act_(()=>root.unmount());box.remove();}
  expect(revoke).toHaveBeenCalledExactlyOnceWith("book","b1",6,second,"one");
});
