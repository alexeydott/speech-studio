import type { CaptureDriver } from "../../components/performance/SampleCapture";
import { toSelection } from "./ranges";
import type { AudioSlice, Focus, LanguagePlan, PerformancePlan, StyleRevision, TextRevision } from "./types";

export type LineProfile = "ru@1" | "zh@1";
export type LineIssue = "differentLine" | "wrongLanguage" | "missingAnchor" | "ambiguousAnchor" | "staleReading" | "unavailable";
export type Timing = {
  id: string;
  expected: Focus;
  from: number;
  to: number;
  required: boolean;
  status: "matched" | "ambiguous" | "missing" | "different";
};
export interface LineReading {
  reading: TextRevision;
  original: string;
  selected: string;
  prepared: string;
  languages: LanguagePlan;
}
export interface LineReview {
  id: string;
  reading: TextRevision;
  projectId: string;
  blockId: string;
  revision: number;
  audio: AudioSlice;
  transcript: string;
  canEditTranscript?: boolean;
  timings: Timing[];
  issues: LineIssue[];
  wer?: number;
  cer?: number;
}
export interface AnchorEdit {
  kind: "focus" | "pause";
  selection: Focus;
  audioFrame: number;
}
export interface LineCorrection {
  review: string;
  transcript: string;
  timings: { id: string; from: number; to: number }[];
  anchors: AnchorEdit[];
}
export type PrivateLinePlan = {
  plan: Pick<PerformancePlan,"id" | "route" | "engine" | "voiceId" | "commands" | "losses">;
  limitations: string[];
  listenOnly: true;
  canAudition: true;
};
export interface PrivateLineAudition {
  preview(review: string, signal: AbortSignal): Promise<PrivateLinePlan>;
  audition(preview: PrivateLinePlan, acceptedLosses: string[], signal: AbortSignal): Promise<Blob>;
}
export type StyleMeasureRole = "neutral" | "demonstrated";
export const stylePauseClasses = ["between_words", "clause", "sentence"] as const;
export type StylePauseClass = typeof stylePauseClasses[number];
export type StyleTimingAnalysis = {
  fullPaceRatio: number;
  activePaceRatio: number;
  pauseClasses: Partial<Record<StylePauseClass, { observedBoundaries: number; withAcousticQuiet: number; medianQuietFraction: number }>>;
};
export type LineStyleMeasurement = { status: "neutral_ready" } | { status: "measured"; style: StyleRevision; analysis: StyleTimingAnalysis };

export function checkLineStyleMeasurement(role: StyleMeasureRole, reply: LineStyleMeasurement) {
  if (role === "neutral") return reply?.status === "neutral_ready";
  if (reply?.status !== "measured" || reply.style?.purpose !== "style" ||
      typeof reply.style.id !== "string" || !reply.style.id || !Number.isSafeInteger(reply.style.rev) ||
      reply.style.rev < 1 || !reply.style.features || !reply.analysis) return false;
  const { fullPaceRatio, activePaceRatio, pauseClasses } = reply.analysis;
  if (![fullPaceRatio, activePaceRatio].every(x => Number.isFinite(x) && x > 0) ||
      !pauseClasses || Array.isArray(pauseClasses) || typeof pauseClasses !== "object") return false;
  return Object.entries(pauseClasses).every(([axis,m]) => stylePauseClasses.some(x => x === axis) && !!m &&
    Number.isSafeInteger(m.observedBoundaries) && m.observedBoundaries > 0 &&
    Number.isSafeInteger(m.withAcousticQuiet) && m.withAcousticQuiet >= 0 && m.withAcousticQuiet <= m.observedBoundaries &&
    Number.isFinite(m.medianQuietFraction) && m.medianQuietFraction >= 0);
}

export interface LineScope {
  measureStyle?(review: string, role: StyleMeasureRole, signal: AbortSignal): Promise<LineStyleMeasurement>;
  privateAudition?: PrivateLineAudition;
  voiceFingerprint: string;
  reading: LineReading;
  capture: CaptureDriver;
  /** Currently live reviewers use ASR-only transcript and timings. */
  live?: { retained: boolean; canRetain: boolean; sampleLang: string };
  retain?(review: string, signal: AbortSignal): Promise<void>;
  audition?(plan: string, acceptedLosses: string[], signal: AbortSignal): Promise<number>;
  analyze(signal: AbortSignal): Promise<LineReview>;
  recheck(edit: LineCorrection, signal: AbortSignal): Promise<LineReview>;
  listen(review: string, from: number, to: number, signal: AbortSignal): Promise<Blob>;
  preview(review: string, confirmation: { language: true; pronunciation: true }, signal: AbortSignal): Promise<{
    plan: PerformancePlan; limitations: string[]; canAudition: boolean;
  }>;
  /** Optional future server adapter: preview the separate style path rather than silently reclassifying line. */
  previewStyle?(review: string, signal: AbortSignal): Promise<{ limitations: string[] }>;
}

export const sameRevision = (a: TextRevision, b: TextRevision) =>
  a.id === b.id && a.rev === b.rev && a.digest === b.digest;

export function verifyAudioRange(audio: AudioSlice, from: number, to: number) {
  return [from,to,audio.from,audio.to,audio.sampleRate].every(Number.isSafeInteger) &&
    audio.sampleRate > 0 && audio.from >= 0 && from >= audio.from && from < to && to <= audio.to;
}

export function checkLineReview(review: LineReview, line: LineReading, pid: string, block: string, revision: number): LineIssue | undefined {
  if (!review.id || review.projectId !== pid || review.blockId !== block || review.revision !== revision ||
      !sameRevision(line.reading,review.reading)) return "staleReading";
  if (!verifyAudioRange(review.audio,review.audio.from,review.audio.to)) return "missingAnchor";
  const ids = new Set<string>();
  let last = review.audio.from, lastText = 0;
  for (const item of review.timings) {
    if (!item.id || ids.has(item.id)) return "ambiguousAnchor";
    ids.add(item.id);
    try { toSelection(line.selected,item.expected); }
    catch { return "staleReading"; }
    if (item.status === "matched") {
      if (!verifyAudioRange(review.audio,item.from,item.to) || item.from < last || item.expected.from < lastText) return "ambiguousAnchor";
      last = item.to;
      lastText = item.expected.to;
    }
  }
}

export function canPlanLine(review: LineReview) {
  return review.timings.length > 0 && review.timings.some(item => item.required) &&
    !review.issues.length && review.timings.every(item => !item.required || item.status === "matched");
}
