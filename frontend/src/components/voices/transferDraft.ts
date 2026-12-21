import { api, type TransferReference, type TransferResult, type VoiceEntry } from "../../lib/api";

// Keep unpublished author work only in this renderer. Browser storage must never contain source
// transcripts, sample phrases, assistant drafts or previews. Server preview files expire separately.
export type TransferDraft = {
  lang: string;
  texts: Record<string, string>;
  manualEngine: string | null;
  range: Pick<TransferReference, "id" | "start" | "end" | "audio_revision" | "origin_revision">;
  bounds: { start: string; end: string };
  transcript: string;
  takes: TransferResult[];
  selected: string;
  name: string;
  group: boolean;
  variant: string;
  fresh: boolean;
  draft: string;
};

const sessions = new Map<string, { value: TransferDraft; until: number }>();
const MAX_SESSIONS = 8;
const HOUR = 60 * 60 * 1000;

export function transferKey(voice: VoiceEntry) {
  return JSON.stringify([voice.name, voice.audio_revision, voice.size, voice.card.lang, voice.transcript]);
}

function expire() {
  const now = Date.now();
  for (const [key, entry] of sessions) if (entry.until <= now) sessions.delete(key);
}

export function readTransferDraft(key: string): TransferDraft | undefined {
  expire();
  return sessions.get(key)?.value;
}

export function writeTransferDraft(key: string, value: TransferDraft) {
  expire();
  sessions.delete(key);
  sessions.set(key, { value, until: Date.now() + HOUR });
  const oldest = sessions.keys().next();
  if (sessions.size > MAX_SESSIONS && !oldest.done) sessions.delete(oldest.value);
}

export function dropTransferDraft(key: string) {
  sessions.delete(key);
}

/** Recheck origin, range, and live handles before exposing any old choices. A network error is
 * not proof of expiry: throw and preserve the unpublished draft so the author can retry. */
export async function restoreTransfer(voice: string, revision: string | undefined, initialEngine: string | undefined,
  draft: TransferDraft | undefined, signal: AbortSignal) {
  const range = draft && { start: draft.range.start, end: draft.range.end };
  // Restore an explicit interval without forcing the cap of a *subsequently* selected engine.
  const clip = await api.voiceTransferReference(voice, revision, range, range ? undefined : initialEngine);
  signal.throwIfAborted();
  const recovery = { clip, takes: [] as TransferResult[], same: false };
  // Audio revision alone ignores edits to the source card or its parent. Existence of a WAV is not
  // proof that a take still belongs to a current origin. Older servers fail closed; a fresh clip
  // remains usable and the authored target text is retained independently of comparison handles.
  if (!draft || !clip.origin_revision || draft.range.origin_revision !== clip.origin_revision ||
    draft.range.audio_revision !== clip.audio_revision ||
    Math.abs(draft.range.start - clip.start) > 1e-6 || Math.abs(draft.range.end - clip.end) > 1e-6) return recovery;
  recovery.same = true;
  if (!await api.voiceTransferSampleExists(draft.range.id, signal)) return recovery;
  // Preserve the actual original played against these takes. Only the fresh capabilities, assistant
  // destination and diagnostics come from the new preparation. Never substitute a different sample.
  recovery.clip = { ...clip, id: draft.range.id };
  for (let i = 0; i < draft.takes.length; i += 4) {
    const batch = draft.takes.slice(i, i + 4);
    const live = await Promise.all(batch.map(take => api.voiceTransferSampleExists(take.id, signal)));
    recovery.takes.push(...batch.filter((_, n) => live[n]));
  }
  return recovery;
}
