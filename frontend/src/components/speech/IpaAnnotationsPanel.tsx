import { useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import {
  ipaApi, ipaFullBlock, ipaProviderAvailable, ipaSelectedRange, ipaSelectedWord, projectIpaMarks,
  type IpaAnchor, type IpaAnnotation, type IpaChange, type IpaChangeResult, type IpaDraft, type IpaPreview, type IpaProposalCapability, type IpaSnapshot, type IpaTrial,
} from "../../lib/ipaAnnotations";
import { DICTIONARY_CHANGED, MCP_PRIVATE, PROJECT_CHANGED, SETTINGS_CHANGED, VOICES_CHANGED, useChanged } from "../../lib/mcpBridge";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import type { ProjectSnapshotActivity } from "../../lib/useSpeechProject";
import { ApiError } from "../../lib/api";
import IpaReadingText from "./IpaReadingText";
import IpaSuggestions from "./IpaSuggestions";

export type IpaEditorScope = {
  revision?: number;
  activity: ProjectSnapshotActivity;
  isCurrent: () => boolean;
  refresh: () => void;
  receipt?: IpaChangeResult;
  commit: (request: () => Promise<IpaChangeResult>) => Promise<IpaChangeResult>;
};

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";

type Props = { pid: string; bid: string; source: string; engine: string; input: RefObject<HTMLTextAreaElement | null>;
  scope: IpaEditorScope; activeTake: number | null; openTrial?: (trial: IpaTrial) => void; auditionOnly?: boolean; trialBlocked?: boolean };
const errors = {
  stale:"ipaLayer.stale",
  change:"ipaLayer.changeFailed",
  read:"ipaLayer.readFailed",
  selection:"ipaLayer.selectWord",
  preview:"ipaLayer.previewFailed",
  trial:"ipaLayer.trialFailed",
} as const;
type Fault = (typeof errors)[keyof typeof errors];

/** Opened on demand. Cold rows use the existing project snapshot; no per-row probe in the book view. */
export default function IpaAnnotationsPanel({ pid, bid, source, engine, input, scope, activeTake, openTrial, auditionOnly = false, trialBlocked = false }: Props) {
  const { t } = useTranslation();
  const { revision, activity } = scope;
  const { busy } = useSyncExternalStore(activity.subscribe, activity.read, activity.read);
  const [epoch, setEpoch] = useState(0);
  const [latest, setLatest] = useState<number>();
  const [fault, setFault] = useState<Fault>();
  const [writing, setWriting] = useState(false);
  const write = useRef(false);
  const again = () => setEpoch(n => n + 1);
  useChanged(DICTIONARY_CHANGED, again);
  useChanged(SETTINGS_CHANGED, again);
  useChanged(VOICES_CHANGED, again);
  useChanged(PROJECT_CHANGED, n => {
    if (n.changed === "everything") { setLatest(undefined); again(); }
    else if (n.pid === pid && n.rev !== undefined) {
      const noticed = n.rev;
      setLatest(old => Math.max(old ?? noticed, noticed));
    }
  });
  const current = revision !== undefined && (latest === undefined || revision >= latest) && !busy && scope.isCurrent();
  const apply = async (change: IpaChange) => {
    if (revision === undefined || !current || !scope.isCurrent() || activity.isBusy() || write.current) return;
    write.current = true;
    setWriting(true);
    setFault(undefined);
    try {
      await scope.commit(() => ipaApi.change(pid, bid, revision, change));
      again();
    } catch (error) {
      setFault(error instanceof ApiError && error.code === "ipa_annotations_changed" ? errors.stale : errors.change);
      again();
    } finally {
      write.current = false;
      setWriting(false);
    }
  };
  const undo = current && scope.receipt?.revision === revision ? scope.receipt?.undo_token : undefined;
  const redo = current && scope.receipt?.revision === revision ? scope.receipt?.redo_token : undefined;
  return <div className="space-y-2 text-[11px]">
    {!auditionOnly && <p className="text-[var(--color-muted)]">{t("ipaLayer.hint")}</p>}
    {fault && <p role="alert" className="text-[var(--color-warn)]">{t(fault)}</p>}
    {writing && <p role="status">{t("ipaLayer.saving")}</p>}
    {!current && !writing && <p role="status">{t("ipaLayer.stale")}</p>}
    {!auditionOnly && <div className="flex flex-wrap gap-1">
      <button type="button" className={button} disabled={writing} onClick={() => { again(); scope.refresh(); }}>{t("ipaLayer.refresh")}</button>
      {undo && <button type="button" {...PERSON_ONLY} className={button} disabled={writing}
        onClick={e => { if (byPerson(e)) void apply({op: "undo", token: undo}); }}>{t("ipaLayer.undo")}</button>}
      {redo && <button type="button" {...PERSON_ONLY} className={button} disabled={writing}
        onClick={e => { if (byPerson(e)) void apply({op: "redo", token: redo}); }}>{t("ipaLayer.redo")}</button>}
    </div>}
    {revision !== undefined && <IpaForm key={JSON.stringify([pid,bid,revision,engine,source,activeTake])} pid={pid} bid={bid} source={source}
      input={input} revision={revision} epoch={epoch} enabled={current && !writing} isCurrent={scope.isCurrent} apply={apply}
      activeTake={activeTake} openTrial={openTrial} auditionOnly={auditionOnly} trialBlocked={trialBlocked} />}
  </div>;
}

function IpaForm({ pid, bid, source, input, revision, epoch, enabled, isCurrent, apply, activeTake, openTrial, auditionOnly, trialBlocked }: Pick<Props, "pid" | "bid" | "source" | "input" | "activeTake" | "openTrial" | "auditionOnly" | "trialBlocked"> & {
  revision: number; epoch:number; enabled:boolean; isCurrent: () => boolean; apply: (change: IpaChange) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [read, setRead] = useState<{epoch:number; snapshot?:IpaSnapshot; error?:Fault}>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Fault>();
  const [proposal, setProposal] = useState<{id?: string; anchor: IpaAnchor; ipa: string}>();
  const [inspected, setPreview] = useState<{epoch:number; value:IpaPreview}>();
  const [hide, setHide] = useState(false);
  const [suggest, setSuggest] = useState<{picked:IpaAnchor|null; scope:"picked"|"whole"|"invalid"; limits:IpaProposalCapability; saved:IpaSnapshot}>();
  const task = useRef<AbortController | null>(null);
  const ipaInput = useRef<HTMLInputElement>(null);
  const msg = useId();
  const scopeMsg = useId();
  const hasDraft = !!proposal;
  const snapshot = enabled && read?.epoch === epoch ? read.snapshot : undefined;
  const canAnnotate = snapshot?.capability.manual_annotation === true;
  const hasTrialInput = snapshot?.capability.status === "experimental_trial" && activeTake != null;
  const canAudition = !!openTrial && hasTrialInput;
  const preview = enabled && inspected?.epoch === epoch ? inspected.value : undefined;
  const previewWire = hasTrialInput && preview?.status === "experimental_trial" ? preview.wire : undefined;
  useLayoutEffect(() => { if (hasDraft && snapshot) ipaInput.current?.focus({preventScroll:true}); }, [hasDraft,snapshot]);

  useEffect(() => {
    if (!enabled) return;
    const req = new AbortController();
    ipaApi.get(pid, bid, req.signal).then(s => {
      if (req.signal.aborted) return;
      if (s?.revision === revision && s.source === source && Array.isArray(s.annotations) && s.capability) setRead({epoch,snapshot:s});
      else setRead({epoch,error:errors.stale});
    }, () => { if (!req.signal.aborted) setRead({epoch,error:errors.read}); });
    return () => { req.abort(); task.current?.abort(); };
  }, [pid, bid, revision, source, epoch, enabled]);

  const take = () => {
    const el = input.current;
    const chosen = el && ipaSelectedWord(source, el.value, el.selectionStart, el.selectionEnd);
    if (!chosen) setError(errors.selection);
    return chosen || null;
  };
  const setDraft = (anchor: IpaAnchor, ipa: string, id?: string) => {
    setPreview(undefined); setError(undefined);
    setProposal({ anchor, ipa, id });
    if (ipaInput.current) ipaInput.current.focus({preventScroll:true});
  };
  const manual = () => {
    if (!snapshot || !canAnnotate) return;
    const anchor = take();
    if (!anchor) return;
    const old = snapshot.annotations.find(a => a.state === "current" && a.start === anchor.start && a.end === anchor.end && a.source === anchor.source);
    setDraft(anchor, old?.ipa ?? "", old?.id);
  };
  const edit = (a: IpaAnnotation) => {
    const anchor = a.state === "current" ? { start: a.start, end: a.end, source: a.source } : take();
    if (anchor) setDraft(anchor, a.ipa, a.id);
  };
  const check = async () => {
    if (!proposal || !proposal.ipa.trim() || task.current || !isCurrent()) return;
    const request = new AbortController();
    const draft: IpaDraft = { ...proposal.anchor, ipa: proposal.ipa };
    task.current = request;
    setBusy(true); setError(undefined); setPreview(undefined);
    try {
      const p = await ipaApi.preview(pid, bid, revision, draft, request.signal);
      if (request.signal.aborted || !isCurrent()) return;
      if (p?.revision !== revision || p.start !== draft.start || p.end !== draft.end || p.source !== draft.source || p.ipa !== draft.ipa ||
          p.language !== "ru" || p.notation !== "ipa" || !Number.isSafeInteger(p.vowel) ||
          (p.status !== "experimental_trial" && p.status !== "linguistic_only")) setError(errors.preview);
      else setPreview({epoch,value:p});
    } catch (e) {
      if (!request.signal.aborted) setError(e instanceof ApiError && e.code === "ipa_annotations_changed" ? errors.stale : errors.preview);
    } finally {
      if (task.current === request) { task.current = null; setBusy(false); }
    }
  };
  const trial = async (a: IpaAnnotation) => {
    if (!openTrial || !canAudition || trialBlocked || activeTake == null || a.state !== "current" || !a.trial_eligible || task.current || !isCurrent()) return;
    const request = new AbortController();
    task.current = request;
    setBusy(true); setError(undefined);
    try {
      const p = await ipaApi.trial(pid, bid, revision, a.id, activeTake, request.signal);
      if (request.signal.aborted || !isCurrent()) return;
      if (p?.revision === revision && p.take === activeTake && p.mode === "drama_ipa" && p.original_audio_origin === "saved_take" &&
          p.selection?.start === a.start && p.selection.end === a.end && p.selection.ipa === a.ipa && p.selection.vowel === a.vowel) openTrial(p);
      else setError(errors.trial);
    } catch (e) {
      if (!request.signal.aborted) setError(e instanceof ApiError && e.code === "ipa_annotations_changed" ? errors.stale : errors.trial);
    } finally {
      if (task.current === request) { task.current = null; setBusy(false); }
    }
  };

  const limits = ipaProviderAvailable(snapshot?.proposal) ? snapshot.proposal : undefined;
  const suggestionsReady = !!limits;
  // Keep the same preview component through a rejected same-revision save; hide it and block all actions until the
  // capability and exact line are acknowledged again. A different revision remounts IpaForm and drops the old draft.
  const selectedRange = suggest?.scope === "whole" ? ipaFullBlock(source) : suggest?.scope === "picked" ? suggest.picked : null;
  const suggestView = suggest ? <div {...MCP_PRIVATE} hidden={!suggestionsReady} className="space-y-1 border border-[var(--color-border)] rounded p-2">
    <label className="block">{t("ipaSuggest.scope")}
      <select {...PERSON_ONLY} className="ml-1 rounded border border-[var(--color-border)]" value={suggest.scope}
        aria-describedby={suggest.scope === "invalid" ? scopeMsg : undefined}
        onChange={e=>{
          const scope=e.target.value;
          if (byPerson(e) && (scope === "whole" || (scope === "picked" && suggest.picked))) setSuggest({...suggest,scope});
        }}>
        {suggest.scope === "invalid" && <option value="invalid" disabled>{t("ipaSuggest.selectionInvalid")}</option>}
        <option value="picked" disabled={!suggest.picked}>{t("ipaSuggest.selection")}</option>
        <option value="whole">{t("ipaSuggest.paragraph")}</option>
      </select>
    </label>
    {suggest.scope === "invalid" && <p id={scopeMsg} role="alert" className="text-[var(--color-warn)]">{t("ipaSuggest.selectionInvalidHint",{whole:t("ipaSuggest.paragraph")})}</p>}
    <IpaSuggestions key={suggest.scope} pid={pid} revision={revision} limits={limits ?? suggest.limits}
      isCurrent={()=>suggestionsReady && isCurrent()}
      targets={selectedRange ? [{bid,n:1,source,selection:selectedRange,saved:snapshot ?? suggest.saved}] : []}
      commitSelection={(_bid,_revision,change)=>apply(change)} />
  </div> : null;
  if (!snapshot) return <>
    {enabled ? read?.epoch !== epoch ? <p role="status" className="text-[var(--color-muted)]">{t("ipaLayer.loading")}</p>
      : <p role="alert" className="text-[var(--color-warn)]">{t(read.error ?? "ipaLayer.readFailed")}</p> : null}
    {suggestView}
  </>;
  const auditionButton=(a:IpaAnnotation)=>canAudition && a.state === "current" && a.trial_eligible &&
    <button type="button" {...PERSON_ONLY} className={button} disabled={busy || trialBlocked} title={t("ipaLayer.trialHint")}
      onClick={e => { if (byPerson(e)) void trial(a); }}>{t("ipaLayer.trial")}</button>;
  if (auditionOnly) return canAudition ? <div {...MCP_PRIVATE} className="space-y-1">
    {error && <p role="alert">{t(error)}</p>}
    <ul aria-label={t("ipaLayer.saved")} className="space-y-1">
      {snapshot.annotations.filter(a=>a.state === "current" && a.trial_eligible).map(a=><li key={a.id} className="flex flex-wrap gap-1 items-center">
        <span>{a.source} · {t("ipaLayer.position",{n:a.start+1})}</span>{auditionButton(a)}
      </li>)}
    </ul>
  </div> : null;
  const hasMarks = snapshot.annotations.length > 0;
  const availability = canAudition ? "ipaLayer.experimental" : !canAnnotate ? "ipaLayer.unsupported" :
    openTrial ? "ipaLayer.manualOnly" : "ipaLayer.deliveryNotesOnly";
  const draftMarks = preview ? projectIpaMarks(source, { source, annotations: [{
    ...preview, id:"preview", trial_eligible:false, state:"current",
  }]}) : [];
  return <>
    <>
      <p id={msg} role="status" className="text-[var(--color-muted)]">{t(availability)}</p>
      <div className="flex flex-wrap gap-1">
        <button type="button" {...PERSON_ONLY} className={button} aria-describedby={msg} title={t("ipaLayer.insertHint")}
          disabled={!canAnnotate || busy} onClick={e => { if (byPerson(e)) manual(); }}>{t("ipaLayer.insert")}</button>
        {(suggestionsReady || !openTrial) && <button type="button" {...PERSON_ONLY} className={button} aria-expanded={!!suggest}
          title={t(suggestionsReady ? "ipaSuggest.hintButton" : "ipaLayer.deliverySuggestionUnavailable")} disabled={busy || !suggestionsReady} onClick={e => {
            if (!byPerson(e) || !ipaProviderAvailable(snapshot.proposal)) return;
            if (suggest) { setSuggest(undefined); return; }
            const el=input.current;
            const picked=el ? ipaSelectedRange(source,el.value,el.selectionStart,el.selectionEnd) : null;
            const scope=picked ? "picked" : el && el.selectionStart !== el.selectionEnd ? "invalid" : "whole";
            setSuggest({picked,scope,limits:snapshot.proposal,saved:snapshot});
          }}>{t("ipaSuggest.title")}</button>}
        {hasMarks && <button type="button" className={button} aria-pressed={!hide} title={t("ipaLayer.showHint")}
          onClick={() => setHide(v => !v)}>{t(hide ? "ipaLayer.show" : "ipaLayer.hide")}</button>}
      </div>
    </>
    {suggestView}
    {error && <p role="alert" className="text-[var(--color-warn)]">{t(error)}</p>}
    {trialBlocked && canAudition && snapshot.annotations.some(a=>a.state === "current" && a.trial_eligible) &&
      <p role="status" className="text-[var(--color-warn)]">{t("ipaLayer.deliveryTrialDraft",{apply:t("speech.deliveryApply")})}</p>}
    {hasMarks && <div {...MCP_PRIVATE} className="space-y-1">
      {!hide && <IpaReadingText text={source} marks={projectIpaMarks(source, snapshot)} className="text-[14px] leading-relaxed" />}
      <ul aria-label={t("ipaLayer.saved")} className="space-y-1">
        {snapshot.annotations.map(a => <li key={a.id} className="space-y-1 border-t border-[var(--color-border)] py-1">
          <p className="break-words"><b>{a.source}</b> · <span className="text-[var(--color-accent)]">{a.ipa}</span>
            {a.state === "current" ? ` · ${t("ipaLayer.position", {n:a.start + 1})}` : <small className="block text-[var(--color-warn)]">{t("ipaLayer.reanchorHint")}</small>}</p>
          <div className="flex flex-wrap gap-1">
            <button type="button" {...PERSON_ONLY} className={button} disabled={busy} onClick={e => { if (byPerson(e)) edit(a); }}>
              {t(a.state === "current" ? "ipaLayer.edit" : "ipaLayer.reanchor")}</button>
            <button type="button" {...PERSON_ONLY} className={button} disabled={busy}
              onClick={e => { if (byPerson(e)) void apply({ op:"remove", id:a.id }); }}>{t("ipaLayer.remove")}</button>
            {auditionButton(a)}
          </div>
        </li>)}
      </ul>
    </div>}
    {proposal && <div {...MCP_PRIVATE} className="space-y-1 border-t border-[var(--color-border)] pt-1">
      <p>{t("ipaLayer.selectedWord", {word:proposal.anchor.source, n:proposal.anchor.start + 1})}</p>
      <label className="block">{t("ipaLayer.input")}
        <input ref={ipaInput} type="text" autoComplete="off" spellCheck={false} maxLength={96} value={proposal.ipa} disabled={busy}
          title={t("ipaLayer.inputHint")} className="mt-1 w-full rounded border border-[var(--color-border)] bg-[var(--color-surface)] p-1 text-[13px]"
          onChange={e => { setProposal({...proposal, ipa:e.target.value}); setPreview(undefined); setError(undefined); }} />
      </label>
      <p className="text-[var(--color-muted)]">{t("ipaLayer.inputHint")}</p>
      <div className="flex flex-wrap gap-1">
        <button type="button" {...PERSON_ONLY} className={button} disabled={busy || !proposal.ipa.trim()}
          onClick={e => { if (byPerson(e)) void apply({op:"set", ...(proposal.id ? {id:proposal.id} : {}),...proposal.anchor,ipa:proposal.ipa}); }}>{t("ipaLayer.save")}</button>
        <button type="button" {...PERSON_ONLY} className={button} disabled={busy || !proposal.ipa.trim()}
          onClick={e => { if (byPerson(e)) void check(); }}>{t("ipaLayer.preview")}</button>
        <button type="button" className={button} disabled={busy} onClick={() => { setProposal(undefined); setPreview(undefined); setError(undefined); }}>{t("ipaLayer.cancel")}</button>
      </div>
      {preview && <>
        <IpaReadingText text={source} marks={draftMarks} className="text-[14px] leading-relaxed" />
        <p>{t(previewWire ? "ipaLayer.wireLabel" : "ipaLayer.linguistic")}</p>
        {previewWire && <p className="break-all whitespace-pre-wrap font-mono">{previewWire}</p>}
      </>}
    </div>}
  </>;
}
