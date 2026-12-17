import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { ActingContext } from "../src/lib/performance/editor";
import { useActingSession } from "../src/lib/performance/session";
import { actingTransport, type ActingTransport } from "../src/lib/performance/transport";
import { act_ } from "./support/mount";
import { block, chapter, speechProject } from "./support/factories";

let trusted = true;
vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string) => key, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => trusted,
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
afterEach(() => {vi.restoreAllMocks(); trusted = true;});

const source = "他答道：明天回来。";
const selected = "Он ответил：明天回来。";
const token = "0123456789abcdef0123456789abcdef";
const undoToken = "1123456789abcdef0123456789abcdef";

async function mounted({enabled = true, protectedBlock = false, proposal = false} = {}) {
  let nonce = "owned";
  let expectedRevision = 4;
  let corruptedPreview = false;
  let pending = false;
  let failApply = false;
  const refresh = vi.fn();
  const onLegacyApply = vi.fn();
  const base = block("b", source);
  const line = protectedBlock ? {...base, review:"approved" as const} : base;
  const project = speechProject({chapters:[chapter("c",[line])]});
  const read = vi.fn<ActingTransport["read"]>(async () => ({nonce,revision:expectedRevision,styles:[],blocks:{
    b:{key:"b",source:"library",readingEnabled:enabled},
  }}));
  const transport: ActingTransport = {...actingTransport, read, close:vi.fn(async () => {})};
  const calls: {path:string;data:Record<string,unknown>;nonce:string | null;method?:string}[] = [];
  vi.spyOn(globalThis,"fetch").mockImplementation(async (url,init) => {
    const data = JSON.parse(String(init?.body)) as Record<string,unknown>;
    const path = new URL(String(url)).pathname;
    calls.push({path, data, nonce:new Headers(init?.headers).get("x-acting-nonce"),method:init?.method});
    const result = (value:unknown,status=200) => Object.defineProperty(Response.json(value,{status}), "url", {value:String(url)});
    const view = {block:"b",sourceText:source,sourceLanguage:"zh-Hans",selectedText:source,profile:null,
      profileSource:"inherited",effectiveLanguage:"zh",engineCode:null,segments:[],
      annotationOnly:false,translationConfirmed:false};
    if (path.endsWith("/reading/view")) return result(view);
    if (path.endsWith("/reading/preview")) {
      const mixed = Array.isArray(data.segments) && data.segments.length > 0;
      if (mixed && !data.annotation_only) return result({error:"mixed_language_unsupported"},422);
      return result({...view, selectedText:corruptedPreview ? "changed" : data.text, profile:data.profile, profileSource:"explicit",
        effectiveLanguage:data.profile === "ru@1" ? "ru" : "zh", engineCode:data.annotation_only ? null : "zh",
        translationConfirmed:data.translation_confirmed, annotationOnly:data.annotation_only, segments:data.segments,
        ...(mixed && data.annotation_only ? {adapterReason:"mixed_language_unsupported"} : {}), plan_id:token});
    }
    if (path.endsWith("/reading/apply")) return failApply ? result({error:"conflict"},409) : result({revision:5,undo_id:undoToken});
    if (path.endsWith("/reading/undo")) return result({revision:6});
    throw new Error("Unexpected request");
  });
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  function Pane({revision}:{revision:number}) {
    const acting = useActingSession({pid:"book",project,revision,disabled:false,isPending:() => pending,refresh},transport);
    return h(ActingContext.Provider,{value:acting.value}, h(DeliveryDialog,{
      proposal:proposal ? {pane:"delivery",section:"reading",bid:"b"} : undefined,
      pid:"book",block:line,voice:null,number:1,engine:"higgs",onClose:vi.fn(),onCompare:vi.fn(),onApply:onLegacyApply,
    }));
  }
  async function render(revision:number, owner = "owned") {
    expectedRevision = revision;
    nonce = owner;
    await act_(() => root.render(h(Pane,{revision})));
  }
  const button = (label:string) => [...box.querySelectorAll("button")].find(b => b.textContent === "readingEditor."+label);
  const click = (label:string) => act_(() => button(label)?.click());
  const panel = () => box.querySelector('section[aria-label="readingEditor.title"]');
  const select = (i:number, value:string) => act_(() => {
    const el = panel()!.querySelectorAll<HTMLSelectElement>("select")[i];
    el.value = value;
    el.dispatchEvent(new Event("change",{bubbles:true}));
  });
  const textBox = () => panel()!.querySelectorAll<HTMLTextAreaElement>("textarea")[1];
  const type = (value:string) => act_(() => {
    const target = textBox();
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.set!.call(target,value);
    target.dispatchEvent(new Event("input",{bubbles:true}));
  });
  const tick = (label:string) => act_(() => {
    const match = [...(panel()?.querySelectorAll<HTMLLabelElement>("label") ?? [])].find(l => l.textContent === "readingEditor."+label);
    match?.querySelector("input")?.click();
  });
  await render(4);
  return {box,calls,refresh,onLegacyApply,render,click,button,tick,panel,textBox,select,type,
    pending:(value:boolean) => {pending=value;},
    corrupt:() => {corruptedPreview=true;},
    rejectApply:() => {failApply=true;},
    close:async () => {await act_(() => root.unmount());box.remove();},
  };
}

it("does not probe legacy, protected or unattended Delivery panels", async () => {
  for (const flags of [{enabled:false},{protectedBlock:true},{}]) {
    const page = await mounted(flags);
    try {
      expect(!!page.panel()).toBe(!flags.protectedBlock && flags.enabled !== false);
      expect(page.calls).toEqual([]);
      trusted = false;
      await page.click("open");
      expect(page.calls).toEqual([]);
    } finally {trusted=true; await page.close();}
  }
});

it("focuses the Reading entry after an editor handoff without reading or writing anything until the human clicks", async () => {
  const page = await mounted({proposal:true});
  try {
    expect(document.activeElement).toBe(page.button("open"));
    expect(page.calls).toEqual([]);
    expect(page.panel()?.querySelector("textarea")).toBeNull();
    trusted = false;
    await page.click("open");
    expect(page.calls).toEqual([]);
    trusted = true;
    await page.click("open");
    expect(page.calls.map(c=>c.path)).toEqual(["/projects/book/performance/reading/view"]);
  } finally {trusted=true; await page.close();}
});

it("keeps the original unchanged, explicitly confirms alternate text, annotates unsupported ranges and undoes at the exact revision", async () => {
  const page = await mounted();
  try {
    await page.click("open");
    expect(page.panel()?.querySelector("textarea")?.value).toBe(source);
    expect(page.panel()?.querySelector("textarea")?.readOnly).toBe(true);
    expect(page.button("preview")?.disabled).toBe(true);
    expect(page.calls.at(-1)).toMatchObject({path:"/projects/book/performance/reading/view",method:"POST",
      nonce:"owned",data:{block:"b",expected_revision:4,request_id:expect.any(String)}});
    expect(page.panel()?.textContent).toContain("readingEditor.origin.inherited");
    await page.select(0,"ru@1");
    expect(page.panel()?.textContent).not.toContain("readingEditor.effectiveLanguage");
    expect(page.panel()?.textContent).toContain("readingEditor.sourceLanguage");
    await page.type(selected);
    expect(page.button("preview")?.disabled).toBe(true);
    await page.tick("confirmTranslation");
    expect(page.button("preview")?.disabled).toBe(false);
    await page.select(1,"zh@1");
    const start = selected.indexOf("明");
    page.textBox().setSelectionRange(start,start+4);
    await page.click("addRange");
    await page.click("preview");
    expect(page.calls.at(-1)?.data).toMatchObject({block:"b",expected_revision:4,text:selected,profile:"ru@1",
      translation_confirmed:true,annotation_only:false,segments:[{from:start,to:start+4,expected:"明天回来",profile:"zh@1"}]});
    expect(page.button("apply")).toBeUndefined();
    expect(page.panel()?.textContent).not.toContain("mixed_language_unsupported");
    await page.tick("annotationOnly");
    await page.click("preview");
    expect(page.panel()?.textContent).toContain("readingEditor.mixedUnsupported");
    expect(page.panel()?.textContent).toContain("readingEditor.origin.explicit");
    expect(page.calls.at(-1)?.data.annotation_only).toBe(true);
    await page.click("apply");
    expect(page.calls.at(-1)).toMatchObject({data:{block:"b",expected_revision:4,plan_id:token,confirmed:true}});
    expect(page.onLegacyApply).not.toHaveBeenCalled();
    expect(page.box.querySelector<HTMLTextAreaElement>("#delivery-words")?.value).toBe(source);
    expect(page.box.innerHTML).not.toContain(undoToken);
    expect(page.button("undo")?.disabled).toBe(true);
    await page.render(5);
    expect(page.button("undo")?.disabled).toBe(false);
    await page.click("undo");
    expect(page.calls.at(-1)).toMatchObject({data:{block:"b",expected_revision:5,undo_id:undoToken,confirmed:true}});
    expect(page.button("undo")).toBeUndefined();
    expect(page.refresh).toHaveBeenCalledTimes(2);
  } finally { await page.close(); }
});

it("invalidates preview on edited text, refuses mismatched response and does not use a reopened lease for Undo", async () => {
  const page = await mounted();
  try {
    await page.click("open");
    await page.select(0,"zh@1");
    await page.click("preview");
    expect(page.button("apply")).toBeDefined();
    await page.type(source+"。");
    expect(page.button("apply")).toBeUndefined();
    await page.click("useOriginal");
    await page.click("preview");
    await page.click("apply");
    await page.render(5,"new editor");
    expect(page.button("undo")?.disabled).toBe(true);
    expect(page.panel()?.textContent).toContain("readingEditor.undoStale");
    await page.click("open");
    await page.select(0,"zh@1");
    page.corrupt();
    await page.click("preview");
    expect(page.button("apply")).toBeUndefined();
    expect(page.calls.filter(row => row.path.endsWith("/apply"))).toHaveLength(1);
    expect(page.calls.filter(row => row.path.endsWith("/undo"))).toHaveLength(0);
  } finally { await page.close(); }
});

it("checks UTF-8 byte budget, clears ranges on editing, and reports an unconfirmed save without handing out Undo", async () => {
  const page = await mounted();
  try {
    await page.click("open");
    await page.select(0,"zh@1");
    await page.select(1,"zh@1");
    const start = source.indexOf("明");
    page.textBox().setSelectionRange(start,start+4);
    await page.click("addRange");
    await page.type("明".repeat(12_000));
    await page.tick("confirmTranslation");
    expect(page.button("preview")?.disabled).toBe(true);
    expect(page.panel()?.textContent).toContain("readingEditor.textLimit");
    expect(page.panel()?.querySelector("q")).toBeNull();
    await page.click("useOriginal");
    page.pending(true);
    await page.click("preview");
    expect(page.calls).toHaveLength(1);
    page.pending(false);
    await page.click("preview");
    page.rejectApply();
    await page.click("apply");
    expect(page.panel()?.textContent).toContain("readingEditor.unconfirmed");
    expect(page.button("undo")).toBeUndefined();
    expect(page.refresh).toHaveBeenCalledOnce();
  } finally { await page.close(); }
});
