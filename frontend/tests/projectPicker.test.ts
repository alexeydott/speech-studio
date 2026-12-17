import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import ProjectsHome from "../src/components/speech/ProjectsHome";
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

async function mount() {
  const box = document.createElement("div");
  document.body.append(box);
  const root = createRoot(box);
  const onOpen = vi.fn();
  await act_(() => root.render(h(ProjectsHome,{onOpen})));
  return {
    box,onOpen,
    card: (name:string) => [...box.querySelectorAll("button")].find(b => b.textContent?.startsWith(name)),
    close: async () => { await act_(() => root.unmount()); box.remove(); },
  };
}

it("paints clickable cards before slow details, matches counts and warnings by PID", async () => {
  vi.spyOn(speechApi,"picker").mockResolvedValue({view:"picker",projects:cards});
  let finish!: (value: {projects:ProjectCard[]}) => void;
  vi.spyOn(speechApi,"list").mockImplementation(() => new Promise(resolve => {finish = resolve;}));
  const m = await mount();
  try {
    expect(m.box.textContent).toContain("speech.pickerLoadingDetails");
    expect(m.box.textContent).not.toContain("0 of 0");
    await act_(() => m.card("One")!.click());
    expect(m.onOpen).toHaveBeenCalledExactlyOnceWith("one");
    await act_(() => finish({projects:[
      {...cards[1],blocks:6,ready:5}, {...cards[0],blocks:3,ready:2,dictionary_error:"broken"},
    ]}));
    expect(m.card("One")!.textContent).toContain("2 of 3");
    expect(m.card("One")!.textContent).toContain("speech.dictionaryBroken");
    expect(m.card("Two")!.textContent).toContain("5 of 6");
    expect(m.box.textContent!.indexOf("One")).toBeLessThan(m.box.textContent!.indexOf("Two"));
    expect(m.box.textContent).not.toContain("speech.pickerLoadingDetails");
  } finally { await m.close(); }
});

it("keeps projects usable when detail loading fails and aborts a pending fetch on unmount", async () => {
  vi.spyOn(speechApi,"picker").mockResolvedValue({view:"picker",projects:cards});
  let fail!: (e:Error) => void;
  const detail = vi.spyOn(speechApi,"list").mockImplementationOnce(() => new Promise((_resolve,reject) => {fail = reject;}))
    .mockImplementationOnce(() => new Promise(() => {}));
  const m = await mount();
  try {
    await act_(() => fail(new Error("details offline")));
    expect(m.box.textContent).toContain("speech.pickerDetailsUnavailable");
    expect(m.box.textContent).not.toContain("0 of 0");
    await act_(() => m.card("One")!.click());
    expect(m.onOpen).toHaveBeenCalledWith("one");
  } finally { await m.close(); }
  const pending = await mount();
  await pending.close();
  expect(detail.mock.calls[1][0]?.aborted).toBe(true);
});

it("does not fetch detailed cards twice against a server that ignores the picker query", async () => {
  vi.spyOn(speechApi,"picker").mockResolvedValue({projects:[{...cards[0],ready:2,blocks:4}]});
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    expect(m.card("One")!.textContent).toContain("2 of 4");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
});
