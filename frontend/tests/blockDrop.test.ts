import { afterEach, expect, it, vi } from "vitest";
import { applyBlockDrop, currentPointerDrop } from "../src/components/speech/blockDrop";
import type { SpeechProject } from "../src/lib/speech";

const project = (ids: string[][]) => ({ chapters: ids.map((list) => ({
  blocks: list.map((id) => ({id, text: "same wording"})),
})) }) as SpeechProject;
const order = (p: SpeechProject) => p.chapters.map((c) => c.blocks.map((b) => b.id));

it("declines a stale sender, target, or selected destination before touching any block", () => {
  const p = project([["a","b"],[],["c","d"]]);
  expect(applyBlockDrop(p, "a", "stale-target", ["a","c"])).toBeNull();
  expect(applyBlockDrop(p, "stale-active", "b", ["a","c"])).toBeNull();
  expect(applyBlockDrop(p, "a", "c", ["a","c"])).toBeNull();
  expect(order(p)).toEqual([["a","b"],[],["c","d"]]);
});

it("moves a canonical selection across chapters, retaining selected rows not shown by the filter", () => {
  const p = project([["a","hidden","b"],[],["c","d"]]);
  expect(applyBlockDrop(p, "a", "c", ["hidden","a"])).toBe(p);
  expect(order(p)).toEqual([["b"],[],["c","a","hidden","d"]]);
  expect(applyBlockDrop(p, "d", "b", ["d"])).toBe(p);
  expect(order(p)).toEqual([["d","b"],[],["c","a","hidden"]]);
});

const rect = (left: number, top: number, width: number, height: number) =>
  ({left, top, width, height, right: left + width, bottom: top + height}) as DOMRect;
afterEach(() => { document.body.replaceChildren(); vi.restoreAllMocks(); });
it("declines a drop into a cold or offscreen stale anchor while the viewport is still catching up", () => {
  const list = document.body.appendChild(document.createElement("div"));
  list.setAttribute("data-block-scroll", "");
  list.getBoundingClientRect = () => rect(80,100,400,400);
  const row = (id: string, bounds: DOMRect, cold = false) => {
    const li = list.appendChild(document.createElement("li"));
    li.id = `block-${id}`;
    if(cold) li.setAttribute("data-cold-block", "");
    li.getBoundingClientRect = () => bounds;
    return li;
  };
  const active = row("active", rect(80,120,400,70));
  const live = row("live", rect(80,140,400,70));
  const stale = row("stale", rect(80,560,400,70));
  const blank = row("blank", rect(80,160,400,70),true);
  const hits = vi.fn<() => Element[]>().mockReturnValue([active, live]);
  const owner = {getElementById: (id: string) => document.getElementById(id), elementsFromPoint:hits} as unknown as Document;
  expect(currentPointerDrop(owner,"active","live",{x:150,y:170})).toBe(true);
  expect(currentPointerDrop(owner,"active","stale",{x:150,y:170})).toBe(false);
  expect(currentPointerDrop(owner,"active","live",{x:30,y:170})).toBe(false);
  hits.mockReturnValue([active,blank]);
  expect(currentPointerDrop(owner,"active","live",{x:150,y:170})).toBe(false);
  expect(currentPointerDrop(owner,"active","blank",{x:150,y:170})).toBe(false);
  const newlyVisible = row("new", rect(80,410,400,70));
  hits.mockReturnValue([newlyVisible]);
  expect(currentPointerDrop(owner,"active","live",{x:150,y:455},445)).toBe(false);
  hits.mockReturnValue([]); // Gap or padding after a viewport jump.
  expect(currentPointerDrop(owner,"active","live",{x:150,y:455},445)).toBe(false);
  // Old hit may differ when the grab point is off center, but the true drag
  // center is still close enough to its intended slot.
  hits.mockReturnValue([newlyVisible]);
  expect(currentPointerDrop(owner,"active","live",{x:150,y:455},179)).toBe(true);
  expect(stale.id).toBe("block-stale");
});
