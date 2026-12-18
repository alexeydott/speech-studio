import { act, createElement, useState, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { describe, it, expect, vi } from "vitest";
import OwnParams from "../src/components/speech/OwnParams";
import { emptyBlock } from "../src/lib/blockEdits";
import { MAX_RENDER_SEED, readBlockSeed, type SpeechParams } from "../src/lib/speech";

vi.mock("react-i18next", async (original) => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, args?: { value?: string; mode?: string; take?: number; seed?: number }) =>
      args?.take !== undefined ? [key, args.take, args.seed].join(" ") : args?.value ? [key, args.value, args.mode].join(" ") : key,
  }),
}));
vi.mock("../src/lib/engines", () => ({ useEngines: () => [
  { id: "drama3", deterministic_seed: true, seed_modes: ["fixed", "inc", "dec", "random"],
    params: [{ key: "temperature", kind: "float", min: 0, max: 2, step: 0.01, default: 0.9 }] },
  { id: "openrouter", deterministic_seed: false, seed_modes: [], params: [] },
] }));

const base: SpeechParams = {
  temperature: 0.4, top_k: 20, top_p: 0.9, seed_mode: "fixed", seed: 87, max_tokens: 0, steps: 0, speed: 1,
};
const speaker = { ...base, seed: 19, temperature: 0.27 };

type Props = ComponentProps<typeof OwnParams>;
function mount() {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  return {
    el,
    draw: (props: Props) => act(() => root.render(createElement(OwnParams, props))),
    render: (C: () => ReturnType<typeof createElement>) => act(() => root.render(createElement(C))),
    input: () => el.querySelector<HTMLInputElement>('input[inputmode="numeric"]')!,
    toggle: () => el.querySelector<HTMLInputElement>('input[type="checkbox"]')!,
    reset: () => [...el.querySelectorAll("button")].find(b => b.textContent === "speech.blockSeedReset"),
    async close() { await act(() => root.unmount()); el.remove(); },
  };
}

describe("block seed next to the existing own-parameters switch", () => {
  it("parses the unsigned engine range without treating zero as empty or random", () => {
    expect(readBlockSeed("")).toBeUndefined();
    expect(readBlockSeed("0")).toBe(0);
    expect(readBlockSeed(String(MAX_RENDER_SEED))).toBe(MAX_RENDER_SEED);
    for (const raw of ["-1", "2e3", "1.4", " 2", String(MAX_RENDER_SEED + 1)]) {
      expect(readBlockSeed(raw)).toBeUndefined();
    }
    expect(emptyBlock("new-block", "Narrator").seed_override).toBeNull();
  });

  it("shows the project number on opening, uses the existing toggle, and leaves other sampling alone", async () => {
    const m = mount();
    const change = vi.fn();
    const seedChange = vi.fn();
    const props: Props = {
      engine: "drama3", value: null, inherited: speaker, onChange: change, label: "Own block parameters",
      blockSeed: { value: null, project: base, onChange: seedChange },
    };
    try {
      await m.draw(props);
      expect(m.input().value).toBe("87");
      expect(m.input().disabled).toBe(true);
      expect(m.input().closest("label")!.parentElement!.parentElement).toBe(m.toggle().closest("label")!.parentElement);
      expect(seedChange).not.toHaveBeenCalled();
      expect(change).not.toHaveBeenCalled();
      await act(() => m.toggle().click());
      expect(change).toHaveBeenLastCalledWith({ ...speaker, seed: 87, seed_mode: "fixed" });
      await m.draw({ ...props, value: change.mock.lastCall![0] });
      expect(m.input().disabled).toBe(false);
      expect(m.input().value).toBe("87");
      expect(seedChange).not.toHaveBeenCalled();
      await act(() => m.toggle().click());
      expect(change).toHaveBeenLastCalledWith(null);
    } finally { await m.close(); }
  });

  it("preserves legacy input, resets to the live project number and makes Random, unsupported and one voice nonoperative", async () => {
    const m = mount();
    const onChange = vi.fn();
    const seedChange = vi.fn();
    const props: Props = {
      engine: "drama3", value: speaker, inherited: speaker, onChange, label: "Own parameters",
      blockSeed: { value: undefined, project: base, onChange: seedChange },
    };
    try {
      await m.draw({ ...props, value: null });
      await act(() => m.toggle().click());
      expect(onChange).toHaveBeenLastCalledWith(speaker);
      expect(seedChange).not.toHaveBeenCalled();
      onChange.mockClear();
      await m.draw(props);
      expect(m.input().placeholder).toBe("19");
      expect(m.el.textContent).toContain("speech.blockSeedLegacy");
      expect(seedChange).not.toHaveBeenCalled();
      await act(() => m.reset()!.click());
      expect(seedChange).toHaveBeenCalledWith(null);
      const changed = { ...props.blockSeed!, value: null, project: { ...base, seed: 92 } };
      await m.draw({ ...props, blockSeed: changed });
      expect(m.input().placeholder).toBe("92");
      const zero = { ...changed, value: 0 };
      await m.draw({ ...props, blockSeed: zero });
      expect(m.input().value).toBe("0");
      expect(m.input().disabled).toBe(false);
      await m.draw({ ...props, blockSeed: { ...zero, locked: "oneVoice" } });
      expect(m.el.textContent).toContain("speech.blockSeedOneVoice");
      expect(m.input().value).toBe("92");
      expect(m.input().disabled).toBe(true);
      await m.draw({ ...props, blockSeed: { ...zero, project: { ...base, seed_mode: "random" } } });
      expect(m.input().placeholder).toBe("speech.seed_random");
      expect(m.el.textContent).toContain("speech.blockSeedRandom");
      expect(m.input().disabled).toBe(true);
      expect(m.reset()).not.toBeUndefined();
      await m.draw({ ...props, engine: "openrouter", blockSeed: zero });
      expect(m.el.textContent).toContain("speech.blockSeedUnsupported");
      expect(m.input().disabled).toBe(true);
      expect(onChange).not.toHaveBeenCalled();
    } finally { await m.close(); }
  });

  it("shows the backend next seed only for the matching saved base, including a wrapped zero", async () => {
    const m = mount();
    const blockSeed = {
      value: null, project: { ...base, seed_mode: "inc" as const, seed: MAX_RENDER_SEED },
      nextForVisibleBlock: true,
      next: { base: MAX_RENDER_SEED, mode: "inc" as const, take: 2, seed: 0 }, onChange: vi.fn(),
    };
    const props: Props = { engine: "drama3", value: speaker, inherited: speaker, label: "Own parameters", onChange: vi.fn(), blockSeed };
    try {
      await m.draw(props);
      expect(m.input().value).toBe(String(MAX_RENDER_SEED));
      expect(m.el.textContent).toContain("speech.blockSeedNext 2 0");
      await m.draw({ ...props, blockSeed: { ...blockSeed, value: 12 } });
      expect(m.el.textContent).not.toContain("speech.blockSeedNext 2 0");
      expect(m.el.textContent).toContain("speech.blockSeedNextPending");
      await m.draw({ ...props, blockSeed: { ...blockSeed, project: { ...base, seed_mode: "random" } } });
      expect(m.el.textContent).not.toContain("speech.blockSeedNext");
    } finally { await m.close(); }
  });

  it("only commits an intentional numeric edit and can enter fixed seed zero", async () => {
    const m = mount();
    const writes = vi.fn();
    const edit = (input: HTMLInputElement, value: string) => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    };
    function Harness() {
      const [value, setValue] = useState<number | null>(null);
      const [sampling, setSampling] = useState<SpeechParams | null>(speaker);
      return createElement(OwnParams, {
        engine: "drama3", value: sampling, inherited: speaker, label: "Own parameters",
        onChange: (next) => { setSampling(next); if (!next) setValue(null); },
        blockSeed: { value, project: base, onChange: (value) => { writes(value); setValue(value); } },
      });
    }
    try {
      await m.render(Harness);
      await act(() => { m.input().focus(); m.input().blur(); });
      expect(writes).not.toHaveBeenCalled();
      await act(() => { m.input().focus(); edit(m.input(), "087"); });
      await act(() => m.input().blur());
      expect(m.input().value).toBe("87");
      expect(writes).not.toHaveBeenCalled();
      for (const invalid of ["", "-1", "0.5", "2147483648", "10000000000"]) {
        await act(() => { m.input().focus(); edit(m.input(), invalid); });
        await act(() => m.input().blur());
        expect(writes).not.toHaveBeenCalled();
        expect(m.input().value).toBe("87");
        expect(m.el.textContent).toContain("speech.blockSeedInvalid");
      }
      await act(() => { m.input().focus(); edit(m.input(), "0"); });
      expect(writes).not.toHaveBeenCalled();
      await act(() => m.input().blur());
      expect(writes).toHaveBeenCalledExactlyOnceWith(0);
      expect(m.input().value).toBe("0");
      for (const invalid of ["2147483648", ""]) {
        await act(() => { m.input().focus(); edit(m.input(), invalid); });
        await act(() => m.input().blur());
      }
      expect(writes).toHaveBeenCalledTimes(1);
      expect(m.input().value).toBe("0");
      expect(m.el.textContent).toContain("speech.blockSeedInvalid");
      await act(() => m.toggle().click());
      await act(() => m.toggle().click());
      expect(m.input().value).toBe("87");
      expect(m.input().getAttribute("aria-invalid")).toBeNull();
      expect(m.el.textContent).not.toContain("speech.blockSeedInvalid");
    } finally { await m.close(); }
  });
});
