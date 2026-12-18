import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, WINDOW_ID } from "../src/lib/api";
import type { SpeechProject } from "../src/lib/speech";
import { block, chapter, speechProject } from "./support/factories";
import { FakeStudio } from "./support/fakeStudio";
import { act_, mountSpeech, noticed, settle } from "./support/mount";

type Editor = Awaited<ReturnType<typeof mountSpeech>>;
const base = () => speechProject({ name:"Before copy", chapters:[chapter("ch",[block("s","Source line."),block("b","Another line.")])] });
const asSpeech = (p:Record<string,unknown>) => p as unknown as SpeechProject;
const ids = (p:SpeechProject) => p.chapters[0].blocks.map(b=>b.id);

let studio: FakeStudio;
let editor: Editor | undefined;
beforeEach(() => {
  studio = new FakeStudio();
  vi.useFakeTimers();
  vi.stubGlobal("fetch",studio.fetch);
});
afterEach(async () => {
  await editor?.unmount();
  editor = undefined;
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function setup(pid:string) {
  studio.install(pid,base());
  editor = await mountSpeech(pid);
  return editor;
}

async function delayedClone(view: Editor, pid:string, reject?: ApiError) {
  let resume!:()=>void;
  const gate=new Promise<void>(resolve=>{resume=resolve;});
  let completion!:Promise<SpeechProject | Error>;
  let written: number | undefined;
  let submitted: number | undefined;
  await act_(() => {
    completion=view.get().replace(async saved=>{
      submitted=saved?.rev;
      if(reject) {
        await gate;
        throw reject;
      }
      written=studio.foreignSave(pid, p=>{
        asSpeech(p).chapters[0].blocks.splice(1,0,block("c","Source line."));
      }, "window:" + WINDOW_ID);
      const acknowledged=studio.project<SpeechProject>(pid);
      await gate;
      return acknowledged;
    },{
      recordEdit:true,writtenRevision:()=>written,rebase:()=>step=>step,
      rejected:e=>e instanceof ApiError&&e.code==="block_clone_changed",
      stale:e=>e instanceof ApiError&&e.code==="block_clone_changed",
    }).catch((e: Error)=>e);
  });
  await settle();
  expect(submitted).toBe(0);
  return { resume, completion };
}

describe("exact clone replacement and concurrent editor saves", () => {
  it("does not install a delayed old clone response and merges an edit made in flight onto the new read", async () => {
    const pid="clonedeferredforeign";
    const view=await setup(pid);
    const clone=await delayedClone(view,pid);
    await view.edit(p=>{p.chapters[0].blocks[1].text="Local text";});
    studio.hold({method:"GET",pid});
    await noticed(()=>studio.foreignSave(pid,p=>{p.name="Foreign title";}));
    expect(studio.pending({method:"GET",pid})).toHaveLength(0);
    expect(ids(view.get().project!)).toEqual(["s","b"]);
    await act_(()=>clone.resume());
    await settle();
    const refresh=studio.next({method:"GET",pid});
    expect(ids(view.get().project!)).toEqual(["s","b"]);
    expect(view.get().canUndo).toBe(false);
    await act_(()=>refresh.respond());
    await settle(1000);
    await clone.completion;
    const saved=studio.project<SpeechProject>(pid);
    expect(ids(saved)).toEqual(["s","c","b"]);
    expect(saved.name).toBe("Foreign title");
    expect(saved.chapters[0].blocks[2].text).toBe("Local text");
    expect(view.get().project?.name).toBe("Foreign title");
    expect(view.get().canUndo).toBe(false);
  });

  it("retains a newer GET already installed before the successful clone's older reply", async () => {
    const pid="clonealreadyread";
    const view=await setup(pid);
    studio.hold({method:"GET",pid});
    await act_(() => { void view.get().reload(); });
    const read=studio.next({method:"GET",pid});
    const clone=await delayedClone(view,pid);
    await noticed(()=>studio.foreignSave(pid,p=>{p.name="Newest book";}));
    await act_(()=>read.respond());
    await settle();
    expect(view.get().project?.name).toBe("Newest book");
    expect(view.get().revision).toBe(2);
    studio.hold({method:"GET",pid});
    await act_(()=>clone.resume());
    await settle();
    expect(view.get().project?.name).toBe("Newest book");
    expect(view.get().revision).toBe(2);
    expect(view.get().canUndo).toBe(false);
    await act_(()=>studio.next({method:"GET",pid}).respond());
    await settle();
    await clone.completion;
    expect(ids(view.get().project!)).toEqual(["s","c","b"]);
    expect(view.get().canUndo).toBe(false);
  });

  it("reads the new base after a 409 without dropping unrelated edits or attempting a plain copy", async () => {
    const pid="clonerejectedread";
    const view=await setup(pid);
    const clone=await delayedClone(view,pid,new ApiError("block_clone_changed","Copy conflict"));
    await view.edit(p=>{p.chapters[0].blocks[1].text="Kept draft";});
    // Ignore the notification: the 409 itself must make the editor refresh.
    studio.foreignSave(pid,p=>{p.name="Changed elsewhere";}, "window:" + WINDOW_ID);
    expect(view.get().project?.name).toBe("Before copy");
    await act_(()=>clone.resume());
    await settle(1000);
    expect(await clone.completion).toBeInstanceOf(ApiError);
    const saved=studio.project<SpeechProject>(pid);
    expect(saved.name).toBe("Changed elsewhere");
    expect(saved.chapters[0].blocks[1].text).toBe("Kept draft");
    expect(ids(saved)).toEqual(["s","b"]);
    expect(view.get().revision).toBe(studio.rev(pid));
  });

  it("keeps a new edit made while retrying a failed recovery read", async () => {
    const pid="clonefailedrefresh";
    const view=await setup(pid);
    const clone=await delayedClone(view,pid,new ApiError("block_clone_changed","Copy conflict"));
    studio.foreignSave(pid,p=>{p.name="Foreign title";}, "window:" + WINDOW_ID);
    studio.hold({method:"GET",pid});
    await act_(()=>clone.resume());
    await settle();
    await act_(()=>studio.next({method:"GET",pid}).failNetwork());
    await settle();
    expect(await clone.completion).toBeInstanceOf(ApiError);
    expect(view.get().error).toContain("Failed to fetch");

    await view.edit(p=>{p.chapters[0].blocks[1].text="Typed during recovery";});
    await settle(2500);
    const saved=studio.project<SpeechProject>(pid);
    expect(saved.name).toBe("Foreign title");
    expect(saved.chapters[0].blocks[1].text).toBe("Typed during recovery");
    expect(ids(saved)).toEqual(["s","b"]);
  });
});
