import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import BatchAuditions from "../src/components/performance/BatchAuditions";
import type { BatchActions } from "../src/lib/performance/batch";
import { block, chapter, speechProject } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => key }),
}));

it("requires opt-in capability, explicit rows and a trusted audition start", async () => {
  const el = document.createElement("div");
  const mounted = createRoot(el);
  const project = speechProject({chapters:[chapter("c",[block("a","ready"),block("b","hidden",{hidden:true}),block("d","protected",{review:"approved"})])]});
  const actions: BatchActions = {revision:7,preview:vi.fn<BatchActions["preview"]>(async () => ({
    batch_plan_id:"preview",revision:7,rows:[{blockId:"a",staleHistory:true,outcome:{status:"ready",plan_id:"p",losses:["loss"],cost:1}}],
  })),start:vi.fn()};
  const draw = (actions?: BatchActions) => act_(() => mounted.render(createElement(BatchAuditions,{pid:"p",project,actions,visible:true,onJump:vi.fn()})));
  const selected = (label: string) => {
    const input = [...el.querySelectorAll("label")].find(item => item.textContent?.includes(label))?.querySelector("input");
    if (!input) throw new Error("Test checkbox missing: " + label);
    return input;
  };
  const button = (label: string) => [...el.querySelectorAll("button")].find(b => b.textContent === label)!;
  try {
    await draw();
    expect(el.childElementCount).toBe(0);
    await draw(actions);
    expect(actions.preview).not.toHaveBeenCalled();
    expect(actions.start).not.toHaveBeenCalled();
    expect(selected("hidden").disabled).toBe(true);
    await act_(() => selected("ready").click());
    await act_(() => button("actingBatch.preview").click());
    expect(actions.preview).toHaveBeenCalledWith("c",["a"],undefined,expect.anything());
    expect(el.textContent).toContain("actingBatch.historyStale");
    expect(el.textContent).toContain("loss");
    expect(button("actingBatch.start").disabled).toBe(true);
    await act_(() => selected("actingBatch.acceptRow").click());
    expect(button("actingBatch.start").hasAttribute("data-person-only")).toBe(true);
    expect(button("actingBatch.start").getAttribute("aria-describedby")).toContain("-batch");
    await act_(() => button("actingBatch.start").click());
    expect(actions.start).not.toHaveBeenCalled();
    await draw({...actions,revision:8});
    expect(button("actingBatch.start")).toBeUndefined();
  } finally {
    await act_(() => mounted.unmount());
  }
});
