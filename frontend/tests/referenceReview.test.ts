import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { createHash } from "node:crypto";
import i18n from "../src/lib/i18n";
import { afterEach, expect, it, vi } from "vitest";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { ActingContext, type ActingScope } from "../src/lib/performance/editor";
import { actingTransport } from "../src/lib/performance/transport";
import { makeReferenceReview, reviewedReferenceCard } from "../src/lib/performance/referenceReview";
import type { VoiceEntry } from "../src/lib/api";
import type { EngineCaps } from "../src/lib/speech";
import { act_ } from "./support/mount";
import { block } from "./support/factories";

const engine = {id:"qwen3-tts",clone:"custom",unavailable:null,presets:[],tags:[],sentence_tags:[],glued_tags:[]} as unknown as EngineCaps;
let activeEngine = engine;
let trusted = true;
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [activeEngine],
}));
vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(), useTranslation: () => ({t:(key:string) => key,i18n:{language:"en"}}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => trusted,
}));
afterEach(() => {vi.restoreAllMocks();activeEngine=engine;trusted=true;});

const voice: VoiceEntry = {
  name:"trusted", audio:"wav", size:1024, audio_revision:"a1", transcript:" Exact text. \n", photo:null, original:false,
  card:{ gender:"",age:"",lang:"en",tags:[],source:"test",consent:"permitted",favorite:false,kind:"clone",
    transcript_auto:false,cleaned:false,variant_of:"",variant:"",license:"test",rotate:false },
};
const line=block("b","Target.");
const noop=()=>{};
function setup(enabled: boolean) {
  const box=document.createElement("div"), root=createRoot(box);
  const scope: ActingScope={key:"b",revision:4,referenceReviewEnabled:enabled,styles:[],source:"library",
    analyze:vi.fn(),preview:vi.fn(async () => {throw Error("stale verified reference");}),apply:vi.fn(),audition:vi.fn()};
  const draw=(v=voice,continuation=false,s=scope)=>act_(() => root.render(h(ActingContext.Provider,{value:{pid:"p",blocks:new Map([["b",s]])}},
    h(DeliveryDialog,{pid:"p",initialActingPane:"style",block:line,voice:v.name,voiceEntry:v,continuation,
      engine:activeEngine.id,number:1,onCompare:noop,onApply:noop,onClose:noop}))));
  const picker=()=>[...box.querySelectorAll("select")].find(select => !!select.querySelector('option[value="x_vector_only"]'));
  const close=()=>act_(() => root.unmount());
  return {box,scope,draw,picker,close};
}

it("keeps old backends, incompatible engines, unknown cards and continuation on automatic", async () => {
  const m=setup(false);
  try {
    await m.draw();
    expect(m.picker()).toBeUndefined();
    await m.draw({...voice,card:{...voice.card,consent:""}},false,{...m.scope,referenceReviewEnabled:true});
    expect(m.picker()).toBeUndefined();
    await m.draw(voice,true,{...m.scope,referenceReviewEnabled:true});
    expect(m.picker()).toBeUndefined();
    expect(m.scope.preview).not.toHaveBeenCalled();
  } finally {await m.close();}
  expect(reviewedReferenceCard(voice,{...engine,id:"higgs"})).toBeUndefined();
  expect(reviewedReferenceCard({...voice,audio:"mp3"},engine)).toBeUndefined();
  expect(reviewedReferenceCard({...voice,audio:"trusted.wav"},engine)).toBeUndefined();
  expect(reviewedReferenceCard({...voice,audio:"WAV"},engine)?.revision).toBe("a1");
  expect(reviewedReferenceCard({...voice,card:{...voice.card,rotate:true}},engine)).toBeUndefined();
  expect(reviewedReferenceCard({...voice,card:{...voice.card,kind:"preset"}},engine)).toBeUndefined();
  expect(reviewedReferenceCard({...voice,card:{...voice.card,lang:"unknown"}},engine)).toBeUndefined();
});

it("requires the displayed whole clip and text confirmation and resets on changed committed revision", async () => {
  const m=setup(true);
  try {
    await m.draw();
    const choose=()=>act_(() => {m.picker()!.value="in_context";m.picker()!.dispatchEvent(new Event("change",{bubbles:true}));});
    const preview=()=>[...m.box.querySelectorAll("button")].find(b => b.textContent === "styleEditor.preview")!;
    expect(m.picker()?.value).toBe("auto");
    expect(m.box.querySelector("audio")).toBeNull();
    await choose();
    expect(m.box.querySelector("blockquote")?.textContent).toBe("Exact text.");
    const audio=m.box.querySelector("audio")!;
    expect(audio.getAttribute("src")).toContain("rev=a1");
    expect(audio.autoplay).toBe(false);
    expect(preview().disabled).toBe(true);
    const consent=m.box.querySelector<HTMLInputElement>("[data-person-only][type=checkbox]")!;
    expect(consent.disabled).toBe(true);
    await act_(() => audio.dispatchEvent(new Event("ended",{bubbles:true})));
    expect(preview().disabled).toBe(true);
    trusted=false;
    await act_(() => consent.click());
    expect(preview().disabled).toBe(true);
    trusted=true;
    await act_(() => consent.click());
    await act_(() => preview().click());
    const ref={reference_mode:"in_context",reference_review:{
      audioRevision:"a1",transcriptDigest:createHash("sha256").update("Exact text.").digest("hex"),consent:true,
    }};
    expect(m.scope.preview).toHaveBeenCalledExactlyOnceWith(expect.anything(),expect.any(AbortSignal),undefined,undefined,ref);
    expect(m.box.textContent).toContain("stale verified reference");
    expect(preview().disabled).toBe(true);
    expect(m.scope.apply).not.toHaveBeenCalled();
    expect(m.scope.audition).not.toHaveBeenCalled();
    await m.draw({...voice,audio_revision:"a2"});
    expect(m.picker()?.value).toBe("auto");
    await choose();
    expect(m.box.querySelector("audio")?.getAttribute("src")).toContain("rev=a2");
    expect(preview().disabled).toBe(true);
  } finally {await m.close();}
});

it("sends a vector review without transcript or language, and prevents saving an explicit audition plan", async () => {
  const m=reviewedReferenceCard(voice,engine)!;
  const ref=await makeReferenceReview("x_vector_only",m);
  const send=vi.spyOn(globalThis,"fetch").mockResolvedValue(Response.json({
    plan:{id:"p1",snapshot:{referenceMode:"x_vector_only"}},affected:["b"],axes:[],blocked:[],canApply:true,canAudition:true,
  }));
  const old=actingTransport.bind({pid:"p",nonce:"n",editor:"e",revision:1},"b",{key:"b",source:"library"},[],noop,noop,false);
  const enabled=actingTransport.bind({pid:"p",nonce:"n",editor:"e",revision:1},"b",{key:"b",source:"library",referenceReviewEnabled:true},[],noop,noop,false);
  const edit={target:"block",mode:"inherit",unlink:false} as const;
  const signal=new AbortController().signal;
  await expect(old.preview(edit,signal,undefined,undefined,ref)).rejects.toThrow();
  expect(send).not.toHaveBeenCalled();
  const result=await enabled.preview(edit,signal,undefined,undefined,ref);
  expect(JSON.parse(String(send.mock.calls[0][1]?.body))).toEqual({
    request_id:expect.any(String),expected_revision:1,block:"b",edit,
    reference_mode:"x_vector_only",reference_review:{audioRevision:"a1",consent:true},
  });
  expect(result.canApply).toBe(false);
  await expect(enabled.apply("p1",[],signal)).rejects.toThrow();
  expect(send).toHaveBeenCalledOnce();
});

it("fails closed with the localized reference-text error when an in-context transcript is missing", async () => {
  const card = reviewedReferenceCard({...voice,transcript:null},engine)!;
  await expect(makeReferenceReview("in_context",card)).rejects.toThrow(i18n.t("voices.transcriptNone"));
  await expect(makeReferenceReview("x_vector_only",card)).resolves.toEqual({
    reference_mode:"x_vector_only",reference_review:{audioRevision:"a1",consent:true},
  });
});
