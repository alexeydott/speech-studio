import type { SpeechProject } from "../speech";

export const proposalModes = ["style","role","scenes","cue","line","line_private","reading","batch","blind","paired_style","restored_history","evidence","prosody"] as const;
export type ProposalMode = typeof proposalModes[number];

export interface ActingProposal {
  proposal_id: string;
  mode: ProposalMode;
  bid?: string;
  chapter?: string;
  take?: number;
  selected_ids?: string[];
  profile?: "ru@1" | "zh@1";
}
export type ProposalDecision = "open" | "decline";
export interface ProposalActions {
  list(signal: AbortSignal): Promise<ActingProposal[] | null>;
  respond(row: ActingProposal, decision: ProposalDecision, signal: AbortSignal): Promise<ActingProposal | null>;
  acknowledgeOpen(row: ActingProposal, signal: AbortSignal): Promise<void>;
}

const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/iu;
const name = /^[A-Za-z0-9_-]{1,96}$/u;
const fields = new Set(["proposal_id","mode","bid","chapter","take","selected_ids","profile"]);

export function proposalFrom(value: unknown): ActingProposal | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some(k => !fields.has(k))) return;
  const v = value as Record<string, unknown>;
  const mode = proposalModes.find(m => m === v.mode);
  if (!mode || typeof v.proposal_id !== "string" || !uuid.test(v.proposal_id)) return;
  const block = !["scenes","batch"].includes(mode);
  const chapter = ["scenes","cue","batch"].includes(mode);
  const take = ["blind","restored_history","evidence"].includes(mode);
  const profile = ["line","line_private"].includes(mode);
  if ((block ? typeof v.bid !== "string" || !name.test(v.bid) : v.bid !== undefined) ||
      (chapter ? typeof v.chapter !== "string" || !name.test(v.chapter) : v.chapter !== undefined) ||
      (take ? typeof v.take !== "number" || !Number.isSafeInteger(v.take) || v.take < 1 : v.take !== undefined) ||
      (profile ? v.profile !== "ru@1" && v.profile !== "zh@1" : v.profile !== undefined)) return;
  if (mode === "batch") {
    if (!Array.isArray(v.selected_ids) || !v.selected_ids.length || v.selected_ids.length > 32 ||
        new Set(v.selected_ids).size !== v.selected_ids.length || v.selected_ids.some(id => typeof id !== "string" || !name.test(id))) return;
  } else if (v.selected_ids !== undefined) return;

  return {proposal_id:v.proposal_id, mode, ...(block ? {bid:v.bid as string} : {}),
    ...(chapter ? {chapter:v.chapter as string} : {}), ...(take ? {take:v.take as number} : {}),
    ...(profile ? {profile:v.profile as ActingProposal["profile"]} : {}),
    ...(mode === "batch" ? {selected_ids:[...v.selected_ids as string[]]} : {})};
}

export type ProposalDestination =
  | { pane:"delivery"; bid:string; section:"style"; goal?:"role" | "paired_style" }
  | { pane:"delivery"; bid:string; section:"line"; profile:"ru@1" | "zh@1" }
  | { pane:"delivery"; bid:string; section:"reading" }
  | { pane:"director"; chapter:string; bid?:string; batch:false }
  | { pane:"director"; chapter:string; batch:true; selectedIds:string[] }
  | { pane:"compare"; bid:string; take:number }
  | { pane:"prosody"; bid:string };
export function proposalDestination(project: SpeechProject, row: ActingProposal): ProposalDestination | undefined {
  const chapter = project.chapters.find(ch => ch.id === row.chapter);
  const block = (chapter ? chapter.blocks : project.chapters.flatMap(ch => ch.blocks)).find(b => b.id === row.bid && !b.hidden);
  if ((row.chapter && !chapter) || (row.bid && !block) ||
    (row.selected_ids && row.selected_ids.some(id => !chapter?.blocks.some(b => b.id === id && !b.hidden)))) return;
  if (row.take != null) {
    if (!block || !block.takes.some(t => t.n === row.take) || (block.approved_take ?? block.active) == null ||
      row.take === (block.approved_take ?? block.active)) return;
    return {pane:"compare",bid:block.id,take:row.take};
  }
  if (row.mode === "batch") {
    if (!chapter || !row.selected_ids?.length) return;
    return {pane:"director",chapter:chapter.id,batch:true,selectedIds:[...row.selected_ids]};
  }
  if (chapter) return {pane:"director",chapter:chapter.id,bid:block?.id,batch:false};
  if (!block) return;
  if (row.mode === "prosody") {
    const reference = block.approved_take ?? block.active;
    return block.takes.some(take => take.n === reference && take.text === block.text) &&
      block.takes.some(take => take.n !== reference && take.text === block.text) ? {pane:"prosody",bid:block.id} : undefined;
  }
  if (row.mode === "reading") {
    if (block.review === "approved" || block.approved_take != null || block.pinned != null) return;
    return {pane:"delivery",bid:block.id,section:"reading"};
  }
  if (row.mode === "line" || row.mode === "line_private") {
    if (!row.profile) return;
    return {pane:"delivery",bid:block.id,section:"line",profile:row.profile};
  }
  const goal = row.mode === "role" || row.mode === "paired_style" ? row.mode : undefined;
  return {pane:"delivery",bid:block.id,section:"style", ...(goal ? {goal} : {})};
}
