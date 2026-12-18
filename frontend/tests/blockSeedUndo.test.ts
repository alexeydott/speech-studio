import { expect, it, vi } from "vitest";
import type { SpeechProject } from "../src/lib/speech";
import { block, chapter, speechProject, take } from "./support/factories";
import { FakeStudio } from "./support/fakeStudio";
import { act_, mountSpeech, settle } from "./support/mount";

it("undoes a saved legacy seed reset without encoding a different mode or changing the old take", async () => {
  const studio = new FakeStudio();
  const pid = "seedlegacyundo";
  const oldTake = { ...take(1), seed: 21 };
  const base = speechProject({
    chapters: [chapter("chapter", [
      block("one", "First", { takes: [oldTake], active: 1, review: "approved", approved_take: 1 }),
      block("two", "Second", { seed_override: null }),
    ])],
  });
  studio.install(pid, base);
  vi.useFakeTimers();
  vi.stubGlobal("fetch", studio.fetch);
  const editor = await mountSpeech(pid);
  const seeds = () => studio.project<SpeechProject>(pid).chapters[0].blocks;
  try {
    expect(editor.get().project!.chapters[0].blocks[0].seed_override).toBeUndefined();
    await editor.edit((p) => { p.chapters[0].blocks[0].seed_override = null; });
    await settle(500);
    expect(seeds()[0].seed_override).toBeNull();
    expect(studio.rev(pid)).toBe(1);

    await act_(() => editor.get().undo());
    await settle();
    const [first, second] = seeds();
    expect(first.seed_override).toBe("legacy"); // fake saves the request, Rust strips this wire marker
    expect(first.takes).toEqual([oldTake]);
    expect([first.active, first.approved_take, second.seed_override]).toEqual([1, 1, null]);
    expect(studio.rev(pid)).toBe(2);

    await act_(() => editor.get().redo());
    await settle();
    expect(seeds()[0].seed_override).toBeNull();
    expect(studio.rev(pid)).toBe(3);
  } finally {
    await editor.unmount();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});
