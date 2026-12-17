/**
 * Keep keyboard drag destinations across an overscan boundary, including rows
 * in the adjacent chapter. Notify only rows whose pinned state changed, rather
 * than rebuilding the entire editor on every drag-over.
 */
export function dragNeighborhood(
  shown: readonly string[],
  active: string,
  over: string | null,
  index = new Map(shown.map((id, i) => [id, i])),
): Set<string> {
  const next = new Set<string>();
  for (const anchor of [active, over]) {
    if (anchor === null) continue;
    const at = index.get(anchor);
    if (at === undefined) continue;
    // Two rows on each side cover an Arrow step even when a single row is
    // taller than the viewport and reserves the whole observer overscan.
    for (let i = Math.max(0, at - 2); i < Math.min(shown.length, at + 3); i++) next.add(shown[i]);
  }
  return next;
}

export function createDragNeighborhood() {
  let ids = new Set<string>();
  const listeners = new Map<string, Set<() => void>>();
  return {
    has: (id: string) => ids.has(id),
    subscribe(id: string, changed: () => void) {
      const group = listeners.get(id) ?? new Set<() => void>();
      listeners.set(id, group);
      group.add(changed);
      return () => {
        group.delete(changed);
        if (!group.size && listeners.get(id) === group) listeners.delete(id);
      };
    },
    set(next: Set<string>) {
      const previous = ids;
      ids = next;
      for (const id of previous) if (!next.has(id)) listeners.get(id)?.forEach((notify) => notify());
      for (const id of next) if (!previous.has(id)) listeners.get(id)?.forEach((notify) => notify());
    },
  };
}

export type DragNeighborhood = ReturnType<typeof createDragNeighborhood>;
