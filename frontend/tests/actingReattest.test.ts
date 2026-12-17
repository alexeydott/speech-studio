import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import DirectorCompare from "../src/components/speech/DirectorCompare";
import { ActingContext, type ActingScope } from "../src/lib/performance/editor";
import { directorApi, type Comparison } from "../src/lib/directorReview";
import { act_ } from "./support/mount";
import { block, take } from "./support/factories";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t:(key: string, meta?: {side?: string}) => meta?.side ? key + ":" + meta.side : key, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => true,
}));
const original = block("b",{active:1,approved_take:1,takes:[take(1),take(2)]});
const comparison = { candidate_take:2, approved_take:1, reference_take:1, mode:"neighbors", can_accept:true,
  comparison:"fresh", fingerprint:"finger", duration_delta:0, text_changed:false,
  sides:[{take:1,reference:true,anchor:0,playback_duration:1},{take:2,reference:false,anchor:0,playback_duration:1}],
} as Comparison;

it("offers explicit fresh restored review but never auto-approves; changes of scope clear the proof", async () => {
  const el = document.createElement("div"), root = createRoot(el);
  vi.spyOn(HTMLMediaElement.prototype,"pause").mockImplementation(() => undefined);
  vi.spyOn(Math,"random").mockReturnValue(0.99);
  const legacy = vi.spyOn(directorApi,"compare");
  const approve = vi.fn(async () => {});
  const reattestCompare = vi.fn(async () => comparison), clearReattestation = vi.fn();
  const scope: ActingScope = {key:"old",revision:4,source:"library",styles:[],analyze:vi.fn(),preview:vi.fn(),apply:vi.fn(),audition:vi.fn(),
    pairs:new Map([[2,{planId:"p",reason:"acting_conflict",reattestCompare,approve,clearReattestation}]]) };
  const render = (value: ActingScope) => act_(() => root.render(h(ActingContext.Provider,{value:{pid:"p",blocks:new Map([["b",value]])}},
    h(DirectorCompare,{pid:"p",block:original,engine:"higgs",voices:[],language:"ru",audition:2,flush:async () => {},onClose:vi.fn(),onAccepted:vi.fn(),onRefresh:vi.fn()}))));
  const button = (key: string) => [...el.querySelectorAll("button")].find(el => el.textContent === key);
  try {
    await render(scope);
    expect(button("directorReview.compareCandidates")).toBeUndefined();
    expect(button("actingReattest.compare")?.hasAttribute("data-person-only")).toBe(true);
    expect(button("actingReattest.compare")?.getAttribute("aria-describedby")).toContain("-history");
    expect(reattestCompare).not.toHaveBeenCalled();
    await act_(() => button("actingReattest.compare")!.click());
    expect(legacy).not.toHaveBeenCalled();
    expect(approve).not.toHaveBeenCalled();
    expect(button("directorReview.acceptCandidate")).toBeUndefined();
    await act_(() => button("styleEditor.prefer:directorReview.sideB")!.click());
    expect(button("directorReview.acceptCandidate")?.disabled).toBe(false);
    expect(approve).not.toHaveBeenCalled();
    await render({...scope,key:"new",revision:5});
    expect(clearReattestation).toHaveBeenCalledOnce();
    expect(button("directorReview.acceptCandidate")).toBeUndefined();
    expect(approve).not.toHaveBeenCalled();
  } finally {
    await act_(() => root.unmount());
    vi.restoreAllMocks();
  }
});
