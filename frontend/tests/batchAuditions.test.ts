import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import BatchAuditions from "../src/components/performance/BatchAuditions";
import * as person from "../src/lib/person";
import type { BatchActions, BatchRun } from "../src/lib/performance/batch";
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

it("prefills only the proposed chapter and visible stable IDs without previewing or starting", async () => {
  const el=document.createElement("div"), root=createRoot(el);
  const project=speechProject({chapters:[
    chapter("other",[block("outside","another chapter")]),
    chapter("c",[block("a","not proposed"),block("h","hidden",{hidden:true}), ...Array.from({length:105},(_,i) => block("f"+i,"unselected")),block("b","proposed")]),
  ]});
  const actions: BatchActions={revision:2,preview:vi.fn(async () => ({batch_plan_id:"p",revision:2,rows:[]})),start:vi.fn()};
  const draw = (entry?: {chapter:string;serial:number;selectedIds:string[]}) => act_(() =>
    root.render(createElement(BatchAuditions,{pid:"p",project,entry,actions,visible:true,onJump:vi.fn()})));
  const input=(text:string) => [...el.querySelectorAll("label")].find(x => x.textContent?.includes(text))!.querySelector("input")!;
  try {
    await draw({chapter:"c",serial:1,selectedIds:["b"]});
    expect(el.querySelector("select")?.value).toBe("c");
    expect(input("not proposed").checked).toBe(false);
    expect(input("Anna: proposed").checked).toBe(true);
    expect(input("hidden").checked).toBe(false);
    expect(actions.preview).not.toHaveBeenCalled();
    expect(actions.start).not.toHaveBeenCalled();
    await draw({chapter:"c",serial:2,selectedIds:["a"]});
    expect(input("not proposed").checked).toBe(true);
    expect(el.textContent).not.toContain("Anna: proposed");
    const preview=[...el.querySelectorAll("button")].find(x => x.textContent === "actingBatch.preview")!;
    await act_(() => preview.click());
    expect(actions.preview).toHaveBeenCalledExactlyOnceWith("c",["a"],undefined,expect.any(AbortSignal));
    expect(actions.start).not.toHaveBeenCalled();
  } finally {await act_(() => root.unmount());}
});

it("lets the same batch report and cancel after unrelated editor capabilities disappear", async () => {
  const trust = vi.spyOn(person,"byPerson").mockReturnValue(true);
  const el=document.createElement("div"), root=createRoot(el);
  const project=speechProject({chapters:[chapter("c",[block("a","first"),block("b","next")])]});
  const run:BatchRun={
    id:"reviewed",abandon:vi.fn(),
    status:vi.fn(async () => ({running:true,cancel_requested:false,outcome:null})),
    cancel:vi.fn<BatchRun["cancel"]>(async () => ({running:false,cancel_requested:true,
      outcome:{stop:"cancelled",revision:8,published:[{blockId:"a",take:1,planId:"p",revision:8}],alreadyCurrent:[],nextBlock:"b"}})),
  };
  const actions:BatchActions={revision:7,preview:vi.fn<BatchActions["preview"]>(async () => ({batch_plan_id:"preview",revision:7,
    rows:[{blockId:"a",staleHistory:false,outcome:{status:"ready",plan_id:"p",losses:[],cost:1}}]})),start:vi.fn(async () => run)};
  const entry={chapter:"c",serial:1,selectedIds:["a"]};
  const draw=(current?:BatchActions) => act_(() => root.render(createElement(BatchAuditions,{pid:"p",project,actions:current,entry,visible:true,onJump:vi.fn()})));
  const button=(label:string) => [...el.querySelectorAll("button")].find(b => b.textContent === label)!;
  try {
    await draw(actions);
    await act_(() => button("actingBatch.preview").click());
    const ack=[...el.querySelectorAll("label")].find(row => row.textContent?.includes("actingBatch.acceptRow"))!.querySelector("input")!;
    await act_(() => ack.click());
    await act_(() => button("actingBatch.start").click());
    expect(run.status).toHaveBeenCalled();
    await draw(undefined);
    expect(el.textContent).toContain("actingBatch.running");
    expect(button("actingBatch.cancel").disabled).toBe(false);
    expect(run.abandon).not.toHaveBeenCalled();
    await act_(() => window.dispatchEvent(new Event("pagehide")));
    expect(run.abandon).toHaveBeenCalledOnce();
    await act_(() => button("actingBatch.cancel").click());
    expect(run.cancel).toHaveBeenCalledOnce();
    expect(el.textContent).toContain("actingBatch.cancelled");
    expect(el.textContent).toContain("#1");
    expect(actions.start).toHaveBeenCalledOnce();
    await act_(() => window.dispatchEvent(new Event("pagehide")));
    expect(run.abandon).toHaveBeenCalledOnce();
  } finally { await act_(() => root.unmount()); trust.mockRestore(); }
});
