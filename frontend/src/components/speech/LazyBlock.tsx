import { memo, useCallback, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import type { DragNeighborhood } from "./dragNeighborhood";
import { guessRow, learnRow, rowId, SCROLLER } from "./blockRows";

/** How far past the screen's edge a row is still drawn, so scrolling meets rows already there. */
const MARGIN = "700px 0px";

type Seen = (near: boolean, element: Element) => void;
const watched = new Map<Element, Seen>();
const observers = new Map<Element | null, IntersectionObserver>();

/** The margin counts from the list's own scrolling area: a row its area clips is out of sight whatever the window's
 * margin is. */
function watch(element: Element, seen: Seen): () => void {
  const root = element.closest(`[${SCROLLER}]`);
  let observer = observers.get(root);
  if (!observer) {
    observer = new IntersectionObserver((entries) => {
      for (const e of entries) watched.get(e.target)?.(e.isIntersecting, e.target);
    }, { root, rootMargin: MARGIN });
    observers.set(root, observer);
  }
  watched.set(element, seen);
  observer.observe(element);
  return () => {
    watched.delete(element);
    observer.unobserve(element);
  };
}

/** A block's place in a long project: the row itself while it is near the screen or in use (`keep`), an empty row of
 * the same height and id otherwise, so a book of thousands of blocks draws and redraws only what is seen. */
export default function LazyBlock({ id, chars, keep, label, children, drag }: {
  id: string; chars: number; keep: boolean; label: string; children: () => ReactNode; drag: DragNeighborhood;
}) {
  const [near, setNear] = useState(false);
  const [height, setHeight] = useState(0);
  const subscribe = useCallback((changed: () => void) => drag.subscribe(id, changed), [drag, id]);
  const snapshot = useCallback(() => drag.has(id), [drag, id]);
  const dragKept = useSyncExternalStore(subscribe, snapshot);
  const shown = near || keep || dragKept;
  useEffect(() => {
    const el = document.getElementById(rowId(id));
    if (!el) return;
    if (shown && !keep) learnRow(chars, el.offsetHeight);
    return watch(el, (isNear, element) => {
      // The first observer entry also fires for offscreen placeholders. They have only a guess,
      // and measuring/fixing that guess would force layout and a state update for every cold row.
      if (!shown && !isNear) return;
      if (!isNear) {
        if (element.contains(document.activeElement)) return;
        setHeight((element as HTMLElement).offsetHeight);
      }
      setNear(isNear);
    });
  }, [id, shown, keep, chars]);
  if (shown) return children();
  return <Place id={id} label={label} height={height || guessRow(chars)} />;
}

/** Stable geometry/anchor, not a drop target while outside the rendered area.
 * A real row registers with dnd-kit when near or pinned by the active drag.
 */
const Place = memo(function Place({ id, label, height }: { id: string; label: string; height: number }) {
  return <li id={rowId(id)} data-cold-block aria-label={label} style={{ height }} />;
});
