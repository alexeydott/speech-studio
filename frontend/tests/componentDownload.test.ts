import { expect, test } from "vitest";
import { componentDownloadNeedsMoreVram } from "../src/lib/componentDownload";

test("low VRAM blocks a new model but not updating an existing engine", () => {
  const tooLarge = { fitsVram: false, installed: false };
  expect(componentDownloadNeedsMoreVram(tooLarge)).toBe(true);
  expect(componentDownloadNeedsMoreVram({ ...tooLarge, engineUpdateAvailable: true })).toBe(false);
  expect(componentDownloadNeedsMoreVram({ ...tooLarge, installed: true })).toBe(false);
  expect(componentDownloadNeedsMoreVram({ ...tooLarge, fitsVram: true })).toBe(false);
});
