import type { Block, SpeechProject } from "../speech";
import type { ActingScope } from "./editor";
import type { ProposalDestination } from "./proposals";

type RoleScope = Pick<ActingScope, "protectedBlock">;
type Status = SpeechProject["status"];

export function canAnchorRoleStyle(block: Block, scope: RoleScope | undefined, status?: Status) {
  return !!scope && !scope.protectedBlock && !!block.speaker.trim() && !!block.text.trim() &&
    !block.hidden && block.review !== "approved" && block.approved_take == null && block.pinned == null &&
    status?.[block.id]?.state !== "skipped";
}

/** First editable, visible block per exact speaker. The server previews and
 * authorizes the whole role from this block; voice names never identify a role. */
export function roleStyleAnchors(blocks: readonly Block[], scopes?: ReadonlyMap<string, RoleScope>, status?: Status) {
  const result = new Map<string, string>();
  if (scopes) for (const block of blocks) {
    if (!result.has(block.speaker) && canAnchorRoleStyle(block, scopes.get(block.id), status)) {
      result.set(block.speaker, block.id);
    }
  }
  return result;
}

export function roleStyleDestination(bid: string): Extract<ProposalDestination, { pane: "delivery"; section: "style" }> {
  return { pane: "delivery", section: "style", goal: "role", bid };
}
