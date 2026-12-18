import ReviewedReferencePlayer from "./ReviewedReferencePlayer";
import Hint from "../Hint";
import { makeReferenceReview, type ReferenceCard, type ReferenceMode, type ReferenceWitness } from "../../lib/performance/referenceReview";
import { useActingHelp } from "../../lib/performance/actingHelp";
import { styleAxis, styleDetail, styleError } from "../../lib/performance/styleLabels";
import { ActingHelpNotes } from "./ActingHelp";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { useMeasuredActingStyle, type ActingScope, type AuditionPair, type BeginEditorWrite, type RhythmPauseResult, type RhythmPauseSuggestion, type StyleEdit, type StylePreview } from "../../lib/performance/editor";
import type { Source, StyleRevision } from "../../lib/performance/types";
import { fromSelection } from "../../lib/performance/ranges";
import { errorText } from "../../lib/voices";
import { actingError } from "../../lib/performance/errors";
import type { Block } from "../../lib/speech";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import SampleCapture from "./SampleCapture";
import RoleMannerCopy from "./RoleMannerCopy";
import type { SavedRoleManners } from "../../lib/performance/roleStyles";

const control = "rounded-md border border-[var(--color-border)] p-1.5 bg-[var(--color-surface)] disabled:opacity-50";
const revision = (s: StyleRevision) => s.id + "@" + s.rev;

export function ActingSource({ source, previous, masked, reason }: {
  source: Source; previous?: { block: string; take: number }; masked?: boolean; reason?: string;
}) {
  const { t } = useTranslation();
  return <div className="text-xs break-words">
    <p>{t(`styleEditor.${source}`)} {previous && <bdi>{previous.block} #{previous.take}</bdi>}</p>
    {masked && <p>{t("styleEditor.masked")}</p>}
    {reason && <p className="text-[var(--color-warn)]">{styleDetail(t, reason)}</p>}
  </div>;
}

type Props = {
  startOpen?: boolean; measuredStyle?: StyleRevision;
  initialGoal?: "role" | "paired_style";
  referenceCard?: ReferenceCard;
  roleManners?: readonly SavedRoleManners[];
  pid: string; block: Block; scope: ActingScope; input: RefObject<HTMLTextAreaElement | null>;
  onSaved: () => void; onCompare: (take: number, pair?: AuditionPair) => void; beginWrite?:BeginEditorWrite; writeBlocked?:boolean;
};

export default function StyleEditor(props: Props) {
  const help = useActingHelp("style");
  const { t } = useTranslation();
  const [open, setOpen] = useState(!!props.startOpen);
  const incoming = props.measuredStyle && revision(props.measuredStyle);
  const [seenIncoming, setSeenIncoming] = useState(incoming);
  if (seenIncoming !== incoming) {
    setSeenIncoming(incoming);
    if (incoming) setOpen(true);
  }
  return <section className="space-y-2 rounded-lg bg-[var(--color-surface-2)] p-3">
    <ActingHelpNotes help={help} visible={open ? undefined : "style"} />
    <button {...help.control("style")} type="button" aria-expanded={open} className={control} onClick={() => setOpen(!open)}>{t("styleEditor.title")}</button>
    {open && <Workspace key={JSON.stringify([props.pid,props.block.id,props.scope.key,props.scope.revision])} {...props} />}
  </section>;
}

function Workspace({ pid, block, scope, input, onSaved, onCompare, initialGoal, referenceCard, roleManners, measuredStyle, beginWrite, writeBlocked }: Props) {
  const help = useActingHelp("style", "source", "losses");
  const { t } = useTranslation();
  const b = scope.binding;
  const measuredProject = useMeasuredActingStyle(pid);
  // Delivery selects from the original. Even matching words/offsets cannot prove
  // a focus or pause was selected in the edition the server actually validates.
  const reading = b?.reading;
  const alternateReading = !!reading && (reading.requiresTranslation ||
    !reading.original?.digest || reading.original.digest !== reading.selected?.digest);
  const [edit, setEdit] = useState<StyleEdit>(() => measuredStyle ? {
    target: "block", mode: "explicit", styleRev: revision(measuredStyle), intensity: b?.intensity ?? 1,
    intent: b?.intent, focus: b?.focus, pauses: b?.pauses, unlink: false,
  } : initialGoal === "role" ? {
    target: "character", mode: "explicit", styleRev: scope.characterStyle ?? scope.effectiveStyle, unlink: false,
  } : { target: "block", mode: b?.mode ?? "inherit",
    styleRev: b?.styleRev, intensity: b?.intensity ?? 1, intent: b?.intent, focus: b?.focus, pauses: b?.pauses, unlink: false });
  const [capture, setCapture] = useState(false);
  const [sample, setSample] = useState(false);
  const [measured, setMeasured] = useState(measuredStyle);
  const [paired, setPaired] = useState(initialGoal === "paired_style");
  const [referenceMode, setReferenceMode] = useState<ReferenceMode>("auto");
  const [referenceHeard, setReferenceHeard] = useState(false);
  const [referenceConfirmed, confirmReference] = useState(false);
  const [proofAudio, setProofAudio] = useState<{key:string;mode:ReferenceMode;voice:ReferenceWitness;url:string}>();
  const proofURL = useRef<string | undefined>(undefined);
  const [preview, setPreview] = useState<StylePreview>();
  const [rhythm, setRhythm] = useState<{ key: string; result: RhythmPauseResult }>();
  const [rhythmGeneration, setRhythmGeneration] = useState(0);
  const [trial, setTrial] = useState<RhythmPauseSuggestion>();
  const [accepted, setAccepted] = useState(false);
  const [confirmedRussianIntent, confirmRussianIntent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [ms, setMs] = useState(300);
  const active = useRef<AbortController | null>(null);
  const activeTrial = useRef<AbortController | null>(null);
  const activeReference = useRef<string | undefined>(undefined);
  const incoming = measuredStyle && revision(measuredStyle);
  const [seenIncoming, setSeenIncoming] = useState(incoming);
  if (seenIncoming !== incoming) {
    setSeenIncoming(incoming);
    setPreview(undefined);
    setRhythm(undefined);
    setTrial(undefined);
    setAccepted(false);
    confirmReference(false);
    confirmRussianIntent(false);
    setBusy(false);
    setError("");
    if (measuredStyle) {
      setMeasured(measuredStyle);
      // A measured profile is a block edit; transfer must not reset the
      // existing block's authored wording, focus, pauses or intensity.
      setEdit(old => ({ ...old, target:"block", mode:"explicit", styleRev:incoming, axesOff:undefined,
        ...(old.target === "character" ? { mood:undefined } : {}) }));
    } else if (measured && revision(measured) === seenIncoming) {
      setMeasured(undefined);
      setEdit(old => old.styleRev === seenIncoming ? { ...old, styleRev:undefined, mode:"inherit", axesOff:undefined } : old);
    }
  }
  useLayoutEffect(() => () => {
    active.current?.abort();
    active.current = null;
  }, [incoming]);
  useLayoutEffect(() => () => {
    active.current?.abort(); active.current = null;
    if (proofURL.current) URL.revokeObjectURL(proofURL.current);
    proofURL.current = undefined;
  }, []);
  const drafts = [measured,measuredProject?.style].filter((s): s is StyleRevision => !!s);
  const styles = Array.from(new Map([...scope.styles, ...drafts]
    .filter(s => s.purpose === "style").map(s => [revision(s),s])).values());
  const selected = styles.find(s => revision(s) === edit.styleRev);
  const character = edit.target === "character";
  const resettingRole = character && edit.mode === "inherit";
  const emptyRoleReset = resettingRole && !edit.mood?.trim() && !scope.characterStyle;
  const plan = preview?.plan;
  const manual = plan && "manual" in plan ? plan : undefined;
  const rendered = plan && !("manual" in plan) ? plan : undefined;
  const languages = rendered?.snapshot.languagePlan;
  const showInstructionConfirmation = !character && edit.mode !== "off" && !!edit.intent?.trim() && (edit.intensity ?? 1) > 0;
  const eligibleReference = referenceCard && scope.reviewReference && !paired && !character && edit.mode !== "off" &&
    !capture && !(confirmedRussianIntent && showInstructionConfirmation) ? referenceCard : undefined;
  const referenceKey = eligibleReference && JSON.stringify([eligibleReference.voice.name, eligibleReference.revision,
    eligibleReference.voice.card.lang, eligibleReference.voice.card.consent, eligibleReference.transcript]);
  const [priorReference, setPriorReference] = useState(referenceKey);
  if (priorReference !== referenceKey) {
    setPriorReference(referenceKey);
    setTrial(undefined);
    setRhythm(undefined);
    setPreview(undefined);
    setAccepted(false);
    if (referenceMode !== "auto") {
      setBusy(false); setPreview(undefined); setAccepted(false);
      setReferenceMode("auto"); setReferenceHeard(false); confirmReference(false); setProofAudio(undefined);
    }
  }
  useLayoutEffect(() => {
    if (activeReference.current && activeReference.current !== referenceKey) {
      active.current?.abort(); active.current = null; activeReference.current = undefined;
    }
  }, [referenceKey]);
  useEffect(() => {
    const url = proofAudio?.url;
    return () => {
      if (url) URL.revokeObjectURL(url);
      if (proofURL.current === url) proofURL.current = undefined;
    };
  }, [proofAudio?.url]);
  const explicitReference = referenceMode !== "auto";
  const witness = proofAudio && proofAudio.key === referenceKey && proofAudio.mode === referenceMode ? proofAudio : undefined;
  const canPreviewReference = !explicitReference || (!!eligibleReference && !!witness && referenceHeard && referenceConfirmed &&
    (referenceMode !== "in_context" || !!eligibleReference.transcript));
  const personAudition = !!trial || explicitReference || (scope.personOnly && paired) || (confirmedRussianIntent && !!languages?.directionLang);
  const canProceed = (!plan?.losses.length || accepted) && !rendered?.snapshot.transition.unavailable;
  const rhythmKey = JSON.stringify([scope.key, edit.styleRev, edit.intensity ?? 1, edit.axesOff ?? [], rhythmGeneration]);
  const rhythmEnabled = (edit.intensity ?? 1) === 1 && !edit.axesOff?.some(axis => axis.startsWith("rhythm_"));
  const currentRhythm = rhythmEnabled && rhythm?.key === rhythmKey ? rhythm.result : undefined;
  const trialCurrent = !trial || (!paired && !explicitReference && !character && !alternateReading && !edit.pauses?.length &&
    !showInstructionConfirmation && currentRhythm?.status==="ready" && currentRhythm.suggestions.some(p => p.trial===trial.trial));
  const change = (patch: Partial<StyleEdit>) => {
    setPreview(undefined);
    setTrial(undefined);
    if (["styleRev","mode","target","axesOff","intensity"].some(key => Object.hasOwn(patch,key))) {
      setRhythmGeneration(n => n + 1);
      setRhythm(undefined);
    }
    setAccepted(false);
    setError("");
    confirmRussianIntent(false);
    confirmReference(false);
    setEdit({ ...edit, ...patch, ...(Object.hasOwn(patch, "styleRev") && patch.styleRev !== edit.styleRev ? { axesOff: undefined } : {}) });
  };
  const mark = (pause: boolean) => {
    if (alternateReading) return;
    const el = input.current;
    if (!el || el.value !== block.text) { setError(t("speech.deliveryChanged")); return; }
    try {
      const f = fromSelection(el.value, el.selectionStart, el.selectionEnd);
      if (pause) change({ pauses: [...edit.pauses ?? [], { after: f.to, ms }] });
      else change({ focus: [...edit.focus ?? [], f] });
    } catch { setError(t("styleEditor.selection")); }
  };
  async function loadRhythm() {
    if (!rhythmEnabled || !scope.proposeRhythmPauses || !edit.styleRev || active.current || alternateReading || character || edit.mode === "off") return;
    const styleRev = edit.styleRev;
    const op = new AbortController();
    active.current = op;
    setTrial(undefined); setPreview(undefined);
    setBusy(true); setError(""); setRhythm(undefined);
    try {
      const result = await scope.proposeRhythmPauses(styleRev,op.signal);
      if (!op.signal.aborted) setRhythm({key:rhythmKey,result});
    } catch (e) {
      if (!op.signal.aborted) setError(errorText(e));
    } finally {
      if (active.current === op) { active.current = null; if (!op.signal.aborted) setBusy(false); }
    }
  }

  async function loadReference() {
    if (!scope.reviewReference || !eligibleReference || !referenceKey || referenceMode === "auto" || active.current) return;
    const op = new AbortController();
    active.current = op;
    activeReference.current = referenceKey;
    setBusy(true); setError(""); setProofAudio(undefined);
    setReferenceHeard(false); confirmReference(false); setPreview(undefined); setAccepted(false);
    try {
      const current = await scope.reviewReference(referenceMode,{
        voice:eligibleReference.voice.name,audioRevision:eligibleReference.revision,
        language:eligibleReference.voice.card.lang,transcript:referenceMode === "in_context" ? eligibleReference.transcript : undefined,
      },op.signal);
      op.signal.throwIfAborted();
      if (current.voice !== eligibleReference.voice.name || current.audioRevision !== eligibleReference.revision ||
        current.language !== eligibleReference.voice.card.lang ||
        (referenceMode === "in_context" && current.transcript !== eligibleReference.transcript)) throw new Error(t("speech.deliveryChanged"));
      const url = URL.createObjectURL(current.audio);
      proofURL.current = url;
      setProofAudio({key:referenceKey,mode:referenceMode,voice:current,url});
    } catch (e) {
      if (!op.signal.aborted) setError(errorText(e));
    } finally {
      if (active.current === op) { active.current = null; activeReference.current = undefined; setBusy(false); }
    }
  }
  async function run(action: "analyze" | "preview" | "apply" | "audition") {
    if (active.current || (action === "preview" && (!canPreviewReference || emptyRoleReset || !trialCurrent || (!!trial && !!preview)))) return;
    const mutating=action !== "preview";
    const release=mutating ? beginWrite?.() : undefined;
    if (mutating && beginWrite && !release) return;
    const op = new AbortController();
    active.current = op;
    activeReference.current = explicitReference ? referenceKey : undefined;
    activeTrial.current=trial && (action==="preview" || action==="audition") ? op : null;
    setBusy(true);
    setError("");
    try {
      if (action === "analyze") {
        measuredProject?.set?.();
        const s = await scope.analyze(op.signal);
        if (op.signal.aborted) return;
        if (s.purpose !== "style" || !Object.values(s.features).some(f => f.origin === "measured")) {
          throw new Error(t("styleEditor.noAnalysis"));
        }
        setSample(false);
        setMeasured(s);
        change({ mode: "explicit", styleRev: revision(s) });
      } else if (action === "preview") {
        setPreview(undefined);
        setAccepted(false);
        const reference = explicitReference && witness
          ? await makeReferenceReview(referenceMode,witness.voice) : undefined;
        op.signal.throwIfAborted();
        const result = trial ? await scope.preview(edit,op.signal,undefined,undefined,undefined,trial)
          : reference ? await scope.preview(edit,op.signal,undefined,undefined,reference)
          : confirmedRussianIntent && showInstructionConfirmation
          ? await scope.preview(edit, op.signal, paired ? true : undefined, "ru")
          : paired ? await scope.preview(edit, op.signal, true) : await scope.preview(edit, op.signal);
        if (op.signal.aborted) return;
        if ("manual" in result.plan) {
          const p = result.plan;
          if (p.manual !== true || !p.id || p.projectId !== pid || p.blockId !== block.id || p.revision !== scope.revision || result.canAudition) {
            throw new Error(t("speech.deliveryChanged"));
          }
          setPreview(result);
          return;
        }
        const { snapshot, route } = result.plan;
        if (route !== "tts_style" || snapshot.projectId !== pid || snapshot.blockId !== block.id ||
          snapshot.revision !== scope.revision || result.plan.sample?.purpose === "line" || result.plan.conversion ||
          (edit.unlink && snapshot.transition.source === "match_previous")) throw new Error(t("speech.deliveryChanged"));
        setPreview(result);
      } else if (plan && canProceed && !preview?.blocked.length) {
        if (action === "apply" && preview?.canApply && !explicitReference && !trial && !rendered?.provenance?.style_quiet_request) {
          await scope.apply(plan.id, plan.losses, op.signal);
          if (!op.signal.aborted) onSaved();
        } else if (action === "audition" && preview?.canAudition) {
          const result = await scope.audition(plan.id, plan.losses, op.signal);
          const n = typeof result === "number" ? result : result.candidate;
          if (op.signal.aborted) return;
          if (!Number.isSafeInteger(n) || n < 1 || n === block.active || n === block.approved_take) throw new Error(t("speech.deliveryChanged"));
          if (paired && typeof result === "number") throw new Error(t("speech.deliveryChanged"));
          if (typeof result === "number") onCompare(n);
          else onCompare(n, result);
        }
      }
    } catch (e) {
      if (!op.signal.aborted) {
        if (action === "preview" && explicitReference) { setReferenceHeard(false); confirmReference(false); setProofAudio(undefined); }
        if (trial && (action==="preview" || action==="audition")) {
          setTrial(undefined);setRhythm(undefined);setAccepted(false);
          setPreview(undefined);setError(errorText(e)+" "+t("actingRhythmProposal.tryAgain"));
        } else {setPreview(undefined); setError(errorText(e));}
      }
    } finally {
      release?.();
      if (activeTrial.current===op) activeTrial.current=null;
      if (active.current === op) {
        if (op.signal.aborted && trial && (action==="preview" || action==="audition")) {
          setTrial(undefined);setRhythm(undefined);setAccepted(false);setPreview(undefined);setError(t("actingRhythmProposal.tryAgain"));
        }
        active.current = null; activeReference.current = undefined; setBusy(false);
      }
    }
  }

  return <>
    <ActingHelpNotes help={help} visible="style" />
    <p>{block.speaker} · {scope.effectiveStyle ?? t("styleEditor.off")}</p>
    <ActingSource source={scope.source} previous={scope.previous} masked={!!block.match_previous && !!block.own_ref?.file} reason={scope.unavailable} />
    {scope.capture && <button {...help.control("style")} type="button" className={control} disabled={busy} onClick={() => {
      change({}); setCapture(!capture);
    }}>{capture ? t("common.cancel") : t("actingCapture.style")}</button>}
    {capture && scope.capture && <SampleCapture personOnly={scope.personOnly} driver={scope.capture} scopeKey={scope.key} beginWrite={beginWrite} writeBlocked={writeBlocked}
      take={block.active ? { block: block.id, take: block.active } : undefined}
      onConfirmed={() => { measuredProject?.set?.(); setSample(true); setCapture(false); }} />}
    <fieldset disabled={busy || capture} className="grid gap-2">
      {sample && <button {...help.control("style")} type="button" className={control} disabled={writeBlocked} onClick={() => void run("analyze")}>{t("styleEditor.analyze")}</button>}
      <label><input {...help.control("style")} type="checkbox" checked={character} onChange={e => {
        if (e.target.checked) change({ target: "character", mode: "explicit", styleRev: selected ? edit.styleRev : scope.characterStyle ?? scope.effectiveStyle,
          intensity: undefined, intent: undefined, focus: undefined, pauses: undefined, addressee: undefined, unlink: false });
        else change({ target: "block", mode: b?.mode ?? "inherit", styleRev: b?.styleRev,
          mood: undefined, intensity: b?.intensity ?? 1, intent: b?.intent, focus: b?.focus, pauses: b?.pauses });
      }} /> {t("styleEditor.character")} · {block.speaker} ({scope.characterStyle ?? t("styleEditor.off")})</label>
      {character ? <>
        <label>{t("styleEditor.mood")} <input {...help.control("style")} className={control} value={edit.mood ?? ""} onChange={e => change({ mood: e.target.value || undefined })} /></label>
        <label>{t("styleEditor.roleAction")} <select {...help.control("style")} className={control} value={edit.mode} onChange={e => {
          const reset = e.target.value === "inherit";
          change({ mode: reset ? "inherit" : "explicit", styleRev: reset ? undefined : scope.characterStyle ?? scope.effectiveStyle, axesOff: undefined });
        }}>
          <option value="explicit">{t("styleEditor.explicit")}</option>
          <option value="inherit">{t("styleEditor.clearRoleStyle")}</option>
        </select></label>
        {resettingRole && <p className="text-xs">{t("styleEditor.roleResetHint")}</p>}
        {roleManners && !scope.protectedBlock && block.review !== "approved" && block.approved_take == null && block.pinned == null && !block.hidden &&
          <RoleMannerCopy roles={roleManners} speaker={block.speaker} styles={scope.styles} control={control}
            onChoose={styleRev => change({ mode: "explicit", styleRev, axesOff: undefined })} />}
      </>
        : <select {...help.control("style")} aria-label={t("styleEditor.title")} className={control} value={edit.mode} onChange={e => {
          const mode = e.target.value as StyleEdit["mode"];
          change({ mode, styleRev: mode === "explicit" ? scope.effectiveStyle : undefined });
        }}>
          {(["inherit", "explicit", "off"] as const).map(m => <option key={m} value={m}>{t(`styleEditor.${m}`)}</option>)}
        </select>}
      {edit.mode === "explicit" && <select {...help.control("style")} className={control} aria-label={t("styleEditor.explicit")} value={edit.styleRev ?? ""}
        onChange={e => change({ styleRev: e.target.value || undefined })}>
        <option value="">—</option>
        {styles.map(s => <option key={revision(s)} value={revision(s)}>{s.name} · {revision(s)} · {s.sampleLang}</option>)}
      </select>}
      {selected && Object.entries(selected.features).map(([axis,f]) =>
        <label key={axis}><input {...help.control("style")} type="checkbox" checked={!edit.axesOff?.includes(axis)} onChange={e => change({
          axesOff: e.target.checked ? edit.axesOff?.filter(other => other !== axis) : [...edit.axesOff ?? [], axis],
        })} /> {styleAxis(t, axis)}: {f.low}…{f.high} · {t("styleEditor.confidence")} {Math.round(f.confidence * 100)}%
          {!!f.observations.length && ` · ${t("styleEditor.observations", { count: f.observations.length })}`}</label>)}
      {!character && <>
        {edit.mode !== "off" && <label>{t("styleEditor.intensity")} {edit.intensity}
          <input {...help.control("style")} type="range" min="0" max="1" step="0.05" value={edit.intensity} onChange={e => change({ intensity: e.target.valueAsNumber })} /></label>}
        <label>{t("styleEditor.intent")} <input {...help.control("style")} className={control} value={edit.intent ?? ""} onChange={e => change({ intent: e.target.value || undefined })} /></label>
        {showInstructionConfirmation && <label>
          <input {...help.control("style")} {...PERSON_ONLY} type="checkbox" checked={confirmedRussianIntent} onChange={e => {
            if (!byPerson(e)) return;
            setPreview(undefined);
            setAccepted(false);
            setError("");
            confirmRussianIntent(e.target.checked);
          }} /> {t("styleEditor.confirmRussianIntent")}
        </label>}
        <p className="text-xs">{t("styleEditor.sceneAddresseeHint")}</p>
        {alternateReading && <p className="text-xs text-[var(--color-warn)]">{t("styleEditor.alternateReadingAnchors")}</p>}
        <div className="flex gap-2 flex-wrap">
          <button {...help.control("style")} type="button" className={control} disabled={alternateReading} onClick={() => mark(false)}>{t("styleEditor.focus")}</button>
          <label>{t("styleEditor.pause")} <input {...help.control("style")} type="number" className={control} min={1} max={10000} value={ms}
            disabled={alternateReading} onChange={e => setMs(Number(e.target.value))} /></label>
          <button {...help.control("style")} type="button" className={control} disabled={alternateReading || !Number.isInteger(ms) || ms < 1 || ms > 10000} onClick={() => mark(true)}>{t("styleEditor.after")}</button>
        </div>
        {!alternateReading && scope.proposeRhythmPauses && selected && ["acting-relative-rhythm-v1","acting-relative-rhythm-v2"].includes(selected.analyzerVersion) && <section className="space-y-1 rounded border p-2">
          <p>{t("actingRhythmProposal.hint")}</p>
          <p>{t("actingRhythmProposal.controlHint")}</p>
          <button {...help.control("style")} {...PERSON_ONLY} type="button" className={control} disabled={!rhythmEnabled} onClick={e => { if (byPerson(e)) void loadRhythm(); }}>
            {t("actingRhythmProposal.suggest")}
          </button>
          {currentRhythm?.status === "unavailable" && <p role="status">{t(`actingRhythmProposal.${currentRhythm.reason}`)}</p>}
          {currentRhythm?.status === "ready" && currentRhythm.trialReason && <p role="status">{t(`actingErrors.${currentRhythm.trialReason}`)}</p>}
          {currentRhythm?.status === "ready" && currentRhythm.suggestions.map(p => {
            const text = Array.from(block.text);
            if (p.after >= text.length) return null;
            const detail = t("actingRhythmProposal.row",{text: text.slice(Math.max(0,p.after - 18),p.after).join(""),ms:p.ms,base:Math.round(p.baselineMs)});
            return <div key={p.after} className="flex flex-wrap items-center gap-2">
              <span>{detail}</span>
              {p.trial && !paired && !explicitReference && !showInstructionConfirmation && !edit.focus?.length && !edit.axesOff?.length &&
                <button {...help.control("style")} {...PERSON_ONLY} type="button" className={control} disabled={!!edit.pauses?.length || trial?.trial===p.trial}
                  title={t("actingRhythmProposal.trialHint")} onClick={e => { if (byPerson(e) && !edit.pauses?.length) {
                    setPreview(undefined); setAccepted(false); setError(""); setTrial(p);
                  } }}>{t("actingRhythmProposal.trial")}</button>}
              <button {...help.control("style")} {...PERSON_ONLY} type="button" className={control} disabled={edit.pauses?.some(x => x.after === p.after)}
                onClick={e => { if (byPerson(e) && !edit.pauses?.some(x => x.after === p.after)) {
                  change({ pauses:[...edit.pauses ?? [],{after:p.after,ms:p.ms}].sort((a,b) => a.after - b.after) });
                } }}>{t("actingRhythmProposal.add")}</button>
            </div>;
          })}
          {trial && <p role="status">{t("actingRhythmProposal.trialHint")}</p>}
        </section>}
        {edit.focus?.map((f,i) => alternateReading
          ? <span key={i}>{f.expected} [{f.from}, {f.to})</span>
          : <button {...help.control("style")} type="button" key={i} className={control} onClick={() => change({ focus: edit.focus?.filter((_,j) => i !== j) })}>{f.expected} [{f.from}, {f.to}) ×</button>)}
        {edit.pauses?.map((p,i) => alternateReading
          ? <span key={i}>{p.after}: {p.ms}</span>
          : <button {...help.control("style")} type="button" key={i} className={control} onClick={() => change({ pauses: edit.pauses?.filter((_,j) => i !== j) })}>{p.after}: {p.ms} ×</button>)}
        {block.match_previous && <label><input {...help.control("source")} type="checkbox" checked={edit.unlink} onChange={e => change({ unlink: e.target.checked })} /> {t("styleEditor.unlink")}</label>}
      </>}
      <label><input {...help.control("style")} type="checkbox" checked={paired} onChange={e => { setPaired(e.target.checked); change({}); }} /> {t("actingPair.request")}</label>
      {eligibleReference && <section className="space-y-2 rounded border border-[var(--color-border)] p-2 text-xs">
        <label>{t("actingReference.mode")} <Hint text={t("actingReference.hint")} />
          <select {...help.control("style")} className={control} value={referenceMode} onChange={e => {
            const next = e.target.value;
            if (next !== "auto" && next !== "in_context" && next !== "x_vector_only") return;
            setTrial(undefined); setRhythm(undefined);
            setReferenceMode(next); setReferenceHeard(false); confirmReference(false); setPreview(undefined); setAccepted(false); setProofAudio(undefined);
          }}>
            <option value="auto">{t("actingReference.auto")}</option>
            {!!eligibleReference.transcript && <option value="in_context">{t("actingReference.context")}</option>}
            <option value="x_vector_only">{t("actingReference.vector")}</option>
          </select>
        </label>
        {explicitReference && <>
          {!witness && <button {...PERSON_ONLY} {...help.control("style")} type="button" className={control}
            onClick={e => { if (byPerson(e)) void loadReference(); }}>{t("actingReference.open")}</button>}
          {witness && <>
            <p>{eligibleReference.voice.card.display || witness.voice.voice} · {witness.voice.language}</p>
            <ReviewedReferencePlayer key={witness.url} url={witness.url} label={t("actingReference.whole")} onProgress={complete => {
              setReferenceHeard(complete); confirmReference(false); setPreview(undefined); setAccepted(false);
            }} />
            {referenceMode === "in_context" && <blockquote className="max-h-40 overflow-auto whitespace-pre-wrap">{witness.voice.transcript}</blockquote>}
            <label><input {...PERSON_ONLY} type="checkbox" checked={referenceConfirmed} disabled={!referenceHeard}
              onChange={e => { if (!byPerson(e)) return; confirmReference(e.target.checked);setPreview(undefined);setAccepted(false); }} />
              {t(referenceMode === "in_context" ? "actingReference.confirmContext" : "actingReference.confirmVector")}
            </label>
          </>}
        </>}
      </section>}
      <button {...help.control("style")} type="button" className={control} disabled={!canPreviewReference || emptyRoleReset || (!!trial && !!preview) || (edit.mode === "explicit" && (!selected || (!!edit.axesOff?.length && edit.axesOff.length === Object.keys(selected.features).length)))} {...(explicitReference || trial ? PERSON_ONLY : {})} onClick={e => { if ((!explicitReference && !trial) || byPerson(e)) void run("preview"); }}>{t("styleEditor.preview")}</button>
      {preview && plan && <>
        {manual && <p role="status">{t("styleEditor.manualPlan")} {manual.reason && (actingError(manual.reason) ?? styleDetail(t, manual.reason))}</p>}
        {rendered && languages && <>
        {paired && <>
          <p>{t("actingPair.maxRenders")}</p>
          {rendered.provenance?.style_pair_mode === "rank_only" && <p>{t("actingPair.rank_only")}</p>}
          {rendered.provenance?.style_pair_mode === "reused" && <p>{t("actingPair.reused")}</p>}
          {rendered.provenance?.style_pair_mode === "matched" && <p>{t("actingPair.matched")}</p>}
        </>}
        <p>{rendered.engine} · {rendered.voiceId} · {rendered.id}</p>
        <p>{t("styleEditor.languages")}: {languages.sourceLang.effective} → {languages.textLang.effective} → {languages.speechLang.effective}</p>
        {languages.sampleLang && <p>{t("actingCapture.language")}: {languages.sampleLang.effective}</p>}
        {languages.segments.map(s => <p key={s.from}>{s.expected}: {s.textLang.effective} → {s.speechLang.effective}</p>)}
        <ActingSource source={rendered.snapshot.transition.source} previous={rendered.snapshot.transition.previous}
          masked={rendered.snapshot.transition.source === "match_previous" && !!block.own_ref?.file} />
        {rendered.snapshot.transition.unavailable && <p role="alert">{styleDetail(t, rendered.snapshot.transition.unavailable)}</p>}
        </>}
        <p>{t("styleEditor.affected")}: {preview.affected.join(", ")}</p>
        {!!preview.affectedSceneIds?.length && <p>{t("styleEditor.affectedScenes")}: {preview.affectedSceneIds.join(", ")}</p>}
        {preview.axes.map((axis, i) => <p key={i}>{styleAxis(t, axis)}</p>)}
        {[...rendered?.commands ?? [], ...rendered?.constraints ?? [], ...plan.losses, ...preview.blocked]
          .map((item,i) => <p key={i}>{styleDetail(t, item, [...preview.affected, block.id])}</p>)}
        {plan.losses.length > 0 && <label><input {...help.control("losses")} type="checkbox" checked={accepted} onChange={e => setAccepted(e.target.checked)} /> {t("styleEditor.losses")}</label>}
        <button {...help.control("style")} type="button" className={control} {...(scope.personOnly ? PERSON_ONLY : {})} disabled={writeBlocked || !!trial || !!rendered?.provenance?.style_quiet_request || explicitReference || scope.protectedBlock || !canProceed || !preview.canApply || !!preview.blocked.length} onClick={e => { if (!scope.personOnly || byPerson(e)) void run("apply"); }}>{t("styleEditor.apply")}</button>
        <button {...help.control("style")} type="button" className={control} disabled={writeBlocked || !canProceed || !preview.canAudition || !!manual || !!preview.blocked.length} {...(personAudition ? PERSON_ONLY : {})} onClick={e => { if (!personAudition || byPerson(e)) void run("audition"); }}>{t("directorReview.newCandidate")}</button>
      </>}
    </fieldset>
    {busy && <button {...help.control("style")} type="button" className={control} onClick={() => {
      const wasTrial=!!active.current && active.current===activeTrial.current;
      active.current?.abort(); active.current=null;activeReference.current=undefined;activeTrial.current=null;
      setBusy(false); setPreview(undefined);
      if (wasTrial) {setTrial(undefined);setRhythm(undefined);setAccepted(false);setError(t("actingRhythmProposal.tryAgain"));}
    }}>{t("audioTools.cancel")}</button>}
    {error && <p role="alert">{styleError(t, error)}</p>}
  </>;
}
