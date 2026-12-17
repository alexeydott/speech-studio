import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import SampleCapture, { type CaptureDriver } from "../src/components/performance/SampleCapture";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async (original) => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key }),
}));

const preview = { assetId: "temp", audio: {from:0,to:8000,sampleRate:16000,format:"pcm_s16le_mono",hash:"a".repeat(64)},
  expiresInSeconds:600,peaks:[0.2,0.1],quality:[] };
const driver = ():CaptureDriver => ({
  devices: vi.fn(async () => ["test"]), start: vi.fn(async () => "mic"),
  pulse: vi.fn(async () => 0.4), stop: vi.fn(async () => preview),
  stage: vi.fn(async () => preview), listen: vi.fn(async () => new Blob()),
  cancel: vi.fn(async () => undefined), saveSample: vi.fn(async () => undefined),
});
const cleanup: Array<() => Promise<void>> = [];
afterEach(async () => { for (const close of cleanup.splice(0)) await close(); vi.restoreAllMocks(); });

async function mount(d: CaptureDriver) {
  const div = document.createElement("div");
  document.body.append(div);
  const root = createRoot(div);
  const onConfirmed = vi.fn();
  const render = (scopeKey:string) => act_(() => root.render(createElement(SampleCapture, {
    scopeKey, driver: d, take:{block:"b1",take:3}, onConfirmed,
  })));
  await render("old");
  cleanup.push(async () => { await act_(() => root.unmount()); div.remove(); });
  const button = (key:string) => [...div.querySelectorAll("button")].find(b => b.textContent === key)!;
  const change = async (el:HTMLInputElement, value:string) => act_(() => {
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(el,value);
    el.dispatchEvent(new Event("input",{bubbles:true}));
  });
  const authorize = async () => {
    await change(div.querySelector<HTMLInputElement>("input[maxlength]")!, "zh-Hans");
    await act_(() => div.querySelector<HTMLInputElement>("input[type=checkbox]")!.click());
  };
  return {div,button,change,authorize,render,onConfirmed};
}

it("requires consent and a user gesture even with an explicitly chosen sample language",async () => {
  const d=driver();
  const {authorize,button}=await mount(d);
  const mic=button("voices.recordStart");
  expect(mic.disabled).toBe(true);
  expect(mic.hasAttribute("data-person-only")).toBe(true);
  expect(mic.getAttribute("aria-describedby")).toContain("-recording");
  await authorize();
  expect(mic.disabled).toBe(false);
  await act_(()=>mic.click());
  expect(d.start).not.toHaveBeenCalled();
});

it("disposes a late stage reply after a text, audio or timing revision change",async () => {
  const d=driver();
  let resolve!: (v:typeof preview)=>void;
  d.stage=vi.fn(()=>new Promise<typeof preview>(r=>{resolve=r;}));
  const {authorize,button,render}=await mount(d);
  await authorize();
  await act_(()=>button("actingCapture.take").click());
  await render("new");
  await act_(()=>resolve(preview));
  expect(d.cancel).toHaveBeenCalledWith("temp");
  expect(d.listen).not.toHaveBeenCalled();
  expect(d.saveSample).not.toHaveBeenCalled();
});

it("keeps the original take and confirms only the requested native frame range",async () => {
  vi.spyOn(URL,"createObjectURL").mockReturnValue("blob:test");
  const revoke=vi.spyOn(URL,"revokeObjectURL").mockImplementation(()=>{});
  const d=driver();
  const {div,button,change,authorize,onConfirmed}=await mount(d);
  await authorize();
  await act_(()=>button("actingCapture.take").click());
  expect(d.stage).toHaveBeenCalledWith({purpose:"style",consent:true,sampleLang:"zh-Hans",storage:"parameters"},{block:"b1",take:3});
  await change(div.querySelector<HTMLInputElement>("input[type=range]")!,"1200");
  await act_(()=>button("actingCapture.confirm").click());
  expect(d.saveSample).toHaveBeenCalledWith("temp",[1200,8000],true);
  expect(onConfirmed).toHaveBeenCalledTimes(1);
  expect(d.cancel).not.toHaveBeenCalled();
  expect(revoke).toHaveBeenCalledWith("blob:test");
});
