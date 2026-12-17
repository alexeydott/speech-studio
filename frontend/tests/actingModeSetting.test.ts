import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ActingModeSetting from "../src/components/settings/ActingModeSetting";
import { actingModeSetting, type ActingModeStatus } from "../src/lib/actingModeSetting";
import { BASE } from "../src/lib/api";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key: string) => key}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(),
  byPerson: (e: {detail: number}) => e.detail === 1,
}));

const initial: ActingModeStatus = {enabled:false,partial:false,active:false,lineActive:false,restartRequired:false,canWrite:true};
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
it("reports legacy partial setup without making the user switch off before enabling the line tools", async () => {
  const write = vi.spyOn(actingModeSetting,"set").mockResolvedValue({
    ...initial,enabled:true,active:true,restartRequired:true,
  });
  const m = await mount({...initial,active:true,partial:true});
  expect(m.control().getAttribute("aria-checked")).toBe("false");
  expect(m.el.textContent).toContain("actingModeSetting.partial");
  await m.personClick();
  expect(write).toHaveBeenCalledExactlyOnceWith(true);
  expect(m.control().getAttribute("aria-checked")).toBe("true");
  expect(m.el.textContent).not.toContain("actingModeSetting.partial");
});

it("uses only the desktop's origin for settings at the canonical HTTP port", async () => {
  const token = "b".repeat(64);
  vi.stubGlobal("window", {
    location: {origin:"http://127.0.0.1",href:"http://127.0.0.1/"},
    __SPEECH_ACTING_SETTINGS_TOKEN__: token,
  });
  const network = vi.spyOn(globalThis,"fetch").mockImplementation(async () => Response.json(initial));
  try {
    expect((await actingModeSetting.get()).canWrite).toBe(true);
    const [getUrl,getInit] = network.mock.calls[0]!;
    expect(getUrl).toBe("/settings/acting");
    expect(getInit).toMatchObject({redirect:"error",credentials:"same-origin"});
    expect(new Headers(getInit?.headers).has("x-speech-settings-token")).toBe(false);

    await actingModeSetting.set(true);
    const [putUrl,putInit] = network.mock.calls[1]!;
    expect(putUrl).toBe("/settings/acting");
    expect(putInit).toMatchObject({method:"PUT",redirect:"error",credentials:"same-origin"});
    expect(new Headers(putInit?.headers).get("x-speech-settings-token")).toBe(token);

    vi.stubGlobal("window", {
      location: {origin:"http://127.0.0.1",href:"http://127.0.0.1/"},
      __TAURI_INTERNALS__: {},
    });
    expect((await actingModeSetting.get()).canWrite).toBe(false);
    expect(network.mock.calls[2]![0]).toBe("/settings/acting");
    await expect(actingModeSetting.set(true)).rejects.toThrow("requires the desktop");
    expect(network).toHaveBeenCalledTimes(3);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("retains the configured API transport for standalone browser reads, without write access", async () => {
  const network = vi.spyOn(globalThis,"fetch").mockImplementation(async () => Response.json(initial));
  const status = await actingModeSetting.get();
  expect(network.mock.calls[0]![0]).toBe(`${BASE}/settings/acting`);
  expect(status.canWrite).toBe(false);
  await expect(actingModeSetting.set(true)).rejects.toThrow("requires the desktop");
  expect(network).toHaveBeenCalledTimes(1);
});
