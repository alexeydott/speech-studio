import { createElement as h, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import BlockRow from "../src/components/speech/BlockRow";
import { act_ } from "./support/mount";
import { block, speechProject, take } from "./support/factories";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string) => key, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
vi.mock("../src/components/speech/VoicePicker", () => ({default: () => null}));
vi.mock("../src/components/voices/RefTrim", () => ({default: () => null}));
afterEach(() => vi.restoreAllMocks());

it("without Acting access blocks managed selection, pin and approval without blocking ordinary takes", async () => {
  vi.spyOn(globalThis,"fetch").mockImplementation(async () => Response.json({voices:[]}));
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  const patch = vi.fn();
  const directorReview = vi.fn();
  const actions = new Proxy({patch,directorReview}, {
    get: (target,key) => key in target ? Reflect.get(target,key) : () => {},
  }) as unknown as ComponentProps<typeof BlockRow>["a"];
  const active = block("b",{
    active:2,takes:[take(1),{...take(2),source:"acting"}, {...take(3),source:"acting_candidate"}, take(4)],
  });
  const render = (b = active) => act_(() => root.render(h(BlockRow,{
    pid:"p",engine:"higgs",projectEngine:"higgs",projectLang:"en",speakerEngine:null,voice:null,
    block:b,index:0,state:"ready",rendering:false,playing:false,playingTake:null,
    simple:false,variants:null,inheritedParams:speechProject().settings.params,projectParams:speechProject().settings.params,oneVoice:false,tint:"",stressing:false,doubts:[],
    selected:false,selecting:false,open:true,side:null,a:actions,managedTakes:new Set([4]),
  })));
  const pick = () => box.querySelector<HTMLSelectElement>('select[aria-label="speech.takes"]')!;
  const pin = () => box.querySelector<HTMLButtonElement>('button[aria-label="speech.pinTake"]')!;
  const approve = () => [...box.querySelectorAll<HTMLButtonElement>('button[role="radio"]')].find(x => x.textContent === "review.approved")!;
  try {
    await render();
    expect(pick().value).toBe("2");
    expect(pick().querySelector<HTMLOptionElement>('option[value="3"]')?.disabled).toBe(true);
    expect(pick().querySelector<HTMLOptionElement>('option[value="4"]')?.disabled).toBe(true);
    expect(pin().disabled).toBe(true);
    expect(approve().disabled).toBe(true);
    expect(box.textContent).toContain("review.managedTakeOff");
    await act_(() => {
      pin().click(); approve().click();
      pick().value = "3"; pick().dispatchEvent(new Event("change",{bubbles:true}));
    });
    expect(patch).not.toHaveBeenCalled();
    const compare = [...box.querySelectorAll("button")].find(x => x.textContent === "directorReview.openCompare")!;
    await act_(() => compare.click());
    expect(directorReview).toHaveBeenCalledOnce();
    expect(patch).not.toHaveBeenCalled();
    await act_(() => {pick().value = "1";pick().dispatchEvent(new Event("change",{bubbles:true}));});
    expect(patch).toHaveBeenCalledWith({active:1});
    await render({...active,active:1});
    expect(pin().disabled).toBe(false);
    expect(approve().disabled).toBe(false);
    await act_(() => {pin().click();approve().click();});
    expect(patch).toHaveBeenCalledWith({pinned:1});
    expect(patch).toHaveBeenCalledWith({review:"approved"});
    await render({...active,pinned:2});
    await act_(() => pin().click());
    expect(patch).toHaveBeenCalledWith({pinned:null});
  } finally { await act_(() => root.unmount()); box.remove(); }
});
