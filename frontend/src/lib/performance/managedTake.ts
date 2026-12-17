import type { Block } from "../speech";
import type { TakePerformance } from "./types";

/** Persisted provenance, not whether the current editor lease enables Acting. */
export function managedTake(block: Block, take: number | null | undefined, recorded?: ReadonlySet<number>): boolean {
  if (take == null) return false;
  const source = block.takes.find(item => item.n === take)?.source;
  return !!recorded?.has(take) || source === "acting" || source === "acting_candidate";
}

export function managedTakeIndex(records?: readonly TakePerformance[]): Map<string, Set<number>> {
  const index = new Map<string, Set<number>>();
  for (const record of records ?? []) {
    const takes = index.get(record.blockId) ?? new Set<number>();
    takes.add(record.take);
    index.set(record.blockId,takes);
  }
  return index;
}
