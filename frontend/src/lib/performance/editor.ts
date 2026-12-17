import type { Comparison } from "../directorReview";
import { createContext, useContext } from "react";
import type { CaptureDriver } from "../../components/performance/SampleCapture";
import type { BlockBinding, Focus, Mode, Pause, PerformancePlan, Source, StyleRevision } from "./types";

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

export interface StylePreview {
  plan: PerformancePlan;
  affected: string[];
  /** Localized by A12 from the engine resolution; never inferred from the interface language. */
  axes: string[];
  blocked: string[];
  canApply: boolean;
  canAudition: boolean;
}

export interface ActingScope {
  key: string;
  protectedBlock?: boolean;
  personOnly?: boolean;
  revision: number;
  binding?: BlockBinding;
  effectiveStyle?: string;
  characterStyle?: string;
  styles: StyleRevision[];
  source: Source;
  previous?: { block: string; take: number };
  unavailable?: string;
  pairs?: ReadonlyMap<number, { planId: string; reason?: string; approve?: (comparison: Comparison, signal: AbortSignal) => Promise<void> }>;
  first?: { take: number; reason?: string; use?: (signal: AbortSignal) => Promise<void> };
  capture?: CaptureDriver;
  analyze(signal: AbortSignal): Promise<StyleRevision>;
  preview(edit: StyleEdit, signal: AbortSignal): Promise<StylePreview>;
  apply(planId: string, acceptedLosses: string[], signal: AbortSignal): Promise<void>;
  audition(planId: string, acceptedLosses: string[], signal: AbortSignal): Promise<number>;
}

export const ActingContext = createContext<{ pid: string; blocks: ReadonlyMap<string, ActingScope> } | null>(null);

export function useActing(pid: string, blockId: string) {
  const editor = useContext(ActingContext);
  return editor?.pid === pid ? editor.blocks.get(blockId) : undefined;
}
