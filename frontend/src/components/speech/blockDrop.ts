import { getClientRect } from "@dnd-kit/core";
import type { SpeechProject } from "../../lib/speech";
import { rowId, SCROLLER } from "./blockRows";

/** Move against the latest editor snapshot, retaining canonical order of selected (including filtered) blocks.
 * A missing active/target or a drop into the moving selection creates no edit.
 */
export function applyBlockDrop(project: SpeechProject, active: string, target: string, selected: readonly string[]): SpeechProject | null {
  const all = project.chapters.flatMap((c) => c.blocks);
  const from = all.findIndex((b) => b.id === active);
  const to = all.findIndex((b) => b.id === target);
  const moving = new Set(selected.includes(active) ? selected : [active]);
  if (from < 0 || to < 0 || moving.has(target)) return null;
  const next = project.chapters.map((c) => c.blocks.filter((b) => !moving.has(b.id)));
  const chapter = next.findIndex((blocks) => blocks.some((b) => b.id === target));
  if (chapter < 0) return null;
  const index = next[chapter].findIndex((b) => b.id === target);
  next[chapter].splice(index + (from < to ? 1 : 0), 0, ...all.filter((b) => moving.has(b.id)));
  if (project.chapters.every((c, n) => next[n].length === c.blocks.length
    && next[n].every((b, i) => b === c.blocks[i]))) return null;
  project.chapters.forEach((c, n) => { c.blocks = next[n]; });
  return project;
}

/** DnD's last collision can predate a fast scroll. Do not commit into a cold
 * placeholder or an old offscreen active/over pair while new rows mount.
 */
export function currentPointerDrop(
  owner: Document, active: string, over: string, point: { x: number; y: number }, intendedY = point.y,
): boolean {
  const target = owner.getElementById(rowId(over));
  const list = target?.closest(`[${SCROLLER}]`);
  if (!target || !list || target.hasAttribute("data-cold-block")) return false;
  const viewport = list.getBoundingClientRect();
  // The sorting animation translates this element. Verify its real row slot
  // just like dnd-kit's default untransformed measurements.
  const r = getClientRect(target, { ignoreTransform: true });
  if (point.x < viewport.left || point.x >= viewport.right || point.y < viewport.top || point.y >= viewport.bottom
    || r.bottom <= viewport.top || r.top >= viewport.bottom || r.right <= viewport.left || r.left >= viewport.right) return false;
  // A nearby chapter heading/gap or a different pointer hit on a very tall
  // dragged source is normal: closestCenter uses the dragged row's center,
  // not the grab point. A far old slot is never a legitimate drop.
  const gap = Math.min(40, Math.max(12, r.height / 3));
  if (!Number.isFinite(intendedY) || intendedY < r.top - gap || intendedY > r.bottom + gap) return false;
  // The dragged row can visually overlap the intended destination. Ignore it,
  // then stop if the leading anchor at release is real but not yet interactive.
  for (const node of owner.elementsFromPoint(point.x, point.y)) {
    const row = node.closest('li[id^="block-"]');
    if (!row || row.id === rowId(active) || !list.contains(row)) continue;
    return !row.hasAttribute("data-cold-block");
  }
  return true;
}
