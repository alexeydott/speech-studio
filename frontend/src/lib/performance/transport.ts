import { api, apiFetch, BASE } from "../api";
import { followJob } from "../followJob";
import i18n from "../i18n";
import { actingError } from "./errors";
import type { ActingScope, AuditionPair, SceneActions, SceneCue, ScenePreview, StyleEdit, StylePreview, TakeEvidence } from "./editor";
import type { StyleRevision } from "./types";

export type Session = { pid: string; editor: string; nonce: string; revision: number };
type Candidate = { take: number; planId: string; reason?: string };
export type ScopeRead = Pick<ActingScope, "key" | "binding" | "effectiveStyle" | "characterStyle" | "source" | "previous" | "unavailable"> & {
  pairs?: Candidate[];
  first?: Candidate;
};
export type ContextRead = Pick<Session, "nonce" | "revision"> & { styles: StyleRevision[]; blocks: Record<string, ScopeRead> };

const route = (pid: string) => BASE + "/projects/" + encodeURIComponent(pid) + "/performance";
const fail = (key: "speech.deliveryChanged" | "styleEditor.unavailable" | "styleEditor.noAnalysis" = "speech.deliveryChanged") => new Error(i18n.t(key));

async function check(response: Response) {
  if (response.ok) return response;
  const { error } = await response.json().catch(() => ({ error: undefined })) as { error?: string };
  throw new Error(response.status === 409 ? i18n.t("speech.deliveryChanged") : (error && (actingError(error) ?? error)) || i18n.t("styleEditor.unavailable"));
}

async function read(pid: string, editor: string, signal: AbortSignal): Promise<ContextRead | null> {
  const r = await apiFetch(route(pid), { headers: { "x-speech-peek": "1", "x-acting-editor": editor }, signal });
  if (r.status === 404) return null;
  const value = await (await check(r)).json() as ContextRead;
  if (!value || !value.nonce || !Number.isSafeInteger(value.revision) || !Array.isArray(value.styles) || !value.blocks) {
    throw fail("styleEditor.unavailable");
  }
  return value;
}

function post(s: Session, path: string, data: object, signal?: AbortSignal, file?: File, keepalive = false) {
  const meta = { request_id: crypto.randomUUID(), expected_revision: s.revision, ...data };
  const headers = new Headers({ "x-speech-peek": "1", "x-acting-editor": s.editor, "x-acting-nonce": s.nonce });
  if (!file) {
    headers.set("Content-Type", "application/json");
    return apiFetch(route(s.pid) + path, { method: "POST", headers, body: JSON.stringify(meta), signal, keepalive }).then(check);
  }
  const body = new FormData();
  body.append("meta", JSON.stringify(meta));
  body.append("file", file);
  return apiFetch(route(s.pid) + path, { method: "POST", headers, body, signal }).then(check);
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
  scenes(session: Session, guard: () => void, refresh: () => void): SceneActions;
  bind(session: Session, bid: string, dto: ScopeRead, styles: StyleRevision[], guard: () => void, refresh: () => void, protectedBlock: boolean): ActingScope;
}

export const actingTransport: ActingTransport = {
  read,
  async close(session) { await post(session, "/close", {}, undefined, undefined, true); },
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
  bind(s, block, dto, styles, guard, refresh, protectedBlock) {
    const previewed = new Map<string, {view: StylePreview; pair?: true}>();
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
    const pairs = new Map(dto.pairs?.map(p => [p.take, { planId: p.planId, reason: p.reason,
      evidence: async (c: import("../directorReview").Comparison, signal: AbortSignal) => {
        if (c.mode !== "neighbors" || c.candidate_take !== p.take || !c.fingerprint || !c.comparison || c.text_changed || !c.sides.some(s => s.reference)) throw fail();
        const result = await send<{ evidence: TakeEvidence }>("/evidence", {
          block, plan_id: p.planId, candidate_take: p.take, approved_take: c.approved_take ?? c.reference_take,
          comparison: c.comparison, fingerprint: c.fingerprint, mode: c.mode, selection: "approve", confirmed: true,
        }, signal);
        signal.throwIfAborted();
        guard();
        if (result.evidence?.authorizesAdoption !== false || !Array.isArray(result.evidence.sides)) throw fail();
        return result.evidence;
      },
      approve: p.reason ? undefined : (c: import("../directorReview").Comparison, signal: AbortSignal) => mutation("/accept", {
        block, plan_id: p.planId, candidate_take: p.take, approved_take: c.approved_take ?? c.reference_take,
        comparison: c.comparison, fingerprint: c.fingerprint, mode: c.mode, selection: "approve", confirmed: true,
      }, signal),
    }]));
    return {
      ...dto, pairs, styles, revision: s.revision, protectedBlock, personOnly: true,
      first: dto.first && !protectedBlock ? {
        take: dto.first.take, reason: dto.first.reason,
        use: dto.first.reason ? undefined : signal => mutation("/accept", { block, plan_id: dto.first!.planId,
          candidate_take: dto.first!.take, selection: "use_first", confirmed: true }, signal),
      } : undefined,
      capture: {
        devices: async () => { guard(); return (await api.recordDevices()).devices; },
        start: async (intent, device) => (await send<{ session: string }>("/record/start", { intent, device })).session,
        pulse: async session => (await send<{ level: number }>("/record/pulse", { session })).level,
        stop: session => send("/record/stop", { session }),
        stage: (intent, source) => source instanceof File ? send("/upload", { intent }, undefined, source) : send("/stage", { intent, ...source }),
        listen: async asset => { guard(); return (await post(s, "/listen", { asset })).blob(); },
        cancel: async token => { await post(s, "/record/cancel", { token }); },
        saveSample: async (asset, trim, consent) => { sample = (await send<{sample_id: string}>("/samples", { asset, trim, consent })).sample_id; },
      },
      async analyze(signal) {
        guard();
        signal.throwIfAborted();
        if (!sample) throw fail("styleEditor.noAnalysis");
        const result = await job<{ style: StyleRevision }>(post(s, "/samples/" + encodeURIComponent(sample) + "/analyze", {}), signal, "analyze");
        return result.style;
      },
      async preview(edit: StyleEdit, signal, pair) {
        const result = await send<StylePreview>("/plan", { block, edit, ...(pair ? { variant: "pair", budget: 2 } : {}) }, signal);
        if (protectedBlock) result.canApply = false;
        if ("manual" in result.plan) result.canAudition = false;
        previewed.clear();
        previewed.set(result.plan.id, {view: result,pair});
        return result;
      },
      async apply(plan_id, accepted_losses, signal) {
        const p = previewed.get(plan_id)?.view;
        if (!p?.canApply || p.blocked.length || protectedBlock) throw fail();
        await mutation("/apply", { plan_id, accepted_losses, selected_ids: p.affected }, signal);
      },
      async audition(plan_id, accepted_losses, signal) {
        const p = previewed.get(plan_id);
        guard();
        signal.throwIfAborted();
        if (!p?.view.canAudition || p.view.blocked.length) throw fail();
        try {
          const result = await job<{candidate_take: number; neutral_take?: number; style_pair_mode?: AuditionPair["mode"]; renders?: number}>(
            post(s, "/candidate", { block, plan_id, accepted_losses, ...(p.pair ? {variant: "pair", budget: 2} : {}) }), signal, "synth");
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
