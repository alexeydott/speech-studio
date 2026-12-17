export type BatchRow = {
  blockId: string;
  staleHistory: boolean;
  outcome: { status: "blocked"; reason: string } | { status: "current"; take: number } |
    { status: "ready"; plan_id: string; losses: string[]; cost: 1 };
};

export type BatchPreview = { batch_plan_id: string; revision: number; rows: BatchRow[] };
export type BatchAccepted = { block: string; losses: string[] };
export type BatchOutcome = {
  stop: "finished" | "cancelled" | "stale" | "rejected" | "failed";
  revision: number;
  published: { blockId: string; planId: string; take: number; revision: number }[];
  alreadyCurrent: string[];
  nextBlock: string | null;
};
export type BatchStatus = { running: boolean; outcome: BatchOutcome | null; cancel_requested: boolean };
export interface BatchRun {
  id: string;
  status(signal: AbortSignal): Promise<BatchStatus>;
  cancel(signal: AbortSignal): Promise<BatchStatus>;
  abandon(): void;
}
export interface BatchActions {
  revision: number;
  preview(chapter: string, selected: string[], resume: string | undefined, signal: AbortSignal): Promise<BatchPreview>;
  start(preview: BatchPreview, accepted: BatchAccepted[]): Promise<BatchRun>;
}

export const MAX_BATCH_BLOCKS = 32;
export function exactBatchSelection(preview: BatchPreview, selected: string[]): BatchAccepted[] {
  const byId = new Map(preview.rows.map(r => [r.blockId,r.outcome]));
  return [...new Set(selected)].flatMap(block => {
    const row = byId.get(block);
    return row?.status === "ready" ? [{block,losses: [...row.losses]}] : [];
  });
}
