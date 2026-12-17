import { createElement as h, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import StyleUndoNotice from "../src/components/performance/StyleUndoNotice";
import DeliveryDialog from "../src/components/speech/DeliveryDialog";
import i18n from "../src/lib/i18n";
import { ActingContext } from "../src/lib/performance/editor";
import { useActingSession } from "../src/lib/performance/session";
import { actingTransport, type ActingTransport } from "../src/lib/performance/transport";
import { act_ } from "./support/mount";
import { block, chapter, speechProject } from "./support/factories";

let trusted = true;
vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string) => key, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/person", async original => ({
  ...await original<typeof import("../src/lib/person")>(), byPerson: () => trusted,
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
afterEach(() => {vi.restoreAllMocks();trusted = true;});

const receipt = "0123456789abcdef0123456789abcdef";
const line = block("b", "Original wording.");
const project = speechProject({chapters:[chapter("c",[line])]});
const response = (value: unknown, status = 200) => Response.json(value,{status});
async function mounted(characterStyle?: string, affectedSceneIds?: string[]) {
  let nonce = "owned";
  let revision = 4;
  let undoStatus = 200;
  let stalePreview = false;
  let pending = false;
  const refresh = vi.fn();
  const previews: Record<string, unknown>[] = [];
  const read = vi.fn<ActingTransport["read"]>(async () => ({nonce,revision,styles:[],blocks:{b:{key:"b",source:"library",characterStyle}}}));
  const transport: ActingTransport = {...actingTransport, read, close:vi.fn(async () => {})};
  const calls: {data:Record<string,unknown>;nonce:string | null}[] = [];
  vi.spyOn(globalThis,"fetch").mockImplementation(async (path,init) => {
    const data = JSON.parse(String(init?.body)) as Record<string,unknown>;
    if (String(path).endsWith("/plan")) {
      previews.push(data);
      if (stalePreview) return response({error:"acting_plan_refresh_required"},409);
      return response({
        plan:{manual:true,id:"p1",losses:[],projectId:"book",blockId:"b",revision},
        affected:["b"],axes:[],blocked:affectedSceneIds ? ["role_mood_used_by_scene"] : [],
        affectedSceneIds,canApply:!affectedSceneIds,canAudition:false,
      });
    }
    if (String(path).endsWith("/apply")) {
      calls.push({data,nonce:new Headers(init?.headers).get("x-acting-nonce")});
      return data.undo_id ? response({revision:6,error:"conflict"},undoStatus) : response({revision:5,undo_id:receipt});
    }
    throw new Error("Unexpected request");
  });
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  function Pane({rev,pid}:{rev:number;pid:string}) {
    const [opened,setOpen] = useState(true);
    const acting = useActingSession({pid,project,revision:rev,disabled:false,isPending:() => pending,refresh},transport);
    return h(ActingContext.Provider,{value:acting.value},
      opened ? h(DeliveryDialog,{pid,block:line,voice:null,number:1,engine:"higgs",initialActingPane:"style",
        onClose:() => setOpen(false),onCompare:vi.fn(),onApply:vi.fn()})
        : h("button",{onClick:() => setOpen(true)},"reopen"),
      acting.styleUndo && h(StyleUndoNotice,{notice:acting.styleUndo}),
    );
  }
  const render = (rev:number, owner = "owned", pid = "book") => {
    revision=rev; nonce=owner;
    return act_(() => root.render(h(Pane,{rev,pid})));
  };
  const button = (label:string) => [...box.querySelectorAll("button")].find(b => b.textContent === label);
  const click = (label:string) => act_(() => button(label)?.click());
  await render(4);
  return {box,calls,refresh,render,click,button,previews,
    failUndo:() => {undoStatus=409;},
    stalePreview:(value:boolean) => {stalePreview=value;},
    pending:(value:boolean) => {pending=value;},
    close:async () => {await act_(() => root.unmount());box.remove();},
    apply:async () => {await click("styleEditor.preview");await click("styleEditor.apply");}};
}

it("asks for a fresh preview without retrying or applying the rejected plan", async () => {
  const page = await mounted();
  try {
    page.stalePreview(true);
    await page.click("styleEditor.preview");
    expect(page.box.textContent).toContain(i18n.t("styleEditor.freshPreview"));
    expect(page.previews).toHaveLength(1);
    expect(page.calls).toHaveLength(0);
    page.stalePreview(false);
    await page.click("styleEditor.preview");
    expect(page.previews).toHaveLength(2);
    expect(page.previews[1].request_id).not.toBe(page.previews[0].request_id);
    expect(page.button("styleEditor.apply")?.disabled).toBe(false);
  } finally {await page.close();}
});

it("retains the checked style receipt after Delivery closes, unlocks at exactly the saved revision and consumes it once", async () => {
  const page = await mounted();
  try {
    await page.apply();
    expect(page.button("reopen")).toBeDefined();
    expect(page.button("styleEditor.undo")?.disabled).toBe(true);
    expect(page.box.innerHTML).not.toContain(receipt);
    await page.render(5);
    expect(page.button("styleEditor.undo")?.disabled).toBe(false);
    await page.click("reopen");
    expect(page.button("styleEditor.preview")).toBeDefined();
    trusted=false;
    await page.click("styleEditor.undo");
    expect(page.calls).toHaveLength(1);
    trusted=true;
    await page.click("styleEditor.undo");
    await page.click("styleEditor.undo");
    expect(page.calls).toHaveLength(2);
    expect(page.calls[1]).toEqual({nonce:"owned",data:{request_id:expect.any(String),expected_revision:5,undo_id:receipt}});
    expect(page.button("styleEditor.undo")).toBeUndefined();
    expect(project.chapters[0].blocks[0].text).toBe("Original wording.");
  } finally {await page.close();}
});

it("names the saved scenes that prevent clearing a role mood and does not send apply", async () => {
  const page = await mounted("calm@1", ["scene-a", "scene-b"]);
  try {
    const role = [...page.box.querySelectorAll("label")].find(label => label.textContent?.includes("styleEditor.character"))!.querySelector("input")!;
    await act_(() => role.click());
    const action = [...page.box.querySelectorAll("label")].find(label => label.textContent?.includes("styleEditor.roleAction"))!.querySelector("select")!;
    await act_(() => { action.value = "inherit"; action.dispatchEvent(new Event("change", { bubbles: true })); });
    await page.click("styleEditor.preview");
    expect(page.box.textContent).toContain("styleEditor.roleMoodUsedByScene");
    expect(page.box.textContent).toContain("styleEditor.affectedScenes: scene-a, scene-b");
    expect(page.button("styleEditor.apply")?.disabled).toBe(true);
    await page.click("styleEditor.apply");
    expect(page.calls).toHaveLength(0);
  } finally { await page.close(); }
});

it("does not undo a foreign lease or later revision; pending ordinary save and server conflict cannot overwrite edits", async () => {
  for (const [rev,nonce] of [[6,"owned"],[5,"foreign"]] as const) {
    const page = await mounted();
    try {
      await page.apply();
      await page.render(rev,nonce);
      expect(page.button("styleEditor.undo")?.disabled).toBe(true);
      await page.click("styleEditor.undo");
      expect(page.calls).toHaveLength(1);
    } finally {await page.close();}
  }
  const page = await mounted();
  try {
    await page.apply(); await page.render(5);
    page.pending(true); await page.click("styleEditor.undo");
    expect(page.calls).toHaveLength(1);
    page.pending(false); page.failUndo();
    await page.click("styleEditor.undo"); await page.click("styleEditor.undo");
    expect(page.calls).toHaveLength(2);
    expect(page.box.querySelector('[role="alert"]')).not.toBeNull();
    expect(page.button("styleEditor.undo")).toBeUndefined();
  } finally {await page.close();}
});

it.each([undefined, "triste"])("previews clearing the role default or a named mood (%s) and keeps checked undo", async (mood) => {
  const page = await mounted(mood ? undefined : "calm@1");
  try {
    const role = [...page.box.querySelectorAll("label")].find(label => label.textContent?.includes("styleEditor.character"))!.querySelector("input")!;
    await act_(() => role.click());
    const action = [...page.box.querySelectorAll("label")].find(label => label.textContent?.includes("styleEditor.roleAction"))!.querySelector("select")!;
    await act_(() => {
      action.value = "inherit";
      action.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(page.box.textContent).toContain("styleEditor.roleResetHint");
    if (mood) {
      expect(page.button("styleEditor.preview")?.disabled).toBe(true);
      const input = [...page.box.querySelectorAll("label")].find(label => label.textContent?.includes("styleEditor.mood"))!.querySelector("input")!;
      await act_(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, mood);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    }
    expect(page.button("styleEditor.preview")?.disabled).toBe(false);
    expect(page.calls).toHaveLength(0);
    await page.click("styleEditor.preview");
    expect(page.previews[0].edit).toEqual({target:"character",mode:"inherit",unlink:false,...(mood ? {mood} : {})});
    expect(page.calls).toHaveLength(0);
    expect(page.button("directorReview.newCandidate")?.disabled).toBe(true);
    await page.click("styleEditor.apply");
    expect(page.calls).toHaveLength(1);
    expect(page.button("styleEditor.undo")?.disabled).toBe(true);
    await page.render(5);
    await page.click("styleEditor.undo");
    expect(page.calls[1]).toEqual({nonce:"owned",data:{request_id:expect.any(String),expected_revision:5,undo_id:receipt}});
  } finally { await page.close(); }
});
