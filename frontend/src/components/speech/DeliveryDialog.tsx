import type { VoiceEntry } from "../../lib/api";
import { reviewedReferenceCard } from "../../lib/performance/referenceReview";
import { useCallback, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AudioLines, X } from "lucide-react";
import { named } from "../../lib/a11y";
import { useEscapeLayer } from "../../lib/escape";
import { useEngines } from "../../lib/engines";
import { ipaSelectedRange, type IpaTrial } from "../../lib/ipaAnnotations";
import PinyinReceipt from "./PinyinReceipt";
import type { Block } from "../../lib/speech";
import { useActing, useMeasuredActingStyle, type AuditionPair, type BeginEditorWrite } from "../../lib/performance/editor";
import type { ProposalDestination } from "../../lib/performance/proposals";
import ReadingEditor from "../performance/ReadingEditor";
import LineReviewEditor from "../performance/LineReviewEditor";
import StyleEditor from "../performance/StyleEditor";
import type { SavedRoleManners } from "../../lib/performance/roleStyles";
import type { StyleRevision } from "../../lib/performance/types";
import StressAudition, {type StressAuditionScope} from "./StressAudition";
import BlockVoiceFx from "./BlockVoiceFx";
import IpaAnnotationsPanel, { type IpaEditorScope } from "./IpaAnnotationsPanel";
import TagPalette from "./TagPalette";
import { blockInputText } from "./blockRows";

const field = "w-full rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] p-2 text-sm focus:border-[var(--color-accent)]";
const suggestions = ["calm", "tense", "warm", "low", "bright", "rough"] as const;

export default function DeliveryDialog({ initialActingPane, actingLeaseNotice, proposal, roleManners, pid, onCompare, block, engine, voice, voiceEntry, continuation, number, onApply, onClose, ipaScope, pinyinScope, onIpaTrial, returnFocus }: {
  initialActingPane?: "style" | "line";
  actingLeaseNotice?: ReactNode;
  roleManners?: readonly SavedRoleManners[];
  proposal?: Extract<ProposalDestination, {pane:"delivery"}>;
  pid: string; onCompare: (take: number, pair?: AuditionPair) => void;
  block?: Block; engine: string; voice: string | null; voiceEntry?: VoiceEntry; continuation?: boolean; number: number;
  pinyinScope?: StressAuditionScope; ipaScope?: IpaEditorScope; onIpaTrial?: (trial:IpaTrial)=>void; returnFocus?: HTMLElement | null;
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
  const [hanAt, setHanAt] = useState<number>();
  const selectHan = (el: HTMLTextAreaElement) => {
    if (!pinyinScope) return;
    const selected = ipaSelectedRange(block?.text ?? "",el.value,el.selectionStart,el.selectionEnd);
    setHanAt(selected && /^\p{Script=Han}$/u.test(selected.source) ? selected.start : undefined);
  };
  const handoffReady = useRef(false);
  const ipaDraftOpen = useRef(false);
  const [ipaDraft, setIpaDraft] = useState(false);
  const noteDraft = useCallback((open:boolean)=>{
    ipaDraftOpen.current = open;
    setIpaDraft(open);
  },[]);
  const dialog = useRef<HTMLFormElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const readyToWrite = useRef(false);
  const writeOwner = useRef<"ipa" | "acting" | undefined>(undefined);
  const [writer,setWriter] = useState<typeof writeOwner.current>();
  const begin = useCallback((owner:"ipa" | "acting") => {
    if (!dialog.current || writeOwner.current ||
        (owner === "acting" && (ipaDraftOpen.current || !readyToWrite.current))) return;
    writeOwner.current=owner;
    setWriter(owner);
    return () => { writeOwner.current=undefined; setWriter(undefined); };
  },[]);
  const beginIpaWrite:BeginEditorWrite = useCallback(()=>begin("ipa"),[begin]);
  const beginActingWrite:BeginEditorWrite = useCallback(()=>begin("acting"),[begin]);
  const canLeaveForActing = () => !!dialog.current && !ipaDraftOpen.current && writeOwner.current !== "ipa";
  const compareFromActing = (take:number, pair?:AuditionPair) => {
    if (!canLeaveForActing()) return;
    if (pair === undefined) onCompare(take);
    else onCompare(take,pair);
  };
  useLayoutEffect(() => {
    const form=dialog.current, opener=returnFocus ?? document.activeElement;
    input.current?.setSelectionRange(0,0);
    const first=input.current?.matches(":disabled") ? close.current : input.current;
    first?.focus({preventScroll:true});
    return ()=>queueMicrotask(()=>{
      // Wait for the dialog (and any last focused input) to leave the DOM. A handoff may already have
      // focused a new panel in the same commit; do not take that focus back.
      const active=document.activeElement;
      if (!form?.isConnected && opener instanceof HTMLElement && opener.isConnected &&
          (!active?.isConnected || active === document.body)) opener.focus({preventScroll:true});
    });
  }, [returnFocus]);
  const caps = useEngines()?.find((e) => e.id === start.engine);
  const presetOnly = caps?.direction_presets_only && start.voice !== null && !caps.presets.some((p) => p.id === start.voice);
  const allowsDirection = caps?.direction && !presetOnly;
  const referenceCard = scope?.referenceReviewEnabled && scope.source === "library" && !continuation &&
    !block?.own_ref && !block?.match_previous && voiceEntry?.name === voice
    ? reviewedReferenceCard(voiceEntry,caps) : undefined;
  const changed = !block || !start.block || block.id !== start.block.id || engine !== start.engine || voice !== start.voice ||
    block.text !== start.block.text || block.direction !== start.block.direction || block.fx !== start.block.fx;
  // Use the same newline semantics as the DOM field. The IPA anchor itself still uses the literal saved text.
  const textDirty = blockInputText(text) !== blockInputText(start.block?.text ?? "");
  const patch: Partial<Pick<Block, "text" | "direction" | "fx">> = {};
  if (textDirty) patch.text = text;
  if (direction !== start.block?.direction && allowsDirection) patch.direction = direction;
  if (fx !== (start.block?.fx ?? "")) patch.fx = fx;
  const protectedBlock = !!scope?.protectedBlock || block?.review === "approved" || block?.approved_take != null;
  const dirty = Object.keys(patch).length > 0;
  const canApply = !protectedBlock && !changed && text.trim().length > 0 && dirty && !ipaDraft && !writer;
  useLayoutEffect(()=>{
    readyToWrite.current=!dirty && !changed;
    handoffReady.current=readyToWrite.current && !protectedBlock;
  });
  const changedDeliveryDraft=()=>{handoffReady.current=false;readyToWrite.current=false;};
  const updateText=(value:string)=>{if(writeOwner.current === "acting") return;if(value!==text) changedDeliveryDraft();setText(value);};
  const updateDirection=(value:string)=>{if(writeOwner.current === "acting") return;if(value!==direction) changedDeliveryDraft();setDirection(value);};
  const updateFx=(value:string)=>{if(writeOwner.current === "acting") return;if(value!==fx) changedDeliveryDraft();setFx(value);};
  // Temporarily editing this field suspends the IPA tools without dropping their local work. The DOM check also
  // closes the window before React has processed an input event. Only the exact acknowledged source can be used.
  const actingWriting = writer === "acting";
  const actingWriteBlocked = ipaDraft || !!writer;
  const ipaSuspended = changed || textDirty || (actingWriting && !protectedBlock);
  const ipaFault = changed ? "ipaLayer.stale" : textDirty ? "ipaLayer.deliveryDraft" : protectedBlock ? "ipaLayer.deliveryReadOnly" :
    actingWriting ? "ipaLayer.deliveryOtherBusy" : undefined;
  useEscapeLayer(onClose);
  return (
    <div className="fixed inset-0 z-[80] grid place-items-center glass-scrim anim-fade">
      <form ref={dialog} role="dialog" aria-modal="true" aria-labelledby="delivery-heading" className="glass-panel anim-pop flex flex-col w-[min(94vw,680px)] max-h-[92vh] rounded-xl shadow-xl"
        onSubmit={(e) => { e.preventDefault(); if (canApply && !ipaDraftOpen.current && !writeOwner.current) onApply(patch); }}>
        <div className="flex items-center gap-2 px-5 py-3 border-b border-[var(--color-border)]">
          <AudioLines size={18} className="text-[var(--color-accent)]" />
          <h2 id="delivery-heading" className="font-semibold">{t("speech.deliveryTitle", { n: index })}</h2>
          <span className="ml-auto text-xs text-[var(--color-muted)]">{caps?.name ?? start.engine}</span>
          <button ref={close} type="button" onClick={onClose} className="p-1.5 rounded-md hover:bg-[var(--color-surface-2)]" {...named(t("a11y.close"))}><X size={16} /></button>
        </div>
        <div className="overflow-y-auto px-5 py-4 space-y-4 text-xs">
          {actingLeaseNotice}
          <fieldset className="space-y-1.5" disabled={actingWriting || (protectedBlock && !pinyinScope)}>
            <label className="font-medium" htmlFor="delivery-words">{t("speech.blockText", { n: index })}</label>
            <textarea id="delivery-words" ref={input} rows={3} onSelect={e=>selectHan(e.currentTarget)} onMouseUp={e=>selectHan(e.currentTarget)} onKeyUp={e=>selectHan(e.currentTarget)} readOnly={protectedBlock} onChange={(e) => { if (!protectedBlock) updateText(e.target.value); }}
              value={text} className={`${field} resize-y`} />
            <p className="text-[var(--color-muted)]">{t("speech.deliverySelection")}</p>
          </fieldset>
          {pinyinScope && block && <section className="rounded-md border border-[var(--color-border)] p-2 space-y-1" aria-label={t("pinyinTrial.title")}>
            <h3 className="font-medium">{t("pinyinTrial.title")}</h3>
            {dirty || changed || !!writer ? <p role="status">{t("pinyinTrial.dirty")}</p> :
              <div onKeyDown={e=>{if(e.key==="Enter" && !e.nativeEvent.isComposing && e.target instanceof HTMLInputElement) e.preventDefault();}}>
                {block.active != null && block.takes.some(take=>take.n===block.active && take.source==="pinyin_audition") &&
                  <PinyinReceipt key={JSON.stringify([pid,block.id,block.active,pinyinScope.revision])} pid={pid} bid={block.id}
                    file={block.takes.find(take=>take.n===block.active)!.file} scope={pinyinScope} />}
                <StressAudition pid={pid} bid={block.id} text={block.text} scope={pinyinScope}
                  engine={engine} mandarin selectedHan={hanAt} />
              </div>}
          </section>}
          {ipaScope && block && <section className="rounded-md border border-[var(--color-border)] p-2 space-y-1" aria-label={t("ipaLayer.title")}>
            <h3 className="font-medium">{t("ipaLayer.title")}</h3>
            {ipaFault && <p role="status" className="text-[var(--color-warn)]">{t(ipaFault,{apply:t("speech.deliveryApply")})}</p>}
            <div onKeyDown={e=>{
              // An IPA field is not a submit control for the outer delivery draft.
              if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target instanceof HTMLInputElement && e.target.type === "text") e.preventDefault();
            }}>
              <IpaAnnotationsPanel pid={pid} bid={block.id} source={block.text} engine={engine} input={input} activeTake={block.active}
                suspended={ipaSuspended} readOnly={protectedBlock} onDraftChange={noteDraft} beginWrite={beginIpaWrite}
                trialBlocked={dirty} openTrial={!protectedBlock && onIpaTrial ? trial=>{
                  // A new delivery or IPA draft while this preparation was loading must not be discarded.
                  if (dialog.current?.isConnected && handoffReady.current && !ipaDraftOpen.current && !writeOwner.current && ipaScope.isCurrent()) onIpaTrial(trial);
                } : undefined}
                scope={{...ipaScope,isCurrent:()=>{
                  const value=input.current?.value;
                  return (protectedBlock || writeOwner.current !== "acting") && ipaScope.isCurrent() &&
                    (value === undefined || blockInputText(value) === blockInputText(block.text));
                }}} />
            </div>
          </section>}
          <fieldset className="space-y-4" disabled={protectedBlock || actingWriting}>
          <div className="space-y-2">
            <label htmlFor="delivery-cue" className="font-medium">{t("speech.deliveryTone")}</label>
            <input id="delivery-cue" value={direction} disabled={!allowsDirection} className={`${field} disabled:opacity-60`}
              placeholder={t("speech.directionHint")} onChange={(e) => updateDirection(e.target.value)} />
            {allowsDirection ? (
              <div className="flex flex-wrap gap-1.5">
                {suggestions.map((key) => {
                  const cue = t(`speech.deliveryCues.${key}`);
                  return <button key={key} type="button" disabled={direction.includes(cue)} className="px-2 py-1 rounded-md border border-[var(--color-border)] hover:border-[var(--color-accent)] disabled:opacity-50"
                    onClick={() => updateDirection([direction.trim().replace(/[.,!?。！？，]+$/u, ""), cue].filter(Boolean).join(", "))}>{cue}</button>;
                })}
              </div>
            ) : caps && <p className="text-[var(--color-warn)]">{t(presetOnly ? "speech.directionPresetsOnly" : "speech.directionIgnored", { engine: caps.name })}</p>}
          </div>
          <div className="rounded-lg bg-[var(--color-surface-2)] p-3 space-y-2">
            <h3 className="font-medium">{t("speech.tagsTitle")}</h3>
            <TagPalette engine={start.engine} input={input} onChange={updateText} />
          </div>
          <BlockVoiceFx value={fx} onChange={updateFx} />
          <p className="text-[var(--color-muted)]">{t("hint.voiceFx")}</p>
          </fieldset>
          {/* Keep other panes mounted and leave playback/capture stop available. Only writes and handoffs wait. */}
          {scope && block && !changed && !dirty &&
            <StyleEditor measuredStyle={timingStyle} startOpen={!!timingStyle || (proposal?.section ?? initialActingPane) === "style"} initialGoal={proposal?.section === "style" ? proposal.goal : undefined} referenceCard={referenceCard} roleManners={roleManners} key={scope.key} pid={pid} scope={scope} block={block} input={input} beginWrite={beginActingWrite} writeBlocked={actingWriteBlocked}
              onSaved={()=>{if(canLeaveForActing()) onClose();}} onCompare={compareFromActing} />}
          {block && <ReadingEditor focusOpen={proposal?.section === "reading"} beginWrite={beginActingWrite} writeBlocked={actingWriteBlocked} action={!changed && !dirty && block.review !== "approved" && !scope?.protectedBlock ? scope?.reading : undefined} />}
          {(scope?.line || scope?.openLine) && block && !changed && !dirty &&
            <LineReviewEditor startOpen={(proposal?.section ?? initialActingPane) === "line"} initialProfile={proposal?.section === "line" ? proposal.profile : undefined} key={scope.key + ":line-review"} pid={pid} block={block} scope={scope} beginWrite={beginActingWrite} writeBlocked={actingWriteBlocked}
              onCompare={compareFromActing} onMeasuredStyle={style => setMeasuredDraft({scope: scope.key,style})} />}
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
