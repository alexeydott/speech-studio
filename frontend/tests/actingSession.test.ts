import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { useActingSession } from "../src/lib/performance/session";
import { actingTransport as defaultTransport, type ActingTransport } from "../src/lib/performance/transport";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import { block, speechProject } from "./support/factories";
import { act_ } from "./support/mount";
vi.mock("../src/lib/engines", () => ({ useEngines: () => [] }));

it("keeps the editor lease across revision refresh and closes it once on pagehide", async () => {
  let revision = 1;
  const read = vi.fn<ActingTransport["read"]>(async () => ({revision,nonce:"same",styles:[],blocks:{}}));
  const transport: ActingTransport = { ...defaultTransport, read, close: vi.fn(async () => {}) };
  const root = createRoot(document.createElement("div"));
  const stable = speechProject();
  function Bound({ rev }: { rev: number }) {
    const { value } = useActingSession({ pid:"p", project:stable,revision:rev,disabled:false,isPending:() => false,refresh:() => {} },transport);
    return createElement("div",null,value?.pid);
  }
  await act_(() => root.render(createElement(Bound,{rev:1})));
  revision = 2;
  await act_(() => root.render(createElement(Bound,{rev:2})));
  expect(read).toHaveBeenCalledTimes(2);
  expect(transport.close).not.toHaveBeenCalled();
  await act_(() => window.dispatchEvent(new Event("pagehide")));
  await act_(() => root.unmount());
  expect(transport.close).toHaveBeenCalledExactlyOnceWith({pid:"p", nonce:"same",editor:read.mock.calls[0]?.[1],revision:2});
});

it.each(["command","reload"] as const)("expires a lease without keepalive or automatic replay (%s)", async expiredOn => {
  vi.useFakeTimers();
  const baseline = Date.now();
  const requests: { method: string; editor: string | null; nonce: string | null }[] = [];
  let serverRevision = 1;
  let opens = 0;
  let ordinaryConflict = false;
  const fetch = vi.spyOn(globalThis,"fetch").mockImplementation(async (_input, options) => {
    const headers = new Headers(options?.headers);
    const method = options?.method ?? "GET";
    const nonce = headers.get("x-acting-nonce");
    requests.push({method,nonce,editor:headers.get("x-acting-editor")});
    const reply = (value: object, status = 200) => new Response(JSON.stringify(value),{status,headers:{"content-type":"application/json"}});
    if (method === "GET" && !nonce) return reply({revision:serverRevision,nonce:"nonce-"+(++opens),styles:[],blocks:{},agentProposalsEnabled:true});
    if (nonce === "nonce-1" && Date.now() >= baseline + 600_000) return reply({error:"acting_lease_expired"},409);
    if (ordinaryConflict) return reply({error:"acting_conflict"},409);
    return reply({});
  });
  const box = document.createElement("div");
  const root = createRoot(box);
  const stable = speechProject();
  let ui!: ReturnType<typeof useActingSession>;
  function Probe({rev}: {rev: number}) {
    ui = useActingSession({pid:"pid",project:stable,revision:rev,disabled:false,isPending:() => false,refresh:vi.fn()});
    return createElement("div",null,ui.expired ? createElement("button",{onClick:ui.reset},"Reset") : null);
  }
  const draw = (rev: number) => act_(() => root.render(createElement(Probe,{rev})));
  try {
    await draw(1);
    expect(ui.value?.proposals).toBeDefined();
    const before = ui.value!.proposals!;
    ordinaryConflict = true;
    await act_(async () => { await expect(before.list(new AbortController().signal)).rejects.toThrow(); });
    expect(ui.expired).toBe(false);
    ordinaryConflict = false;
    await act_(async () => { await vi.advanceTimersByTimeAsync(600_000); });
    expect(requests.map(r => r.method)).toEqual(["GET","POST"]);
    serverRevision = 2;
    if (expiredOn === "command") {
      await act_(async () => { await expect(before.list(new AbortController().signal)).rejects.toThrow(); });
    } else {
      await draw(2);
      expect(requests.at(-1)).toMatchObject({method:"GET",nonce:"nonce-1"});
    }
    expect(ui.expired).toBe(true);
    expect(ui.value).toBeNull();
    const expiredRequests = requests.length;
    await draw(2);
    await act_(async () => { await vi.advanceTimersByTimeAsync(600_000); });
    expect(requests).toHaveLength(expiredRequests);
    expect(opens).toBe(1);

    await act_(() => { box.querySelector("button")?.click(); });
    expect(ui.expired).toBe(false);
    expect(ui.value?.proposals).toBeDefined();
    expect(requests).toHaveLength(expiredRequests+1);
    expect(requests.at(-1)).toMatchObject({method:"GET",nonce:null});
    expect(requests.at(-1)?.editor).not.toBe(requests[0]?.editor);
    expect(opens).toBe(2);

    await act_(async () => { await expect(before.list(new AbortController().signal)).rejects.toThrow(); });
    expect(requests).toHaveLength(expiredRequests+1);
  } finally {
    await act_(() => root.unmount());
    fetch.mockRestore();
    vi.useRealTimers();
  }
});

it("lets the person reset inside Delivery without discarding text or enabling a protected take", async () => {
  const box = document.createElement("div"), root = createRoot(box);
  const draft = block("b","Original words.");
  const approved = block("c","Protected words.",{approved_take: 1});
  const save = vi.fn(), reset = vi.fn();
  const notice = createElement("button",{type:"button",onClick:reset},"New session");
  const draw = (locked: boolean, show: boolean) => act_(() => root.render(createElement(DeliveryDialog,{
    key:locked ? approved.id : draft.id,pid:"project",block:locked ? approved : draft,engine:"",voice:null,number:1,
    actingLeaseNotice:show ? notice : undefined,onCompare:vi.fn(),onApply:save,onClose:vi.fn(),
  })));
  const words = () => box.querySelector<HTMLTextAreaElement>("#delivery-words")!;
  try {
    await draw(false,false);
    await act_(() => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value")?.set?.call(words(),"Uncommitted words.");
      words().dispatchEvent(new Event("input",{bubbles:true}));
    });
    await draw(false,true);
    const button = [...box.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')].find(x => x.textContent === "New session")!;
    expect(words().value).toBe("Uncommitted words.");
    await act_(() => button.click());
    expect(reset).toHaveBeenCalledOnce();
    expect(save).not.toHaveBeenCalled();
    await draw(true,true);
    expect(words().closest("fieldset")?.disabled).toBe(true);
    expect(box.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true);
  } finally { await act_(() => root.unmount()); }
});

it("keeps a measured style across block views in the same editor, never across project revisions", async () => {
  let revision = 1;
  const read = vi.fn<ActingTransport["read"]>(async () => ({revision,nonce:"editor-lease",styles:[],blocks:{}}));
  const transport: ActingTransport = { ...defaultTransport, read, close: vi.fn(async () => {}) };
  const root = createRoot(document.createElement("div"));
  const stable = speechProject();
  let editor!: ReturnType<typeof useActingSession>;
  function Bound({ rev, currentBlock }: { rev: number; currentBlock: string }) {
    editor = useActingSession({ pid:"p", project:stable,revision:rev,disabled:false,isPending:() => false,refresh:() => {} },transport);
    return createElement("div",null,currentBlock);
  }
  const draft = {id:"style-1",rev:1,name:"Measured",sampleLang:"ru",purpose:"style" as const,features:{},analyzerVersion:"rhythm"};
  try {
    await act_(() => root.render(createElement(Bound,{rev:1,currentBlock:"reference"})));
    await act_(() => editor.value?.setMeasuredStyle?.(draft));
    expect(editor.value?.measuredStyle).toEqual(draft);
    await act_(() => root.render(createElement(Bound,{rev:1,currentBlock:"destination"})));
    expect(editor.value?.measuredStyle).toEqual(draft);
    expect(read).toHaveBeenCalledTimes(1);
    revision = 2;
    await act_(() => root.render(createElement(Bound,{rev:2,currentBlock:"destination"})));
    expect(editor.value?.measuredStyle).toBeUndefined();
  } finally { await act_(() => root.unmount()); }
});