import type { ReferenceMode, ReferenceReview, ReferenceWitness } from "./referenceReview";
import type { ReadingActions } from "./readingEditor";
import type { LineProfile, LineScope } from "./lineEditor";
import type { ProposalActions } from "./proposals";
import type { BatchActions } from "./batch";
import type { JevMode, JevReport } from "./jev";
import type { Comparison, QuietGapSide, TakeProsody } from "../directorReview";
import { createContext, useContext } from "react";
import type { CaptureDriver } from "../../components/performance/SampleCapture";
import type { BlockBinding, Focus, Mode, Pause, PerformancePlan, SceneAction, ScenePlan, Source, StyleRevision } from "./types";

export interface StyleEdit {
  target: "block" | "character";
  mode: Mode;
  styleRev?: string;
  axesOff?: string[];
  intensity?: number;
  intent?: string;
  addressee?: string;
  mood?: string;
  focus?: Focus[];
  pauses?: Pause[];
  unlink: boolean;
}

export type StyleUndoReceipt = { revision: number; undo_id: string };

export interface StylePreview {
  plan: PerformancePlan | { manual: true; id: string; losses: string[]; projectId: string; blockId: string; revision: number; reason?: string };
  affected: string[];
  affectedSceneIds?: string[];
  /** Localized by A12 from the engine resolution; never inferred from the interface language. */
  axes: string[];
  blocked: string[];
  canApply: boolean;
  canAudition: boolean;
}

export interface TakeEvidence {
  status: "unmatchedControls" | "manualReview";
  sides: { take: number; contrastDb: number | null; spanSt: number | null; audioStatus: "measured" | "unavailable" | "overBudget";
    measuredQuiet?: { format:"target-quiet-v1"; status:"applied"; baselineQuietMs:number; requestedQuietMs:number; dryQuietMs:number; finalQuietMs:number; insertedFrames:number; sampleRate:number };
  }[];
  authorizesAdoption: false;
}

export type AuditionPair = { candidate: number; neutral: number; mode: "matched" | "rank_only" | "reused"; renders: number };

export interface ActingScope {
  reading?: ReadingActions;
  key: string;
  protectedBlock?: boolean;
  personOnly?: boolean;
  referenceReviewEnabled?: boolean;
  checkProsody?(take: number, comparison: Comparison, signal: AbortSignal): Promise<TakeProsody>;
  previewProsody?(take: number, comparison: Comparison, seamAfter: number, previewKey: string, side: QuietGapSide, signal: AbortSignal): Promise<Blob>;
  reviewReference?(mode: Exclude<ReferenceMode,"auto">, expected: Pick<ReferenceWitness,"audioRevision"|"voice"|"language"|"transcript">, signal: AbortSignal): Promise<ReferenceWitness>;
  revision: number;
  binding?: BlockBinding;
  effectiveStyle?: string;
  characterStyle?: string;
  styles: StyleRevision[];
  source: Source;
  previous?: { block: string; take: number };
  unavailable?: string;
  pairs?: ReadonlyMap<number, { planId: string; reason?: string; reattestCompare?: (signal: AbortSignal) => Promise<Comparison>; clearReattestation?: () => void; advisory?: (comparison: Comparison, mode: JevMode, signal: AbortSignal) => Promise<JevReport>; evidence?: (comparison: Comparison, signal: AbortSignal) => Promise<TakeEvidence>; approve?: (comparison: Comparison, signal: AbortSignal) => Promise<void> }>;
  first?: { take: number; reason?: string; use?: (signal: AbortSignal) => Promise<void> };
  capture?: CaptureDriver;
  line?: LineScope;
  openLine?(profile: LineProfile, signal: AbortSignal): Promise<LineScope>;
  proposeRhythmPauses?(styleRev: string, signal: AbortSignal): Promise<RhythmPauseResult>;
  analyze(signal: AbortSignal): Promise<StyleRevision>;
  preview(edit: StyleEdit, signal: AbortSignal, pair?: true, instructionLanguage?: "ru", reference?: ReferenceReview, rhythmTrial?: RhythmPauseSuggestion): Promise<StylePreview>;
  apply(planId: string, acceptedLosses: string[], signal: AbortSignal): Promise<void>;
  audition(planId: string, acceptedLosses: string[], signal: AbortSignal): Promise<number | AuditionPair>;
}

export interface RhythmPauseSuggestion {
  after: number;
  ms: number;
  kind: "clause" | "sentence";
  baselineMs: number;
  trial?: string;
}
export type RhythmPauseResult = {status:"ready";suggestions:RhythmPauseSuggestion[];trialReason?:"acting_similarity_reference_required"} |
  {status:"unavailable";suggestions:[];reason:"style_required"|"baseline_required"|"wrong_language"|"no_verified_boundary"|"timing_unverified"|"author_constraint"};

export interface ScenePreview {
  plan_id: string;
  revision: number;
  rows: {
    blockId: string; sceneId: string; characterId: string; intent: string; manual: boolean; protected: boolean;
    link: string; previousVisible: string | null;
    state: { style: string | null; fromStyle: string | null; mood: string | null; source: string | null; reset: boolean; fraction: number };
  }[];
}
export interface SceneCue {
  blockId: string;
  characterId: string;
  context: string;
  revision: number;
  language: string;
  evidence: Focus;
  action: SceneAction;
  addressee: string | null;
  strength: number;
}

export interface SceneActions {
  suggest(chapter: string, block: string, signal: AbortSignal): Promise<SceneCue | null>;
  revision: number;
  preview(chapter: string, scenes: ScenePlan[], signal: AbortSignal): Promise<ScenePreview>;
  apply(planId: string, ids: string[]): Promise<{revision: number; undo_id: string}>;
  undo(receipt: string): Promise<void>;
}

export const ActingContext = createContext<{
  pid: string; blocks: ReadonlyMap<string, ActingScope>; scenes?: SceneActions; batch?: BatchActions; proposals?: ProposalActions;
  measuredStyle?: StyleRevision; setMeasuredStyle?: (style?: StyleRevision) => void;
} | null>(null);

export function useMeasuredActingStyle(pid: string) {
  const editor = useContext(ActingContext);
  return editor?.pid === pid ? { style: editor.measuredStyle, set: editor.setMeasuredStyle } : undefined;
}

/** Obtain an exclusive local editor lease before a write or navigating away. Release only when it settles. */
export type BeginEditorWrite = () => (() => void) | undefined;

export function useActing(pid: string, blockId: string) {
  const editor = useContext(ActingContext);
  return editor?.pid === pid ? editor.blocks.get(blockId) : undefined;
}
