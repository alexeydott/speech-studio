import { expect, it } from "vitest";
import { removeTransition, setTransition, transitionWindow } from "../src/lib/performance/sceneTransitions";
import type { ScenePlan } from "../src/lib/performance/types";
import { block } from "./support/factories";

const lines = [
  block("because",{speaker:"Anna"}), block("narrator",{speaker:"Narrator"}),
  block("still",{speaker:"Anna"}), block("past",{speaker:"Anna"}),
  block("next",{speaker:"Anna"}),
];
const scene: ScenePlan = {
  id:"scene",chapter:"chapter",firstBlock:"because",lastBlock:"past",participants:["anna","narrator"],
  addressees:["narrator"],intent:"test", reset:true, origin:"user",changes:[{blockId:"because",characterId:"anna",origin:"user",reset:true}],
  tempoMarks:[],transitions:["legacy"],
};

it("counts only this role, stops before the next role cue, rejects out-of-scene ends", () => {
  expect(transitionWindow(scene,lines,"because").own).toBe(3);
  expect(transitionWindow(scene,lines,"because","narrator").own).toBe(1);
  expect(transitionWindow(scene,lines,"because","past").own).toBe(3);
  expect(transitionWindow(scene,lines,"because","next").own).toBe(0);
  expect(transitionWindow(scene,lines,"narrator").own).toBe(0);
  expect(transitionWindow({ ...scene, changes:[...scene.changes,{blockId:"still", characterId:"anna", origin:"user", reset:true}] },
    lines,"because").own).toBe(1);
});

it("preserves legacy transition IDs, keeps authored typed identity on edits and removes only the explicit selection", () => {
  const first = setTransition(scene,{id:"typed",blockId:"because",steps:3,action:"persuade",strength:0.8,untilBlock:"past",addressee:"narrator"});
  expect(first.transitions).toEqual(["legacy","typed"]);
  const edited = setTransition(first,{...first.transitionDetails![0],id:"not-a-replacement",action:"ask",steps:2});
  expect(edited.transitions).toEqual(["legacy","typed"]);
  expect(edited.transitionDetails).toEqual([{...first.transitionDetails![0],action:"ask",steps:2}]);
  expect(removeTransition(edited,"typed")).toEqual(scene);
  expect(removeTransition(edited,"legacy")).toBe(edited);
});
