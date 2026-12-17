import i18n from "../i18n";
import { toSelection } from "./ranges";
import type { Focus } from "./types";

export const MAX_READING_TEXT_BYTES = 32 * 1024;
export const MAX_READING_SEGMENTS = 32;
export const readingProfiles = ["ru@1", "zh@1"] as const;
export type ReadingProfileId = typeof readingProfiles[number];
export type ReadingRange = Focus & { profile: ReadingProfileId };
export type ReadingDraft = {
  text: string;
  profile: ReadingProfileId;
  translationConfirmed: boolean;
  annotationOnly: boolean;
  segments: ReadingRange[];
};
export type ReadingView = {
  block: string;
  sourceText: string;
  selectedText: string;
  profile: ReadingProfileId | null;
  sourceLanguage: string | null;
  profileSource: "explicit" | "inherited" | "unresolved";
  effectiveLanguage: string;
  engineCode: string | null;
  segments: ReadingRange[];
  annotationOnly: boolean;
  translationConfirmed: boolean;
  adapterReason?: string | null;
};
export type ReadingPreview = ReadingView & { plan_id: string };
export type ReadingReceipt = { revision: number; undo_id: string };

export interface ReadingActions {
  viewKey: string;
  revision: number;
  view(signal: AbortSignal): Promise<ReadingView>;
  preview(sourceText: string, draft: ReadingDraft, signal: AbortSignal): Promise<ReadingPreview>;
  apply(preview: ReadingPreview): Promise<ReadingReceipt>;
  canUndo(receipt: ReadingReceipt): boolean;
  undo(receipt: ReadingReceipt): Promise<void>;
}

const receipts = new WeakMap<ReadingReceipt, string>();
const unavailable = () => new Error(i18n.t("readingEditor.unavailable"));
const id = (value: unknown) => typeof value === "string" && /^[\da-f-]{16,80}$/iu.test(value);
export const isReadingProfile = (value: unknown): value is ReadingProfileId => value === "ru@1" || value === "zh@1";

function parseView(value: unknown, block: string): ReadingView {
  if (!value || typeof value !== "object") throw unavailable();
  const v = value as ReadingView;
  if (v.block !== block || typeof v.sourceText !== "string" || typeof v.selectedText !== "string" ||
      (v.profile != null && !isReadingProfile(v.profile)) || (v.sourceLanguage != null && typeof v.sourceLanguage !== "string") ||
      !["explicit","inherited","unresolved"].includes(v.profileSource) || typeof v.effectiveLanguage !== "string" ||
      (v.engineCode != null && typeof v.engineCode !== "string") ||
      typeof v.annotationOnly !== "boolean" || typeof v.translationConfirmed !== "boolean" || !Array.isArray(v.segments) || v.segments.length > MAX_READING_SEGMENTS) {
    throw unavailable();
  }
  let end = 0;
  try {
    for (const range of v.segments) {
      if (!range || !isReadingProfile(range.profile) || range.from < end) throw unavailable();
      toSelection(v.selectedText, range);
      end = range.to;
    }
  } catch { throw unavailable(); }
  return {...v, profile: v.profile ?? null, sourceLanguage: v.sourceLanguage ?? null, engineCode:v.engineCode ?? null};
}

function sameDraft(v: ReadingView, source: string, draft: ReadingDraft) {
  return v.sourceText === source && v.selectedText === draft.text && v.profile === draft.profile &&
    v.translationConfirmed === (draft.text !== source && draft.translationConfirmed) &&
    v.annotationOnly === draft.annotationOnly &&
    v.segments.length === draft.segments.length && v.segments.every((a, i) => {
      const b = draft.segments[i];
      return a.from === b.from && a.to === b.to && a.expected === b.expected && a.profile === b.profile;
    });
}

type Route = "/reading/view" | "/reading/preview" | "/reading/apply" | "/reading/undo";

/** Private editor transport uses the same lease and revision guard as the other Delivery panels. */
export function bindReading(
  revision: number,
  block: string,
  leaseIdentity: string,
  post: (path: Route, body: object, signal?: AbortSignal) => Promise<Response>,
  guard: () => void,
  refresh: () => void,
): ReadingActions {
  let reviewed: ReadingPreview | undefined;
  let mutationPending = false;
  const canUndo = (receipt: ReadingReceipt) => receipt.revision === revision && receipts.get(receipt) === leaseIdentity;
  const newer = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value > revision;
  return {
    viewKey: crypto.randomUUID(),
    revision,
    async view(signal) {
      guard();
      signal.throwIfAborted();
      const v = parseView(await (await post("/reading/view", {block}, signal)).json(), block);
      signal.throwIfAborted();
      guard();
      return v;
    },
    async preview(sourceText, draft, signal) {
      guard();
      signal.throwIfAborted();
      reviewed = undefined;
      const body = await (await post("/reading/preview", {
        block, text: draft.text, profile: draft.profile, translation_confirmed: draft.translationConfirmed,
        annotation_only: draft.annotationOnly, segments: draft.segments,
      }, signal)).json() as {plan_id?: unknown} | null;
      signal.throwIfAborted();
      guard();
      if (!body || !id(body.plan_id)) throw unavailable();
      const v = parseView(body, block);
      if ((v.adapterReason && !v.annotationOnly) || !sameDraft(v, sourceText, draft)) throw unavailable();
      reviewed = {...v, plan_id: body.plan_id as string};
      return reviewed;
    },
    async apply(preview) {
      guard();
      if (mutationPending || reviewed !== preview) throw unavailable();
      mutationPending = true;
      reviewed = undefined;
      try {
        const body = await (await post("/reading/apply", {block, plan_id: preview.plan_id, confirmed: true})).json() as ReadingReceipt | null;
        if (!body || !id(body.undo_id) || !newer(body.revision)) throw unavailable();
        receipts.set(body, leaseIdentity);
        return body;
      } finally { refresh(); }
    },
    canUndo,
    async undo(receipt) {
      guard();
      if (mutationPending || !canUndo(receipt)) throw unavailable();
      mutationPending = true;
      receipts.delete(receipt);
      try {
        const body = await (await post("/reading/undo", {block, undo_id: receipt.undo_id, confirmed: true})).json() as {revision?: unknown} | null;
        if (!newer(body?.revision)) throw unavailable();
      } finally { refresh(); }
    },
  };
}

export function readingErrorKey(code?: string) {
  switch (code) {
    case "translation_confirmation_required": return "readingEditor.confirmTranslation";
    case "reading_range_invalid": return "readingEditor.rangeError";
    case "reading_engine_unsupported": return "readingEditor.adapterUnsupported";
    case "mixed_language_unsupported": return "readingEditor.mixedUnsupported";
    case "reading_language_unverified": return "readingEditor.languageUnverified";
    case "reading_annotation_only": return "readingEditor.annotationOnly";
    case "reading_has_anchors": return "readingEditor.existingAnchors";
    case "missing_profile": return "readingEditor.chooseProfile";
    default: return "readingEditor.unavailable";
  }
}
