import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { createHash } from "node:crypto";
import i18n from "../src/lib/i18n";
import { afterEach, expect, it, vi } from "vitest";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { ActingContext, type ActingScope } from "../src/lib/performance/editor";
import { actingTransport } from "../src/lib/performance/transport";
import { makeReferenceReview, reviewedReferenceCard, type ReferenceWitness } from "../src/lib/performance/referenceReview";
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
const proof = "a".repeat(64);
const witness: ReferenceWitness = {
  proof,audioRevision:"a1",voice:voice.name,language:"en",transcript:"Exact text.",audio:new Blob(["synthetic"],{type:"audio/wav"}),
};
const line=block("b","Target.");
const noop=()=>{};
function setup(enabled: boolean) {
  const box=document.createElement("div"), root=createRoot(box);
  const scope: ActingScope={key:"b",revision:4,referenceReviewEnabled:enabled,styles:[],source:"library",reviewReference:vi.fn(async () => witness),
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
  vi.spyOn(URL,"createObjectURL").mockReturnValue("blob:verified-reference");
  vi.spyOn(URL,"revokeObjectURL").mockImplementation(() => {});
  try {
    await m.draw();
    const choose=()=>act_(() => {m.picker()!.value="in_context";m.picker()!.dispatchEvent(new Event("change",{bubbles:true}));});
    const preview=()=>[...m.box.querySelectorAll("button")].find(b => b.textContent === "styleEditor.preview")!;
    expect(m.picker()?.value).toBe("auto");
    expect(m.box.querySelector("audio")).toBeNull();
    await choose();
    expect(m.box.querySelector("audio")).toBeNull();
    expect(m.scope.reviewReference).not.toHaveBeenCalled();
    const open = [...m.box.querySelectorAll("button")].find(b => b.textContent === "actingReference.open")!;
    trusted=false; await act_(() => open.click());
    expect(m.scope.reviewReference).not.toHaveBeenCalled();
    trusted=true; await act_(() => open.click());
    expect(m.scope.reviewReference).toHaveBeenCalledExactlyOnceWith("in_context",expect.objectContaining({voice:"trusted",audioRevision:"a1",transcript:"Exact text."}),expect.any(AbortSignal));
    expect(m.box.querySelector("blockquote")?.textContent).toBe("Exact text.");
    const audio=m.box.querySelector("audio")!;
    expect(audio.getAttribute("src")).toBe("blob:verified-reference");
    expect(m.box.innerHTML).not.toContain(proof);
    expect(audio.autoplay).toBe(false);
    expect(preview().disabled).toBe(true);
    const consent=m.box.querySelector<HTMLInputElement>("[data-person-only][type=checkbox]")!;
    expect(consent.disabled).toBe(true);
    const fire = (name:string) => audio.dispatchEvent(new Event(name,{bubbles:true}));
    Object.defineProperties(audio,{
      duration:{value:5}, currentTime:{value:0,writable:true},
      played:{value:{length:1,start:()=>0,end:()=>5}},
    });
    await act_(() => {fire("play");audio.currentTime=5;fire("seeking");fire("ended");});
    expect(consent.disabled).toBe(true);
    await act_(() => {audio.currentTime=0;fire("seeking");fire("play");audio.currentTime=5;fire("ended");});
    expect(consent.disabled).toBe(false);
    expect(preview().disabled).toBe(true);
    trusted=false;
    await act_(() => consent.click());
    expect(preview().disabled).toBe(true);
    trusted=true;
    await act_(() => consent.click());
    await act_(() => preview().click());
    const ref={reference_mode:"in_context",reference_review:{
      audioRevision:"a1",proof,transcriptDigest:createHash("sha256").update("Exact text.").digest("hex"),consent:true,
    }};
    expect(m.scope.preview).toHaveBeenCalledExactlyOnceWith(expect.anything(),expect.any(AbortSignal),undefined,undefined,ref);
    expect(m.box.textContent).toContain("stale verified reference");
    expect(preview().disabled).toBe(true);
    expect(m.scope.apply).not.toHaveBeenCalled();
    expect(m.scope.audition).not.toHaveBeenCalled();
    await m.draw({...voice,audio_revision:"a2"});
    expect(m.picker()?.value).toBe("auto");
    await choose();
    expect(m.box.querySelector("audio")).toBeNull();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:verified-reference");
    expect(preview().disabled).toBe(true);
  } finally {await m.close();}
});

it("sends a vector review without transcript or language, and prevents saving an explicit audition plan", async () => {
  const ref=await makeReferenceReview("x_vector_only",{...witness,transcript:undefined});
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
    reference_mode:"x_vector_only",reference_review:{audioRevision:"a1",proof,consent:true},
  });
  expect(result.canApply).toBe(false);
  await expect(enabled.apply("p1",[],signal)).rejects.toThrow();
  expect(send).toHaveBeenCalledOnce();
});

it("fails closed with the localized reference-text error when an in-context transcript is missing", async () => {
  const card = {...witness,transcript:undefined};
  await expect(makeReferenceReview("in_context",card)).rejects.toThrow(i18n.t("voices.transcriptNone"));
  await expect(makeReferenceReview("x_vector_only",card)).resolves.toEqual({
    reference_mode:"x_vector_only",reference_review:{audioRevision:"a1",proof,consent:true},
  });
});

it("requests the verified WAV with the same editor capability, block, mode and proof", async () => {
  const {audio: _audio,...meta}=witness;
  void _audio;
  const send=vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(Response.json(meta))
    .mockResolvedValueOnce(new Response(witness.audio,{headers:{"Content-Type":"audio/wav"}}));
  const scope=actingTransport.bind({pid:"p",nonce:"owned",editor:"e",revision:4},
    "b",{key:"b",source:"library",referenceReviewEnabled:true},[],noop,noop,false);
  const loaded=await scope.reviewReference!("in_context",meta,new AbortController().signal);
  expect(loaded).toMatchObject(meta);
  expect(loaded.audio.type).toBe("audio/wav");
  expect(send).toHaveBeenCalledTimes(2);
  const [first,second]=send.mock.calls;
  expect(String(first[0])).toMatch(/\/performance\/reference\/review$/);
  expect(String(second[0])).toMatch(/\/performance\/reference\/audio$/);
  const body=(call:typeof first) => JSON.parse(String(call[1]?.body));
  expect(body(first)).toMatchObject({block:"b",expected_revision:4,reference_mode:"in_context"});
  expect(body(second)).toMatchObject({block:"b",expected_revision:4,reference_mode:"in_context",proof});
  expect(new Headers(second[1]?.headers).get("x-acting-nonce")).toBe("owned");
  send.mockResolvedValueOnce(Response.json({...meta,audioRevision:"changed"}));
  await expect(scope.reviewReference!("in_context",meta,new AbortController().signal)).rejects.toThrow();
  expect(send).toHaveBeenCalledTimes(3);
  expect(String(send.mock.calls[2][0]).endsWith("/performance/reference/review")).toBe(true);
});
