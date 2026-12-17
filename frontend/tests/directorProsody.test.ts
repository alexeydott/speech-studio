import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DirectorProsody from "../src/components/speech/DirectorProsody";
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
const measured: TakeProsody = {schema:1,snapshot,status:"ready",checkedWords:5,language:"ru",compound:{
  schema:1,seams:[
    {after:8,compound:[1,12],status:"quietBreak",evidence:{asrFromMs:400,asrToMs:750,quietFromMs:500,quietToMs:710}},
    {after:20,compound:[17,22],status:"unverified"},
  ],
  punctuation:[{after:24,evidence:{asrFromMs:800,asrToMs:850}}],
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
async function mount(value:TakeProsody) {
  const start = vi.fn<(signal: AbortSignal) => Promise<TakeProsody>>(async () => value);
  const flush = vi.fn(async () => {});
  const div = document.createElement("div"), root = createRoot(div);
  cleanups.push(() => act_(() => root.unmount()));
  await act_(() => root.render(createElement(DirectorProsody,{pid:"book",bid:"line",take:2,revision:4,flush,inspect:start})));
  const button = (key:string) => [...div.querySelectorAll("button")].find(button => button.textContent === key)!;
  return {div,start,flush,button,click:(person=true)=>act_(() => button("directorProsody.check").dispatchEvent(
    new MouseEvent("click",{bubbles:true,detail:person?1:0}))) };
}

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
