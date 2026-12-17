import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import LazyBlock from "../src/components/speech/LazyBlock";
import { rowId, SCROLLER } from "../src/components/speech/blockRows";

vi.mock("@dnd-kit/sortable", () => ({
  useSortable: () => ({ setNodeRef: () => undefined, transform: null, transition: undefined }),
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

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("IntersectionObserver", Observer);
  box = document.body.appendChild(document.createElement("ul"));
  box.setAttribute(SCROLLER, "");
  root = createRoot(box);
});
afterEach(() => {
  act(() => root.unmount());
  box.remove();
  vi.unstubAllGlobals();
});

function mount(keep: boolean, ids: string[] = ["row"]) {
  act(() => root.render(ids.map(id => createElement(LazyBlock, { key: id, id, chars: 40, keep, label: id,
    children: () => createElement("li", { id: rowId(id) }, createElement("textarea")) }))));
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
