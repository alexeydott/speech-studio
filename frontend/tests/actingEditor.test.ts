import { createHash } from "node:crypto";
import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { ActingContext, type ActingScope, type StylePreview } from "../src/lib/performance/editor";
import { directorApi } from "../src/lib/directorReview";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import StyleEditor from "../src/components/performance/StyleEditor";
import DirectorCompare from "../src/components/speech/DirectorCompare";
import { act_ } from "./support/mount";
import { block, take } from "./support/factories";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string, opts?: { side?: string }) => opts?.side ? key + ":" + opts.side : key, i18n: { language: "en" } }),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));

const source = block("b", { text: "😀 Привет!", voice: "Anna", active: 1, takes: [take(1), take(2)],
  own_ref: { file: "private.wav", text: "secret", whole: true }, match_previous: true });
const plan = () => ({
  plan: { id: "p1", route: "tts_style", voiceId: "Anna", engine: "drama3", commands: ["calm"], constraints: [],
    losses: ["ranking only"], snapshot: { blockId: "b", projectId: "book", revision: 10, transition: { source: "own_ref" },
      languagePlan: { sourceLang: { effective: "zh" }, textLang: { effective: "ru" }, speechLang: { effective: "ru" }, segments: [] } } },
  affected: ["b","c"], axes: ["tempo"], blocked: [], canApply: true, canAudition: true,
} as unknown as StylePreview);
function scope(): ActingScope {
  return { key: "10", revision: 10, source: "match_previous", previous: { block: "a", take: 7 },
    styles: [{ id: "calm", rev: 3, sampleLang: "de", name: "quiet", purpose: "style", analyzerVersion: "v1", features: {} }],
    effectiveStyle: "calm@3", analyze: vi.fn(), preview: vi.fn(async () => plan()),
    apply: vi.fn(async () => undefined), audition: vi.fn(async () => 2) };
}

const cleanup: (() => Promise<void>)[] = [];
afterEach(async () => { for (const close of cleanup.splice(0)) await close(); vi.restoreAllMocks(); });

async function mount(s?: ActingScope, mode?: "first" | "pair" | "control", goal?: "role" | "paired_style") {
  const div = document.createElement("div");
  const root = createRoot(div);
  const onClose = vi.fn(), onApply = vi.fn(), onCompare = vi.fn();
  const dialog = mode ? h(DirectorCompare, {
    pid: "book", engine: "drama3", voices: [], language: "ru", audition: 2,
    controlPair: mode === "control" ? { candidate:2,neutral:3,mode:"matched",renders:2 } : undefined,
    block: mode === "first" ? { ...source, active: null } : mode === "control" ? {...source,takes:[...source.takes,take(3)]} : source, flush: async () => {}, onClose, onAccepted: onApply, onRefresh: vi.fn(),
  }) : h(DeliveryDialog, { proposal:goal ? {pane:"delivery",section:"style",bid:"b",goal} : undefined, pid: "book", block: source, voice: "Anna", number: 2, engine: "drama3", onClose, onCompare, onApply });
  const render = (next?: ActingScope) => act_(() => root.render(h(ActingContext.Provider, {
    value: next ? { pid: "book", blocks: new Map([["b",next]]) } : null,
  }, dialog)));
  cleanup.push(() => act_(() => root.unmount()));
  await render(s);
  const button = (key: string) => [...div.querySelectorAll("button")].find(el => el.textContent === key)!;
  const click = (key: string) => act_(() => button(key).click());
  const check = (key: string) => act_(() => [...div.querySelectorAll("label")].find(el => el.textContent?.includes(key))!.querySelector("input")!.click());
  if (s && !mode && !goal) await click("styleEditor.title");
  return { div, render, click, check, button, onApply, onCompare, onClose };
}

it("keeps legacy delivery untouched without a scope", async () => {
  const m = await mount();
  expect(m.button("styleEditor.title")).toBeUndefined();
  expect(m.button("speech.deliveryApply").disabled).toBe(true);
});

it("drops rhythm proposals when the measured pause axis is disabled and does not resurrect them", async () => {
  const person = await import("../src/lib/person");
  vi.spyOn(person, "byPerson").mockReturnValue(true);
  const s = scope();
  s.binding = { schema: 1, blockId: "b", mode: "explicit", styleRev: "calm@3" };
  s.styles = [{ ...s.styles[0], analyzerVersion: "acting-relative-rhythm-v1", features: {
    rhythm_clause_pause_ratio: { low:1.6, high:1.6, confidence:1, origin:"measured", observations:["one","two"] },
  } }];
  s.proposeRhythmPauses = vi.fn(async () => ({
    status:"ready" as const, suggestions:[{kind:"clause" as const, after:1,ms:180,baselineMs:120}],
  }));
  const m = await mount(s);
  await m.click("actingRhythmProposal.suggest");
  expect(m.button("actingRhythmProposal.add")).toBeDefined();
  await m.check("actingStyleMeasure.clauseRatio");
  expect(m.button("actingRhythmProposal.suggest").disabled).toBe(true);
  expect(m.button("actingRhythmProposal.add")).toBeUndefined();
  await m.check("actingStyleMeasure.clauseRatio");
  expect(m.button("actingRhythmProposal.suggest").disabled).toBe(false);
  expect(m.button("actingRhythmProposal.add")).toBeUndefined();
  expect(s.apply).not.toHaveBeenCalled();
});

it("sends a target quiet trial only after explicitly selecting it, without applying it", async () => {
  const person=await import("../src/lib/person");
  vi.spyOn(person,"byPerson").mockReturnValue(true);
  const s=scope();
  s.binding={schema:1,blockId:"b",mode:"explicit",styleRev:"calm@3"};
  s.styles=[{...s.styles[0],analyzerVersion:"acting-relative-rhythm-v2",features:{
    rhythm_clause_pause_ratio:{low:1.6,high:1.6,confidence:1,origin:"measured",observations:["one","two"]},
  }}];
  const row={kind:"clause" as const,after:1,ms:220,baselineMs:125,trial:"a".repeat(32)};
  s.proposeRhythmPauses=vi.fn(async()=>({status:"ready" as const,suggestions:[row]}));
  const m=await mount(s);
  await m.click("actingRhythmProposal.suggest");
  expect(s.preview).not.toHaveBeenCalled();
  await m.click("actingRhythmProposal.trial");
  expect(s.apply).not.toHaveBeenCalled();
  expect(m.button("styleEditor.preview").hasAttribute("data-person-only")).toBe(true);
  vi.mocked(person.byPerson).mockReturnValue(false);
  await m.click("styleEditor.preview");expect(s.preview).not.toHaveBeenCalled();
  vi.mocked(person.byPerson).mockReturnValue(true);
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({pauses:undefined}),
    expect.anything(),undefined,undefined,undefined,row);
  expect(m.button("styleEditor.preview").disabled).toBe(true);
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenCalledTimes(1);
  expect(s.audition).not.toHaveBeenCalled();
  await m.click("styleEditor.apply");
  await m.click("styleEditor.apply");
  expect(s.apply).not.toHaveBeenCalled();
  await m.click("actingRhythmProposal.suggest");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({pauses:undefined}),expect.anything());
  await m.click("actingRhythmProposal.trial");
  await m.check("actingPair.request");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({pauses:undefined}),expect.anything(),true);
  expect(s.apply).not.toHaveBeenCalled();
});

it("discards a consumed trial on failure and offers a fresh suggestion without changing the draft", async () => {
  const person=await import("../src/lib/person");vi.spyOn(person,"byPerson").mockReturnValue(true);
  const s=scope();
  s.binding={schema:1,blockId:"b",mode:"explicit",styleRev:"calm@3"};
  s.styles=[{...s.styles[0],analyzerVersion:"acting-relative-rhythm-v2",features:{
    rhythm_clause_pause_ratio:{low:1.6,high:1.6,confidence:1,origin:"measured",observations:["one","two"]},
  }}];
  const row={kind:"clause" as const,after:1,ms:220,baselineMs:125,trial:"a".repeat(32)};
  s.proposeRhythmPauses=vi.fn(async()=>({status:"ready" as const,suggestions:[row]}));
  vi.mocked(s.preview).mockRejectedValueOnce(new Error("expired"));
  const m=await mount(s);
  await m.click("actingRhythmProposal.suggest");await m.click("actingRhythmProposal.trial");await m.click("styleEditor.preview");
  expect(m.div.textContent).toContain("actingRhythmProposal.tryAgain");
  expect(m.button("actingRhythmProposal.trial")).toBeUndefined();
  await m.click("actingRhythmProposal.suggest");expect(s.proposeRhythmPauses).toHaveBeenCalledTimes(2);
  expect(s.apply).not.toHaveBeenCalled();
  let inFlight:AbortSignal|undefined;
  vi.mocked(s.preview).mockImplementationOnce((_edit,signal)=>new Promise((_resolve,reject)=>{
    inFlight=signal;signal.addEventListener("abort",()=>reject(new DOMException("Aborted","AbortError")),{once:true});
  }));
  await m.click("actingRhythmProposal.trial");await m.click("styleEditor.preview");
  expect(inFlight?.aborted).toBe(false);
  await m.click("audioTools.cancel");expect(inFlight?.aborted).toBe(true);
  expect(m.button("actingRhythmProposal.trial")).toBeUndefined();
  expect(m.div.textContent).toContain("actingRhythmProposal.tryAgain");
  s.proposeRhythmPauses=vi.fn(async()=>({status:"ready" as const,trialReason:"acting_similarity_reference_required" as const,
    suggestions:[{kind:"clause" as const,after:1,ms:220,baselineMs:125}]}));
  await m.click("actingRhythmProposal.suggest");
  expect(m.div.textContent).toContain("actingErrors.acting_similarity_reference_required");
  expect(m.button("actingRhythmProposal.trial")).toBeUndefined();
});

it("keeps an unsaved author cue when a measured profile replaces the selected style", async () => {
  const div = document.createElement("div"), root = createRoot(div);
  cleanup.push(() => act_(() => root.unmount()));
  const s = scope(), input = { current: document.createElement("textarea") };
  s.binding = { schema: 1, blockId:"b", mode:"explicit", styleRev:"calm@3" };
  const render = (draft?: ActingScope["styles"][number]) => act_(() => root.render(h(StyleEditor, {
    pid:"book", block:source, scope:s, input, startOpen:true, measuredStyle:draft, onSaved:vi.fn(), onCompare:vi.fn(),
  })));
  const cue = () => [...div.querySelectorAll("label")].find(el => el.textContent?.includes("styleEditor.intent"))!.querySelector("input")!;
  const button = (key: string) => [...div.querySelectorAll("button")].find(b => b.textContent === key);
  await render();
  await act_(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(cue(), "Unsaved cue");
    cue().dispatchEvent(new Event("input", { bubbles:true }));
  });
  await act_(() => button("styleEditor.preview")!.click());
  expect(s.preview).toHaveBeenCalledTimes(1);
  const draft = { ...s.styles[0], id:"measured", name:"Measured profile", analyzerVersion:"acting-relative-rhythm-v1" };
  await render(draft);
  expect(cue().value).toBe("Unsaved cue");
  expect(button("styleEditor.apply")).toBeUndefined();
  await act_(() => button("styleEditor.preview")!.click());
  expect(s.preview).toHaveBeenLastCalledWith(
    expect.objectContaining({styleRev:"measured@3",intent:"Unsaved cue"}), expect.anything(),
  );
});

it("P06 previews unlink without changing the recording and requires explicit loss acceptance", async () => {
  const s = scope(), original = structuredClone(source);
  const m = await mount(s);
  expect(m.div.textContent).toContain("styleEditor.masked");
  expect(m.button("styleEditor.preview").getAttribute("aria-describedby")).toContain("-style");
  expect(m.div.textContent).not.toContain("secret");
  await m.check("styleEditor.unlink");
  await m.click("styleEditor.preview");
  expect(m.div.textContent).toContain("styleEditor.own_ref");
  expect(m.div.textContent).toContain("zh → ru → ru");
  expect(m.button("styleEditor.apply").disabled).toBe(true);
  await m.click("styleEditor.title");
  expect(s.apply).not.toHaveBeenCalled();
  await m.click("styleEditor.title");
  await m.check("styleEditor.unlink");
  await m.click("styleEditor.preview");
  await m.check("styleEditor.losses");
  await m.click("styleEditor.apply");
  expect(s.apply).toHaveBeenCalledWith("p1", ["ranking only"], expect.anything());
  expect(m.onApply).not.toHaveBeenCalled();
  expect(source).toEqual(original);
});

it("U01 submits a role-only immutable style assignment without copying a sample or take", async () => {
  const s = scope();
  const m = await mount(s);
  await m.check("styleEditor.character");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenCalledWith(expect.objectContaining({ target: "character", styleRev: "calm@3", unlink: false }), expect.anything());
  expect(m.div.textContent).toContain("b, c");
  await m.check("styleEditor.losses");
  await m.click("styleEditor.apply");
  expect(s.apply).toHaveBeenCalledOnce();
  expect(m.onApply).not.toHaveBeenCalled();
});

it("invalidates a plan on selection edits and uses scalar offsets", async () => {
  const s = scope(), m = await mount(s);
  await m.click("styleEditor.preview");
  m.div.querySelector("textarea")!.setSelectionRange(3,9);
  await m.click("styleEditor.focus");
  expect(m.button("styleEditor.apply")).toBeUndefined();
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({ focus: [{ from: 2, to: 8, expected: "Привет" }] }), expect.anything());
});

it("cannot add an original focus or pause when the same visible offsets also fit an alternate reading", async () => {
  const sha = (text:string) => createHash("sha256").update(text).digest("hex");
  const alternate = "😀 Привет?";
  const focus = {from:2,to:8,expected:"Привет"};
  expect(Array.from(alternate).slice(focus.from,focus.to).join("")).toBe(focus.expected);
  const oldPauses = [{after:1,ms:450}];
  const s = scope();
  s.binding = { schema:1, blockId:"b", mode:"inherit", focus:[focus], pauses:oldPauses,
    reading:{original:{id:"orig",rev:1,digest:sha(source.text)},selected:{id:"alt",rev:1,digest:sha(alternate)},
      approved:true,requiresTranslation:false,preparedDigest:sha(alternate)} };
  const m = await mount(s);
  m.div.querySelector("textarea")!.setSelectionRange(3,9);
  expect(m.button("styleEditor.focus").disabled).toBe(true);
  expect(m.button("styleEditor.after").disabled).toBe(true);
  expect(m.div.querySelector<HTMLInputElement>('input[type=number]')?.disabled).toBe(true);
  expect(m.div.textContent).toContain("styleEditor.alternateReadingAnchors");
  await m.click("styleEditor.focus");
  await m.click("styleEditor.after");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({focus:[focus],pauses:oldPauses}),expect.anything());
  await m.check("styleEditor.character");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenLastCalledWith(expect.objectContaining({target:"character",focus:undefined,pauses:undefined}),expect.anything());
});

it("aborts stale candidate completions on revision change", async () => {
  const s = scope();
  let done!: (n: number) => void;
  let signal!: AbortSignal;
  s.audition = (_id,_losses,op) => { signal = op; return new Promise(r => { done = r; }); };
  const m = await mount(s);
  await m.click("styleEditor.preview");
  await m.check("styleEditor.losses");
  await m.click("directorReview.newCandidate");
  await m.render({ ...s, revision: 11, key: "11" });
  expect(signal.aborted).toBe(true);
  await act_(() => done(2));
  expect(m.onCompare).not.toHaveBeenCalled();
});

it("first audition can only become active through the explicit first-use action", async () => {
  const s = scope();
  const use = vi.fn(async () => undefined);
  s.first = { take: 2, use };
  const m = await mount(s, "first");
  expect(use).not.toHaveBeenCalled();
  expect(m.button("styleEditor.useFirst").getAttribute("aria-describedby")).toContain("-first");
  expect(m.button("directorReview.compareCandidates")).toBeUndefined();
  expect(m.button("directorReview.acceptCandidate")).toBeUndefined();
  await m.click("styleEditor.useFirst");
  expect(use).toHaveBeenCalledOnce();
  expect(m.onApply).not.toHaveBeenCalled();
});

it("opens paired auditions with neighbors without requesting acceptance", async () => {
  const accept = vi.spyOn(directorApi,"accept");
  const m = await mount(scope(), "pair");
  expect(m.div.querySelector<HTMLSelectElement>('select[title="hint.directorCompareMode"]')?.value).toBe("neighbors");
  expect(accept).not.toHaveBeenCalled();
});

vi.mock("../src/lib/followJob", () => ({ followJob: vi.fn() }));
import { followJob } from "../src/lib/followJob";

it.each([false,true])("requires person-only reveal and keeps prosody separate from can_accept=%s", async allowed => {
  const s = scope();
  s.checkProsody = vi.fn();
  vi.spyOn(Math, "random").mockReturnValue(0.99);
  const approve = vi.fn(async () => undefined);
  const evidence = vi.fn(async () => ({ authorizesAdoption: false as const, status: "unmatchedControls" as const, sides: [] }));
  s.pairs = new Map([[2,{ planId: "p2", approve, evidence }]]);
  vi.spyOn(directorApi, "compare").mockResolvedValue({job_id:"test"});
  const accept = vi.spyOn(directorApi, "accept");
  vi.mocked(followJob).mockResolvedValue({
    candidate_take: 2, approved_take: 1, reference_take: 1, mode: "neighbors", can_accept: allowed,
    comparison: "server-proof", fingerprint: "pair", duration_delta: 0, text_changed: false, prosody_ready: true,
    sides: [{ take: 1, reference: true, playback_duration: 2, anchor: 0 }, { take: 2, reference: false, playback_duration: 2, anchor: 0 }],
  });
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  const m = await mount(s,"pair");
  await m.click("directorReview.compareCandidates");
  expect(m.button("directorReview.acceptCandidate")).toBeUndefined();
  expect(m.button("directorProsody.check")).toBeUndefined();
  expect(m.button("directorReview.reveal")).toBeUndefined();
  expect(m.button("actingEvidence.inspect")).toBeUndefined();
  await m.click("styleEditor.prefer:directorReview.sideB");
  expect(m.button("directorProsody.check")).toBeUndefined();
  const person = await import("../src/lib/person");
  vi.spyOn(person, "byPerson").mockReturnValueOnce(true);
  await m.click("styleEditor.prefer:directorReview.sideB");
  expect(m.button("directorProsody.check")).toBeDefined();
  if (allowed) {
    expect(m.button("actingEvidence.inspect").hasAttribute("data-person-only")).toBe(true);
    await m.click("actingEvidence.inspect");
  } else expect(m.button("actingEvidence.inspect")).toBeUndefined();
  expect(evidence).not.toHaveBeenCalled();
  expect(approve).not.toHaveBeenCalled();
  expect(m.button("directorReview.acceptCandidate").disabled).toBe(!allowed);
  await m.click("directorReview.acceptCandidate");
  expect(approve).toHaveBeenCalledTimes(allowed ? 1 : 0);
  expect(accept).not.toHaveBeenCalled();
});

it("only analyzes a confirmed style sample, without registering a voice or starting a mic", async () => {
  vi.spyOn(URL,"createObjectURL").mockReturnValue("blob:test");
  vi.spyOn(URL,"revokeObjectURL").mockImplementation(() => undefined);
  const s = scope();
  s.capture = {
    devices: vi.fn(async () => ["test"]), start: vi.fn(), pulse: vi.fn(), stop: vi.fn(), cancel: vi.fn(),
    stage: vi.fn(async () => ({ assetId: "sample", audio: { from: 0, to: 8000, sampleRate: 16000, format: "pcm_s16le_mono", hash: "0".repeat(64) },
      peaks: [0.1], quality: [], expiresInSeconds: 120 })),
    listen: vi.fn(async () => new Blob()), saveSample: vi.fn(async () => undefined),
  };
  s.analyze = async () => ({ ...s.styles[0], id: "analyzed", features: {
    tempo: { low: 1, high: 2, origin: "measured", confidence: 0.8, observations: [] },
  } });
  const m = await mount(s);
  expect(s.capture.devices).not.toHaveBeenCalled();
  await m.click("actingCapture.style");
  expect(m.div.textContent).not.toContain("actingCapture.line");
  const el = m.div.querySelector<HTMLInputElement>("input[maxlength]")!;
  await act_(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, "de");
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await m.check("actingCapture.consent");
  await m.click("actingCapture.take");
  await m.click("actingCapture.confirm");
  expect(s.capture.saveSample).toHaveBeenCalledWith("sample",[0,8000],true);
  await m.click("styleEditor.analyze");
  expect(m.div.textContent).toContain("80%");
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenCalledWith(expect.objectContaining({ styleRev: "analyzed@3" }),expect.anything());
  expect(s.capture.start).not.toHaveBeenCalled();
  expect(m.onApply).not.toHaveBeenCalled();
});

it("protected delivery has a comparison path without generic or style apply", async () => {
  const s = { ...scope(), protectedBlock: true };
  const m = await mount(s);
  expect(m.div.querySelector<HTMLFieldSetElement>("fieldset")?.disabled).toBe(true);
  expect(m.button("speech.deliveryApply").disabled).toBe(true);
  await m.click("styleEditor.preview");
  await m.check("styleEditor.losses");
  expect(m.button("styleEditor.apply").disabled).toBe(true);
  await m.click("directorReview.newCandidate");
  expect(m.onCompare).toHaveBeenCalledWith(2);
  expect(s.apply).not.toHaveBeenCalled();
});

it.each(["styleEditor.bothBad","directorReview.equivalent"])("blind %s reveals sides but cannot approve", async choice => {
  const s = scope();
  const approve = vi.fn(async () => undefined);
  s.pairs = new Map([[2,{ planId: "person-identifying-plan", approve }]]);
  vi.spyOn(directorApi,"compare").mockResolvedValue({job_id:"test"});
  vi.mocked(followJob).mockResolvedValue({
    candidate_take: 2, approved_take: 1, reference_take: 1, mode: "neighbors", can_accept: true,
    comparison: "server-proof", fingerprint: "pair", duration_delta: 0, text_changed: false,
    sides: [{ take: 1, reference: true, playback_duration: 2, anchor: 0 }, { take: 2, reference: false, playback_duration: 2, anchor: 0 }],
  });
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => undefined);
  const m = await mount(s,"pair");
  await m.click("directorReview.compareCandidates");
  expect(m.div.textContent).not.toContain("person-identifying-plan");
  expect(m.div.textContent).not.toContain("directorReview.durationDelta");
  await m.click(choice);
  expect(m.div.textContent).toContain("person-identifying-plan");
  expect(m.button("directorReview.acceptCandidate").disabled).toBe(true);
  expect(approve).not.toHaveBeenCalled();
});

it("permits manual plans without pretending to offer a synthesis preview", async () => {
  const s = scope();
  s.preview = async () => ({ ...plan(), canAudition:false, plan:{
    id:"manual", manual:true, projectId:"book", blockId:"b", revision:10, losses:[],
  } });
  const m = await mount(s);
  await m.click("styleEditor.preview");
  expect(m.div.textContent).toContain("styleEditor.manualPlan");
  expect(m.button("directorReview.newCandidate").disabled).toBe(true);
  await m.click("styleEditor.apply");
  expect(s.apply).toHaveBeenCalledWith("manual",[],expect.anything());
});

it("paired neutral control is blind and cannot be adopted through K7", async () => {
  const accept = vi.spyOn(directorApi,"accept");
  vi.spyOn(Math,"random").mockReturnValue(0.1);
  vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => undefined);
  const m = await mount(scope(),"control");
  expect(m.div.querySelectorAll("audio")).toHaveLength(2);
  expect(m.div.textContent).not.toContain("actingPair.neutral");
  expect(m.button("directorReview.compareCandidates")).toBeUndefined();
  await m.click("styleEditor.prefer:directorReview.sideA");
  expect(m.div.textContent).toContain("actingPair.neutral");
  expect(m.button("actingPair.reviewBook").disabled).toBe(true);
  expect(m.button("directorReview.acceptCandidate")).toBeUndefined();
  expect(accept).not.toHaveBeenCalled();
});

it("preferring the directed control lets the operator enter separate book comparison", async () => {
  vi.spyOn(Math,"random").mockReturnValue(0.1);
  vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => undefined);
  const m = await mount(scope(),"control");
  await m.click("styleEditor.prefer:directorReview.sideB");
  await m.click("actingPair.reviewBook");
  expect(m.button("directorReview.compareCandidates")).toBeDefined();
  expect(m.div.querySelector<HTMLSelectElement>('select[title="hint.directorCompareTakes"] option[value="3"]')).toBeNull();
  expect(m.button("directorReview.acceptCandidate")).toBeUndefined();
});

it("prefills role or paired style without previewing, rendering or saving", async () => {
  for (const [goal,label] of [["role","styleEditor.character"],["paired_style","actingPair.request"]] as const) {
    const s=scope(), m=await mount(s,undefined,goal);
    const check=[...m.div.querySelectorAll("label")].find(x => x.textContent?.includes(label))?.querySelector("input");
    expect(check?.checked).toBe(true);
    expect(s.preview).not.toHaveBeenCalled();
    expect(s.apply).not.toHaveBeenCalled();
    expect(s.audition).not.toHaveBeenCalled();
  }
});

it("leaves the scene addressee alone and never exposes raw plan diagnostic codes", async () => {
  const s = scope();
  s.unavailable = "missing_model";
  s.preview = vi.fn(async () => ({
    ...plan(), axes:["pace_ratio","future_axis_67"], blocked:["unsupported_addressee","c"],
    canApply:false, canAudition:false,
    plan:{manual:true as const,id:"manual",losses:["synthesis:unverified_trial","new_engine_limit"],projectId:"book",blockId:"b",revision:10,reason:"missing_profile"},
  }));
  const m = await mount(s);
  expect(m.div.textContent).toContain("styleEditor.sceneAddresseeHint");
  expect(m.div.textContent).toContain("styleEditor.modelRequired");
  expect([...m.div.querySelectorAll("label")].some(label => label.textContent?.includes("styleEditor.addressee"))).toBe(false);
  await m.click("styleEditor.preview");
  expect(s.preview).toHaveBeenCalledWith(expect.not.objectContaining({ addressee: expect.anything() }),expect.anything());
  for (const key of ["styleEditor.axisPace","styleEditor.unknownAxis","styleEditor.profileRequired","styleEditor.axisLimitation","styleEditor.unknownDetail","styleEditor.protectedNamed"]) {
    expect(m.div.textContent).toContain(key);
  }
  for (const code of ["missing_model","missing_profile","unsupported_addressee","synthesis:unverified_trial","new_engine_limit","future_axis_67"]) {
    expect(m.div.textContent).not.toContain(code);
  }
  await m.check("styleEditor.losses");
  expect(m.button("styleEditor.apply").disabled).toBe(true);
  expect(m.button("directorReview.newCandidate").disabled).toBe(true);
});
