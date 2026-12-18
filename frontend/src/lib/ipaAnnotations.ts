import { getCoded, postCoded } from "./api";
import { readingSelection } from "./performance/readingRanges";

/** Half-open Unicode scalar range in the literal saved block. Never search for a repeated word by value. */
export type IpaAnchor = { start: number; end: number; source: string };
export type IpaAnnotation = IpaAnchor & {
  id: string; ipa: string; vowel: number | null; language: "ru"; notation: "ipa"; trial_eligible: boolean; state: "current" | "needs_reanchor";
};
export type IpaProjection = { source: string; annotations: IpaAnnotation[] };

export type IpaMark = { from: number; to: number; ipa: string };

/** Match the textarea's actual edition (including HTML newline normalization), never infer an occurrence. */
export function ipaSelectedWord(text: string, value: string, left: number, right: number): IpaAnchor | null {
  try {
    const {from: start, to: end, expected: source} = readingSelection(text, value, left, right);
    // Allow literal existing + / combining acute as part of the selected word. Never translate them into IPA.
    if (!/^(?:\+?[аеёиоуыэюя]\u0301?|[бвгджзйклмнпрстфхцчшщъь])+$/iu.test(source.normalize("NFC"))) return null;
    const chars = [...text];
    // Preview on the server will check its own whole-word boundary and notation rules again.
    const joins = (at: number) => {
      const ch = chars[at] ?? "";
      return /[\p{L}\p{M}\p{N}+\u2010\u2011-]/u.test(ch) || ch === "\u200c" || ch === "\u200d";
    };
    return joins(start - 1) || joins(end) ? null : { start, end, source };
  } catch { return null; }
}

/** A DOM Range's text contains the prose only: IPA stays outside text nodes even in reflowed ruby. */
export function ipaProseSelection(prose: HTMLElement, picked: Selection | null): { from: number; to: number } | null {
  if (picked?.rangeCount !== 1 || picked.isCollapsed) return null;
  const range = picked.getRangeAt(0);
  if (!prose.contains(range.startContainer) || !prose.contains(range.endContainer)) return null;
  const prefix = range.cloneRange();
  prefix.selectNodeContents(prose);
  prefix.setEnd(range.startContainer, range.startOffset);
  const from = prefix.toString().length;
  return { from, to: from + range.toString().length };
}

export function projectIpaMarks(text: string, projection?: IpaProjection): IpaMark[] {
  if (!projection?.annotations.length || projection.source !== text) return [];
  const offsets = [0];
  for (const scalar of text) offsets.push(offsets[offsets.length - 1] + scalar.length);
  const marks = projection.annotations.flatMap(({start, end, source, ipa, state}): IpaMark[] => {
    if (state !== "current" || !Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start < 0 || end <= start || end >= offsets.length) return [];
    const from = offsets[start], to = offsets[end];
    return ipa && text.slice(from, to) === source ? [{ from, to, ipa }] : [];
  }).sort((a, b) => a.from - b.from || a.to - b.to);
  // Corrupt or overlapping projections are not moved to another occurrence or displayed ambiguously.
  return marks.some(({from}, i) => i > 0 && marks[i - 1].to > from) ? [] : marks;
}

export type IpaCapability = { status: "experimental_trial" | "unsupported"; profile?: string | null };
export type IpaSnapshot = IpaProjection & { revision: number; capability: IpaCapability };
export type IpaDraft = IpaAnchor & { ipa: string };
export type IpaPreview = IpaDraft & { revision: number; language: "ru"; notation: "ipa"; vowel: number; status: "experimental_trial" | "linguistic_only"; wire?: string };
export type IpaChange = ({ op: "set"; id?: string } & IpaDraft) | { op: "remove"; id: string } | { op: "undo" | "redo"; token: string };
export type IpaChangeResult = Omit<IpaSnapshot, "capability"> & { undo_token?: string; redo_token?: string };
export type StressPreview = { token: string; current_preparation: string; wire: string; original_audio_origin: "saved_take";
  mode: "stress" | "drama_ipa"; seed: number; voice: string; revision: number; take: number };
export type IpaTrial = StressPreview & { mode: "drama_ipa"; selection: Pick<IpaAnnotation, "start" | "end" | "ipa"> & {vowel:number} };

const blockPath = (pid: string, bid: string) => `/projects/${encodeURIComponent(pid)}/blocks/${encodeURIComponent(bid)}/ipa-annotations`;
export const ipaApi = {
  get: (pid: string, bid: string, signal: AbortSignal) => getCoded<IpaSnapshot>(blockPath(pid, bid), signal),
  preview: (pid: string, bid: string, revision: number, draft: IpaDraft, signal: AbortSignal) =>
    postCoded<IpaPreview>(`${blockPath(pid, bid)}/preview`, { revision, ...draft }, signal),
  change: (pid: string, bid: string, revision: number, change: IpaChange) =>
    postCoded<IpaChangeResult>(`${blockPath(pid, bid)}/change`, { revision, change }),
  trial: (pid: string, bid: string, revision: number, id: string, take: number, signal: AbortSignal) =>
    postCoded<IpaTrial>(`${blockPath(pid, bid)}/trial`, { revision, id, take }, signal),
};
