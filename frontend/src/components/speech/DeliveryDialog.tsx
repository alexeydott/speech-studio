import type { VoiceEntry } from "../../lib/api";
import { reviewedReferenceCard } from "../../lib/performance/referenceReview";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AudioLines, X } from "lucide-react";
import { named } from "../../lib/a11y";
import { useEscapeLayer } from "../../lib/escape";
import { useEngines } from "../../lib/engines";
import type { Block } from "../../lib/speech";
import { useActing, useMeasuredActingStyle, type AuditionPair } from "../../lib/performance/editor";
import type { ProposalDestination } from "../../lib/performance/proposals";
import ReadingEditor from "../performance/ReadingEditor";
import LineReviewEditor from "../performance/LineReviewEditor";
import StyleEditor from "../performance/StyleEditor";
import type { SavedRoleManners } from "../../lib/performance/roleStyles";
import type { StyleRevision } from "../../lib/performance/types";
import BlockVoiceFx from "./BlockVoiceFx";
import TagPalette from "./TagPalette";

const field = "w-full rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] p-2 text-sm focus:border-[var(--color-accent)]";
const suggestions = ["calm", "tense", "warm", "low", "bright", "rough"] as const;

export default function DeliveryDialog({ initialActingPane, actingLeaseNotice, proposal, roleManners, pid, onCompare, block, engine, voice, voiceEntry, continuation, number, onApply, onClose }: {
  initialActingPane?: "style" | "line";
  actingLeaseNotice?: ReactNode;
  roleManners?: readonly SavedRoleManners[];
  proposal?: Extract<ProposalDestination, {pane:"delivery"}>;
  pid: string; onCompare: (take: number, pair?: AuditionPair) => void;
  block?: Block; engine: string; voice: string | null; voiceEntry?: VoiceEntry; continuation?: boolean; number: number;
  onApply: (change: Partial<Pick<Block, "text" | "direction" | "fx">>) => void; onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  const scope = useActing(pid, block?.id ?? "");
  const index = number.toLocaleString(i18n.language);
  const [start] = useState(() => ({ block, engine, voice }));
  const [text, setText] = useState(start.block?.text ?? "");
  const [direction, setDirection] = useState(start.block?.direction ?? "");
  const [fx, setFx] = useState(start.block?.fx ?? "");
  const [measuredDraft, setMeasuredDraft] = useState<{ scope: string; style: StyleRevision }>();
  const activeDraft = useMeasuredActingStyle(pid)?.style;
  const timingStyle = scope && measuredDraft?.scope === scope.key && activeDraft &&
    activeDraft.id === measuredDraft.style.id && activeDraft.rev === measuredDraft.style.rev ? measuredDraft.style : undefined;
  const input = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => { input.current?.setSelectionRange(0, 0); }, []);
  const caps = useEngines()?.find((e) => e.id === start.engine);
  const presetOnly = caps?.direction_presets_only && start.voice !== null && !caps.presets.some((p) => p.id === start.voice);
  const allowsDirection = caps?.direction && !presetOnly;
  const referenceCard = scope?.referenceReviewEnabled && scope.source === "library" && !continuation &&
    !block?.own_ref && !block?.match_previous && voiceEntry?.name === voice
    ? reviewedReferenceCard(voiceEntry,caps) : undefined;
  const changed = !block || !start.block || block.id !== start.block.id || engine !== start.engine || voice !== start.voice ||
    block.text !== start.block.text || block.direction !== start.block.direction || block.fx !== start.block.fx;
  const patch: Partial<Pick<Block, "text" | "direction" | "fx">> = {};
  if (text !== start.block?.text) patch.text = text;
  if (direction !== start.block?.direction && allowsDirection) patch.direction = direction;
  if (fx !== (start.block?.fx ?? "")) patch.fx = fx;
  const protectedBlock = !!scope?.protectedBlock || block?.review === "approved" || block?.approved_take != null;
  const canApply = !protectedBlock && !changed && text.trim().length > 0 && Object.keys(patch).length > 0;
  useEscapeLayer(onClose);
  return (
    <div className="fixed inset-0 z-[80] grid place-items-center glass-scrim anim-fade">
      <form role="dialog" aria-modal="true" aria-labelledby="delivery-heading" className="glass-panel anim-pop flex flex-col w-[min(94vw,680px)] max-h-[92vh] rounded-xl shadow-xl"
        onSubmit={(e) => { e.preventDefault(); if (canApply) onApply(patch); }}>
        <div className="flex items-center gap-2 px-5 py-3 border-b border-[var(--color-border)]">
          <AudioLines size={18} className="text-[var(--color-accent)]" />
          <h2 id="delivery-heading" className="font-semibold">{t("speech.deliveryTitle", { n: index })}</h2>
          <span className="ml-auto text-xs text-[var(--color-muted)]">{caps?.name ?? start.engine}</span>
          <button type="button" onClick={onClose} className="p-1.5 rounded-md hover:bg-[var(--color-surface-2)]" {...named(t("a11y.close"))}><X size={16} /></button>
        </div>
        <div className="overflow-y-auto px-5 py-4 space-y-4 text-xs">
          {actingLeaseNotice}
          <fieldset className="space-y-4" disabled={protectedBlock}>
          <div className="space-y-1.5">
            <label className="font-medium" htmlFor="delivery-words">{t("speech.blockText", { n: index })}</label>
            <textarea id="delivery-words" ref={input} rows={3} autoFocus onChange={(e) => setText(e.target.value)}
              value={text} className={`${field} resize-y`} />
            <p className="text-[var(--color-muted)]">{t("speech.deliverySelection")}</p>
          </div>
          <div className="space-y-2">
            <label htmlFor="delivery-cue" className="font-medium">{t("speech.deliveryTone")}</label>
            <input id="delivery-cue" value={direction} disabled={!allowsDirection} className={`${field} disabled:opacity-60`}
              placeholder={t("speech.directionHint")} onChange={(e) => setDirection(e.target.value)} />
            {allowsDirection ? (
              <div className="flex flex-wrap gap-1.5">
                {suggestions.map((key) => {
                  const cue = t(`speech.deliveryCues.${key}`);
                  return <button key={key} type="button" disabled={direction.includes(cue)} className="px-2 py-1 rounded-md border border-[var(--color-border)] hover:border-[var(--color-accent)] disabled:opacity-50"
                    onClick={() => setDirection([direction.trim().replace(/[.,!?。！？，]+$/u, ""), cue].filter(Boolean).join(", "))}>{cue}</button>;
                })}
              </div>
            ) : caps && <p className="text-[var(--color-warn)]">{t(presetOnly ? "speech.directionPresetsOnly" : "speech.directionIgnored", { engine: caps.name })}</p>}
          </div>
          <div className="rounded-lg bg-[var(--color-surface-2)] p-3 space-y-2">
            <h3 className="font-medium">{t("speech.tagsTitle")}</h3>
            <TagPalette engine={start.engine} input={input} onChange={setText} />
          </div>
          <BlockVoiceFx value={fx} onChange={setFx} />
          <p className="text-[var(--color-muted)]">{t("hint.voiceFx")}</p>
          </fieldset>
          {scope && block && !changed && !Object.keys(patch).length &&
            <StyleEditor measuredStyle={timingStyle} startOpen={!!timingStyle || (proposal?.section ?? initialActingPane) === "style"} initialGoal={proposal?.section === "style" ? proposal.goal : undefined} referenceCard={referenceCard} roleManners={roleManners} key={scope.key + (timingStyle ? ":timing:" + timingStyle.id + "@" + timingStyle.rev : "")} pid={pid} scope={scope} block={block} input={input} onSaved={onClose} onCompare={onCompare} />}
          {block && <ReadingEditor focusOpen={proposal?.section === "reading"} action={!changed && !Object.keys(patch).length && block.review !== "approved" && !scope?.protectedBlock ? scope?.reading : undefined} />}
          {(scope?.line || scope?.openLine) && block && !changed && !Object.keys(patch).length &&
            <LineReviewEditor startOpen={(proposal?.section ?? initialActingPane) === "line"} initialProfile={proposal?.section === "line" ? proposal.profile : undefined} key={scope.key + ":line-review"} pid={pid} block={block} scope={scope} onCompare={onCompare} onMeasuredStyle={style => setMeasuredDraft({scope: scope.key,style})} />}
        </div>
        <div className="flex items-center gap-3 px-5 py-3 border-t border-[var(--color-border)]">
          {changed ? <p role="alert" className="text-xs text-[var(--color-warn)]">{t("speech.deliveryChanged")}</p>
            : <p className="text-xs text-[var(--color-muted)]">{t("speech.deliveryHint")}</p>}
          <button type="button" onClick={onClose} className="ml-auto text-sm hover:text-[var(--color-accent)]">{t("common.cancel")}</button>
          <button type="submit" disabled={!canApply} className="rounded-lg px-3 py-2 text-sm font-medium bg-[var(--color-accent)] text-[var(--color-on-accent)] disabled:opacity-40">{t("speech.deliveryApply")}</button>
        </div>
      </form>
    </div>
  );
}
