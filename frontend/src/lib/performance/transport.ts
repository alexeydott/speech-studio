import { MAX_REFERENCE_BYTES, type ReferenceWitness } from "./referenceReview";
import { jevComparison, projectJev, type JevMode } from "./jev";
import type { Comparison, TakeProsody } from "../directorReview";
import { api, apiFetch, BASE } from "../api";
import { followJob } from "../followJob";
import i18n from "../i18n";
import { proposalFrom, type ProposalActions } from "./proposals";
import { actingError } from "./errors";
import type { ActingScope, AuditionPair, RhythmPauseResult, RhythmPauseSuggestion, SceneActions, SceneCue, ScenePreview, StyleEdit, StylePreview, TakeEvidence, StyleUndoReceipt } from "./editor";
import type { CaptureDriver } from "../../components/performance/SampleCapture";
import { checkLineStyleMeasurement, sameRevision, type LineReading, type LineReview, type LineScope, type LineStyleMeasurement, type PrivateLinePlan } from "./lineEditor";
import { exactBatchSelection, MAX_BATCH_BLOCKS, type BatchActions, type BatchPreview, type BatchStatus } from "./batch";
import type { Storage, StyleRevision } from "./types";

import { bindReading, readingErrorKey } from "./readingEditor";

export type Session = { pid: string; editor: string; nonce: string; revision: number; onExpired?: () => void };
const MAX_PROSODY_PREVIEW_BYTES = 8 * 1024 * 1024;
type Candidate = { take: number; planId: string; reason?: string; canReattest?: true; reattested?: true };
export type ScopeRead = Pick<ActingScope, "key" | "binding" | "effectiveStyle" | "characterStyle" | "source" | "previous" | "unavailable" | "referenceReviewEnabled"> & {
  readingEnabled?: boolean;
  pairs?: Candidate[];
  first?: Candidate;
};
export type ContextRead = Pick<Session, "nonce" | "revision"> & { styles: StyleRevision[]; blocks: Record<string, ScopeRead>; lineEnabled?: boolean; linePrivateAuditionEnabled?: boolean; batchEnabled?: boolean; agentProposalsEnabled?: boolean; jevAdvisoryEnabled?: boolean; referenceReviewEnabled?: boolean };

const route = (pid: string) => BASE + "/projects/" + encodeURIComponent(pid) + "/performance";
const fail = (key: "speech.deliveryChanged" | "styleEditor.unavailable" | "styleEditor.noAnalysis" = "speech.deliveryChanged") => new Error(i18n.t(key));

export class ActingLeaseExpired extends Error {
  constructor() { super(i18n.t("styleEditor.leaseExpired")); }
}

async function check(response: Response, onExpired?: () => void, reading = false) {
  if (response.ok) return response;
  const { error } = await response.json().catch(() => ({ error: undefined })) as { error?: string };
  if (response.status === 409 && error === "acting_lease_expired") {
    onExpired?.();
    throw new ActingLeaseExpired();
  }
  if (response.status === 409 && error === "acting_plan_refresh_required") {
    throw new Error(i18n.t("styleEditor.freshPreview"));
  }
  if (reading && response.status !== 409) throw new Error(i18n.t(readingErrorKey(error)));
  if ((response.status === 422 || response.status === 503) && error === "prosody_preview_unavailable") throw new Error(i18n.t("directorProsody.gapUnavailable"));
  const lineError = error === "transcription_requires_recheck" ? i18n.t("actingLine.recheckRequired") :
    error === "source_pause_unverified" ? i18n.t("actingLine.sourcePauseUnverified") :
    error === "ambiguous_alignment" ? i18n.t("actingLine.ambiguousAnchor") :
    error === "pronunciation_required" ? i18n.t("actingLine.pronunciationRequired") :
    error === "line_retention_required" ? i18n.t("actingLine.retainHint") :
    error === "wrong_language" ? i18n.t("actingLine.wrongLanguage") :
    (error === "sample_purpose" || error === "unsupported_mode") && response.url.includes("/performance/line/") ? i18n.t("actingLine.unavailable") : undefined;
  throw new Error(response.status === 409 ? i18n.t("speech.deliveryChanged") : (error === "style_rhythm_unverified" ? i18n.t("actingStyleMeasure.rhythmUnverified") : lineError) ?? ((error && (actingError(error) ?? error)) || i18n.t("styleEditor.unavailable")));
}

async function read(pid: string, editor: string, signal: AbortSignal, nonce?: string): Promise<ContextRead | null> {
  const r = await apiFetch(route(pid), { headers: { "x-speech-peek": "1", "x-acting-editor": editor, ...(nonce ? {"x-acting-nonce":nonce} : {}) }, signal });
  if (r.status === 404) return null;
  const value = await (await check(r)).json() as ContextRead;
  if (!value || !value.nonce || !Number.isSafeInteger(value.revision) || !Array.isArray(value.styles) || !value.blocks) {
    throw fail("styleEditor.unavailable");
  }
  return value;
}

function post(s: Session, path: string, data: object, signal?: AbortSignal, file?: File, keepalive = false, requestId: string = crypto.randomUUID(), allowMissing = false) {
  const meta = { request_id: requestId, expected_revision: s.revision, ...data };
  const headers = new Headers({ "x-speech-peek": "1", "x-acting-editor": s.editor, "x-acting-nonce": s.nonce });
  if (!file) {
    headers.set("Content-Type", "application/json");
    return apiFetch(route(s.pid) + path, { method: "POST", headers, body: JSON.stringify(meta), signal, keepalive }).then(response => allowMissing && response.status === 404 ? response : check(response, s.onExpired, path.startsWith("/reading/")));
  }
  const body = new FormData();
  body.append("meta", JSON.stringify(meta));
  body.append("file", file);
  return apiFetch(route(s.pid) + path, { method: "POST", headers, body, signal }).then(response => check(response,s.onExpired));
}

async function job<T>(start: Promise<Response>, signal: AbortSignal, kind: "analyze" | "synth") {
  const { job_id } = await (await start).json() as { job_id: string };
  if (!job_id) throw fail("styleEditor.unavailable");
  const cancel = () => { void api.cancelJob(job_id).catch((error: unknown) => console.warn("Acting job cancellation failed", error)); };
  if (signal.aborted) { cancel(); signal.throwIfAborted(); }
  signal.addEventListener("abort", cancel, { once: true });
  try {
    const result = await followJob(job_id, kind);
    signal.throwIfAborted();
    return result as T;
  } finally { signal.removeEventListener("abort", cancel); }
}

export interface ActingTransport {
  read: typeof read;
  close(session: Session): Promise<void>;
  proposals(session: Session, guard: () => void): ProposalActions;
  batch(session: Session, guard: () => void, refresh: () => void): BatchActions;
  scenes(session: Session, guard: () => void, refresh: () => void): SceneActions;
  bind(session: Session, bid: string, dto: ScopeRead, styles: StyleRevision[], guard: () => void, refresh: () => void, protectedBlock: boolean, lineEnabled?: boolean, privateLineEnabled?: boolean, jevAdvisoryEnabled?: boolean, onStyleApplied?: (receipt: StyleUndoReceipt) => void): ActingScope;
}

export const actingTransport: ActingTransport = {
  read,
  async close(session) {
    try { await post(session, "/close", {}, undefined, undefined, true); }
    catch (error) { if (!(error instanceof ActingLeaseExpired)) throw error; }
  },
  proposals(session,guard) {
    return {
      async list(signal) {
        guard(); signal.throwIfAborted();
        const response = await post(session,"/agent/list",{},signal,undefined,false,undefined,true);
        if (response.status === 404) return null;
        const body = await response.json() as { requests?: unknown[] };
        guard(); signal.throwIfAborted();
        if (!Array.isArray(body?.requests) || body.requests.length > 24) throw fail();
        const parsed = body.requests.map(proposalFrom);
        if (parsed.some(row => !row) || new Set(parsed.map(row => row?.proposal_id)).size !== parsed.length) throw fail();
        return parsed.flatMap(row => row ? [row] : []);
      },
      async respond(row,decision,signal) {
        guard(); signal.throwIfAborted();
        if (!proposalFrom(row)) throw fail();
        const body = await (await post(session,"/agent/respond",{proposal_id:row.proposal_id,decision:decision === "open" ? "prepare_open" : decision},signal)).json() as { status?: unknown; request?: unknown };
        guard(); signal.throwIfAborted();
        if (decision === "decline" && body.status === "declined" && body.request === null) return null;
        const target = body.status === "awaiting_user" && proposalFrom(body.request);
        if (decision !== "open" || !target || JSON.stringify(target) !== JSON.stringify(row)) throw fail();
        return target;
      },
      async acknowledgeOpen(row,signal) {
        guard(); signal.throwIfAborted();
        if (!proposalFrom(row)) throw fail();
        const body = await (await post(session,"/agent/respond",{proposal_id:row.proposal_id,decision:"ack_open"},signal)).json() as { status?: unknown; request?: unknown };
        guard(); signal.throwIfAborted();
        if (body.status !== "opened" || body.request !== null) throw fail();
      },
    };
  },
  batch(session, guard, refresh) {
    let verified: BatchPreview | undefined;
    let startRequest: { requestId: string; payload: string } | undefined;
    let started = false;
    return {
      revision: session.revision,
      async preview(chapter, selected_ids, resume, signal) {
        guard(); signal.throwIfAborted();
        if (started || !chapter || !selected_ids.length || selected_ids.length > MAX_BATCH_BLOCKS ||
          new Set(selected_ids).size !== selected_ids.length || selected_ids.some(id => !id)) throw fail();
        verified = undefined;
        startRequest = undefined;
        const draft = await (await post(session,"/batch/preview",{ chapter,selected_ids,...(resume ? {resume} : {}) },signal)).json() as BatchPreview;
        signal.throwIfAborted(); guard();
        if (!draft.batch_plan_id || draft.revision !== session.revision || !Array.isArray(draft.rows) ||
          draft.rows.length > selected_ids.length || new Set(draft.rows.map(r => r.blockId)).size !== draft.rows.length ||
          draft.rows.some(r => !selected_ids.includes(r.blockId) || !["ready","current","blocked"].includes(r.outcome?.status) ||
            (r.outcome.status === "ready" && (r.outcome.cost !== 1 || !r.outcome.plan_id || !Array.isArray(r.outcome.losses))))) throw fail();
        verified = draft;
        return draft;
      },
      async start(preview, accepted) {
        guard();
        if (started || verified !== preview || !accepted.length || accepted.length > MAX_BATCH_BLOCKS ||
          JSON.stringify(accepted) !== JSON.stringify(exactBatchSelection(verified, accepted.map(row => row.block)))) throw fail();
        const data = {batch_plan_id: verified.batch_plan_id,accepted};
        const payload = JSON.stringify(data);
        if (startRequest && startRequest.payload !== payload) throw fail();
        startRequest ??= {requestId: crypto.randomUUID(),payload};
        const { batch_id } = await (await post(session,"/batch/start",data,undefined,undefined,false,startRequest.requestId)).json() as {batch_id: string};
        if (!batch_id) throw fail();
        started = true;
        let refreshed = false;
        const read = async (operation: "status" | "cancel", signal: AbortSignal) => {
          signal.throwIfAborted();
          const result = await (await post(session,"/batch/" + operation,{batch_id},signal)).json() as BatchStatus;
          if (typeof result.running !== "boolean" || typeof result.cancel_requested !== "boolean" ||
              (!result.running && !result.outcome) ||
              (result.outcome && (!Array.isArray(result.outcome.published) || !Array.isArray(result.outcome.alreadyCurrent)))) throw fail();
          if (!result.running && !refreshed) { refreshed = true; started = false; verified = undefined; startRequest = undefined; refresh(); }
          return result;
        };
        return {
          id:batch_id,status:signal => read("status",signal),cancel:signal => read("cancel",signal),
          abandon() { void post(session,"/batch/cancel",{batch_id},undefined,undefined,true).catch(() => undefined); },
        };
      },
    };
  },
  scenes(session, guard, refresh) {
    return {
      revision: session.revision,
      async suggest(chapter, block, signal) {
        guard();
        signal.throwIfAborted();
        const { cue } = await job<{ cue: SceneCue | null }>(post(session,"/suggest",{chapter,block}),signal,"analyze");
        guard();
        if (cue === null) return null;
        if (!cue || cue.blockId !== block || cue.revision !== session.revision || !cue.characterId || !cue.context ||
          !cue.language || !cue.evidence?.expected || !["unknown","hide","persuade","interrupt","ask","exclaim"].includes(cue.action) ||
          !Number.isFinite(cue.strength) || cue.strength < 0 || cue.strength > 1) throw fail();
        return cue;
      },
      async preview(chapter, scenes, signal) {
        guard();
        const result = await (await post(session, "/plan", { chapter, scenes }, signal)).json() as ScenePreview;
        signal.throwIfAborted();
        guard();
        if (result.revision !== session.revision || !result.plan_id || !Array.isArray(result.rows)) throw fail();
        return result;
      },
      async apply(plan_id, selected_ids) {
        guard();
        try {
          return await (await post(session, "/apply", { plan_id, selected_ids, accepted_losses: [] })).json();
        } finally { refresh(); }
      },
      async undo(undo_id) {
        guard();
        try { await post(session, "/apply", { undo_id }); }
        finally { refresh(); }
      },
    };
  },
  bind(s, block, dto, styles, guard, refresh, protectedBlock, lineEnabled, privateLineEnabled, jevAdvisoryEnabled, onStyleApplied) {
    const previewed = new Map<string, {view: StylePreview; pair?: true; rhythmTrial?: RhythmPauseSuggestion}>();
    let sample: string | undefined;
    async function send<T>(path: string, data: object, signal?: AbortSignal, file?: File): Promise<T> {
      if (path !== "/record/cancel") guard();
      signal?.throwIfAborted();
      return (await post(s, path, data, signal, file)).json() as Promise<T>;
    }
    async function mutation(path: string, data: object, signal: AbortSignal) {
      guard();
      signal.throwIfAborted();
      try { await post(s, path, data); }
      finally { refresh(); }
    }
    function driver(onSaved: (id: string) => void, line?: LineReading, canRetain = false): CaptureDriver {
      const target = line ? {target_block: block} : {};
      function intentFor(intent: Parameters<CaptureDriver["start"]>[0]) {
        if (line && (intent.purpose !== "line" || !sameRevision(intent.reading,line.reading) ||
          intent.sampleLang !== line.languages.speechLang.effective || intent.storage === "parameters" ||
          (intent.storage === "project" && !canRetain))) throw fail();
        if (!line && intent.purpose !== "style") throw fail();
        return intent;
      }
      return {
        devices: async () => { guard(); return (await api.recordDevices()).devices; },
        start: async (intent, device) => (await send<{ session: string }>("/record/start", { intent: intentFor(intent), device, ...target })).session,
        pulse: async session => (await send<{ level: number }>("/record/pulse", { session })).level,
        stop: session => send("/record/stop", { session, ...target }),
        stage: (intent, source) => source instanceof File
          ? send("/upload", { intent: intentFor(intent), ...target }, undefined, source)
          : send("/stage", { intent: intentFor(intent), ...source, ...target }),
        listen: async asset => { guard(); return (await post(s, "/listen", { asset })).blob(); },
        cancel: async token => { await post(s, "/record/cancel", { token }); },
        saveSample: async (asset, trim, consent) => onSaved((await send<{sample_id: string}>("/samples", { asset, trim, consent, ...target })).sample_id),
      };
    }
    const pairs: NonNullable<ActingScope["pairs"]> = new Map(dto.pairs?.map(p => {
      const scoped = p.canReattest === true || p.reattested === true;
      let proof: { comparison: Comparison; token: string } | undefined;
      const fields = {block,plan_id:p.planId,candidate_take:p.take};
      const permit = (c: Comparison) => {
        if (!scoped) return {};
        if (proof?.comparison !== c || !c.can_accept) throw fail();
        return {restored_proof:proof.token};
      };
      const advisoryRequests = new WeakMap<Comparison, { id: string; mode: JevMode }>();
      return [p.take,{
      planId: p.planId, reason: p.reason,
      clearReattestation: scoped ? () => { proof = undefined; } : undefined,
      reattestCompare: scoped ? async (signal: AbortSignal) => {
        proof = undefined;
        guard(); signal.throwIfAborted();
        const ack = await send<{plan_id: string; take: number; restored: boolean}>("/reattest",fields,signal);
        if (ack.restored !== true || ack.take !== p.take || ack.plan_id !== p.planId) throw fail();
        guard(); signal.throwIfAborted();
        const result = await job<Comparison & {restored_proof?: string}>(post(s,"/reattest/compare",fields),signal,"analyze");
        guard(); signal.throwIfAborted();
        const { restored_proof, ...comparison } = result;
        if (comparison.mode !== "neighbors" || comparison.candidate_take !== p.take || comparison.baseline_chapter != null ||
          !Array.isArray(comparison.sides) || !comparison.sides.some(side => side.reference) ||
          !comparison.sides.some(side => !side.reference && side.take === p.take)) throw fail();
        if (comparison.can_accept === true && restored_proof && comparison.fingerprint && comparison.comparison && !comparison.text_changed) {
          proof = {comparison,token:restored_proof};
        } else comparison.can_accept = false;
        return comparison;
      } : undefined,
      advisory: jevAdvisoryEnabled && (!p.reason || scoped) ? async (c: Comparison, mode: JevMode, signal: AbortSignal) => {
        guard(); signal.throwIfAborted();
        if (!jevComparison(c,p.take) || (mode !== "manual" && mode !== "automatic")) throw fail();
        const restored = permit(c);
        const prior = advisoryRequests.get(c);
        if (prior && mode !== prior.mode) throw fail();
        const id = prior?.id ?? crypto.randomUUID();
        advisoryRequests.set(c,{id,mode});
        const { advisory } = await job<{ advisory: unknown }>(post(s,"/evidence",{
          ...fields, approved_take: c.reference_take, comparison: c.comparison, fingerprint: c.fingerprint, mode: "neighbors",
          view: "assisted", advisory: mode === "automatic" ? "jev_auto" : "jev", ...restored,
        },signal,undefined,false,id),signal,"analyze");
        guard(); signal.throwIfAborted();
        const report = projectJev(advisory,mode,block,p.take);
        if (!report) throw fail("styleEditor.unavailable");
        return report;
      } : undefined,
      evidence: async (c: Comparison, signal: AbortSignal) => {
        if (c.mode !== "neighbors" || c.candidate_take !== p.take || !c.fingerprint || !c.comparison || c.text_changed || !c.sides.some(s => s.reference)) throw fail();
        const result = await send<{ evidence: TakeEvidence }>("/evidence", {
          block, plan_id: p.planId, candidate_take: p.take, approved_take: c.approved_take ?? c.reference_take,
          comparison: c.comparison, fingerprint: c.fingerprint, mode: c.mode, selection: "approve", confirmed: true, ...permit(c),
        }, signal);
        signal.throwIfAborted();
        guard();
        if (result.evidence?.authorizesAdoption !== false || !Array.isArray(result.evidence.sides)) throw fail();
        for (const {measuredQuiet:r} of result.evidence.sides) {
          if (r && (r.format!=="target-quiet-v1" || r.status!=="applied" || r.sampleRate!==24000 ||
            ![r.baselineQuietMs,r.requestedQuietMs,r.dryQuietMs,r.finalQuietMs].every(x=>Number.isSafeInteger(x)&&x>=0&&x<=2020) ||
            !Number.isSafeInteger(r.insertedFrames) || r.insertedFrames<=0 || r.insertedFrames>14400 ||
            r.dryQuietMs>=r.finalQuietMs || Math.abs(r.finalQuietMs-r.requestedQuietMs)>20)) throw fail();
        }
        return result.evidence;
      },
      approve: p.reason && !scoped ? undefined : (c: Comparison, signal: AbortSignal) => mutation("/accept", {
        block, plan_id: p.planId, candidate_take: p.take, approved_take: c.approved_take ?? c.reference_take,
        comparison: c.comparison, fingerprint: c.fingerprint, mode: c.mode, selection: "approve", confirmed: true, ...permit(c),
      }, signal),
      }];
    }));
    return {
      ...dto, pairs, styles, revision: s.revision, protectedBlock, personOnly: true,
      async checkProsody(take, comparison, signal) {
        guard(); signal.throwIfAborted();
        if (comparison.prosody_ready !== true || comparison.text_changed || comparison.baseline_chapter ||
            !comparison.sides.some(side => side.take === take) || !/^[0-9a-f]{64}$/u.test(comparison.comparison)) throw fail();
        const id = crypto.randomUUID();
        const cancel = () => {
          // Do not abort the check fetch: its settlement acknowledges the
          // bounded worker has exited. The authenticated cancel changes only it.
          void post(s,"/prosody/cancel",{target_request_id:id},undefined,undefined,true)
            .catch(() => {}); // A disconnect cannot make a late response visible.
        };
        signal.addEventListener("abort",cancel,{once:true});
        let report: TakeProsody;
        try {
          const response = await post(s,"/prosody/check",{block,take,comparison:comparison.comparison},undefined,undefined,false,id);
          report = await response.json() as TakeProsody;
        } finally {
          signal.removeEventListener("abort",cancel);
        }
        guard(); signal.throwIfAborted();
        if (report?.schema !== 1 || report.snapshot?.projectId !== s.pid || report.snapshot.blockId !== block ||
            report.snapshot.take !== take || report.snapshot.revision !== s.revision) throw fail();
        return report;
      },
      async previewProsody(take, comparison, seamAfter, previewKey, side, signal) {
        guard(); signal.throwIfAborted();
        if (protectedBlock || comparison.approved_take === take || comparison.mode !== "line" ||
            comparison.prosody_ready !== true || comparison.text_changed || comparison.baseline_chapter ||
            !comparison.sides.some(side => side.take === take) ||
            !Number.isSafeInteger(seamAfter) || seamAfter < 1 || (side !== "original" && side !== "shortened") ||
            !/^[0-9a-f]{64}$/u.test(comparison.comparison) || !/^[0-9a-f]{64}$/u.test(previewKey)) throw fail();
        const id = crypto.randomUUID();
        const cancel = () => {
          void post(s,"/prosody/cancel",{target_request_id:id},undefined,undefined,true).catch(() => {});
        };
        signal.addEventListener("abort",cancel,{once:true});
        try {
          const response = await post(s,"/prosody/preview",{
            block,take,comparison:comparison.comparison,seam_after:seamAfter,preview_key:previewKey,side,
          },signal,undefined,false,id);
          guard(); signal.throwIfAborted();
          if (response.headers.get("content-type") !== "audio/wav" ||
              Number(response.headers.get("content-length")) > MAX_PROSODY_PREVIEW_BYTES) throw fail("styleEditor.unavailable");
          const wav = await response.blob();
          guard(); signal.throwIfAborted();
          if (!wav.size || wav.size > MAX_PROSODY_PREVIEW_BYTES) throw fail("styleEditor.unavailable");
          return wav;
        } finally {
          signal.removeEventListener("abort",cancel);
        }
      },
      reading: dto.readingEnabled === true && !protectedBlock
        ? bindReading(s.revision, block, JSON.stringify([s.pid, s.editor, s.nonce, block]),
          (path, body, signal) => post(s, path, body, signal), guard, refresh) : undefined,
      first: dto.first && !protectedBlock ? {
        take: dto.first.take, reason: dto.first.reason,
        use: dto.first.reason ? undefined : signal => mutation("/accept", { block, plan_id: dto.first!.planId,
          candidate_take: dto.first!.take, selection: "use_first", confirmed: true }, signal),
      } : undefined,
      reviewReference: dto.referenceReviewEnabled === true ? async (mode, expected, signal) => {
        if (mode !== "in_context" && mode !== "x_vector_only") throw fail();
        const reference = { block, reference_mode:mode };
        const witness = await send<Omit<ReferenceWitness,"audio">>("/reference/review",reference,signal);
        if (!witness || !/^[0-9a-f]{64}$/u.test(witness.proof) ||
          typeof witness.audioRevision !== "string" || !witness.audioRevision || witness.audioRevision.length > 128 ||
          typeof witness.voice !== "string" || !witness.voice || typeof witness.language !== "string" || !witness.language ||
          (mode === "in_context" ? typeof witness.transcript !== "string" || !witness.transcript : witness.transcript !== undefined)) throw fail();
        guard();
        signal.throwIfAborted();
        if (witness.audioRevision !== expected.audioRevision || witness.voice !== expected.voice ||
          witness.language !== expected.language || witness.transcript !== expected.transcript) throw fail();
        const response = await post(s,"/reference/audio",{...reference,proof:witness.proof},signal);
        if (response.headers.get("content-type")?.split(";")[0].trim().toLowerCase() !== "audio/wav") throw fail();
        const length = Number(response.headers.get("content-length"));
        if (length > MAX_REFERENCE_BYTES) throw fail();
        const audio = await response.blob();
        guard();
        signal.throwIfAborted();
        if (!audio.size || audio.size > MAX_REFERENCE_BYTES) throw fail();
        return {...witness,audio};
      } : undefined,
      proposeRhythmPauses: lineEnabled ? async (style_rev,signal) => {
        guard(); signal.throwIfAborted();
        const result = await send<RhythmPauseResult>("/line/rhythm-proposals",{block,style_rev},signal);
        if (!result || !Array.isArray(result.suggestions) || result.suggestions.length > 64) throw fail();
        if (result.status==="ready" && result.trialReason!==undefined &&
            (result.trialReason!=="acting_similarity_reference_required" || result.suggestions.some(p=>p?.trial!==undefined))) throw fail();
        if (result.status === "unavailable") {
          if (result.suggestions.length || !["style_required","baseline_required","wrong_language","no_verified_boundary","timing_unverified","author_constraint"].includes(result.reason)) throw fail();
        } else if (result.status !== "ready" || !result.suggestions.length || result.suggestions.some((p,i,list) =>
          !p || !Number.isSafeInteger(p.after) || p.after < 1 || (i > 0 && list[i - 1].after >= p.after) ||
          !Number.isSafeInteger(p.ms) || p.ms < 1 || p.ms > 2000 || !Number.isFinite(p.baselineMs) ||
          p.baselineMs <= 0 || (p.kind !== "clause" && p.kind !== "sentence") ||
          (p.trial !== undefined && (typeof p.trial !== "string" || !/^[0-9a-f]{32}$/.test(p.trial) || p.ms <= p.baselineMs)))) throw fail();
        guard(); signal.throwIfAborted();
        return result;
      } : undefined,
      capture: driver(id => { sample = id; }),
      openLine: lineEnabled ? async (profile, signal): Promise<LineScope> => {
        if (profile !== "ru@1" && profile !== "zh@1") throw fail();
        const { reading, voiceFingerprint, styleMeasureEnabled } = await send<{reading: LineReading; voiceFingerprint: string; styleMeasureEnabled?: boolean}>("/line/reading",{block,profile},signal);
        signal.throwIfAborted();
        guard();
        if (!reading?.reading?.digest || !voiceFingerprint || !reading.languages?.speechLang?.effective) throw fail();
        const sampleLang = reading.languages.speechLang.effective;
        const retained = dto.binding?.sample?.purpose === "line" ? dto.binding.sample.id : undefined;
        const canRetain = !protectedBlock && !dto.binding?.sample;
        let draft: string | undefined;
        let ticket: string | undefined;
        let stagedStorage: Storage | undefined;
        let draftStorage: Storage | undefined;
        let privatePlan: PrivateLinePlan | undefined;
        const capture = driver(id => {
          draft = id; draftStorage = stagedStorage; ticket = undefined; privatePlan = undefined;
        },reading,canRetain);
        const captureWithStorage: CaptureDriver = { ...capture,
          async start(intent,device) {
            const session = await capture.start(intent,device);
            stagedStorage = intent.storage;
            return session;
          },
          async stage(intent,source) {
            const asset = await capture.stage(intent,source);
            stagedStorage = intent.storage;
            return asset;
          },
        };
        return {
          privateAudition: privateLineEnabled && !retained ? {
            async preview(review,signal) {
              if (draftStorage !== "session") throw fail();
              privatePlan = undefined;
              const result = await send<PrivateLinePlan>("/line/audition/plan",{block,review,language:true,pronunciation:true},signal);
              guard(); signal.throwIfAborted();
              if (result.listenOnly !== true || result.canAudition !== true || result.plan?.route !== "tts_line" ||
                !result.plan.id || !result.plan.voiceId || !result.plan.engine || !Array.isArray(result.plan.commands) ||
                !Array.isArray(result.plan.losses) || !Array.isArray(result.limitations)) throw fail();
              privatePlan = result;
              return result;
            },
            async audition(preview,accepted_losses,signal) {
              guard(); signal.throwIfAborted();
              if (draftStorage !== "session" || !privatePlan || preview !== privatePlan ||
                JSON.stringify(accepted_losses) !== JSON.stringify(privatePlan.plan.losses)) throw fail();
              privatePlan = undefined;
              const {audition_id,listen_only} = await job<{audition_id: string;listen_only: boolean}>(
                post(s,"/line/audition/start",{block,plan_id:preview.plan.id,accepted_losses,variant:"line",budget:1}),signal,"synth");
              guard(); signal.throwIfAborted();
              if (!audition_id || listen_only !== true) throw fail();
              const response = await post(s,"/line/audition/listen",{block,audition_id},signal);
              if (response.headers.get("Content-Type")?.split(";")[0].trim().toLowerCase() !== "audio/flac") throw fail();
              const length = Number(response.headers.get("content-length"));
        if (length > MAX_REFERENCE_BYTES) throw fail();
        const audio = await response.blob();
              signal.throwIfAborted(); guard();
              if (!audio.size || audio.size > 8 * 1024 * 1024) throw fail();
              return audio;
            },
          } : undefined,
          measureStyle: styleMeasureEnabled === true && !retained ? async (review,role,signal) => {
            guard(); signal.throwIfAborted();
            if (draftStorage !== "session") throw fail();
            ticket = undefined; privatePlan = undefined;
            const reply = await send<LineStyleMeasurement>("/line/style-measure", {
              block,review,role,language:true,pronunciation:true,same_speaker:true,
            },signal);
            guard(); signal.throwIfAborted();
            if (!checkLineStyleMeasurement(role,reply) || (reply.status === "measured" && reply.style.sampleLang !== sampleLang)) throw fail();
            return reply;
          } : undefined,
          reading, voiceFingerprint,
          live: { retained: !!retained, canRetain, sampleLang },
          capture: captureWithStorage,
          async analyze(signal) {
            guard(); signal.throwIfAborted(); ticket = undefined; privatePlan = undefined;
            const sample_id = retained ?? draft;
            if (!sample_id) throw fail();
            const { review } = await job<{review: string}>(post(s,retained ? "/line/reopen" : "/line/analyze",{block,profile,sample_id}),signal,"analyze");
            if (!review) throw fail();
            return send<LineReview>("/line/result",{block,review},signal);
          },
          listen: async (review,from,to,signal) => { guard(); return (await post(s,"/line/listen",{block,review,from,to},signal)).blob(); },
          recheck: (edit,signal) => { ticket = undefined; privatePlan = undefined; return send("/line/recheck",{block,...edit},signal); },
          retain: canRetain ? async (review,signal) =>
            mutation("/line/retain",{block,review,language:true,pronunciation:true,confirmed:true},signal) : undefined,
          async preview(review, confirmation, signal) {
            if (!retained) throw fail();
            const result = await send<Awaited<ReturnType<LineScope["preview"]>>>("/line/plan",{block,review,...confirmation},signal);
            ticket = result.canAudition && result.plan.route === "tts_line" ? result.plan.id : undefined;
            return result;
          },
          audition: retained ? async (plan_id,accepted_losses,signal) => {
            guard(); signal.throwIfAborted();
            if (!ticket || ticket !== plan_id) throw fail();
            ticket = undefined;
            try {
              const result = await job<{candidate_take: number}>(post(s,"/candidate",{block,plan_id,accepted_losses,variant:"line",budget:1}),signal,"synth");
              if (!Number.isSafeInteger(result.candidate_take) || result.candidate_take < 1) throw fail();
              return result.candidate_take;
            } finally { refresh(); }
          } : undefined,
        };
      } : undefined,
      async analyze(signal) {
        guard();
        signal.throwIfAborted();
        if (!sample) throw fail("styleEditor.noAnalysis");
        const result = await job<{ style: StyleRevision }>(post(s, "/samples/" + encodeURIComponent(sample) + "/analyze", {}), signal, "analyze");
        return result.style;
      },
      async preview(edit: StyleEdit, signal, pair, instructionLanguage, reference, rhythmTrial) {
        previewed.clear();
        if (rhythmTrial && (!rhythmTrial.trial || pair || instructionLanguage || reference || edit.pauses?.length)) throw fail();
        if (reference && (dto.referenceReviewEnabled !== true || pair || instructionLanguage || edit.target !== "block" || edit.mode === "off")) throw fail();
        const result = await send<StylePreview>("/plan", {
          block, edit, ...reference, ...(pair ? { variant: "pair", budget: 2 } : {}),
          ...(instructionLanguage ? { instruction_language: instructionLanguage } : {}),
          ...(rhythmTrial ? {rhythm_trial:{format:"target-quiet-v1",token:rhythmTrial.trial}} : {}),
        }, signal);
        if (reference && ("manual" in result.plan || result.plan.snapshot?.referenceMode !== reference.reference_mode)) throw fail();
        if (rhythmTrial && ("manual" in result.plan || result.plan.provenance?.style_quiet_request !== "target-quiet-v1" ||
          !result.canAudition || result.canApply)) throw fail();
        if (protectedBlock || reference || rhythmTrial) result.canApply = false;
        if ("manual" in result.plan) result.canAudition = false;
        previewed.set(result.plan.id, {view: result,pair,rhythmTrial});
        return result;
      },
      async apply(plan_id, accepted_losses, signal) {
        const p = previewed.get(plan_id)?.view;
        if (!p?.canApply || p.blocked.length || protectedBlock) throw fail();
        guard();
        signal.throwIfAborted();
        try {
          const receipt = await (await post(s, "/apply", { plan_id, accepted_losses, selected_ids: p.affected })).json() as StyleUndoReceipt;
          if (!Number.isSafeInteger(receipt?.revision) || receipt.revision !== s.revision + 1 ||
            typeof receipt.undo_id !== "string" || !/^[0-9a-f]{32}$/u.test(receipt.undo_id)) throw fail();
          onStyleApplied?.(receipt);
        } finally { refresh(); }
      },
      async audition(plan_id, accepted_losses, signal) {
        const p = previewed.get(plan_id);
        guard();
        signal.throwIfAborted();
        if (!p?.view.canAudition || p.view.blocked.length) throw fail();
        try {
          const result = await job<{candidate_take: number; neutral_take?: number; style_pair_mode?: AuditionPair["mode"]; renders?: number; style_quiet_result?:{
            format:string;status:string;after:number;baselineQuietMs:number;requestedQuietMs:number;dryQuietMs:number;finalQuietMs:number;insertedFrames:number;sampleRate:number;
          }}>(
            post(s, "/candidate", { block, plan_id, accepted_losses, ...(p.pair ? {variant: "pair", budget: 2} : {}) }), signal, "synth");
          if (p.rhythmTrial) {
            const a=p.rhythmTrial, r=result.style_quiet_result;
            if (!r || r.format!=="target-quiet-v1" || r.status!=="applied" || r.after!==a.after ||
              r.baselineQuietMs!==a.baselineMs || r.requestedQuietMs!==a.ms || !Number.isSafeInteger(r.dryQuietMs) ||
              !Number.isSafeInteger(r.finalQuietMs) || r.finalQuietMs<=r.dryQuietMs || Math.abs(r.finalQuietMs-a.ms)>20 ||
              !Number.isSafeInteger(r.insertedFrames) || r.insertedFrames<=0 || r.sampleRate!==24000) throw fail();
          }
          if (!p.pair) return result.candidate_take;
          const { candidate_take: candidate, neutral_take: neutral, style_pair_mode: mode, renders } = result;
          if (!Number.isSafeInteger(candidate) || candidate < 1 || typeof neutral !== "number" || !Number.isSafeInteger(neutral) || neutral < 1 ||
            (mode !== "matched" && mode !== "rank_only" && mode !== "reused") || (mode === "reused") !== (candidate === neutral) ||
            (renders !== 1 && renders !== 2)) throw fail();
          return { candidate, neutral, mode, renders };
        } finally { refresh(); }
      },
    };
  },
};
