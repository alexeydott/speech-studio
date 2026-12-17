import { getCoded, postCoded } from "./api";
import type { QcCheck } from "./speech";
import type { DirectorAnnotationsPayload } from "./directorAnnotations";

export type TempoRow = {
  block: string; chapter: string; speaker: string;
  source: "asr" | "needs_asr" | "skipped" | "unvoiced";
  start?: number; end?: number; duration?: number; words?: number; take?: number; approved_take?: number | null;
  block_wpm?: number | null; speech_wpm?: number | null; baseline_wpm?: number | null;
  deviation_pct?: number | null; tempo_warning?: boolean; qc_warning?: boolean;
};
export type Join = {
  left: string; right: string; time: number; gap: number; word_gap: number | null;
  kind: "pause" | "overlap" | "interrupt" | "chapter";
  explicit_pause_ms: number | null; cue_time: number | null; complex: boolean; unchecked: boolean;
  warning: boolean; audio_url?: string; jev_eligible: boolean;
  pace?: PaceChange | null;
  jev?: { question_version: number; answer: { answers: Record<string, { choice?: string; probabilities?: Record<string, number>; legend?: Record<string, string> }> } };
  jev_error?: string;
};
export type PaceChange = { before_wpm: number; after_wpm: number; change_pct: number; threshold: number; warning: boolean };
export type Pronunciation = {
  audio_seconds: number; duration: number; qc: QcCheck | null; model_error: string | null;
  jev: Record<"accent" | "clarity", { decision?: { choice: string; probabilities: Record<string, number> }; error?: string }> | null;
};
export type CompoundEvidence = {
  asrFromMs: number; asrToMs: number; quietFromMs?: number; quietToMs?: number;
};
export type QuietGapPreview = {key: string; fromMs: number; toMs: number};
export type QuietGapSide = "original" | "shortened";
export type CompoundCheck = {
  schema: 1;
  seams: { after: number; compound: [number, number]; status: "quietBreak" | "noExtendedQuiet" | "unverified"; evidence?: CompoundEvidence; preview?: QuietGapPreview }[];
  punctuation: { after: number; evidence?: CompoundEvidence }[];
};
export type ProsodySpan = {start_sample: number; end_sample: number};
export type ProsodyAcoustic = {
  version: "prosody-qc-relative-v1" | "prosody-qc-relative-v2"; sample_rate: 16000; sample_count: number; time_basis: "kept_pcm";
  pitch: {voiced_coverage: number | null} & (
    | {status: "unknown"; reason: string}
    | {status: "measured"; metrics: {span_p10_p90_st: number; local_movement: {
      jump_count: number; jumps: {span: ProsodySpan; delta_st: number}[];
    } | null}}
  );
  rhythm:
    | {status: "unknown"; reason: string}
    | {status: "measured"; metrics: {active_span: ProsodySpan | null; stable_quiet_count: number;
      stable_quiet: {span: ProsodySpan}[]; thresholds_disagree: boolean}};
  linguistic_evidence: "not_assessed";
};
export type ProsodySnapshot = {projectId: string; blockId: string; revision: number; take: number};
export type TakeProsody = {schema: 1; snapshot: ProsodySnapshot} & (
  | {status: "unavailable"; reason: "freshTimingRequired" | "ineligibleTake"}
  | {status: "ready"; language: string; checkedWords: number; compound: CompoundCheck | null; acoustic: ProsodyAcoustic | null}
);
export type DirectorReport = {
  schema: number; stale?: boolean; status?: "not_analyzed"; duration?: number;
  blocks?: TempoRow[]; joins?: Join[];
  model?: { status: "not_requested" | "not_applicable" | "partial" | "evaluated" | "unavailable"; error?: string | null };
  annotations?: DirectorAnnotationsPayload;
};
export type CompareMode = "line" | "neighbors";
export type Comparison = {
  fingerprint: string; comparison: string; approved_take: number | null; candidate_take: number; reference_take: number; mode: CompareMode;
  identical_audio?: boolean; approved_inferred: boolean; duration_delta: number; text_changed: boolean;
  sides: { take: number; audio_url: string; duration: number; playback_duration: number; anchor: number; qc: QcCheck | null; reference: boolean }[];
  can_accept: boolean; baseline_chapter: string | null; prosody_ready?: true;
};
export type AcceptedTake = { match_previous?: boolean; active: number; approved_take: number; review: "approved"; pinned: number | null };
const path = (pid: string) => `/projects/${encodeURIComponent(pid)}`;
const block = (pid: string, bid: string) => `${path(pid)}/blocks/${encodeURIComponent(bid)}/director-review`;

export const directorApi = {
  report: (pid: string) => getCoded<DirectorReport>(`${path(pid)}/director-review`),
  analyze: (pid: string, body: { tempo_threshold: number; jev?: boolean; joins?: Pick<Join, "left" | "right">[] }) =>
    postCoded<{ job_id: string }>(`${path(pid)}/director-review/analyze`, body),
  candidate: (pid: string, bid: string, check: boolean, voice?: string, rate?: number, match_previous?: { block: string; take: number }) =>
    postCoded<{ job_id: string }>(`${block(pid, bid)}/candidate`, { check, voice, rate, match_previous }),
  pronunciation: (pid: string, bid: string, take?: number) =>
    postCoded<{ job_id: string }>(`${block(pid, bid)}/pronunciation`, { take }),
  compare: (pid: string, bid: string, candidate_take: number, mode: CompareMode, baseline_chapter?: string) =>
    postCoded<{ job_id: string }>(`${block(pid, bid)}/compare`, { candidate_take, mode, ...(baseline_chapter ? { baseline_chapter } : {}) }),
  accept: (pid: string, bid: string, { approved_take, reference_take, candidate_take, comparison, fingerprint, mode }: Comparison) =>
    postCoded<AcceptedTake>(`${block(pid, bid)}/accept`, { approved_take: approved_take ?? reference_take, candidate_take, comparison, fingerprint, mode }),
};

export function comparisonStart(sides: Comparison["sides"]): number {
  return sides.length ? -Math.min(...sides.map(side => side.anchor)) : 0;
}

export function comparisonPosition(previous: Comparison["sides"][number], next: Comparison["sides"][number], at: number): number {
  const offset = Math.min(previous.playback_duration - previous.anchor, next.playback_duration - next.anchor, at - previous.anchor);
  return Math.min(next.playback_duration, Math.max(0, next.anchor + offset));
}
