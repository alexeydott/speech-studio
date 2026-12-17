import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ProjectsHome from "../src/components/speech/ProjectsHome";
import ListeningHome from "../src/components/listening/ListeningHome";
import * as appApi from "../src/lib/api";
import { PROJECTS_CHANGED } from "../src/lib/mcpBridge";
import { speechApi, type ProjectCard } from "../src/lib/speech";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({t: (key:string, args?:{ready?:number;total?:number}) =>
    key === "speech.readyOf" ? `${args?.ready} of ${args?.total}` : key, i18n:{language:"en"}}),
}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(), useEngines: () => [],
}));
vi.mock("../src/components/speech/VoicePicker", () => ({default: () => null}));
afterEach(() => vi.restoreAllMocks());

const cards: ProjectCard[] = [
  {pid:"one",name:"One",kind:"speech",mtime:3},
  {pid:"two",name:"Two",kind:"speech",mtime:2},
];

async function mount(Screen = ProjectsHome) {
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  const onOpen = vi.fn();
  await act_(() => root.render(h(Screen,{onOpen})));
  return {
    box,onOpen,
    card: (name:string) => [...box.querySelectorAll("button")].find(b => b.textContent?.startsWith(name)),
    close: async () => { await act_(() => root.unmount()); box.remove(); },
  };
}

it("opens a shallow card without requesting detailed readiness before or after clicking", async () => {
  const quick = vi.spyOn(speechApi,"picker").mockResolvedValue({view:"picker",projects:cards});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    expect(quick).toHaveBeenCalledOnce();
    expect(m.card("One")).toBeDefined();
    expect(m.box.textContent).not.toContain("0 of 0");
    await act_(() => m.card("One")!.click());
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("one");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});

it("offers retry after initial failure without falling back to detailed cards, and cancels on unmount", async () => {
  let fail!: (e:Error) => void;
  const quick = vi.spyOn(speechApi,"picker").mockImplementationOnce(() => new Promise((_resolve,reject) => {fail = reject;}))
    .mockResolvedValueOnce({view:"picker",projects:cards})
    .mockImplementationOnce(() => new Promise(() => {}));
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    await act_(() => fail(new Error("list offline")));
    expect(m.box.querySelector('[role="alert"]')?.textContent).toBe("list offline");
    expect(m.box.querySelector(".animate-spin")).toBeNull();
    await act_(() => m.card("speech.retryProjects")!.click());
    expect(m.box.textContent).not.toContain("list offline");
    expect(m.card("One")).toBeDefined();
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
  const pending = await mount();
  await pending.close();
  expect(quick.mock.calls[2][0].aborted).toBe(true);
  await act_(() => window.dispatchEvent(new CustomEvent(PROJECTS_CHANGED, { detail: { changed: "projects" } })));
  expect(quick).toHaveBeenCalledTimes(3);
});

it("never displays status totals or repeats fetches if the server responds with legacy detail", async () => {
  vi.spyOn(speechApi,"picker").mockResolvedValue({projects:[{...cards[0],ready:2,blocks:4}]});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    expect(m.card("One")!.textContent).not.toContain("2 of 4");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});
it("ignores an older Listening refresh after delete and recovers if the new list fetch fails", async () => {
  const item = {pid:"recording",kind:"listening",name:"Recording",mtime:3,created:3,duration:1,lines:0,speakers:0,transcribed:false};
  const page = {projects:[item]};
  let stale!: (result: typeof page) => void;
  const list = vi.spyOn(appApi,"getCoded")
    .mockResolvedValueOnce(page)
    .mockImplementationOnce(() => new Promise(resolve => { stale = resolve; }))
    .mockRejectedValueOnce(new Error("refresh failed"))
    .mockResolvedValueOnce({projects:[]});
  const remove = vi.spyOn(speechApi,"remove").mockResolvedValue({deleted:"recording"});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount(ListeningHome);
  try {
    expect(m.card("Recording")).toBeDefined();
    await act_(() => window.dispatchEvent(new CustomEvent(PROJECTS_CHANGED, {detail:{changed:"projects"}})));
    const deleteAction = m.box.querySelector<HTMLButtonElement>('button[aria-label="listen.remove"]');
    expect(deleteAction).not.toBeNull();
    await act_(() => deleteAction!.click());
    expect(remove).toHaveBeenCalledExactlyOnceWith("recording");
    expect(list.mock.calls[1][1]?.aborted).toBe(true);
    expect(m.card("Recording")).toBeUndefined();
    expect(m.box.querySelector('[role="alert"]')?.textContent).toBe("refresh failed");
    await act_(() => stale(page)); // Transport can complete after abort.
    expect(m.card("Recording")).toBeUndefined();
    await act_(() => m.card("speech.retryProjects")!.click());
    expect(m.box.querySelector('[role="alert"]')).toBeNull();
    expect(m.card("Recording")).toBeUndefined();
    expect(list.mock.calls.map(([url]) => url)).toEqual(Array(4).fill("/projects?view=listening"));
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});
