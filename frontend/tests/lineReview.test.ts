import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { act_ } from "./support/mount";
import { block, take } from "./support/factories";
import LineReviewEditor from "../src/components/performance/LineReviewEditor";
import { canPlanLine, checkLineReview, checkLineStyleMeasurement, type LineStyleMeasurement, type LineReview, type LineScope } from "../src/lib/performance/lineEditor";
import type { ActingScope } from "../src/lib/performance/editor";
import type { LanguagePlan } from "../src/lib/performance/types";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(),
  byPerson: (e: { detail?: number; nativeEvent?: { detail?: number } }) => (e.detail ?? e.nativeEvent?.detail) === 1,
}));

const reading = { id:"b",rev:2,digest:"a".repeat(64) };
const lang = { selected:"ru",effective:"ru",source:"block" as const };
const languages: LanguagePlan = { sourceLang:lang,textLang:lang,speechLang:lang,
  profile:{ id:"ru",version:"1",rules:[],segmenter:"word",alignmentUnit:"word",metricUnit:"word",pronunciation:[] },segments:[] };
const audio = {hash:"b".repeat(64),format:"pcm_s16le_mono",from:0,to:8000,sampleRate:16000};
const result: LineReview = { id:"draft",projectId:"p",blockId:"b",revision:10,reading,audio,
  transcript:"Не один.",timings:[{id:"u1",expected:{from:0,to:2,expected:"Не"},from:0,to:900,required:true,status:"matched"},
    {id:"u2",expected:{from:3,to:7,expected:"один"},from:950,to:2000,required:true,status:"matched"}],issues:[],wer:0 };
const lineReading = {reading,original:"Не 1.",selected:"Не один.",prepared:"Не один.",languages};
const cleanup: (() => Promise<void>)[] = [];
afterEach(async () => { for (const close of cleanup.splice(0)) await close(); vi.restoreAllMocks(); });

function scope(): ActingScope & { line: LineScope } {
  return {key:"key",revision:10,source:"library",styles:[],analyze:vi.fn(),preview:vi.fn(),apply:vi.fn(),audition:vi.fn(), line:{
    voiceFingerprint:"voice", reading:lineReading, capture:{
      devices:vi.fn(async () => ["mock"]), start:vi.fn(), stop:vi.fn(), pulse:vi.fn(), cancel:vi.fn(),
      stage:vi.fn(async () => ({assetId:"x",audio,expiresInSeconds:20,peaks:[0.2],quality:[]})),
      listen:vi.fn(async () => new Blob()), saveSample:vi.fn(async () => {}),
    }, analyze:vi.fn(async () => result), recheck:vi.fn(), listen:vi.fn(async () => new Blob()), preview:vi.fn(),
  }};
}
async function mount(s: ReturnType<typeof scope>, onMeasuredStyle = vi.fn()) {
  const el = document.createElement("div"), root = createRoot(el);
  const render = (next: ReturnType<typeof scope>) => act_(() => root.render(createElement(LineReviewEditor,{
    pid:"p",block:block("b",{text:"Не 1.",voice:"author",active:1,takes:[take(1)]}),scope: next,onMeasuredStyle,
  })));
  cleanup.push(() => act_(async () => root.unmount()));
  vi.spyOn(URL,"createObjectURL").mockReturnValue("blob:audition");
  vi.spyOn(URL,"revokeObjectURL").mockImplementation(() => {});
  await render(s);
  const button = (label: string) => [...el.querySelectorAll("button")].find(b => b.textContent === label)!;
  const click = (label: string) => act_(() => button(label).click());
  const check = (label: string) => act_(() => [...el.querySelectorAll("label")].find(b => b.textContent === label)!.querySelector("input")!.click());
  async function capture(open = true) {
    if (open) await click("actingLine.title");
    await click("actingCapture.line");
    const language = el.querySelector<HTMLInputElement>("input[maxlength]")!;
    await act_(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(language,"ru");
      language.dispatchEvent(new Event("input",{bubbles:true}));
    });
    await check(" actingCapture.consent");
    await click("actingCapture.take");
    await click("actingCapture.confirm");
  }
  const personClick = (label: string) => act_(() => button(label).dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1})));
  const personCheck = (label: string) => act_(() => [...el.querySelectorAll("label")].find(b => b.textContent === label)!
    .querySelector("input")!.dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1})));
  return {el,button,click,check,capture,render,personClick,personCheck};
}

it("locks capture to an exact line reading and requires two human confirmations even with zero WER", async () => {
  const s = scope(), m = await mount(s);
  await m.capture();
  expect(s.line.capture.stage).toHaveBeenCalledWith(expect.objectContaining({purpose:"line",reading}),{block:"b",take:1});
  await m.click("actingLine.align");
  expect(m.button("styleEditor.preview").disabled).toBe(true);
  await m.check(" actingLine.confirmLanguages");
  expect(m.button("styleEditor.preview").disabled).toBe(true);
  await m.check(" actingLine.confirmPronunciation");
  expect(m.button("styleEditor.preview").disabled).toBe(false);
  expect(s.line.capture.start).not.toHaveBeenCalled();
  expect(s.apply).not.toHaveBeenCalled();
});

it("reports different speech even with zero WER and permits listening without autoplay", async () => {
  const s = scope();
  s.line.analyze = async () => ({ ...result, issues:["differentLine"] });
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  expect(m.el.textContent).toContain("actingLine.differentLine");
  expect(m.button("styleEditor.preview")).toBeUndefined();
  expect(m.button("actingLine.word").getAttribute("aria-describedby")).toContain("-anchors");
  await m.click("actingLine.word");
  expect(s.line.listen).toHaveBeenCalledWith("draft",0,4900,expect.anything());
  expect(m.el.querySelector("audio")?.hasAttribute("autoplay")).toBe(false);
});

it.each([false, true])("keeps frozen words listenable after an unverified pause (retained: %s)", async retained => {
  const s = scope();
  s.line.live = {retained,canRetain:false,sampleLang:"ru"};
  s.line.recheck = vi.fn<LineScope["recheck"]>()
    .mockRejectedValueOnce(new Error("actingLine.sourcePauseUnverified"))
    .mockResolvedValueOnce({...result,id:"fresh"});
  const m = await mount(s);
  if (retained) await m.click("actingLine.title");
  else await m.capture();
  await m.click("actingLine.align");
  await m.click("actingLine.word");
  const words = () => [...m.el.querySelectorAll("button")].filter(button => button.textContent === "actingLine.word");
  const selected = [...m.el.querySelectorAll("textarea")].find(el => el.parentElement?.textContent?.startsWith("actingLine.selected"))!;
  selected.setSelectionRange(0,2);
  const frame = [...m.el.querySelectorAll("input[type=number]")].find(el => el.parentElement?.textContent?.startsWith("actingLine.anchorFrame"))!;
  await act_(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value")!.set!.call(frame,"920");
    frame.dispatchEvent(new Event("input",{bubbles:true}));
  });
  await m.click("styleEditor.after");
  expect(m.el.querySelector("audio")).toBeNull();
  expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:audition");
  await m.click("actingLine.recheck");
  expect(s.line.recheck).toHaveBeenLastCalledWith(expect.objectContaining({
    review:"draft",anchors:[{kind:"pause",selection:result.timings[0].expected,audioFrame:920}],
  }),expect.any(AbortSignal));
  expect(m.el.textContent).toContain("actingLine.sourcePauseUnverified");
  expect(m.button("styleEditor.preview")).toBeUndefined();
  expect(m.button("actingLine.retain")).toBeUndefined();
  expect(m.button("actingPrivate.preview")).toBeUndefined();
  for (const word of words()) {
    expect(word.disabled).toBe(false);
    await act_(() => word.click());
  }
  expect(s.line.listen).toHaveBeenNthCalledWith(2,"draft",0,4900,expect.any(AbortSignal));
  expect(s.line.listen).toHaveBeenNthCalledWith(3,"draft",0,6000,expect.any(AbortSignal));
  expect(m.el.querySelector("audio")?.autoplay).toBe(false);
  expect(m.el.textContent).toContain("actingLine.sourcePauseUnverified");
  await m.click(`${result.timings[0].expected.expected} · styleEditor.pause 920 ×`);
  await m.click("actingLine.recheck");
  expect(s.line.recheck).toHaveBeenLastCalledWith(expect.objectContaining({review:"draft",anchors:[]}),expect.any(AbortSignal));
  expect(m.el.textContent).not.toContain("actingLine.sourcePauseUnverified");
  expect(m.el.querySelector("audio")).toBeNull();
  if (retained) expect(m.button("styleEditor.preview").disabled).toBe(true);
  expect(s.line.preview).not.toHaveBeenCalled();
  await m.click("actingLine.word");
  expect(s.line.listen).toHaveBeenLastCalledWith("fresh",0,4900,expect.any(AbortSignal));
});

it("rejects mismatched revisions and ambiguous overlap independently of recognition rates", () => {
  expect(checkLineReview(result,lineReading,"p","b",11)).toBe("staleReading");
  expect(checkLineReview({ ...result, timings:[result.timings[0],{ ...result.timings[1],from:500 }] },lineReading,"p","b",10)).toBe("ambiguousAnchor");
  expect(canPlanLine({ ...result, timings:[{ ...result.timings[0],status:"missing" }] })).toBe(false);
  expect(canPlanLine({ ...result, issues:["wrongLanguage"] })).toBe(false);
});

it("drops pending analysis on close and rejects late results from another line", async () => {
  const s = scope();
  let done!: (review: LineReview) => void;
  let signal!: AbortSignal;
  s.line.analyze = input => {
    signal = input;
    return new Promise(resolve => { done = resolve; });
  };
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  await m.click("actingLine.title");
  expect(signal.aborted).toBe(true);
  await act_(() => done({ ...result, blockId:"other" }));
  expect(m.el.textContent).not.toContain("actingLine.transcript");
  expect(s.line.preview).not.toHaveBeenCalled();
});

it("requires fresh review of transcript and manually projected scalar anchors", async () => {
  const s = scope();
  s.line.recheck = vi.fn(async () => ({...result, id:"review2"}));
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  const selected = [...m.el.querySelectorAll("textarea")].find(el => el.readOnly && el.value === "Не один." && el.parentElement?.textContent?.startsWith("actingLine.selected"))!;
  selected.setSelectionRange(3,7);
  await m.click("styleEditor.focus");
  expect(m.button("styleEditor.preview")).toBeUndefined();
  expect(m.button("actingLine.word").disabled).toBe(true); // Legacy timings are editable.
  await m.click("actingLine.recheck");
  expect(s.line.recheck).toHaveBeenCalledWith(expect.objectContaining({review:"draft",anchors:[
    {kind:"focus",selection:{from:3,to:7,expected:"один"},audioFrame:0},
  ]}),expect.anything());
  expect(m.button("styleEditor.preview").disabled).toBe(true);
  expect(s.line.preview).not.toHaveBeenCalled();
});

it("only sends a capability-gated transcript correction with checked timings and cleared anchors", async () => {
  const s = scope();
  s.line.live = {retained:false,canRetain:false,sampleLang:"ru"};
  s.line.analyze = async () => ({ ...result, canEditTranscript:true });
  s.line.recheck = vi.fn(async () => ({ ...result,id:"verified2",transcript:"Не  один." }));
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  const editor = [...m.el.querySelectorAll("textarea")].find(input => !input.readOnly)!;
  expect(editor).toBeDefined();
  await act_(() => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")!.set!.call(editor,"Не  один.");
    editor.dispatchEvent(new Event("input",{bubbles:true}));
  });
  expect(m.button("actingLine.word").disabled).toBe(true); // Dirty transcript is not an anchor edit.
  await m.click("actingLine.correctAndClear");
  expect(s.line.recheck).toHaveBeenCalledWith({
    review:"draft",transcript:"Не  один.",timings:result.timings.map(({id,from,to}) => ({id,from,to})),anchors:[],
  },expect.anything());
  expect(s.line.preview).not.toHaveBeenCalled();
  expect(m.el.querySelectorAll("textarea:not([readonly])")).toHaveLength(0);
});

it("does not permit unadvertised transcript edits in live line review", async () => {
  const s = scope();
  s.line.live = {retained:false,canRetain:false,sampleLang:"ru"};
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  expect(m.el.querySelectorAll("textarea:not([readonly])")).toHaveLength(0);
  expect(m.el.textContent).toContain("actingLine.asrTranscript");
  expect(s.line.recheck).not.toHaveBeenCalled();
});

it("shows a proposed line profile but does not open a reading or record until a separate deliberate action", async () => {
  const original=scope();
  const openLine=vi.fn(async () => original.line);
  const el=document.createElement("div"), root=createRoot(el);
  cleanup.push(() => act_(() => root.unmount()));
  await act_(() => root.render(createElement(LineReviewEditor,{
    pid:"p",block:block("b","Text"),scope:{...original,openLine},startOpen:true,initialProfile:"zh@1",
  })));
  expect(el.querySelector("select")?.value).toBe("zh@1");
  expect(openLine).not.toHaveBeenCalled();
  expect(original.line.capture.start).not.toHaveBeenCalled();
  const button=[...el.querySelectorAll("button")].find(x => x.textContent === "actingLine.openReading")!;
  expect(button.hasAttribute("data-person-only")).toBe(true);
  await act_(() => button.click());
  expect(openLine).not.toHaveBeenCalled();
  await act_(() => button.dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1})));
  expect(openLine).toHaveBeenCalledExactlyOnceWith("zh@1",expect.any(AbortSignal));
  expect(original.line.capture.start).not.toHaveBeenCalled();
});

const measuredTiming: Extract<LineStyleMeasurement,{status:"measured"}> = {
  status:"measured",
  style:{ id:"time",rev:1,name:"Relative rhythm",sampleLang:"ru",purpose:"style",features:{},analyzerVersion:"test" },
  analysis:{fullPaceRatio:0.8,activePaceRatio:0.9,pauseClasses:{
    clause:{observedBoundaries:2,withAcousticQuiet:1,medianQuietFraction:0.1},
  }},
};

it("requires two freshly reviewed session samples and explicitly opens a style draft without applying it", async () => {
  const s = scope(), pick = vi.fn();
  s.line.analyze = vi.fn().mockResolvedValueOnce(result).mockResolvedValueOnce({...result,id:"second"});
  const measure = vi.fn<NonNullable<LineScope["measureStyle"]>>()
    .mockResolvedValueOnce({status:"neutral_ready"}).mockResolvedValueOnce(measuredTiming);
  s.line.measureStyle = measure;
  const m = await mount(s,pick);
  const consent = async () => {
    await m.check(" actingLine.confirmLanguages");
    await m.check(" actingLine.confirmPronunciation");
    await m.personCheck(" actingStyleMeasure.sameSpeaker");
  };
  await m.capture();
  await m.click("actingLine.align");
  expect(m.button("actingStyleMeasure.neutral").disabled).toBe(true);
  await consent();
  await m.click("actingStyleMeasure.neutral");
  expect(measure).not.toHaveBeenCalled();
  await m.personClick("actingStyleMeasure.neutral");
  expect(measure).toHaveBeenCalledWith("draft","neutral",expect.anything());
  expect(m.button("actingStyleMeasure.measure").disabled).toBe(true);
  await m.capture(false);
  await m.click("actingLine.align");
  await consent();
  await m.personClick("actingStyleMeasure.measure");
  expect(measure).toHaveBeenLastCalledWith("second","demonstrated",expect.anything());
  expect(pick).not.toHaveBeenCalled();
  await m.personClick("actingStyleMeasure.choose");
  expect(pick).toHaveBeenCalledWith(measuredTiming.style);
  expect(s.apply).not.toHaveBeenCalled();
});

it.each([false, true])("requires a new private plan once a style measurement starts (fails: %s)", async fails => {
  const s = scope();
  s.line.measureStyle = vi.fn<NonNullable<LineScope["measureStyle"]>>(async () => {
    if (fails) throw new Error("measurement did not finish");
    return {status:"neutral_ready"};
  });
  const preview = vi.fn<NonNullable<LineScope["privateAudition"]>["preview"]>(async () => ({
    plan:{id:"private",engine:"qwen3-tts",route:"tts_line",voiceId:"voice",commands:[],losses:[]},
    limitations:[],listenOnly:true,canAudition:true,
  }));
  const audition = vi.fn();
  s.line.privateAudition = {preview, audition};
  const m = await mount(s);
  await m.capture();
  await m.click("actingLine.align");
  await m.check(" actingLine.confirmLanguages");
  await m.check(" actingLine.confirmPronunciation");
  await m.click("actingPrivate.preview");
  expect(m.button("actingPrivate.render")).toBeDefined();
  await m.personCheck(" actingStyleMeasure.sameSpeaker");
  await m.personClick("actingStyleMeasure.neutral");
  expect(s.line.measureStyle).toHaveBeenCalledOnce();
  expect(m.button("actingPrivate.render")).toBeUndefined();
  expect(audition).not.toHaveBeenCalled();
  await m.click("actingPrivate.preview");
  expect(preview).toHaveBeenCalledTimes(2);
  expect(m.button("actingPrivate.render")).toBeDefined();
});

it("rejects malformed or mislabeled measurement replies", () => {
  expect(checkLineStyleMeasurement("demonstrated",measuredTiming)).toBe(true);
  expect(checkLineStyleMeasurement("demonstrated",{status:"neutral_ready"})).toBe(false);
  expect(checkLineStyleMeasurement("neutral",measuredTiming)).toBe(false);
  expect(checkLineStyleMeasurement("demonstrated",{
    ...measuredTiming,analysis:{...measuredTiming.analysis,activePaceRatio:Infinity},
  })).toBe(false);
  expect(checkLineStyleMeasurement("demonstrated",{
    ...measuredTiming,analysis:{...measuredTiming.analysis,pauseClasses:{
      sentence:{observedBoundaries:1,withAcousticQuiet:2,medianQuietFraction:0.5},
    }},
  })).toBe(false);
});
