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

it("labels a Drama 3 fork reading as a draft and never selects or applies it by default",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const draft:IpaSuggestionPiece={...second,status:"profile_draft",ipa:"mʊˈku",vowel:1,origin:"alexeydott/uccharan/drama3-ru-draft-v1"};
  vi.spyOn(ipaApi,"suggest").mockResolvedValue(result(selection,[{...first,status:"preserved"},draft]));
  const m=await mount();
  try {
    await m.click("generate");
    expect(m.box.textContent).toContain("ipaSuggest.profileDraft");
    expect(m.box.querySelector<HTMLInputElement>("input[type=text]")?.value).toBe(draft.ipa);
    expect(button(m.box,"confirm")?.disabled).toBe(true);
    expect(m.confirm).not.toHaveBeenCalled();
    await toggle(m.box.querySelector<HTMLInputElement>("input[type=checkbox]")!);
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledExactlyOnceWith("b1",6,{op:"set_batch",marks:[{...second,ipa:draft.ipa}]});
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


it("shows anchored stress alternatives only as hints; an opt-in does not save or select a reading", async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(false);
  const choice:IpaSuggestionPiece={...second,status:"unsupported",stress_hint:{status:"alternatives",candidates:[
    {display:"му́ку",vowel:0,yo_vowels:[],sources:["ruaccent_homographs","uccharan_stress_ru"]},
    {display:"муку́",vowel:1,yo_vowels:[],sources:["ruaccent_homographs"]},
  ]}};
  const reply:Proposal={...result(selection,[{...first,status:"preserved"},choice]),stress_sources:[
    {id:"uccharan_stress_ru",status:"available"},{id:"ruaccent_homographs",status:"available"},{id:"ruaccent_yo_homographs",status:"unavailable"},
  ]};
  const ask=vi.spyOn(ipaApi,"suggest").mockResolvedValue(reply);
  const m=await mount([target],{...limits,local_stress_hints:true});
  try {
    const checkbox=()=>m.box.querySelector<HTMLInputElement>("input[data-person-only]")!;
    expect(checkbox().checked).toBe(false);
    await toggle(checkbox());
    expect(checkbox().checked).toBe(false);
    vi.spyOn(person,"byPerson").mockReturnValue(true);
    await toggle(checkbox());
    expect(checkbox().checked).toBe(true);
    await m.click("generate");
    expect(ask.mock.calls[0][6]).toBe(true);
    expect(m.box.textContent).toContain("ipaSuggest.stressAlternatives");
    expect(m.box.textContent).toContain("му́ку");
    expect(m.box.textContent).toContain("муку́");
    expect(m.box.textContent).toContain("ipaSuggest.stressUnavailable");
    expect(m.box.querySelector("input[type=text]")).toBeNull();
    expect(m.box.querySelector("select")).toBeNull();
    expect(button(m.box,"confirm")?.disabled).toBe(true);
    expect(m.confirm).not.toHaveBeenCalled();
    expect(JSON.stringify(readPage())).not.toContain("муку́");
    await toggle(checkbox());
    expect(m.box.textContent).not.toContain("муку́");
    await toggle(checkbox());
    expect(m.box.textContent).toContain("муку́"); // turning the option back on restores the unsubmitted review
    expect(ask).toHaveBeenCalledTimes(1);
    await toggle(checkbox());
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.[6]).toBe(false);
    expect(m.confirm).not.toHaveBeenCalled();
  } finally {await m.close();}
});

it("refuses a hint with vowel ordinals outside the exact graphemes or on protected markup",()=>{
  const bad = {...candidate, stress_hint:{status:"proposed",candidates:[
    {display:"му́ку",vowel:2,yo_vowels:[],sources:["uccharan_stress_ru"]},
  ]}} satisfies IpaSuggestionPiece;
  expect(validateIpaSuggestions(result(second,[bad]),source,second,6)).toBe(false);
  const manual = {...first,status:"preserved",stress_hint:{status:"manual",written_vowels:[0],yo_vowels:[],chosen_vowel:null}} satisfies IpaSuggestionPiece;
  expect(validateIpaSuggestions(result(first,[manual]),source,first,6)).toBe(false);
});

it("only the author's explicit approval can include local stress hints in the agent response",async()=>{
  const allow=vi.spyOn(ipaApi,"allow").mockResolvedValue({approved:true});
  vi.spyOn(ipaApi,"pending").mockResolvedValue({requests:[{public_id:"hints-offer",display_code:"aabbaabb",state:"pending"}]});
  vi.spyOn(ipaApi,"revoke").mockResolvedValue({revoked:true});
  const host=document.body.appendChild(document.createElement("div"));
  const root=createRoot(host);
  try {
    await act_(()=>root.render(h(IpaSuggestionAccess,{pid:"book",bid:"b1",revision:6,selection:second,isCurrent:()=>true,withStress:true})));
    expect(host.textContent).toContain("ipaSuggest.stressAgentScope");
    const trusted=vi.spyOn(person,"byPerson").mockReturnValue(true);
    await act_(()=>button(host,"agentFind")?.click());
    const permit=[...host.querySelectorAll<HTMLButtonElement>("button")].find(b=>b.textContent?.includes("aabbaabb"))!;
    trusted.mockReturnValue(false);
    await act_(()=>permit.click());
    expect(allow).not.toHaveBeenCalled();
    trusted.mockReturnValue(true);
    await act_(()=>permit.click());
    expect(allow).toHaveBeenCalledExactlyOnceWith("book","b1",6,second,"hints-offer",true);
  } finally {await act_(()=>root.unmount());host.remove();}
});

it("retains edited IPA, checked notes and exact vowel decisions when regenerating only the dictionary evidence",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,rev,_sel,_signal,choices,withStress)=>({
    ...reviewWords(rev,choices),stress_sources:[{id:"uccharan_stress_ru",status:withStress ? "available" : "not_requested"}],
  }));
  const m=await mount([ambiguousTarget],{...limits,local_stress_hints:true});
  try {
    await m.click("generate");
    await select(reviewRows(m.box)[1].querySelector("select")!,"0");
    await m.click("recheck");
    await set(reviewField(m.box,0)!,"ˈtʲɵpɫɨj");
    await toggle(reviewCheck(m.box,0)!);
    await toggle(reviewCheck(m.box,1)!);
    await select(reviewRows(m.box)[2].querySelector("select")!,"1"); // not yet committed to a recheck
    await toggle(m.box.querySelector<HTMLInputElement>("input[data-person-only]")!);
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.slice(5)).toEqual([[{...firstCastle,vowel:0}],true]);
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵpɫɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(true);
    expect(reviewField(m.box,1)?.value).toBe("ˈzamək");
    expect(reviewCheck(m.box,1)?.checked).toBe(true);
    expect(reviewRows(m.box)[2].querySelector("select")?.value).toBe("1");
    expect(button(m.box,"confirm")?.disabled).toBe(true);
    await toggle(m.box.querySelector<HTMLInputElement>("input[data-person-only]")!);
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.slice(5)).toEqual([[{...firstCastle,vowel:0}],false]);
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵpɫɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(true);
    expect(reviewCheck(m.box,1)?.checked).toBe(true);
    expect(reviewRows(m.box)[2].querySelector("select")?.value).toBe("1");
    await m.click("recheck");
    expect(ask.mock.calls.at(-1)?.[5]).toEqual([{...firstCastle,vowel:0},{...secondCastle,vowel:1}]);
    await m.click("confirm");
    expect(m.confirm).toHaveBeenCalledExactlyOnceWith("stress",6,{op:"set_batch",marks:[
      {...warm,ipa:"ˈtʲɵpɫɨj"},{...firstCastle,ipa:"ˈzamək"},
    ]});
  } finally {await m.close();}
});

it("discards a changed base reading and never reuses author choices at another revision",async()=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,rev,_sel,_signal,choices,withStress)=>
    reviewWords(rev,choices,withStress)
  );
  const m=await mount([ambiguousTarget],{...limits,local_stress_hints:true});
  try {
    await m.click("generate");
    await set(reviewField(m.box,0)!,"ˈtʲɵpɫəj");
    await toggle(reviewCheck(m.box,0)!);
    await toggle(m.box.querySelector<HTMLInputElement>("input[data-person-only]")!);
    await m.click("generate");
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵpɫɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(false);
    expect(m.box.textContent).toContain("ipaSuggest.recheckChanged");
    await select(reviewRows(m.box)[1].querySelector("select")!,"1");
    await m.click("recheck");
    expect(ask.mock.calls.at(-1)?.[5]).toEqual([{...firstCastle,vowel:1}]);
    await toggle(reviewCheck(m.box,1)!);
    await m.draw(7);
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.[5]).toBeUndefined();
    expect(reviewRows(m.box)[1].querySelector("select")?.value).toBe("");
    expect(reviewCheck(m.box,1)).toBeNull();
    expect(m.confirm).not.toHaveBeenCalled();
  } finally {await m.close();}
});
it.each([false,true])("ordinary Generate resets the trial at the same dictionary mode (%s)",async(withStress)=>{
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const ask=vi.spyOn(ipaApi,"suggest").mockImplementation(async(_pid,_bid,rev,_sel,_signal,choices)=>reviewWords(rev,choices));
  const m=await mount([ambiguousTarget],{...limits,local_stress_hints:true});
  try {
    if (withStress) await toggle(m.box.querySelector<HTMLInputElement>("input[data-person-only]")!);
    await m.click("generate");
    await select(reviewRows(m.box)[1].querySelector("select")!,"0");
    await m.click("recheck");
    await set(reviewField(m.box,0)!,"ˈtʲɵpɫəj");
    await toggle(reviewCheck(m.box,0)!);
    await toggle(reviewCheck(m.box,1)!);
    expect(reviewRows(m.box)[1].querySelector("select")).toBeNull();
    await m.click("generate");
    expect(ask.mock.calls.at(-1)?.slice(5)).toEqual([undefined,withStress]);
    expect(reviewField(m.box,0)?.value).toBe("ˈtʲɵplɨj");
    expect(reviewCheck(m.box,0)?.checked).toBe(false);
    const reopened=reviewRows(m.box)[1].querySelector("select")!;
    expect(reopened.value).toBe("");
    await select(reopened,"1");
    await m.click("recheck");
    expect(ask.mock.calls.at(-1)?.[5]).toEqual([{...firstCastle,vowel:1}]);
    expect(m.confirm).not.toHaveBeenCalled();
  } finally {await m.close();}
});
