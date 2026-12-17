import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import PrivateLineAudition from "../src/components/performance/PrivateLineAudition";
import type { PrivateLineAudition as Driver, PrivateLinePlan } from "../src/lib/performance/lineEditor";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(), useTranslation: () => ({t:(id: string) => id}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => true,
}));

const plan: PrivateLinePlan = {listenOnly:true,canAudition:true,limitations:[],
  plan:{id:"private",route:"tts_line",engine:"higgs",voiceId:"voice",commands:[],losses:["limited"]}};

it.each([true,false])("requires explicit preview and render, revokes or rejects audio when closed (%s)", async finished => {
  const el = document.createElement("div"), root = createRoot(el);
  vi.spyOn(HTMLMediaElement.prototype,"canPlayType").mockReturnValue("probably");
  const create = vi.spyOn(URL,"createObjectURL").mockReturnValue("blob:private");
  const revoke = vi.spyOn(URL,"revokeObjectURL").mockImplementation(() => {});
  let done!: (audio: Blob) => void, signal!: AbortSignal;
  let mounted = true;
  const driver: Driver = {preview:vi.fn(async () => plan),audition:vi.fn<Driver["audition"]>((_plan,_losses,op) => {
    signal = op;
    return new Promise<Blob>(resolve => { done = resolve; });
  })};
  const button = (key: string) => [...el.querySelectorAll("button")].find(b => b.textContent === key)!;
  try {
    await act_(() => root.render(createElement(PrivateLineAudition,{review:"id",driver})));
    expect(driver.preview).not.toHaveBeenCalled();
    expect(driver.audition).not.toHaveBeenCalled();
    await act_(() => button("actingPrivate.preview").click());
    expect(button("actingPrivate.render").disabled).toBe(true);
    await act_(() => el.querySelector("input")!.click());
    expect(button("actingPrivate.render").hasAttribute("data-person-only")).toBe(true);
    expect(button("actingPrivate.render").getAttribute("aria-describedby")).toContain("-privateAudio");
    await act_(() => button("actingPrivate.render").click());
    expect(driver.audition).toHaveBeenCalledWith(plan,["limited"],expect.anything());
    if (finished) {
      vi.useFakeTimers();
      await act_(() => done(new Blob(["short"],{type:"audio/flac"})));
      expect(el.querySelector("audio")?.hasAttribute("autoplay")).toBe(false);
      expect(el.querySelector("audio")?.getAttribute("src")).toBe("blob:private");
      await act_(() => vi.advanceTimersByTimeAsync(120_000));
      expect(el.querySelector("audio")).toBeNull();
    }
    await act_(() => root.unmount()); mounted = false;
    if (finished) expect(revoke).toHaveBeenCalledWith("blob:private");
    else {
      expect(signal.aborted).toBe(true);
      await act_(() => done(new Blob(["late"],{type:"audio/flac"})));
      expect(create).not.toHaveBeenCalled();
    }
  } finally {
    if (mounted) await act_(() => root.unmount());
    vi.useRealTimers();
    vi.restoreAllMocks();
  }
});
