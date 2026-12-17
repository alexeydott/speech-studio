import type { Block } from "../speech";
import type { ScenePlan, SceneTransition } from "./types";

export function transitionWindow(scene: ScenePlan, lines: Block[], blockId: string, untilBlock?: string) {
  const first = lines.findIndex(line => line.id === scene.firstBlock);
  const last = lines.findIndex(line => line.id === scene.lastBlock);
  const start = lines.findIndex(line => line.id === blockId);
  const end = untilBlock ? lines.findIndex(line => line.id === untilBlock) : last;
  if (first < 0 || last < first || start < first || end < start || end > last ||
      !scene.changes.some(change => change.blockId === blockId)) return { ends: [], own: 0 };
  const speaker = lines[start].speaker;
  const next = lines.findIndex((line, i) => i > start && line.speaker === speaker && scene.changes.some(c => c.blockId === line.id));
  const usableEnd = next < 0 ? end : Math.min(end, next - 1);
  return { ends: lines.slice(start, last + 1), own: lines.slice(start, usableEnd + 1).filter(line => line.speaker === speaker).length };
}

export function setTransition(scene: ScenePlan, detail: SceneTransition): ScenePlan {
  const old = scene.transitionDetails?.find(d => d.blockId === detail.blockId);
  const id = old?.id ?? detail.id;
  return {
    ...scene,
    transitions: scene.transitions.includes(id) ? scene.transitions : [...scene.transitions,id],
    transitionDetails: [...scene.transitionDetails?.filter(d => d.blockId !== detail.blockId) ?? [], {...detail,id}],
  };
}

export function removeTransition(scene: ScenePlan, id: string): ScenePlan {
  if (!scene.transitionDetails?.some(detail => detail.id === id)) return scene;
  const transitionDetails = scene.transitionDetails.filter(d => d.id !== id);
  return { ...scene, transitions: scene.transitions.filter(value => value !== id),
    transitionDetails: transitionDetails.length ? transitionDetails : undefined };
}
