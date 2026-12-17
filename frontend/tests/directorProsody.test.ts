import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DirectorProsody from "../src/components/speech/DirectorProsody";
import type { GapAudition } from "../src/components/speech/ShorterGapAudition";
import type { TakeProsody } from "../src/lib/directorReview";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, data?: Record<string,number|string>) => data ? `${key}:${Object.values(data).join(",")}` : key,
    i18n:{language:"en"},
  }),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(),
  byPerson: (e: {detail:number}) => e.detail === 1,
}));

const snapshot = {projectId:"book",blockId:"line",revision:4,take:2};
// Scalar indexes: the emoji is one position. «общем-то» is [8,16),
// hyphen at 13, immediate comma at 16; «кое-что» is [18,25).
const bookSource = "🧪 Ну, в общем-то, кое-что.";
const measured: TakeProsody = {schema:1,snapshot,status:"ready",checkedWords:5,language:"ru",compound:{
  schema:1,seams:[
    {after:13,compound:[8,16],status:"quietBreak",evidence:{asrFromMs:400,asrToMs:750,quietFromMs:500,quietToMs:710}},
    {after:21,compound:[18,25],status:"unverified"},
  ],
  punctuation:[{after:16,evidence:{asrFromMs:800,asrToMs:850}}],
},acoustic:{
  version:"prosody-qc-relative-v1",time_basis:"kept_pcm",sample_rate:16000,sample_count:32000,linguistic_evidence:"not_assessed",
  rhythm:{status:"measured",metrics:{active_span:{start_sample:1600,end_sample:28800},stable_quiet_count:1,
    stable_quiet:[{span:{start_sample:8000,end_sample:11520}}],thresholds_disagree:true}},
  pitch:{status:"measured",voiced_coverage:0.86,metrics:{span_p10_p90_st:2.55,local_movement:null}},
}};

const cleanups: (()=>Promise<void>)[] = [];
afterEach(async () => {
  for (const clean of cleanups.splice(0)) await clean();
  vi.restoreAllMocks();
});
async function mount(value:TakeProsody, gapAudition?:GapAudition) {
  const start = vi.fn<(signal: AbortSignal) => Promise<TakeProsody>>(async () => value);
  const flush = vi.fn(async () => {});
  const div = document.createElement("div"), root = createRoot(div);
  cleanups.push(() => act_(() => root.unmount()));
  const render = (sourceText = bookSource, revision = 4) => act_(() => root.render(createElement(
    DirectorProsody,{pid:"book",bid:"line",take:2,revision,sourceText,flush,inspect:start,gapAudition},
  )));
  await render();
  const button = (key:string) => [...div.querySelectorAll("button")].find(button => button.textContent === key)!;
  return {div,start,flush,button,render,click:(person=true)=>act_(() => button("directorProsody.check").dispatchEvent(
    new MouseEvent("click",{bubbles:true,detail:person?1:0}))) };
}

const gap = {key:"a".repeat(64),fromMs:560,toMs:660};

function checkedGap(preview = gap, quiet?: {quietFromMs: number; quietToMs: number}): TakeProsody {
  if (measured.status !== "ready" || !measured.compound) throw new Error("invalid fixture");
  const first = measured.compound.seams[0];
  if (!first) throw new Error("missing compound fixture");
  return {...measured,compound:{...measured.compound,seams:[
    {...first, preview, evidence:quiet && first.evidence ? {...first.evidence,...quiet} : first.evidence},
    ...measured.compound.seams.slice(1),
  ]}};
}

function auditionHarness() {
  const blobs = {
    original: new Blob(["original fixture"],{type:"audio/wav"}),
    shortened: new Blob(["shortened fixture"],{type:"audio/wav"}),
  };
  const listen = vi.fn<GapAudition["listen"]>(async (_after,_key,side) => blobs[side]);
  const lease = {release: vi.fn(), discard: undefined as (() => void) | undefined};
  const claim = vi.fn<GapAudition["claim"]>((discard) => { lease.discard = discard; return lease.release; });
  const audition:GapAudition = {listen,claim};
  const created = vi.spyOn(URL,"createObjectURL").mockImplementation(blob =>
    blob === blobs.original ? "blob:original-proof" : "blob:shortened-proof");
  const revoked = vi.spyOn(URL,"revokeObjectURL").mockImplementation(() => {});
  const pause = vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => {});
  const play = vi.spyOn(HTMLMediaElement.prototype,"play").mockResolvedValue(undefined);
  return {audition,blobs,listen,lease,created,revoked,pause,play};
}

const clickPerson = (button: HTMLButtonElement, person = true) => act_(() => button.dispatchEvent(
  new MouseEvent("click",{bubbles:true,detail:person?1:0})));

it("cues both authenticated snapshots, not the mutable take URL, without autoplay", async () => {
  const a = auditionHarness();
  const m = await mount(checkedGap(),a.audition);
  expect(m.button("directorProsody.gapCopy")).toBeUndefined();
  await m.click();
  expect(m.div.textContent).toContain("directorProsody.gapWarning:0.5,0.71,210");
  expect(m.div.textContent).toContain("directorProsody.gapRemoval:0.56,0.66,100");
  expect(m.div.querySelector("audio")).toBeNull();
  await clickPerson(m.button("directorProsody.gapCopy"),false);
  expect(a.listen).not.toHaveBeenCalled();
  await clickPerson(m.button("directorProsody.gapOriginal"));
  const original = m.div.querySelector("audio")!;
  expect(a.listen).toHaveBeenNthCalledWith(1,13,gap.key,"original",expect.any(AbortSignal));
  expect(a.created).toHaveBeenNthCalledWith(1,a.blobs.original);
  expect(original.getAttribute("src")).toBe("blob:original-proof");
  expect(original.autoplay).toBe(false);
  expect(original.hasAttribute("disableremoteplayback")).toBe(true);
  Object.defineProperty(original,"duration",{value:2});
  await act_(() => original.dispatchEvent(new Event("loadedmetadata")));
  expect(original.currentTime).toBeCloseTo(0.2);
  const originalCue = original.currentTime;
  await clickPerson(m.button("directorProsody.gapCopy"));
  expect(a.listen).toHaveBeenNthCalledWith(2,13,gap.key,"shortened",expect.any(AbortSignal));
  expect(a.created).toHaveBeenNthCalledWith(2,a.blobs.shortened);
  expect(a.revoked).toHaveBeenNthCalledWith(1,"blob:original-proof");
  const copy = m.div.querySelector("audio")!;
  expect(copy.getAttribute("src")).toBe("blob:shortened-proof");
  expect(copy.hasAttribute("disableremoteplayback")).toBe(true);
  Object.defineProperty(copy,"duration",{value:1.9,configurable:true});
  await act_(() => copy.dispatchEvent(new Event("loadedmetadata")));
  expect(copy.currentTime).toBeCloseTo(originalCue);
  Object.defineProperty(copy,"duration",{value:0.1});
  await act_(() => copy.dispatchEvent(new Event("loadedmetadata")));
  expect(copy.currentTime).toBeCloseTo(0.099);
  expect(a.play).not.toHaveBeenCalled();
  expect(a.pause).toHaveBeenCalled();
  await act_(() => a.lease.discard?.()); // Parent switched back to original A/B.
  expect(m.div.querySelector("audio")).toBeNull();
  expect(a.revoked).toHaveBeenNthCalledWith(2,"blob:shortened-proof");
  expect(m.button("directorProsody.gapCopy")).toBeDefined();
});

it("cues before the whole observed silence even if the removed range starts much later", async () => {
  const a = auditionHarness();
  const m = await mount(checkedGap({...gap,fromMs:950,toMs:1100},{quietFromMs:500,quietToMs:1450}),a.audition);
  await m.click();
  for (const label of ["directorProsody.gapOriginal","directorProsody.gapCopy"]) {
    await clickPerson(m.button(label));
    const audio = m.div.querySelector("audio")!;
    Object.defineProperty(audio,"duration",{value:2});
    await act_(() => audio.dispatchEvent(new Event("loadedmetadata")));
    expect(audio.currentTime).toBeCloseTo(0.2);
    expect(audio.currentTime).toBeLessThan(0.5);
  }
});

it.each(["visibilitychange","pagehide"] as const)("pauses and revokes an installed copy on %s without autoplay", async (event) => {
  const a = auditionHarness();
  const m = await mount(checkedGap(),a.audition);
  await m.click();
  await clickPerson(m.button("directorProsody.gapCopy"));
  expect(m.div.querySelector("audio")).not.toBeNull();
  if (event === "visibilitychange") vi.spyOn(document,"hidden","get").mockReturnValue(true);
  const target = event === "pagehide" ? window : document;
  await act_(() => target.dispatchEvent(new Event(event)));
  expect(m.div.querySelector("audio")).toBeNull();
  expect(a.pause).toHaveBeenCalled();
  expect(a.revoked).toHaveBeenCalledExactlyOnceWith("blob:shortened-proof");
  expect(a.play).not.toHaveBeenCalled();
});

it("cancels generation on request or revision change and never installs a late copy", async () => {
  const a = auditionHarness();
  const m = await mount(checkedGap(),a.audition);
  await m.click();
  for (const action of [
    () => clickPerson(m.button("audioTools.cancel")),
    () => act_(() => window.dispatchEvent(new Event("pagehide"))),
    () => m.render(bookSource,5),
  ]) {
    let finish!: (blob: Blob) => void;
    a.listen.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    await clickPerson(m.button("directorProsody.gapCopy"));
    const signal = a.listen.mock.lastCall?.[3];
    await action();
    expect(signal?.aborted).toBe(true);
    await act_(() => finish(a.blobs.shortened));
    expect(a.created).not.toHaveBeenCalled();
    expect(m.div.querySelector("audio")).toBeNull();
  }
  expect(m.button("directorProsody.gapCopy")).toBeUndefined();
});

it.each([
  ["directorProsody.gapOriginal","directorProsody.gapCopy","blob:original-proof"],
  ["directorProsody.gapCopy","directorProsody.gapOriginal","blob:shortened-proof"],
])("drops the first checked side when the other goes stale (%s)", async (first, second, buffered) => {
  const a = auditionHarness();
  const m = await mount(checkedGap(),a.audition);
  await m.click();
  await clickPerson(m.button(first));
  expect(m.div.querySelector("audio")?.getAttribute("src")).toBe(buffered);
  a.listen.mockRejectedValueOnce(new Error("recording changed"));
  await clickPerson(m.button(second));
  expect(a.revoked).toHaveBeenCalledExactlyOnceWith(buffered);
  expect(a.lease.release).toHaveBeenCalledTimes(2);
  expect(a.created).toHaveBeenCalledTimes(1);
  expect(m.div.querySelector("audio")).toBeNull();
  expect(m.div.querySelector('[role="alert"]')?.textContent).toBe("recording changed");
  expect(a.play).not.toHaveBeenCalled();
});

it("runs only after a click and keeps compound, punctuation, rhythm and pitch observations distinct",async () => {
  const m = await mount(measured);
  expect(m.start).not.toHaveBeenCalled();
  expect(m.div.querySelector("button")?.hasAttribute("data-person-only")).toBe(true);
  await m.click(false);
  expect(m.start).not.toHaveBeenCalled();
  await m.click();
  expect(m.flush).toHaveBeenCalledBefore(m.start);
  expect(m.start).toHaveBeenCalledWith(expect.any(AbortSignal));
  expect(m.div.textContent).toContain("directorProsody.words:5");
  expect(m.div.textContent).toContain("directorProsody.quietBreak directorProsody.interval:0.5,0.71");
  expect(m.div.textContent).toContain("directorProsody.unverified");
  expect(m.div.textContent).toContain("directorProsody.punctuation");
  const labels = [...m.div.querySelectorAll("bdi")].map(node => node.textContent);
  expect(labels).toEqual(["общем-то","кое-что","общем-то,"]);
  expect(m.div.querySelector("bdi span")?.textContent).toBe("-то");
  expect(m.div.textContent).toContain("directorProsody.stableQuiet:1");
  expect(m.div.textContent).toContain("directorProsody.thresholdSensitive");
  expect(m.div.textContent).toContain("directorProsody.pitchSpan:2.55");
  expect(m.div.textContent).toContain("directorProsody.voicedCoverage:86%");
  expect(m.div.textContent).toContain("directorProsody.noIntent");
  expect(m.div.textContent).toContain("directorProsody.listen:2");
  expect(m.div.querySelectorAll("button")).toHaveLength(1);
  expect(m.div.querySelector("audio")).toBeNull();
});

it("requests cancellation, discards a late report and does not retry until it settles",async () => {
  const m = await mount(measured);
  let finish!: (value:TakeProsody) => void;
  m.start.mockImplementationOnce(() => new Promise(resolve => { finish=resolve; }));
  await m.click();
  expect(m.start).toHaveBeenCalledTimes(1);
  await act_(() => m.button("audioTools.cancel").click());
  expect(m.start.mock.calls[0][0].aborted).toBe(true);
  expect(m.button("directorProsody.check").disabled).toBe(true);
  expect(m.button("audioTools.cancel").disabled).toBe(true);
  await m.click();
  expect(m.start).toHaveBeenCalledTimes(1);
  await act_(() => finish(measured));
  expect(m.div.textContent).not.toContain("directorProsody.pitchSpan");
  expect(m.button("directorProsody.check").disabled).toBe(false);
  await m.click();
  expect(m.start).toHaveBeenCalledTimes(2);
  expect(m.div.textContent).toContain("directorProsody.pitchSpan:2.55");
});

it("hides mismatched UTF-16 ranges, unsupported punctuation and old source text",async () => {
  const source = await mount(measured);
  await source.click();
  expect(source.div.querySelector("bdi")?.textContent).toBe("общем-то");
  // Unsaved local text changes do not necessarily change the server revision.
  // Never apply the returned scalar indexes to that new text.
  await source.render("🧪 Ну, в общем-то, заменено.");
  expect(source.div.querySelector("bdi")).toBeNull();
  expect(source.div.textContent).toContain("directorProsody.stale");

  const ranges = await mount({...measured,compound:{schema:1,seams:[
    // Incorrect UTF-16 indexes would select the first compound here.
    {compound:[9,17],after:14,status:"quietBreak"},
    {compound:[-1,16],after:13,status:"noExtendedQuiet"},
    {compound:[8,16],after:13,status:"unverified"},
  ],punctuation:[{after:16}]}});
  await ranges.render("🧪 Ну, в общем-то», кое-что.");
  await ranges.click();
  expect([...ranges.div.querySelectorAll("bdi")].map(node => node.textContent)).toEqual(["общем-то"]);
  expect(ranges.div.textContent).not.toContain("directorProsody.punctuation");
  expect(ranges.div.textContent).not.toMatch(/quietBreak|noExtendedQuiet/);
});

it("displays version 2 observations without inventing an uncertain active span",async () => {
  const previous = measured.acoustic!;
  if (previous.rhythm.status !== "measured") throw new Error("invalid fixture");
  const m = await mount({...measured,acoustic:{...previous,version:"prosody-qc-relative-v2",
    rhythm:{status:"measured",metrics:{...previous.rhythm.metrics,active_span:null,thresholds_disagree:true}}}});
  await m.click();
  expect(m.div.textContent).toContain("directorProsody.thresholdSensitive");
  expect(m.div.textContent).toContain("directorProsody.stableQuiet:1");
  expect(m.div.textContent).toContain("directorProsody.pitchSpan:2.55");
  expect(m.div.textContent).not.toContain("directorProsody.activeSpan");
  expect(m.div.textContent).not.toContain("directorProsody.acousticLimit");
});

it("does not invent pitch metrics or a positive pass when evidence is missing",async () => {
  const m = await mount({...measured,acoustic:null,compound:{schema:1,seams:[],punctuation:[]}});
  await m.click();
  expect(m.div.textContent).toContain("directorProsody.notMeasured");
  expect(m.div.textContent).toContain("directorProsody.noCompounds");
  expect(m.div.textContent).not.toMatch(/pitchSpan|quietBreak|noExtendedQuiet/);
});

it("identifies a take requiring fresh saved word evidence without falling back",async () => {
  const m = await mount({schema:1,snapshot,status:"unavailable",reason:"freshTimingRequired"});
  await m.click();
  expect(m.div.textContent).toContain("directorProsody.freshTimingRequired");
  expect(m.start).toHaveBeenCalledTimes(1);
  expect(m.div.textContent).not.toContain("directorProsody.pitch");
});

it.each([{...snapshot,take:3},{...snapshot,revision:3}])("discards a receipt for the wrong take or revision",async mismatch => {
  const m = await mount({...measured,snapshot:mismatch});
  await m.click();
  expect(m.div.querySelector('[role="alert"]')?.textContent).toBe("directorProsody.stale");
  expect(m.div.textContent).not.toContain("directorProsody.pitch");
});
