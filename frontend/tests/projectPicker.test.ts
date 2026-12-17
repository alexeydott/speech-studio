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

it("does not fall back to detailed cards on failure and cancels pending picker requests on unmount", async () => {
  let fail!: (e:Error) => void;
  const quick = vi.spyOn(speechApi,"picker").mockImplementationOnce(() => new Promise((_resolve,reject) => {fail = reject;}))
    .mockImplementationOnce(() => new Promise(() => {}));
  const detail = vi.spyOn(speechApi,"list");
  const m = await mount();
  try {
    await act_(() => fail(new Error("list offline")));
    expect(m.box.textContent).toContain("list offline");
    expect(detail).not.toHaveBeenCalled();
  } finally { await m.close(); }
  const pending = await mount();
  await pending.close();
  expect(quick.mock.calls[1][0].aborted).toBe(true);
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