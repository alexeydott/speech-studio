import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import AgentProposals from "../src/components/performance/AgentProposals";
import { proposalFrom, type ProposalActions } from "../src/lib/performance/proposals";
import { PERFORMANCE_REQUESTS_CHANGED } from "../src/lib/mcpBridge";
import { speechProject,chapter,block } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(), useTranslation: () => ({t:(key: string) => key}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: (e: {detail:number}) => e.detail === 1,
}));

const row = {proposal_id:"9d1527f4-d24b-47cc-8701-afdfa0677895",mode:"style" as const,bid:"b"};
const project = speechProject({chapters:[chapter("c",[block("b","private manuscript")])]});
const cleanups: (()=>Promise<void>)[] = [];
afterEach(async () => {for(const cleanup of cleanups.splice(0)) await cleanup(); vi.restoreAllMocks();});
async function mount(actions: ProposalActions) {
  vi.spyOn(document,"hasFocus").mockReturnValue(true);
  const el = document.createElement("div"), root = createRoot(el);
  document.body.append(el);
  const open = vi.fn(() => true);
  const draw = (actions?: ProposalActions) => act_(() => root.render(createElement(AgentProposals,{pid:"p",project,actions,open})));
  cleanups.push(async () => {await act_(() => root.unmount());el.remove();});
  await draw(actions);
  const button = (key: string) => [...el.querySelectorAll("button")].find(b => b.textContent === key)!;
  const click = (key: string, trusted: boolean) => act_(() => button(key).dispatchEvent(new MouseEvent("click",{bubbles:true,detail:trusted?1:0})));
  return {el,open,draw,button,click};
}
it("lists a proposal privately and navigates only after a deliberate choice, never a tooltip", async () => {
  const actions: ProposalActions = { list:vi.fn(async () => [row]), respond:vi.fn(async () => row) };
  const m = await mount(actions);
  expect(m.el.textContent).toContain("actingProposal.style");
  expect(m.el.textContent).not.toContain("private manuscript");
  expect(m.el.innerHTML).not.toContain(row.proposal_id);
  await act_(() => m.button("actingProposal.open").focus());
  await m.click("actingProposal.open",false);
  expect(actions.respond).not.toHaveBeenCalled();
  expect(m.open).not.toHaveBeenCalled();
  await m.click("actingProposal.open",true);
  expect(actions.respond).toHaveBeenCalledWith(row,"open",expect.any(AbortSignal));
  expect(m.open).toHaveBeenCalledExactlyOnceWith({pane:"delivery",bid:"b",section:"style"});
});
it("declines with no navigation, ignores wake for another project", async () => {
  const actions: ProposalActions = { list:vi.fn().mockResolvedValueOnce([row]).mockResolvedValue([]), respond:vi.fn(async () => null) };
  const m = await mount(actions);
  await act_(() => window.dispatchEvent(new CustomEvent(PERFORMANCE_REQUESTS_CHANGED,{detail:{pid:"other"}})));
  expect(actions.list).toHaveBeenCalledOnce();
  await m.click("actingProposal.decline",true);
  expect(m.open).not.toHaveBeenCalled();
  expect(m.el.textContent).toContain("actingProposal.declined");
});
it("removes a cancelled proposal on the matching editor wake without refocusing", async () => {
  const actions: ProposalActions = {
    list:vi.fn().mockResolvedValueOnce([row]).mockResolvedValue([]),
    respond:vi.fn(async () => null),
  };
  const m = await mount(actions);
  expect(m.button("actingProposal.open")).toBeDefined();
  await act_(() => window.dispatchEvent(new CustomEvent(PERFORMANCE_REQUESTS_CHANGED,{detail:{pid:"p"}})));
  expect(actions.list).toHaveBeenCalledTimes(2);
  expect(m.button("actingProposal.open")).toBeUndefined();
  expect(m.button("actingProposal.decline")).toBeUndefined();
  expect(m.open).not.toHaveBeenCalled();
  expect(actions.respond).not.toHaveBeenCalled();
});
it("discards a late response after scope changes without opening a panel", async () => {
  let finish!: (result: typeof row) => void;
  let signal!: AbortSignal;
  const actions: ProposalActions = { list:vi.fn(async () => [row]), respond:vi.fn<ProposalActions["respond"]>((_row,_choice,op) => {
    signal = op; return new Promise<typeof row>(resolve => {finish = resolve;});
  }) };
  const m = await mount(actions);
  await m.click("actingProposal.open",true);
  await m.draw();
  expect(signal.aborted).toBe(true);
  await act_(() => finish(row));
  expect(m.open).not.toHaveBeenCalled();
});
it("rejects malformed, overbroad, or private fields", () => {
  expect(proposalFrom({...row,mode:"line"})).toBeUndefined();
  expect(proposalFrom({...row,nonce:"secret"})).toBeUndefined();
  expect(proposalFrom({...row,bid:"/untrusted"})).toBeUndefined();
  expect(proposalFrom({...row,mode:"batch",chapter:"c",selected_ids:["b","b"]})).toBeUndefined();
  expect(proposalFrom({...row,mode:"blind",take:0})).toBeUndefined();
});
