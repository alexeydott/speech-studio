import { createElement as h } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { useActingHelp, actingHelpTopics } from "../src/lib/performance/actingHelp";
import { ActingHelpNotes } from "../src/components/performance/ActingHelp";
import en from "../src/locales/en.json";
import es from "../src/locales/es.json";
import fr from "../src/locales/fr.json";
import pt from "../src/locales/pt.json";
import ru from "../src/locales/ru.json";
import zh from "../src/locales/zh.json";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({ t: (key: string) => en.actingHelp[key.split(".")[1] as keyof typeof en.actingHelp] ?? key }),
}));

it("keeps real translated descriptions for every acting control group", () => {
  for (const bundle of [en,es,fr,pt,ru,zh]) {
    expect(Object.keys(bundle.actingHelp).sort()).toEqual([...actingHelpTopics].sort());
    for (const topic of actingHelpTopics) expect(bundle.actingHelp[topic].length).toBeGreaterThan(15);
    if (bundle !== en) for (const topic of actingHelpTopics) expect(bundle.actingHelp[topic]).not.toBe(en.actingHelp[topic]);
  }
});

it("describes every control group on focus without executing an action or showing private project data", async () => {
  const div = document.createElement("div");
  document.body.append(div);
  const root = createRoot(div);
  const command = vi.fn();
  function Probe() {
    const help = useActingHelp(...actingHelpTopics);
    return h("section",{onClick:command},h(ActingHelpNotes,{help,visible:"storage"}),
      ...actingHelpTopics.map(topic => h("button",{key:topic,type:"button",...help.control(topic)},topic)));
  }
  try {
    await act_(() => root.render(h(Probe)));
    for (const button of div.querySelectorAll("button")) {
      await act_(() => button.focus());
      const id = button.getAttribute("aria-describedby");
      const text = id && document.getElementById(id);
      expect(text).toBeTruthy();
      if (!text) throw new Error("Missing contextual description");
      expect(text.className).not.toContain("sr-only");
      expect(text.textContent).toBe(button.getAttribute("title"));
    }
    const help = div.querySelector<HTMLElement>('[role="button"][tabindex="0"]');
    if (!help) throw new Error("Missing common Help affordance");
    await act_(() => help.focus());
    const tooltip = document.querySelector('[role="tooltip"]');
    expect(tooltip?.textContent).toBe(en.actingHelp.storage);
    expect(command).not.toHaveBeenCalled();
    await act_(() => help.click());
    expect(command).not.toHaveBeenCalled();
    expect(div.querySelector("form")).toBeNull();
    expect(div.innerHTML).not.toMatch(/x-acting-nonce|restored_proof|blob:|file:\//);
  } finally {
    await act_(() => root.unmount());
    div.remove();
  }
});

import SceneReview from "../src/components/performance/SceneReview";
import SceneTransitionEditor from "../src/components/performance/SceneTransitionEditor";
import { block, chapter, speechProject } from "./support/factories";
import type { CharacterProfile, ScenePlan } from "../src/lib/performance/types";

it("renders chapter, scene, and cue controls with contextual descriptions without saving", async () => {
  const div = document.createElement("div");
  document.body.append(div);
  const root = createRoot(div);
  const scene: ScenePlan = {id:"s",chapter:"c",firstBlock:"b",lastBlock:"b",participants:["role"],addressees:[],
    intent:"synthetic",changes:[{blockId:"b",characterId:"role",reset:true,origin:"user"}],tempoMarks:[],transitions:[],reset:true,origin:"user"};
  const profile: CharacterProfile = {id:"role",speaker:"A",traits:[],moods:{},locks:[],overrides:{},calibrations:[]};
  const line = block("b",{speaker:"A",text:"Synthetic line"});
  const project = speechProject({chapters:[chapter("c",[line])],performance:{schema:1,characters:[profile],scenes:[scene]}});
  const preview = vi.fn(), apply = vi.fn(), suggest = vi.fn(), edit = vi.fn();
  try {
    await act_(() => root.render(h("div",null,h(SceneReview,{project,actions:{revision:1,preview,apply,suggest,undo:vi.fn()},onJump:vi.fn()}),
      h(SceneTransitionEditor,{scene,lines:[line],profiles:[profile],onEdit:edit,suggest}))));
    const summary = div.querySelector("summary");
    const select = div.querySelector('[aria-describedby$="-cue"]');
    expect(summary?.getAttribute("aria-describedby")).toContain("-scene");
    expect(select?.getAttribute("title")).toBe(en.actingHelp.cue);
    await act_(() => summary?.dispatchEvent(new MouseEvent("mouseover",{bubbles:true})));
    expect(preview).not.toHaveBeenCalled();
    expect(apply).not.toHaveBeenCalled();
    expect(suggest).not.toHaveBeenCalled();
    expect(edit).not.toHaveBeenCalled();
  } finally {
    await act_(() => root.unmount());
    div.remove();
  }
});
