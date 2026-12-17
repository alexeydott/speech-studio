import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import AgentProposals from "../src/components/performance/AgentProposals";
import { proposalDestination, proposalFrom, type ProposalActions } from "../src/lib/performance/proposals";
import { PERFORMANCE_REQUESTS_CHANGED } from "../src/lib/mcpBridge";
import { speechProject,chapter,block,take } from "./support/factories";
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
async function mount(actions: ProposalActions, canOpen?: () => boolean, shownProject = project) {
  vi.spyOn(document,"hasFocus").mockReturnValue(true);
  const el = document.createElement("div"), root = createRoot(el);
  document.body.append(el);
  const open = vi.fn(() => true);
  const draw = (actions?: ProposalActions) => act_(() => root.render(createElement(AgentProposals,{pid:"p",project:shownProject,actions,canOpen,open})));
  cleanups.push(async () => {await act_(() => root.unmount());el.remove();});
  await draw(actions);
  const button = (key: string) => [...el.querySelectorAll("button")].find(b => b.textContent === key)!;
  const click = (key: string, trusted: boolean) => act_(() => button(key).dispatchEvent(new MouseEvent("click",{bubbles:true,detail:trusted?1:0})));
  return {el,open,draw,button,click};
}
it("lists a proposal privately and navigates only after a deliberate choice, never a tooltip", async () => {
  const actions: ProposalActions = { list:vi.fn(async () => [row]), respond:vi.fn(async () => row), acknowledgeOpen:vi.fn(async () => {}) };
  const m = await mount(actions);
  expect(m.el.textContent).toContain("actingProposal.style");
  expect(m.el.textContent).not.toContain("private manuscript");
  expect(m.el.innerHTML).not.toContain(row.proposal_id);
  const decline = m.button("actingProposal.decline");
  expect(decline.title).toBe("actingProposal.declineHint");
  expect(document.getElementById(decline.getAttribute("aria-describedby")!)?.textContent).toBe("actingProposal.declineHint");
  await act_(() => decline.focus());
  await m.click("actingProposal.decline",false);
  await act_(() => m.button("actingProposal.open").focus());
  await m.click("actingProposal.open",false);
  expect(actions.respond).not.toHaveBeenCalled();
  expect(m.open).not.toHaveBeenCalled();
  await m.click("actingProposal.open",true);
  expect(actions.respond).toHaveBeenCalledWith(row,"open",expect.any(AbortSignal));
  expect(m.open).toHaveBeenCalledExactlyOnceWith({pane:"delivery",bid:"b",section:"style"});
  expect(actions.acknowledgeOpen).toHaveBeenCalledExactlyOnceWith(row,expect.any(AbortSignal));
  expect(m.open.mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(actions.acknowledgeOpen).mock.invocationCallOrder[0]);
  expect(m.el.textContent).toContain("actingProposal.opened");
});
it("opens only the exact Reading navigation target and keeps reading details out of the proposal", async () => {
  const reading = {...row,mode:"reading" as const};
  const actions: ProposalActions = {list:vi.fn(async () => [reading]), respond:vi.fn(async () => reading),
    acknowledgeOpen:vi.fn(async () => {})};
  const m = await mount(actions);
  expect(m.el.textContent).toContain("actingProposal.reading");
  expect(m.el.textContent).not.toContain("private manuscript");
  await m.click("actingProposal.open",false);
  expect(m.open).not.toHaveBeenCalled();
  await m.click("actingProposal.open",true);
  expect(m.open).toHaveBeenCalledExactlyOnceWith({pane:"delivery",bid:"b",section:"reading"});
  expect(actions.acknowledgeOpen).toHaveBeenCalledExactlyOnceWith(reading,expect.any(AbortSignal));
  expect(proposalFrom({...reading,bid:undefined})).toBeUndefined();
  expect(proposalFrom({...reading,profile:"ru@1"})).toBeUndefined();
  expect(proposalFrom({...reading,text:"private"})).toBeUndefined();
  expect(proposalDestination(project,{...reading,bid:"missing"})).toBeUndefined();
  const locked = speechProject({chapters:[chapter("c",[block("b","protected",{review:"approved"})])]});
  expect(proposalDestination(locked,reading)).toBeUndefined();
});

it("opens only an unselected comparison for a prosody handoff; it never chooses a take", async () => {
  const prosody={...row,mode:"prosody" as const};
  const show=speechProject({chapters:[chapter("c",[block("b","one",{active:1,takes:[take(1),take(2)]})])]});
  const actions: ProposalActions={list:vi.fn(async()=>[prosody]),respond:vi.fn(async()=>prosody),
    acknowledgeOpen:vi.fn(async()=>{})};
  const m=await mount(actions,undefined,show);
  expect(m.el.textContent).toContain("actingProposal.prosody");
  expect(m.el.textContent).not.toContain("actingProposal.take");
  expect(m.el.textContent).not.toContain("directorProsody.check");
  await m.click("actingProposal.open",false);
  expect(m.open).not.toHaveBeenCalled();
  await m.click("actingProposal.open",true);
  expect(m.open).toHaveBeenCalledExactlyOnceWith({pane:"prosody",bid:"b"});
  expect(proposalFrom({...prosody,take:2})).toBeUndefined();
  expect(proposalDestination(project,prosody)).toBeUndefined();
});

it("leaves a prepared proposal pending when local navigation fails", async () => {
  const actions: ProposalActions = { list:vi.fn(async () => [row]), respond:vi.fn(async () => row), acknowledgeOpen:vi.fn(async () => {}) };
  const m = await mount(actions);
  m.open.mockReturnValue(false);
  await m.click("actingProposal.open",true);
  expect(actions.acknowledgeOpen).not.toHaveBeenCalled();
  expect(m.el.textContent).toContain("actingProposal.stale");
  expect(m.button("actingProposal.open")).toBeDefined();
});
it("declines with no navigation, ignores wake for another project", async () => {
  const actions: ProposalActions = { list:vi.fn().mockResolvedValueOnce([row]).mockResolvedValue([]), respond:vi.fn(async () => null), acknowledgeOpen:vi.fn(async () => {}) };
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
    acknowledgeOpen:vi.fn(async () => {}),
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
  }), acknowledgeOpen:vi.fn(async () => {}) };
  const m = await mount(actions);
  await m.click("actingProposal.open",true);
  await m.draw();
  expect(signal.aborted).toBe(true);
  await act_(() => finish(row));
  expect(m.open).not.toHaveBeenCalled();
  expect(actions.acknowledgeOpen).not.toHaveBeenCalled();
});
it("rejects malformed, overbroad, or private fields", () => {
  expect(proposalFrom({...row,mode:"line"})).toBeUndefined();
  expect(proposalFrom({...row,nonce:"secret"})).toBeUndefined();
  expect(proposalFrom({...row,bid:"/untrusted"})).toBeUndefined();
  expect(proposalFrom({...row,mode:"batch",chapter:"c",selected_ids:["b","b"]})).toBeUndefined();
  expect(proposalFrom({...row,mode:"blind",take:0})).toBeUndefined();
});

it("does not consume an otherwise valid proposal while its local editor destination is unavailable", async () => {
  const actions: ProposalActions = { list:vi.fn(async () => [row]), respond:vi.fn(async () => row), acknowledgeOpen:vi.fn(async () => {}) };
  const m = await mount(actions, () => false);
  expect(m.button("actingProposal.open").disabled).toBe(true);
  await m.click("actingProposal.open",true);
  expect(actions.respond).not.toHaveBeenCalled();
  expect(m.open).not.toHaveBeenCalled();
});

it("carries exact batch IDs, line profile, role and paired-style intent only to the scoped destination", () => {
  const mixed = speechProject({chapters:[chapter("c",[block("b","one"),block("x","hidden",{hidden:true}),block("d","two")]),chapter("other",[block("z","outside")])]});
  const destination = (extra: object) => proposalDestination(mixed,proposalFrom({proposal_id:row.proposal_id,...extra})!);
  expect(destination({mode:"batch",chapter:"c",selected_ids:["d","b"]})).toEqual({pane:"director",chapter:"c",batch:true,selectedIds:["d","b"]});
  expect(destination({mode:"batch",chapter:"c",selected_ids:["b","x"]})).toBeUndefined();
  expect(destination({mode:"batch",chapter:"c",selected_ids:["b","z"]})).toBeUndefined();
  expect(destination({mode:"line",bid:"b",profile:"zh@1"})).toEqual({pane:"delivery",section:"line",bid:"b",profile:"zh@1"});
  expect(destination({mode:"line_private",bid:"b",profile:"ru@1"})).toEqual({pane:"delivery",section:"line",bid:"b",profile:"ru@1"});
  for(const mode of ["role","paired_style"]) {
    expect(destination({mode,bid:"b"})).toEqual({pane:"delivery",section:"style",bid:"b",goal:mode});
  }
});
