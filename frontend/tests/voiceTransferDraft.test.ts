import { afterEach, expect, it, vi } from "vitest";
import { dropTransferDraft, readTransferDraft, type TransferDraft, writeTransferDraft } from "../src/components/voices/transferDraft";

const value: TransferDraft = {
  lang: "ru", texts: { ru: "temporary" }, manualEngine: null,
  range: { id: "clip", start: 1, end: 3, audio_revision: "rev", origin_revision: "full-origin" }, bounds: { start: "1", end: "3" },
  transcript: "changed", takes: [], selected: "", name: "Draft", group: true, variant: "RU", fresh: false, draft: "",
};
afterEach(() => vi.useRealTimers());

it("bounds per-window unpublished drafts, refreshes active entries, expires idle drafts and forgets explicit resets", () => {
  vi.useFakeTimers();
  vi.setSystemTime(100000);
  for (let i=0; i<8; i++) writeTransferDraft(String(i), value);
  writeTransferDraft("0", value);
  writeTransferDraft("8", value);
  expect(readTransferDraft("1")).toBeUndefined();
  expect(readTransferDraft("0")).toBe(value);
  dropTransferDraft("0");
  expect(readTransferDraft("0")).toBeUndefined();
  vi.setSystemTime(100000+60*60*1000+1);
  expect(readTransferDraft("8")).toBeUndefined();
});
