import { act, createElement, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import HiggsModel from "../src/components/setup/HiggsModel";
import ModelsSection from "../src/components/setup/ModelsSection";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }) }));
const mocks = vi.hoisted(() => ({
  selection: { tts_provider: "local", higgs_model: "D:\\models\\higgs-custom", llm_provider: "local" } as Record<string, string>,
  setSelection: vi.fn(async (key: string, value: string) => { mocks.selection[key] = value; }),
}));
vi.mock("../src/lib/api", () => ({
  api: {
    capabilities: async () => ({ selection: { ...mocks.selection }, asr_engines: [] }),
    openrouterVoices: async () => ({ voices: [], supportsRussian: null }),
    setSelection: mocks.setSelection,
  },
  llmProviderOf: () => "local",
  SELECTION_CHANGED: "selection-changed",
  slot: (selection: Record<string, unknown> | undefined, key: string) => selection?.[key],
  SetupError: class SetupError extends Error {},
}));
vi.mock("../src/lib/settingsNav", () => ({ OPEN_SETTINGS_EVENT: "open-settings", openSettings: vi.fn() }));
vi.mock("../src/lib/mcpBridge", () => ({ SETTINGS_CHANGED: "settings-changed", useChanged: vi.fn() }));
vi.mock("../src/lib/useSetupStatus", () => ({
  cachedStatus: () => null,
  useSetupStatus: () => ({
    status: { components: [], ready: true, updates: [], downloadPending: 0, driverOk: true, llamaBuild: "", llamaNote: null, modelsDir: "", freeBytes: null, gpu: { cudaBuild: null }, active: null },
    error: null, refresh: vi.fn(), adopt: vi.fn(), downloading: null, catalogue: null, catalogueErr: null, catalogueBusy: null,
    refreshCatalogue: vi.fn(), rollbackCatalogue: vi.fn(),
  }),
}));
vi.mock("../src/lib/setupText", () => ({ useDownloadErrorText: () => (value: string) => value, useGpuReasonText: () => () => "" }));
vi.mock("../src/lib/format", () => ({ fmtBytes: (value: number) => String(value) }));
vi.mock("../src/lib/programs", () => ({ takenFromLabel: () => "" }));
vi.mock("../src/components/Hint", () => ({ default: () => null }));
vi.mock("../src/components/OpenRouterKey", () => ({ default: () => null }));
vi.mock("../src/components/GoogleTts", () => ({ default: () => null, GoogleKey: () => null }));
vi.mock("../src/components/OpenRouterModelSelect", () => ({ default: () => null, OpenRouterCatalogRow: () => null }));
vi.mock("../src/components/LlmProviders", () => ({ default: () => null }));
vi.mock("../src/components/YtDlpTool", () => ({ default: () => null }));
vi.mock("../src/components/setup/AudioTools", () => ({ FishBatchTool: () => null, JevAudioTool: () => null }));
vi.mock("../src/components/ModelsFolder", () => ({ default: () => null }));
vi.mock("../src/components/GpuNotice", () => ({ default: () => null }));
vi.mock("../src/components/shell/EngineTable", () => ({ default: () => null }));
vi.mock("../src/components/DownloadProgress", () => ({ default: () => null }));
vi.mock("../src/components/RemoveComponent", () => ({ default: () => null }));
vi.mock("../src/components/ConfirmDialog", () => ({ default: () => null }));

const roots: ReturnType<typeof createRoot>[] = [];
const containers: HTMLDivElement[] = [];

function mount(element: ReturnType<typeof createElement>) {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  roots.push(root);
  containers.push(container);
  act(() => root.render(element));
  return container;
}

afterEach(() => {
  for (const root of roots.splice(0)) act(() => root.unmount());
  for (const container of containers.splice(0)) container.remove();
});

describe("Higgs model control in Settings → Models → Voicing", () => {
  it("reflects the path when settings load after the section opens, then clears it", async () => {
    const saved = "D:\\models\\higgs-custom";
    const onSave = vi.fn();
    let setPath!: (value: string) => void;
    function SettingsHarness() {
      const [path, updatePath] = useState("");
      setPath = updatePath;
      return createElement(HiggsModel, {
        key: path,
        path,
        onSave: async (value: string) => { onSave(value); updatePath(value); },
        onClear: async () => updatePath("none"),
      });
    }
    const container = mount(createElement(SettingsHarness));
    const input = container.querySelector<HTMLInputElement>("input[aria-label='settings.higgsModel']")!;
    expect(input.value).toBe("");

    await act(async () => setPath(saved));
    const savedInput = container.querySelector<HTMLInputElement>("input[aria-label='settings.higgsModel']")!;
    expect(savedInput.value).toBe(saved);
    await act(async () => container.querySelectorAll("button")[0].click());
    expect(onSave).toHaveBeenCalledWith(saved);
    await act(async () => container.querySelectorAll("button")[1].click());
    expect(container.querySelector<HTMLInputElement>("input[aria-label='settings.higgsModel']")!.value).toBe("");
    expect(container.querySelectorAll("button")).toHaveLength(1);
  });

  it("is rendered from ModelsSection with the saved path and persists Apply", async () => {
    mocks.selection.higgs_model = "D:\\models\\higgs-custom";
    mocks.setSelection.mockClear();
    const container = mount(createElement(ModelsSection, { part: "models" }));
    const input = container.querySelector<HTMLInputElement>("input[aria-label='settings.higgsModel']")!;
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(input.value).toBe("D:\\models\\higgs-custom");

    await act(async () => {
      input.value = "  D:\\models\\higgs-next  ";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      container.querySelector<HTMLButtonElement>("button")!.click();
    });
    expect(mocks.setSelection).toHaveBeenCalledWith("higgs_model", "D:\\models\\higgs-next");
  });

  it("clears the selected path and shows a rejected selection error", async () => {
    const onClear = vi.fn();
    const container = mount(createElement(HiggsModel, {
      path: "D:\\models\\higgs-custom",
      onSave: async () => { throw new Error("folder must contain one GGUF"); },
      onClear,
    }));
    const input = container.querySelector<HTMLInputElement>("input[aria-label='settings.higgsModel']")!;
    await act(async () => {
      input.value = "D:\\models\\invalid";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      container.querySelector<HTMLButtonElement>("button")!.click();
    });
    expect(container.querySelector("[role='alert']")?.textContent).toBe("folder must contain one GGUF");

    await act(async () => container.querySelectorAll("button")[1].click());
    expect(onClear).toHaveBeenCalledOnce();
    expect(input.value).toBe("");
  });
});
