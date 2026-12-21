import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import TransferDialog from "../src/components/voices/TransferDialog";
import { act_ } from "./support/mount";

it("keeps keyboard focus above the library, returns from blind listening to Compare and restores the exact invoking card", async () => {
  const outer = document.createElement("section");
  const invoke = document.createElement("button");
  const host = document.createElement("div");
  outer.append(invoke, host);
  document.body.append(outer);
  document.body.tabIndex = -1;
  invoke.focus();
  const root = createRoot(host);
  // happy-dom has no layout; give only the two real controls visible boxes.
  const visible = (node: HTMLButtonElement | null) => {
    if (node) Object.defineProperty(node, "getClientRects", {configurable: true, value: () => [new DOMRect(0,0,20,10)]});
  };
  const show = (blind: boolean) => act_(() => root.render(h(TransferDialog, {
    blind, onPlay: () => {}, children: [
      h("button", { key:"close", ref:visible, "data-transfer-close": true }, "Close"),
      h("button", { key:"compare", ref:visible, "data-transfer-compare": true }, "Compare"),
    ],
  })));
  try {
    await show(false);
    const [first,last] = host.querySelectorAll("button");
    expect(invoke.inert).toBe(true);
    expect(document.activeElement).toBe(first);
    const reverse = new KeyboardEvent("keydown", {key:"Tab",shiftKey:true,bubbles:true,cancelable:true});
    first.dispatchEvent(reverse);
    expect(reverse.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(last);
    await show(true);
    expect(document.activeElement).toBe(host.querySelector("[data-transfer-close]"));
    await show(false);
    expect(document.activeElement).toBe(host.querySelector("[data-transfer-compare]"));
    await act_(() => root.unmount());
    expect(invoke.inert).toBe(false);
    expect(document.activeElement).toBe(invoke);
  } finally {
    await act_(() => root.unmount());
    outer.remove();
    document.body.removeAttribute("tabindex");
  }
});
