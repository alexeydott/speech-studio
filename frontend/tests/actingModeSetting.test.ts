import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ActingModeSetting from "../src/components/settings/ActingModeSetting";
import { actingModeSetting, type ActingModeStatus } from "../src/lib/actingModeSetting";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key: string) => key}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(),
  byPerson: (e: {detail: number}) => e.detail === 1,
}));

const initial: ActingModeStatus = {enabled:false,active:false,lineActive:false,restartRequired:false,canWrite:true};
const clean: Array<() => Promise<void>> = [];
afterEach(async () => { for (const fn of clean.splice(0)) await fn(); vi.restoreAllMocks(); });

async function mount(initialStatus: ActingModeStatus) {
  vi.spyOn(actingModeSetting,"get").mockResolvedValue(initialStatus);
  const el = document.createElement("div"), root = createRoot(el);
  clean.push(() => act_(() => root.unmount()));
  await act_(() => root.render(createElement(ActingModeSetting)));
  const control = () => el.querySelector<HTMLButtonElement>('[role="switch"]')!;
  return { el,control,personClick: () => act_(() => control().dispatchEvent(new MouseEvent("click",{bubbles:true,detail:1}))) };
}

it("starts off, requires the person's click, saves a preference and shows that a restart is needed", async () => {
  const write = vi.spyOn(actingModeSetting,"set").mockResolvedValue({...initial,enabled:true,restartRequired:true});
  const m = await mount(initial);
  expect(m.control().getAttribute("aria-checked")).toBe("false");
  expect(m.control().hasAttribute("data-person-only")).toBe(true);
  await act_(() => m.control().click());
  expect(write).not.toHaveBeenCalled();
  await m.personClick();
  expect(write).toHaveBeenCalledExactlyOnceWith(true);
  expect(m.control().getAttribute("aria-checked")).toBe("true");
  expect(m.el.querySelector('[role="status"]')?.textContent).toBe("actingModeSetting.restart");
});

it("does not offer writes from a read-only window and leaves the previous setting on failure", async () => {
  const write = vi.spyOn(actingModeSetting,"set").mockRejectedValue(new Error("permission"));
  const m = await mount({...initial,canWrite:false});
  expect(m.control().disabled).toBe(true);
  expect(m.el.textContent).toContain("actingModeSetting.desktopOnly");
  await m.personClick();
  expect(write).not.toHaveBeenCalled();

  const writable = await mount(initial);
  await writable.personClick();
  expect(writable.control().getAttribute("aria-checked")).toBe("false");
  expect(writable.el.querySelector('[role="alert"]')?.textContent).toBe("actingModeSetting.saveFailed");
});