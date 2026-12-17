import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import DirectorCompare from "../src/components/speech/DirectorCompare";
import { ActingContext, type ActingScope } from "../src/lib/performance/editor";
import { directorApi, type Comparison } from "../src/lib/directorReview";
import { projectJev } from "../src/lib/performance/jev";
import { actingTransport } from "../src/lib/performance/transport";
import { followJob } from "../src/lib/followJob";
import { act_ } from "./support/mount";
import { block, take } from "./support/factories";
import en from "../src/locales/en.json";
import es from "../src/locales/es.json";
import fr from "../src/locales/fr.json";
import pt from "../src/locales/pt.json";
import ru from "../src/locales/ru.json";
import zh from "../src/locales/zh.json";

let trusted = true;
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => trusted,
}));
vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t:(key: string, meta?: Record<string,string>) => {
    const label = key.startsWith("actingJev.") ? en.actingJev[key.split(".")[1] as keyof typeof en.actingJev] : key;
    return (label ?? key).replace(/\{\{(\w+)\}\}/g,(_,k:string) => meta?.[k] ?? "");
  },i18n:{language:"en"}}),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
vi.mock("../src/lib/followJob", () => ({followJob: vi.fn()}));
afterEach(() => { vi.restoreAllMocks(); trusted = true; });

const original = block("b",{active:1,approved_take:1,takes:[take(1),take(2)]});
const comparison = { candidate_take:2, approved_take:1, reference_take:1, mode:"neighbors", can_accept:true,
  comparison:"fresh", fingerprint:"finger", duration_delta:0, text_changed:false, baseline_chapter:null,
  sides:[{take:1,reference:true,anchor:0,playback_duration:4},{take:2,reference:false,anchor:0,playback_duration:4}],
} as Comparison;
const manualPayload = {
  status:"evaluated", mode:"manual", engine:"audio_jev", question_version:1, language:"en",
  pronunciation_window:{block:"b",take:2,time_basis:"kept_clip",start_seconds:0,end_seconds:3.25},
  pronunciation:{
    accent:{status:"evaluated",decision:{choice:"insufficient evidence",probabilities:{
      "noticeable non-native accent":0.1,"pronunciation close to native":0.1,"insufficient evidence":0.8,
    }}},
    clarity:{status:"evaluated",decision:{choice:"words pronounced clearly",probabilities:{
      "words pronounced clearly":0.8,"some words hard to understand":0.1,"insufficient evidence":0.1,
    }}},
  },
  joins:[{left:"private-neighbor",right:"b",left_take:22,right_take:2,time_basis:"montage",start_seconds:22,end_seconds:26,boundary_seconds:24,
    status:"evaluated",decision:{choice:"естественный переход",probabilities:{
      "естественный переход":0.7,"неестественно длинная пауза":0.1,"резкий обрыв или нахлёст":0.1,"недостаточно данных":0.1,
    }} }],
};
const automaticPayload = {...manualPayload,mode:"automatic",shortlist:{state:"suggest_listen",reason:"technical_checks_support_listening"}};

it("projects only exact localized Jev v1 observations, bound to current block/take", () => {
  const report = projectJev({...manualPayload,raw_response:"secret text"},"manual","b",2);
  expect(report?.pronunciation).toEqual({take:2,language:"en",start:0,end:3.25,accent:"unclear",clarity:"clear"});
  expect(report?.joins[0]).toEqual({start:22,end:26,boundary:24,leftTake:22,rightTake:2,candidateSide:"right",answer:"smooth"});
  expect(JSON.stringify(report)).not.toMatch(/private-neighbor|secret text|probabilities/);
  expect(projectJev(manualPayload,"manual","wrong",2)).toBeUndefined();
  expect(projectJev(manualPayload,"manual","b",3)).toBeUndefined();
  expect(projectJev(manualPayload,"automatic","b",2)).toBeUndefined();
  expect(projectJev({...manualPayload,joins:[{...manualPayload.joins[0],boundary_seconds:27}]},"manual","b",2)).toBeUndefined();
  expect(projectJev({...automaticPayload,shortlist:{reason:"technical_checks_support_listening",state:"needs_review"}},"automatic","b",2)).toBeUndefined();
  for (const locale of [es,fr,pt,ru,zh]) {
    expect(Object.keys(locale.actingJev).sort()).toEqual(Object.keys(en.actingJev).sort());
    for (const key of Object.keys(en.actingJev) as (keyof typeof en.actingJev)[]) {
      expect(locale.actingJev[key]).not.toBe(en.actingJev[key]);
      expect(locale.actingJev[key].match(/\{\{\w+\}\}/g)?.sort()).toEqual(en.actingJev[key].match(/\{\{\w+\}\}/g)?.sort());
    }
  }
});

it("uses assisted evidence on explicit capability, never sends approval keys, and replays only the same mode and receipt", async () => {
  const fn = vi.spyOn(globalThis,"fetch").mockImplementation(async () => Response.json({job_id:"local-je"}));
  const follow = vi.mocked(followJob).mockResolvedValueOnce({advisory:automaticPayload}).mockResolvedValueOnce({advisory:automaticPayload});
  let stale = false;
  const bind = (enabled?: boolean) => actingTransport.bind({pid:"book",editor:"editor",nonce:"nonce",revision:4},
    "b",{key:"b",source:"library",pairs:[{take:2,planId:"saved"}]},[],() => { if (stale) throw Error("stale"); },
    () => {},false,false,false,enabled).pairs!.get(2)!;
  expect(bind().advisory).toBeUndefined();
  const inspect = bind(true).advisory!;
  const signal = new AbortController().signal;
  await expect(inspect({...comparison,mode:"line"},"automatic",signal)).rejects.toThrow();
  await expect(inspect(comparison,"automatic",signal)).resolves.toMatchObject({shortlist:"technical_checks_support_listening"});
  await expect(inspect(comparison,"manual",signal)).rejects.toThrow();
  await inspect(comparison,"automatic",signal);
  const [url,init] = fn.mock.calls[0];
  expect(url).toMatch(/\/performance\/evidence$/);
  const data = JSON.parse(String(init?.body));
  expect(data).toEqual({request_id:expect.any(String),expected_revision:4,view:"assisted",advisory:"jev_auto",mode:"neighbors",
    block:"b",plan_id:"saved",candidate_take:2,approved_take:1,comparison:"fresh",fingerprint:"finger"});
  expect(JSON.parse(String(fn.mock.calls[1][1]?.body))).toEqual(data);
  expect(follow).toHaveBeenCalledWith("local-je","analyze");
  stale = true;
  await expect(inspect(comparison,"automatic",signal)).rejects.toThrow("stale");
  expect(fn).toHaveBeenCalledTimes(2);
});

function fixture(canAccept = true) {
  const el = document.createElement("div"); document.body.append(el);
  const root = createRoot(el);
  vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => undefined);
  const compare = vi.spyOn(directorApi,"compare").mockResolvedValue({job_id:"compare"});
  const generate = vi.spyOn(directorApi,"candidate").mockRejectedValue(new Error("must not generate"));
  vi.mocked(followJob).mockImplementation(async () => ({...comparison,can_accept:canAccept}));
  const approve = vi.fn(async () => {});
  const inspect = vi.fn(async (_c: Comparison, mode: "manual" | "automatic", signal: AbortSignal) => {
    signal.throwIfAborted();
    return projectJev(mode === "manual" ? manualPayload : automaticPayload,mode,"b",2)!;
  });
  const scope: ActingScope = {key:"fresh",revision:4,source:"library",styles:[],analyze:vi.fn(),preview:vi.fn(),apply:vi.fn(),audition:vi.fn(),
    pairs:new Map([[2,{planId:"p",approve,advisory:inspect}]])};
  const render = (value = scope) => act_(() => root.render(h(ActingContext.Provider,{value:{pid:"p",blocks:new Map([["b",value]])}},
    h(DirectorCompare,{pid:"p",block:original,engine:"higgs",voices:[],language:"en",audition:2,
      flush:async () => {},onClose:vi.fn(),onAccepted:vi.fn(),onRefresh:vi.fn()}))));
  const button = (name: string) => [...el.querySelectorAll("button")].find(e => e.textContent === name);
  const click = (name: string) => act_(() => button(name)!.click());
  return {el,scope,render,button,click,compare,generate,inspect,approve,close:async () => { await act_(() => root.unmount()); el.remove(); }};
}

it("keeps Jev off in blind review, focus and injected clicks do nothing, dedicated assisted review stays read-only", async () => {
  const a = fixture();
  try {
    await a.render();
    expect(a.button(en.actingJev.open)?.hasAttribute("data-person-only")).toBe(true);
    expect(a.button(en.actingJev.open)?.getAttribute("aria-describedby")).toContain("-jev");
    await act_(() => a.button(en.actingJev.open)?.focus());
    expect(a.compare).not.toHaveBeenCalled();
    trusted = false;
    await a.click(en.actingJev.open);
    expect(a.button(en.actingJev.back)).toBeUndefined();
    trusted = true;
    await a.click("directorReview.compareCandidates");
    expect(a.button(en.actingJev.open)).toBeUndefined();
    expect(a.el.textContent).not.toContain(en.actingJev.evaluated);
    expect(a.inspect).not.toHaveBeenCalled();
    await a.click("directorReview.equivalent"); // tie, not a preference or approval.
    await a.click(en.actingJev.open);
    expect(a.button("directorReview.acceptCandidate")).toBeUndefined();
    expect(a.button("directorReview.newCandidate")).toBeUndefined();
    expect(a.compare).toHaveBeenCalledOnce(); // reuses same saved comparison.
    expect(a.inspect).not.toHaveBeenCalled();
    trusted = false;
    await a.click(en.actingJev.run);
    expect(a.inspect).not.toHaveBeenCalled();
    trusted = true;
    await a.click(en.actingJev.run);
    expect(a.inspect).toHaveBeenCalledWith(expect.objectContaining({candidate_take:2}),"manual",expect.any(AbortSignal));
    expect(a.el.textContent).toContain("Kept clip, candidate #2 (en): 0–3.25 s");
    expect(a.el.textContent).toContain("takes #22 → #2: montage 22–26 s, join at 24 s");
    expect(a.el.textContent).not.toContain("private-neighbor");
    expect(a.approve).not.toHaveBeenCalled();
    expect(a.generate).not.toHaveBeenCalled();
    await a.click(en.actingJev.back);
    expect(a.el.textContent).not.toContain("Kept clip, candidate");
    expect(a.button("directorReview.acceptCandidate")).toBeUndefined();
  } finally { await a.close(); }
});

it("auto runs once only after a person opts in and obtains an eligible comparison; stale completion is discarded", async () => {
  const a = fixture();
  let resolve!: (v: ReturnType<typeof projectJev>) => void;
  try {
    a.inspect.mockImplementationOnce(() => new Promise(ok => {resolve = (r) => ok(r!);}));
    await a.render();
    await a.click(en.actingJev.open);
    expect(a.button(en.actingJev.auto)?.getAttribute("aria-pressed")).toBe("false");
    await a.click(en.actingJev.auto);
    expect(a.inspect).not.toHaveBeenCalled();
    expect(a.compare).not.toHaveBeenCalled();
    await a.click("directorReview.compareCandidates");
    await act_(async () => { await new Promise(ok => setTimeout(ok,10)); });
    expect(a.inspect).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({candidate_take:2}),"automatic",expect.any(AbortSignal));
    const signal = a.inspect.mock.calls[0][2];
    await a.render({...a.scope,key:"changed",revision:5});
    expect(signal.aborted).toBe(true);
    await act_(() => resolve(projectJev(automaticPayload,"automatic","b",2)));
    expect(a.el.textContent).not.toContain(en.actingJev.technical_checks_support_listening);
    expect(a.approve).not.toHaveBeenCalled();
  } finally { await a.close(); }

  const stale = fixture(false);
  try {
    await stale.render();
    await stale.click(en.actingJev.open);
    await stale.click(en.actingJev.auto);
    await stale.click("directorReview.compareCandidates");
    expect(stale.inspect).not.toHaveBeenCalled();
    expect(stale.button(en.actingJev.run)).toBeUndefined();
    expect(stale.el.textContent).toContain(en.actingJev.needComparison);
    expect(stale.generate).not.toHaveBeenCalled();
  } finally { await stale.close(); }
});

it("preserves a legacy Match Previous candidate and automatic neighbors comparison through the resulting revision reload", async () => {
  const el = document.createElement("div");
  document.body.append(el);
  const root = createRoot(el);
  vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => undefined);
  const generate = vi.spyOn(directorApi,"candidate").mockResolvedValue({job_id:"generated"});
  const compare = vi.spyOn(directorApi,"compare").mockResolvedValue({job_id:"compared"});
  let finishCompare!: (result: Comparison) => void;
  vi.mocked(followJob).mockImplementation(job => job === "generated"
    ? Promise.resolve({candidate_take:2,qc_error:"candidate QC detail"})
    : new Promise(resolve => {finishCompare = resolve;}));
  const source: ActingScope = {key:"before",revision:4,source:"library",styles:[],analyze:vi.fn(),preview:vi.fn(),apply:vi.fn(),audition:vi.fn()};
  const input = block("b",{active:1,approved_take:1,takes:[take(1)]});
  const refreshed = {...input,takes:[take(1),{...take(2),source:"director_candidate"}]};
  const refresh = vi.fn();
  const previous = {block:"a",take:9,text:"Previous."};
  const render = (saved: typeof input, scope?: ActingScope, pid = "p") => act_(() =>
    root.render(h(ActingContext.Provider, {value:scope ? {pid,blocks:new Map([["b",scope]])} : null},
      h(DirectorCompare,{pid,block:saved,engine:"higgs",voices:[],language:"en",previous,flush:async () => {},
        onClose:vi.fn(),onAccepted:vi.fn(),onRefresh:refresh}))));
  const button = (name: string) => [...el.querySelectorAll("button")].find(e => e.textContent === name);
  try {
    await render(input,source);
    await act_(() => button("directorReview.matchPrevious")!.click());
    expect(refresh).toHaveBeenCalledOnce();
    expect(compare).toHaveBeenCalledExactlyOnceWith("p","b",2,"neighbors",undefined);
    // First the saved revision supersedes the editor context; then a new
    // lease arrives while the already-started comparison is still pending.
    await render(refreshed,undefined);
    await render(refreshed,{...source,key:"after",revision:5});
    await act_(() => finishCompare(comparison));
    expect(button("directorReview.reveal")).toBeDefined();
    expect(el.textContent).toContain("candidate QC detail");
    expect(el.querySelector<HTMLSelectElement>("select:has(option[value='2'])")?.value).toBe("2");
    expect(generate).toHaveBeenCalledOnce();
    expect(compare).toHaveBeenCalledOnce();
    // Another editor with the same stable block ID cannot inherit its state.
    await render(refreshed,undefined,"different-project");
    expect(button("directorReview.reveal")).toBeUndefined();
    expect(el.textContent).not.toContain("candidate QC detail");
  } finally { await act_(() => root.unmount()); el.remove(); }
});

it("discards a late managed compare on lease replacement and never enables legacy acceptance for the take", async () => {
  const a = fixture();
  let finish!: (result: Comparison) => void;
  vi.mocked(followJob).mockImplementationOnce(() => new Promise(resolve => {finish = resolve;}));
  try {
    await a.render();
    await a.click("directorReview.compareCandidates");
    await a.render({...a.scope,key:"other-lease",revision:5,pairs:undefined});
    await act_(() => finish(comparison));
    expect(a.el.querySelector("audio")).toBeNull();
    expect(a.button("directorReview.reveal")).toBeUndefined();
    expect(a.button("directorReview.acceptCandidate")).toBeUndefined();
    expect(a.approve).not.toHaveBeenCalled();
  } finally { await a.close(); }
});
