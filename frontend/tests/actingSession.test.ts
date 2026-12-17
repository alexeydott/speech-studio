import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { useActingSession } from "../src/lib/performance/session";
import { actingTransport as defaultTransport, type ActingTransport } from "../src/lib/performance/transport";
import { speechProject } from "./support/factories";
import { act_ } from "./support/mount";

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
