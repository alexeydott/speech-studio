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
export function ipaSelectedRange(text: string, value: string, left: number, right: number): IpaAnchor | null {
  try {
    const {from: start, to: end, expected: source} = readingSelection(text, value, left, right);
    return {start,end,source};
  } catch { return null; }
}

export function ipaSelectedWord(text: string, value: string, left: number, right: number): IpaAnchor | null {
  const anchor = ipaSelectedRange(text, value, left, right);
  // Allow literal existing + / combining acute as part of the selected word. Never translate them into IPA.
  if (!anchor || !/^(?:\+?[аеёиоуыэюя]\u0301?|[бвгджзйклмнпрстфхцчшщъь])+$/iu.test(anchor.source.normalize("NFC"))) return null;
  const chars = [...text];
  // Match the surrounding token punctuation used by speech-ipa-proposal. The server rechecks the exact range.
  const joins = (at: number) => {
    const ch = chars[at] ?? "";
    return /[\p{L}\p{M}\p{N}_+'’\u00ad\u2010\u2011-]/u.test(ch) || ch === "\u200c" || ch === "\u200d";
  };
  return joins(anchor.start - 1) || joins(anchor.end) ? null : anchor;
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

export type IpaCapability = { status: "experimental_trial" | "unsupported"; profile?: string | null;
  /** Admission to author a new note, independent of a take. Older servers may omit it. */
  manual_annotation?: boolean };
export type IpaProposalCapability = { available: boolean; language: "ru"; notation: "ipa";
  max_selection_bytes: number; max_words: number; max_saved_per_block: number; local_stress_hints?: boolean };
export type IpaSnapshot = IpaProjection & { revision: number; capability: IpaCapability; proposal?: IpaProposalCapability };
export type IpaDraft = IpaAnchor & { ipa: string };
export type IpaPreview = IpaDraft & { revision: number; language: "ru"; notation: "ipa"; vowel: number; status: "experimental_trial" | "linguistic_only"; wire?: string };
export type IpaChange = ({ op: "set"; id?: string } & IpaDraft) | { op: "set_batch"; marks: IpaDraft[] } | { op: "remove"; id: string } | { op: "undo" | "redo"; token: string };
export type IpaChangeResult = Omit<IpaSnapshot, "capability" | "proposal"> & { undo_token?: string; redo_token?: string };
export type StressPreview = { token: string; current_preparation: string; wire: string; original_audio_origin: "saved_take";
  mode: "stress" | "drama_ipa" | "drama_pinyin"; seed: number; voice: string; revision: number; take: number };
export type IpaTrial = StressPreview & { mode: "drama_ipa"; selection: Pick<IpaAnnotation, "start" | "end" | "ipa"> & {vowel:number} };

export type IpaStressChoice = IpaAnchor & { vowel: number };
export type IpaPieceState = "candidate" | "profile_draft" | "lexical_option" | "context_option" | "conflict" | "needs_stress" | "unsupported" | "preserved" | "gap";
export const stressSources = ["uccharan_stress_ru", "ruaccent_homographs", "ruaccent_yo_homographs"] as const;
export type StressSource = typeof stressSources[number];
export type IpaStressSourceState = { id:StressSource; status:"not_requested"|"no_unmarked_words"|"available"|"unavailable"|"busy" };
export type IpaStressHint = {status:"manual"; written_vowels:number[]; yo_vowels:number[]; chosen_vowel:number|null} |
  {status:"proposed"|"alternatives"|"unknown"; candidates:{display:string; vowel:number|null; yo_vowels:number[];
    sources:(StressSource|"audited_word")[]}[]};
export type IpaSuggestionPiece = IpaAnchor & { status: IpaPieceState; ipa?: string; vowel?: number; origin?: string; choices?: number[];
  options?: {ipa:string; vowel:number; origin:string}[]; reason?: string; stress_hint?: IpaStressHint };
export type IpaSuggestions = {revision:number; start:number; end:number; status:"linguistic_only"; language:"ru"; notation:"ipa";
  provider:string; pieces:IpaSuggestionPiece[]; stress_sources?:IpaStressSourceState[] };
export type IpaAgentOffer = {public_id:string; display_code:string; state?:"pending"|"approved"};

export const ipaProviderAvailable = (cap?: IpaProposalCapability): cap is IpaProposalCapability => cap?.available === true && cap.language === "ru" &&
  cap.notation === "ipa" && [cap.max_selection_bytes, cap.max_words, cap.max_saved_per_block].every(value => Number.isSafeInteger(value) && value > 0);

export function ipaFullBlock(source:string): IpaAnchor { return {start:0,end:[...source].length,source}; }

export function validateIpaSuggestions(result:IpaSuggestions, source:string, selection:IpaAnchor, revision:number): boolean {
  if (result?.revision !== revision || result.language !== "ru" || result.notation !== "ipa" || result.status !== "linguistic_only" ||
      result.start !== selection.start || result.end !== selection.end || !Array.isArray(result.pieces)) return false;
  const scalars = [...source];
  let at = selection.start;
  for (const piece of result.pieces) {
    if (!Number.isSafeInteger(piece.start) || !Number.isSafeInteger(piece.end) || piece.start < at || piece.end <= piece.start || piece.end > selection.end ||
        scalars.slice(piece.start,piece.end).join("") !== piece.source) return false;
    if (piece.stress_hint !== undefined && !validStressHint(piece)) return false;
    at = piece.end;
  }
  return result.stress_sources === undefined || (Array.isArray(result.stress_sources) &&
    result.stress_sources.length <= stressSources.length &&
    result.stress_sources.every(s=>s && stressSources.includes(s.id) &&
      ["not_requested","no_unmarked_words","available","unavailable","busy"].includes(s.status)));
}

function validStressHint(piece:IpaSuggestionPiece) {
  const hint=piece.stress_hint;
  if (!hint || piece.status === "gap" || piece.status === "preserved") return false;
  const n=[...piece.source.normalize("NFC")].filter(c=>/[аеёиоуыэюя]/iu.test(c)).length;
  const vowel=(v:unknown):v is number=>typeof v === "number" && Number.isSafeInteger(v) && v >= 0 && v < n;
  const ordinals=(a:unknown)=>Array.isArray(a) && a.length <= n && a.every(vowel);
  if (hint.status === "manual") return ordinals(hint.written_vowels) && ordinals(hint.yo_vowels) &&
    (hint.chosen_vowel === null || vowel(hint.chosen_vowel));
  return ["proposed","alternatives","unknown"].includes(hint.status) && Array.isArray(hint.candidates) && hint.candidates.length <= 18 &&
    hint.candidates.every(c=>c && typeof c.display === "string" && c.display.length <= 160 &&
      (c.vowel === null || vowel(c.vowel)) && ordinals(c.yo_vowels) && Array.isArray(c.sources) && c.sources.length > 0 &&
      c.sources.length <= 4 && c.sources.every(s=>s === "audited_word" || stressSources.includes(s)));
}

const blockPath = (pid: string, bid: string) => `/projects/${encodeURIComponent(pid)}/blocks/${encodeURIComponent(bid)}/ipa-annotations`;
export const ipaApi = {
  get: (pid: string, bid: string, signal: AbortSignal) => getCoded<IpaSnapshot>(blockPath(pid, bid), signal),
  preview: (pid: string, bid: string, revision: number, draft: IpaDraft, signal: AbortSignal) =>
    postCoded<IpaPreview>(`${blockPath(pid, bid)}/preview`, { revision, ...draft }, signal),
  change: (pid: string, bid: string, revision: number, change: IpaChange) =>
    postCoded<IpaChangeResult>(`${blockPath(pid, bid)}/change`, { revision, change }),
  trial: (pid: string, bid: string, revision: number, id: string, take: number, signal: AbortSignal) =>
    postCoded<IpaTrial>(`${blockPath(pid, bid)}/trial`, { revision, id, take }, signal),
  suggest: (pid:string, bid:string, revision:number, selection:IpaAnchor, signal:AbortSignal, choices?:IpaStressChoice[], localStressHints=false) =>
    postCoded<IpaSuggestions>(`${blockPath(pid, bid)}/suggest`, {revision,selection,...(choices?.length ? {choices} : {}),
      ...(localStressHints ? {include_local_stress_hints:true} : {})},signal),
  pending: (pid:string,bid:string,revision:number,selection:IpaAnchor,signal:AbortSignal) =>
    postCoded<{requests:IpaAgentOffer[]}>(`${blockPath(pid,bid)}/agent/pending`,{revision,selection},signal),
  allow: (pid:string,bid:string,revision:number,selection:IpaAnchor,public_id:string,localStressHints=false) =>
    postCoded<{approved:boolean}>(`${blockPath(pid,bid)}/agent/allow`,{revision,selection,public_id,
      ...(localStressHints ? {include_local_stress_hints:true} : {})}),
  revoke: (pid:string,bid:string,revision:number,selection:IpaAnchor,public_id:string) =>
    postCoded<{revoked:boolean}>(`${blockPath(pid,bid)}/agent/revoke`,{revision,selection,public_id},undefined,true),
};
