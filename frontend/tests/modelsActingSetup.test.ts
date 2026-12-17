import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ModelsSection from "../src/components/setup/ModelsSection";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async (importOriginal) => ({
  ...await importOriginal<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));

afterEach(() => { vi.unstubAllGlobals(); });

it("installs and redownloads WeSpeaker through confirmed setup without changing voicing", async () => {
  const downloads: unknown[] = [];
  const selectionWrites: string[] = [];
  let installed = false;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = new URL(input instanceof Request ? input.url : String(input), window.location.href).pathname;
    if (path === "/engine/capabilities") return Response.json({ selection: { tts_provider: "local", tts_engine: "higgs" } });
    if (path === "/engine/select" && init?.method === "POST") selectionWrites.push(path);
    if (path === "/setup/status") return Response.json({
      components: [{ id: "wespeaker", name: "WeSpeaker", requirement: "optional", delivery: "download",
        size: 26530309, bytesOnDisk: installed ? 26530309 : 0, spaceNeeded: 26530309, installed }],
      active: null, gpu: { cards: [], cudaBuild: null, cuda13Ok: false },
    });
    if (path === "/setup/download" && init?.method === "POST") {
      downloads.push(JSON.parse(String(init.body)));
      installed = true;
      return Response.json({ download: null });
    }
    return Response.json({});
  }));

  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const action = (selector: string, label: string) => {
    const button = [...container.querySelectorAll<HTMLButtonElement>(selector)].find((item) => item.textContent === label);
    expect(button).toBeDefined();
    return act_(() => { button!.click(); });
  };
  try {
    await act_(() => root.render(createElement(ModelsSection)));
    expect(container.textContent).toContain("audioTools.actingChecksHint");
    expect(downloads).toEqual([]);

    await action('[data-model="wespeaker"] button', "setup.downloadOne");
    expect(downloads).toEqual([]);
    await action('[role="alertdialog"] button', "common.cancel");
    expect(downloads).toEqual([]);

    await action('[data-model="wespeaker"] button', "setup.downloadOne");
    await action('[role="alertdialog"] button', "setup.downloadOne");
    expect(downloads).toEqual([{ ids: ["wespeaker"] }]);
    await action('[data-model="wespeaker"] button', "settings.redownload");
    await action('[role="alertdialog"] button', "setup.downloadOne");
    expect(downloads).toEqual([{ ids: ["wespeaker"] }, { ids: ["wespeaker"] }]);
    expect(selectionWrites).toEqual([]);
  } finally {
    await act_(() => root.unmount());
    container.remove();
  }
});
