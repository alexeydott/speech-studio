import type { Block, SpeechProject } from "../speech";
import type { ActingScope } from "./editor";
import type { ProposalDestination } from "./proposals";
import type { CharacterProfile, StyleRevision } from "./types";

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

export type SavedRoleManners = Pick<CharacterProfile, "id" | "speaker" | "defaultStyleRev" | "moods">;

type MannerChoice = { slot: string; mood?: string; styleRef: string; styleName: string };

export function roleMannerChoices(
  roles: readonly SavedRoleManners[], speaker: string, savedStyles: readonly StyleRevision[],
): { id: string; speaker: string; choices: MannerChoice[] }[] {
  const styles = new Map(savedStyles.filter(style => style.purpose === "style").map(style => [`${style.id}@${style.rev}`, style]));
  return roles.flatMap(role => {
    if (!role.id || !role.speaker.trim() || role.speaker === speaker) return [];
    const choices: MannerChoice[] = [];
    const add = (slot: string, styleRef?: string, mood?: string) => {
      if (!styleRef) return;
      const saved = styles.get(styleRef);
      if (saved) choices.push({ slot, mood, styleRef, styleName: saved.name });
    };
    add("default", role.defaultStyleRev);
    for (const [mood, styleRef] of Object.entries(role.moods ?? {})) {
      if (mood.trim()) add(`mood:${mood}`, styleRef, mood);
    }
    return choices.length ? [{ id: role.id, speaker: role.speaker, choices }] : [];
  });
}
