import type { Comparison } from "../directorReview";

export type JevMode = "manual" | "automatic";
export const jevReasons = {
  asr_not_verified: ["not_eligible"],
  jev_no_decision: ["missing", "unclear"],
  jev_insufficient_evidence: ["unclear"],
  asr_pass_jev_clarity_concern: ["needs_review"],
  jev_join_concern: ["needs_review"],
  technical_checks_support_listening: ["suggest_listen"],
} as const;

const labels = {
  accent: [["noticeable non-native accent","заметный иностранный акцент"], ["pronunciation close to native","произношение близко к нейтральному русскому"]],
  clarity: [["words pronounced clearly","слова произнесены отчётливо"], ["some words hard to understand","часть слов трудно разобрать"]],
  join: [["естественный переход"], ["неестественно длинная пауза"], ["резкий обрыв или нахлёст"]],
} as const;
type Answer = "accentNoted" | "accentNotNoted" | "clear" | "clarityConcern" | "smooth" | "longPause" | "abrupt" | "unclear" | "unavailable";
const answers: Record<keyof typeof labels, Answer[]> = {
  accent: ["accentNoted","accentNotNoted"], clarity: ["clear","clarityConcern"], join: ["smooth","longPause","abrupt"],
};
type Interval = { start: number; end: number };
export type JevReport = {
  status: "evaluated" | "partial" | "unavailable" | "not_applicable";
  pronunciation?: Interval & { take: number; language: string; accent: Answer; clarity: Answer };
  joins: (Interval & { boundary: number; leftTake: number; rightTake: number; candidateSide: "left" | "right"; answer: Answer })[];
  shortlist?: keyof typeof jevReasons;
};
const isObject = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
const takeNo = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v > 0;
const time = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;

export function jevComparison(c: Comparison, candidate: number, reference?: number) {
  return c.can_accept === true && c.mode === "neighbors" && c.baseline_chapter == null && !c.text_changed &&
    !c.identical_audio && !!c.comparison && !!c.fingerprint && takeNo(c.candidate_take) && c.candidate_take === candidate &&
    takeNo(c.reference_take) && c.reference_take !== candidate && (reference === undefined || c.reference_take === reference) &&
    (c.approved_take == null || c.approved_take === c.reference_take) && c.sides.length === 2 &&
    c.sides.some(s => s.reference && s.take === c.reference_take) && c.sides.some(s => !s.reference && s.take === candidate);
}

function interval(row: Record<string, unknown>): Interval | undefined {
  const { start_seconds: start, end_seconds: end } = row;
  if (time(start) && time(end) && start < end) return { start, end };
}
function answer(row: unknown, kind: keyof typeof labels, ru: boolean): Answer | undefined {
  if (!isObject(row)) return;
  if (row.status === "unavailable" && row.decision === undefined) return "unavailable";
  if (row.status !== "evaluated" || !isObject(row.decision)) return;
  const { choice, probabilities } = row.decision;
  if (typeof choice !== "string" || !isObject(probabilities)) return;
  const offered: readonly string[] = labels[kind].map(l => (ru ? l[1] : undefined) ?? l[0]);
  const none = kind === "join" || ru ? "недостаточно данных" : "insufficient evidence";
  const expected = [...offered, none];
  if (!expected.some(k => k === choice) || Object.keys(probabilities).length !== expected.length) return;
  const scores = expected.map(k => probabilities[k]);
  if (!scores.every((n): n is number => time(n) && n <= 1) || Math.abs(scores.reduce((a,b) => a + b, 0) - 1) > 0.03 ||
      scores.some(n => n > scores[expected.findIndex(k => k === choice)] + 0.000001)) return;
  return choice === none ? "unclear" : answers[kind][offered.findIndex(k => k === choice)];
}

/** Project only frozen v1 evidence. No model prose, project IDs, proofs or raw responses enter the UI. */
export function projectJev(v: unknown, mode: JevMode, block: string, take: number): JevReport | undefined {
  if (!isObject(v) || v.engine !== "audio_jev" || v.question_version !== 1 || v.mode !== mode ||
      !Array.isArray(v.joins) || v.joins.length > 2) return;
  const { status } = v;
  if (status !== "evaluated" && status !== "partial" && status !== "unavailable" && status !== "not_applicable") return;
  const report: JevReport = { status, joins: [] };
  if (v.pronunciation_window !== undefined || v.pronunciation !== undefined || v.language !== undefined) {
    const w = v.pronunciation_window;
    const language = v.language;
    if (!isObject(w) || w.block !== block || w.take !== take || w.time_basis !== "kept_clip" ||
        typeof language !== "string" || !/^[a-z0-9-]{1,35}$/i.test(language) || !isObject(v.pronunciation)) return;
    const bounds = interval(w);
    const accent = answer(v.pronunciation.accent,"accent",language === "ru");
    const clarity = answer(v.pronunciation.clarity,"clarity",language === "ru");
    if (!bounds || bounds.start !== 0 || bounds.end > 24 || !accent || !clarity) return;
    report.pronunciation = { ...bounds, take, language, accent, clarity };
  }
  const used = new Set<string>();
  for (const row of v.joins) {
    if (!isObject(row) || row.time_basis !== "montage" || !takeNo(row.left_take) || !takeNo(row.right_take) ||
        typeof row.left !== "string" || !row.left || typeof row.right !== "string" || !row.right ||
        row.left === row.right || (row.left !== block && row.right !== block)) return;
    const candidateSide = row.left === block ? "left" : "right";
    const boundary = row.boundary_seconds;
    const bounds = interval(row);
    const verdict = answer(row,"join",true);
    if (used.has(candidateSide) || (candidateSide === "left" ? row.left_take : row.right_take) !== take ||
        !bounds || !time(boundary) || boundary < bounds.start || boundary >= bounds.end || !verdict) return;
    used.add(candidateSide);
    report.joins.push({ ...bounds, boundary, leftTake: row.left_take, rightTake: row.right_take, candidateSide, answer: verdict });
  }
  const observations = [...report.joins.map(j => j.answer), ...(report.pronunciation ? [report.pronunciation.accent, report.pronunciation.clarity] : [])];
  const evaluated = observations.filter(a => a !== "unavailable").length;
  if ((status === "evaluated" && (!evaluated || observations.length !== evaluated)) ||
      (status === "partial" && (!evaluated || observations.length === evaluated)) ||
      (status === "unavailable" && evaluated) || (status === "not_applicable" && observations.length)) return;
  if (mode === "automatic") {
    if (!isObject(v.shortlist) || typeof v.shortlist.reason !== "string" || !Object.hasOwn(jevReasons,v.shortlist.reason)) return;
    const reason = v.shortlist.reason as keyof typeof jevReasons;
    if (!(jevReasons[reason] as readonly unknown[]).includes(v.shortlist.state)) return;
    report.shortlist = reason;
  } else if (v.shortlist !== undefined) return;
  return report;
}
