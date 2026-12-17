import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import LazyBlock from "../src/components/speech/LazyBlock";
import { rowId, SCROLLER, showBlockRow } from "../src/components/speech/blockRows";
import { createDragNeighborhood, dragNeighborhood, type DragNeighborhood } from "../src/components/speech/dragNeighborhood";
import { useSortable } from "@dnd-kit/sortable";

vi.mock("@dnd-kit/sortable", () => ({
  useSortable: vi.fn(() => ({ setNodeRef: () => undefined, transform: null, transition: undefined })),
}));

class Observer {
  static current: Observer;
  private watching = new Set<Element>();

  private callback: IntersectionObserverCallback;

  constructor(callback: IntersectionObserverCallback) {
    this.callback = callback;
    Observer.current = this;
  }
  observe(node: Element) { this.watching.add(node); }
  unobserve(node: Element) { this.watching.delete(node); }
  notify(entries: [Element, boolean][]) {
    for (const [element] of entries) expect(this.watching.has(element)).toBe(true);
    this.callback(entries.map(([target, isIntersecting]) => ({ target, isIntersecting } as IntersectionObserverEntry)),
      this as unknown as IntersectionObserver);
  }
}

let box: HTMLUListElement;
let root: ReturnType<typeof createRoot>;
let drag: DragNeighborhood;
function FakeRealRow({ id }: { id: string }) {
  useSortable({ id });
  return createElement("li", {id: rowId(id)}, createElement("textarea"));
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("IntersectionObserver", Observer);
  box = document.body.appendChild(document.createElement("ul"));
  box.setAttribute(SCROLLER, "");
  root = createRoot(box);
  drag = createDragNeighborhood();
  vi.mocked(useSortable).mockClear();
});
afterEach(() => {
  act(() => root.unmount());
  box.remove();
  vi.unstubAllGlobals();
});

function mount(keep: boolean, ids: string[] = ["row"]) {
  act(() => root.render(ids.map(id => createElement(LazyBlock, { key: id, id, chars: 40, keep, label: id, drag,
    children: () => createElement(FakeRealRow, { id }) }))));
}

function row(id = "row") { return document.getElementById(rowId(id)) as HTMLLIElement; }
function height(node: Element, value: number) {
  const read = vi.fn(() => value);
  Object.defineProperty(node, "offsetHeight", { get: read });
  return read;
}

it("does not measure or re-render cold offscreen placeholders on first observation", () => {
  const ids = Array.from({ length: 256 }, (_, i) => `cold-${i}`);
  mount(false, ids);
  const nodes = ids.map(row);
  const reads = nodes.map(node => height(node, 90));
  const guesses = nodes.map(node => node.style.height);
  act(() => Observer.current.notify(nodes.map(node => [node, false])));
  expect(reads.reduce((n, read) => n + read.mock.calls.length, 0)).toBe(0);
  expect(nodes.map(node => node.style.height)).toEqual(guesses);
  expect(useSortable).not.toHaveBeenCalled();
});

it("measures a real row when it leaves view but does not unmount a focused editor", () => {
  mount(false);
  act(() => Observer.current.notify([[row(), true]]));
  const live = row();
  const field = live.querySelector("textarea")!;
  const read = height(live, 103);
  field.focus();
  act(() => Observer.current.notify([[live, false]]));
  expect(row()).toBe(live);
  expect(document.activeElement).toBe(field);
  expect(read).not.toHaveBeenCalled();
  field.blur();
  act(() => Observer.current.notify([[live, false]]));
  expect(read).toHaveBeenCalledTimes(1);
  expect(row().querySelector("textarea")).toBeNull();
  expect(row().style.height).toBe("103px");
});

it("preserves the measured height of a real row kept offscreen", () => {
  mount(true);
  const live = row();
  const read = height(live, 121);
  act(() => Observer.current.notify([[live, false]]));
  expect(row()).toBe(live);
  expect(read).toHaveBeenCalledTimes(1);
  mount(false);
  expect(row().style.height).toBe("121px");
});


it("keeps only neighborhoods around both drag ends, independent of chapter and direction, then releases them", () => {
  const ids = Array.from({ length: 320 }, (_, i) => `book-${i}`);
  // Chapters are [0..159] and [160..319]; the ordered IDs are visible-only.
  mount(false, ids);
  const active = ids[23], firstOver = ids[159], nextOver = ids[160];
  act(() => drag.set(dragNeighborhood(ids, active, firstOver)));
  expect([...box.querySelectorAll("textarea")].map((n) => n.parentElement?.id))
    .toEqual([21,22,23,24,25,157,158,159,160,161].map(i => rowId(ids[i])));
  expect(vi.mocked(useSortable).mock.calls.every(([{ id }]) => drag.has(String(id)))).toBe(true);
  act(() => drag.set(dragNeighborhood(ids, active, nextOver)));
  expect(row(ids[157]).querySelector("textarea")).toBeNull();
  expect(row(ids[162]).querySelector("textarea")).not.toBeNull();
  // If pointer briefly has no target, the active source can never unmount.
  act(() => drag.set(dragNeighborhood(ids, active, null)));
  expect(row(active).querySelector("textarea")).not.toBeNull();
  expect(row(nextOver).querySelector("textarea")).toBeNull();
  act(() => drag.set(new Set()));
  expect(box.querySelectorAll("textarea")).toHaveLength(0);
  expect(box.querySelectorAll("li")).toHaveLength(ids.length);
});

it("can reveal and focus a distant passive anchor without registering the other offscreen rows", () => {
  const ids = Array.from({ length: 210 }, (_, i) => `chapter-${i}`);
  const target = ids[205];
  mount(false, ids);
  const pending: FrameRequestCallback[] = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { pending.push(callback); return pending.length; });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  const placeholder = row(target);
  placeholder.scrollIntoView = vi.fn();
  showBlockRow(target, { smooth: true, focus: true });
  expect(placeholder.scrollIntoView).toHaveBeenCalledOnce();
  act(() => Observer.current.notify([[placeholder,true]]));
  act(() => pending.shift()?.(0));
  expect(document.activeElement).toBe(row(target).querySelector("textarea"));
  expect(vi.mocked(useSortable).mock.calls.every(([{ id }]) => id === target)).toBe(true);
  expect(row(ids[80]).querySelector("textarea")).toBeNull();
});

it("passes updates only to changed pins", () => {
  const a = vi.fn(), b = vi.fn(), ignored = vi.fn();
  const un = drag.subscribe("a", a);
  drag.subscribe("b", b);
  drag.subscribe("x", ignored);
  drag.set(new Set(["a","b"]));
  drag.set(new Set(["a"]));
  un();
  drag.set(new Set());
  expect(a).toHaveBeenCalledTimes(1);
  expect(b).toHaveBeenCalledTimes(2);
  expect(ignored).not.toHaveBeenCalled();
});
