import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PROJECT_CHANGED } from "../src/lib/mcpBridge";
import type { SpeechProject } from "../src/lib/speech";
import { useSpeechProject } from "../src/lib/useSpeechProject";
import { block, chapter, speechProject } from "./support/factories";
import { act_, mountSpeech, settle } from "./support/mount";

const speech = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn() }));
vi.mock("../src/lib/speech", () => ({
  speechApi: { get: async (pid: string) => speech.get(pid), put: async (pid: string, project: unknown) => speech.put(pid, project) },
  mergeSpeechRead: (_before: unknown, _current: unknown, read: unknown) => read,
}));

let mounted: Awaited<ReturnType<typeof mountSpeech>> | null = null;
let seq = 0;

beforeEach(() => {
  vi.useFakeTimers();
  speech.get.mockReset();
  speech.put.mockReset();
});

afterEach(async () => {
  if (mounted) await mounted.unmount();
  mounted = null;
  vi.useRealTimers();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

async function open() {
  const pid = `p${++seq}`;
  const base = speechProject(pid, [chapter("c1", [block("a", "original")])]);
  speech.get.mockResolvedValue(base);
  const editor = await mountSpeech(pid);
  mounted = editor;
  return { editor, pid, base };
}

describe("project save ordering", () => {
  it("defers a manual reload until the held save answers and keeps its acknowledged state", async () => {
    const { editor, base } = await open();
    const write = deferred<SpeechProject>();
    const saved = { ...base, name: "saved" };
    speech.put.mockImplementationOnce(() => write.promise);
    await editor.edit((p) => { p.name = "saved"; });
    await settle(500);
    expect(speech.put).toHaveBeenCalledTimes(1);

    await act_(async () => { editor.get().reload(); });
    expect(speech.get).toHaveBeenCalledTimes(1);
    await act_(async () => { write.resolve(saved); });
    await settle();

    expect(speech.get).toHaveBeenCalledTimes(2);
    expect(editor.get().project?.name).toBe("saved");
  });

  it("keeps a deferred foreign refresh pending until a failed draft is saved", async () => {
    const { editor, pid, base } = await open();
    const write = deferred<SpeechProject>();
    speech.put.mockImplementationOnce(() => write.promise).mockResolvedValueOnce({ ...base, name: "kept" });
    await editor.edit((p) => { p.name = "kept"; });
    await settle(500);
    await act_(async () => {
      window.dispatchEvent(new CustomEvent(PROJECT_CHANGED, { detail: { changed: "project", pid, by: "agent" } }));
    });
    await act_(async () => { write.reject(new Error("disk full")); });
    await settle();

    expect(speech.get).toHaveBeenCalledTimes(1);
    expect(editor.get().error).toContain("disk full");
    expect(editor.get().project?.name).toBe("kept");

    speech.get.mockResolvedValue({ ...base, name: "kept" });
    await act_(async () => { await editor.get().flush(); });
    await settle();
    expect(speech.put).toHaveBeenCalledTimes(2);
    expect(speech.get).toHaveBeenCalledTimes(2);
    expect(editor.get().error).toBeNull();
    expect(editor.get().project?.name).toBe("kept");
  });
});
