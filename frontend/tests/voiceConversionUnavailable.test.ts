import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { ActingContext, type ActingScope } from "../src/lib/performance/editor";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { block } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(),
  useEngines: () => [],
}));

it("only shows the unavailable conversion note in the active line editor, without a fallback", async () => {
  const el = document.createElement("div");
  const root = createRoot(el);
  const row = block("b", "The original line.");
  const scope: ActingScope = {
    key: "known", revision: 7, source: "library", styles: [], openLine: vi.fn(),
    analyze: vi.fn(), preview: vi.fn(), apply: vi.fn(), audition: vi.fn(),
  };
  const dialog = h(DeliveryDialog, { pid: "book", block: row, voice: null, number: 1,
    engine: "drama3", onClose: vi.fn(), onCompare: vi.fn(), onApply: vi.fn() });
  const draw = (active?: ActingScope) => act_(() => root.render(h(ActingContext.Provider, {
    value: active ? { pid: "book", blocks: new Map([["b", active]]) } : null,
  }, dialog)));
  const title = "actingLine.voiceConversionTitle";
  const getNote = () => el.querySelector(`aside[aria-label="${title}"]`);
  try {
    await draw();
    expect(getNote()).toBeNull();
    expect(el.textContent).not.toContain("actingLine.title");
    await draw({ ...scope, openLine: undefined });
    expect(getNote()).toBeNull();
    expect(el.textContent).not.toContain("actingLine.title");
    await draw(scope);
    expect(getNote()).toBeNull();
    const open = [...el.querySelectorAll("button")].find(b => b.textContent === "actingLine.title")!;
    await act_(() => open.click());
    const note = getNote();
    expect(note?.textContent).toContain("actingLine.voiceConversionUnavailable");
    expect(note?.querySelector("button, a, audio, input, [tabindex]")).toBeNull();
    expect(scope.openLine).not.toHaveBeenCalled();
    expect(scope.analyze).not.toHaveBeenCalled();
    expect(scope.preview).not.toHaveBeenCalled();
    expect(scope.apply).not.toHaveBeenCalled();
    expect(scope.audition).not.toHaveBeenCalled();
    await act_(() => open.click());
    expect(getNote()).toBeNull();
  } finally {
    await act_(() => root.unmount());
  }
});
