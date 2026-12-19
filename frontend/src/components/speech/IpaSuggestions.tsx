import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { ApiError } from "../../lib/api";
import { useEscapeLayer } from "../../lib/escape";
import { MCP_PRIVATE } from "../../lib/mcpBridge";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { openSettings } from "../../lib/settingsNav";
import { IPA_DICTIONARY_SETTINGS_TARGET } from "../../lib/ipaDictionaryDownload";
import {
  ipaApi, projectIpaMarks, validateIpaSuggestions,
  type IpaAnchor, type IpaAnnotation, type IpaChange, type IpaChangeResult, type IpaDraft, type IpaPieceState,
  type IpaProjection, type IpaProposalCapability, type IpaStressChoice, type IpaStressHint, type IpaSuggestionPiece,
  type IpaSuggestions as Suggestions,
} from "../../lib/ipaAnnotations";
import IpaReadingText from "./IpaReadingText";
import IpaSuggestionAccess from "./IpaSuggestionAccess";

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
export type IpaSuggestionTarget = { bid:string; n:number; source:string; selection:IpaAnchor; saved?:IpaProjection };
type Props = { pid:string; revision:number; limits:IpaProposalCapability; targets:readonly IpaSuggestionTarget[]; isCurrent:()=>boolean;
  commitSelection:(bid:string, revision:number, change:IpaChange)=>Promise<unknown> };
type Result = { pid:string; revision:number; withStress:boolean; targets:IpaSuggestionTarget[]; suggestions:Record<string,Suggestions> };
type WordReview = {checked?:boolean; edit?:string; choice?:number; alternative?:number};
type ReviewState = {words:Record<number,WordReview>; applied:IpaStressChoice[]; show:boolean; readingsChanged?:boolean};
const emptyReview:ReviewState = {words:{},applied:[],show:false};
const faults={stale:"ipaSuggest.stale",failed:"ipaSuggest.failed",limit:"ipaSuggest.limit",save:"ipaSuggest.saveUnknown"} as const;
const labels = {
  candidate:"ipaSuggest.candidate", profile_draft:"ipaSuggest.profileDraft", lexical_option:"ipaSuggest.lexical", context_option:"ipaSuggest.context",
  conflict:"ipaSuggest.conflict", needs_stress:"ipaSuggest.needsStress", unsupported:"ipaSuggest.unsupported",
  preserved:"ipaSuggest.preserved", gap:"ipaSuggest.gap",
} as const satisfies Record<IpaPieceState,string>;
const permitted = (state:IpaPieceState, ipa?:string) => !!ipa && (state === "candidate" || state === "profile_draft" || state === "lexical_option" || state === "context_option");
const annotationOverlaps = (a:IpaAnchor, b:IpaAnnotation) => b.state === "current" && a.start < b.end && b.start < a.end;
const sourceLabels = {
  uccharan_stress_ru:"ipaSuggest.stressSourceUcd", ruaccent_homographs:"ipaSuggest.stressSourceHomographs",
  ruaccent_yo_homographs:"ipaSuggest.stressSourceYo", audited_word:"ipaSuggest.stressSourceAudited",
} as const;
const sourceStates = {
  not_requested:"ipaSuggest.stressSkipped", no_unmarked_words:"ipaSuggest.stressNotNeeded",
  available:"ipaSuggest.stressAvailable", unavailable:"ipaSuggest.stressUnavailable", busy:"ipaSuggest.stressBusy",
} as const;
const hintLabels = {
  manual:"ipaSuggest.stressManual", proposed:"ipaSuggest.stressProposed",
  alternatives:"ipaSuggest.stressAlternatives", unknown:"ipaSuggest.stressUnknown",
} as const;
const sameAnchor = (a:IpaAnchor,b:IpaAnchor) => a.start === b.start && a.end === b.end && a.source === b.source;
const anchorOf = ({start,end,source}:IpaAnchor) => ({start,end,source});

function sameReading(a:IpaSuggestionPiece,b:IpaSuggestionPiece) {
  const choices = b.choices ?? [], options = b.options ?? [];
  return sameAnchor(a,b) && a.status === b.status && a.ipa === b.ipa && a.vowel === b.vowel && a.origin === b.origin && a.reason === b.reason &&
    (a.choices?.length ?? 0) === choices.length && choices.every((n,i)=>n === a.choices?.[i]) &&
    (a.options?.length ?? 0) === options.length && options.every(({ipa,vowel,origin},i)=>{
      const before=a.options?.[i];
      return !!before && ipa === before.ipa && vowel === before.vowel && origin === before.origin;
    });
}

/** A new answer may retain only reviews of the same reading at the exact same occurrence. The caller has checked the
 * project revision and selection. Vowel decisions accepted for this request are separate from unsubmitted choices. */
function afterRecheck(before:Suggestions, next:Suggestions, saved:ReviewState, sent:IpaStressChoice[], submitted:boolean):ReviewState {
  const oldRows = new Map(before.pieces.map(p=>[p.start,p]));
  const newRows = new Map(next.pieces.map(p=>[p.start,p]));
  const words:Record<number,WordReview> = {};
  let readingsChanged = saved.readingsChanged;
  for (const [key,review] of Object.entries(saved.words)) {
    const at=Number(key), old=oldRows.get(at), item=newRows.get(at);
    if (old && item && before.provider === next.provider && sameReading(old,item)) words[at]=submitted ? {...review,choice:undefined} : review;
    else if (review.checked || review.edit !== undefined || review.alternative !== undefined || review.choice !== undefined) readingsChanged=true;
  }
  const applied=sent.filter(choice=>{
    const item=newRows.get(choice.start), old=oldRows.get(choice.start);
    return before.provider === next.provider && item && sameAnchor(choice,item) &&
      item.status !== "preserved" && item.status !== "gap" && (submitted || (old && sameReading(old,item)));
  });
  return {words,applied,show:saved.show,readingsChanged};
}

export default function IpaSuggestions({pid,revision,limits,targets,isCurrent,commitSelection}:Props) {
  const {t} = useTranslation();
  const [result,setResult] = useState<Result>();
  const [reviews,setReviews] = useState<Record<string,ReviewState>>({});
  const [active,setActive] = useState("");
  const [busy,setBusy] = useState(false);
  const [withStress,setWithStress] = useState(false);
  const [applying,setApplying] = useState(false);
  const [error,setError] = useState<(typeof faults)[keyof typeof faults]>();
  const request = useRef<AbortController|null>(null);
  const writing = useRef(false);
  const unchanged = result?.pid === pid && result.revision === revision && result.targets.length === targets.length && result.targets.every((a,i) =>
    a.bid === targets[i].bid && a.source === targets[i].source && sameAnchor(a.selection,targets[i].selection));
  const current = isCurrent();
  // A temporarily changed Delivery source must not receive a late review. Keep completed local reviews in memory.
  useEffect(() => current ? () => request.current?.abort() : undefined, [current]);
  const useCurrentResult = unchanged && result?.withStress === withStress;
  const target = useCurrentResult && current ? (targets.find(a=>a.bid === active) ?? targets[0]) : undefined;
  const proposal = target && result?.suggestions[target.bid];

  const ask = async (forTargets:readonly IpaSuggestionTarget[], choices?:IpaStressChoice[]) => {
    if (!isCurrent() || request.current || writing.current || !forTargets.length) return;
    // Preserve an exact review only when adding/removing optional evidence
    // or explicitly rechecking a vowel. Ordinary Generate resets the draft.
    const retainDraft = unchanged && (choices !== undefined || result?.withStress !== withStress);
    const previous = retainDraft ? result?.suggestions : undefined;
    const selectedBid = forTargets[0].bid;
    if (choices && (!previous?.[selectedBid] || choices.length > limits.max_saved_per_block)) return;
    if (forTargets.some(a => !a.selection.source.trim() || new TextEncoder().encode(a.selection.source).length > limits.max_selection_bytes)) {
      setError(faults.limit); return;
    }
    const ctl = new AbortController();
    request.current = ctl;
    setBusy(true); setError(undefined);
    try {
      const next:Record<string,Suggestions> = Object.create(null);
      const sent:Record<string,IpaStressChoice[]> = Object.create(null);
      // Sequential reads keep the request load bounded and all pieces belong to one acknowledged project revision.
      for (const item of forTargets) {
        if (ctl.signal.aborted || !isCurrent()) return;
        const picked=choices ?? (previous?.[item.bid] ? reviews[item.bid]?.applied : undefined);
        sent[item.bid]=picked ?? [];
        const data = await ipaApi.suggest(pid,item.bid,revision,item.selection,ctl.signal,picked?.length ? picked : undefined,withStress);
        if (ctl.signal.aborted || !isCurrent()) return;
        if (!validateIpaSuggestions(data,item.source,item.selection,revision)) { setError(faults.stale); return; }
        next[item.bid] = data;
      }
      setResult({pid,revision,withStress,targets:[...targets],suggestions:{...previous,...next}});
      setReviews(old=>{
        if (!previous) return {};
        const updated={...old};
        for (const item of forTargets) {
          const prior=previous[item.bid];
          if (!prior) delete updated[item.bid];
          else updated[item.bid]=afterRecheck(prior,next[item.bid],old[item.bid] ?? emptyReview,sent[item.bid],!!choices);
        }
        return updated;
      });
      setActive(selectedBid);
    } catch (e) {
      if (!ctl.signal.aborted) setError(e instanceof ApiError && e.code === "ipa_annotations_changed" ? faults.stale : faults.failed);
    } finally {
      if (request.current === ctl) { request.current = null; setBusy(false); }
    }
  };
  const save = async (marks:IpaDraft[]) => {
    if (!target || !unchanged || !isCurrent() || writing.current || request.current || !marks.length) return;
    writing.current = true; setApplying(true); setError(undefined);
    try { await commitSelection(target.bid,revision,{op:"set_batch",marks}); }
    catch(e) { setError(e instanceof ApiError && e.code === "ipa_annotations_changed" ? faults.stale : faults.save); }
    finally { writing.current = false; setApplying(false); }
  };
  return <div {...MCP_PRIVATE} className="space-y-2 text-[11px]">
    <p>{t("ipaSuggest.hint", {bytes:limits.max_selection_bytes, words:limits.max_words})}</p>
    <p className="text-[var(--color-muted)]">{t("ipaSuggest.linguistic")}</p>
    {limits.local_stress_hints === true && <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
      <label>
        <input {...PERSON_ONLY} type="checkbox" disabled={busy || applying} checked={withStress} onChange={e=>{
          if (!byPerson(e) || busy || applying || writing.current || request.current) return;
          setWithStress(e.target.checked);setError(undefined);
        }} /> {t("ipaSuggest.stressOptIn")}
      </label>
      <button type="button" className="text-[var(--color-accent)] underline"
        onClick={() => openSettings(IPA_DICTIONARY_SETTINGS_TARGET)}>{t("ipaDictionary.open")}</button>
    </div>}
    {withStress && <p className="text-[var(--color-muted)]">{t("ipaSuggest.stressScope")}</p>}
    {targets.length > 1 && <p>{t("ipaSuggest.perBlock", {n:targets.length})}</p>}
    {(!current || (result && !unchanged)) && <p role="status" className="text-[var(--color-warn)]">{t("ipaSuggest.stale")}</p>}
    {error && <p role="alert" className="text-[var(--color-warn)]">{t(error)}</p>}
    <button type="button" {...PERSON_ONLY} className={button} disabled={busy || applying || !current || !targets.length}
      onClick={e => {if(byPerson(e)) void ask(targets);}}>{t("ipaSuggest.generate")}</button>
    {busy && <p role="status">{t("ipaSuggest.working")}</p>}
    {target && proposal && <>
      {targets.length > 1 && <label className="block">{t("ipaSuggest.block")}
        <select className="ml-1 rounded border border-[var(--color-border)]" value={target.bid} disabled={busy || applying} onChange={e=>setActive(e.target.value)}>
          {targets.map(item => <option value={item.bid} key={item.bid}>{t("ipaSuggest.blockN", {n:item.n})}</option>)}
        </select>
      </label>}
      {withStress && !!proposal.stress_sources?.length && <div className="text-[var(--color-muted)]">
        {proposal.stress_sources.map(s=><p key={s.id}>{t(sourceLabels[s.id])}: {t(sourceStates[s.status])}</p>)}
      </div>}
      <ProposalReview target={target} proposal={proposal} limit={limits.max_saved_per_block} busy={busy || applying} withStress={withStress}
        review={reviews[target.bid] ?? emptyReview} change={fn=>setReviews(old=>({...old,[target.bid]:fn(old[target.bid] ?? emptyReview)}))}
        retry={choices=>ask([target],choices)} save={save} />
      <IpaSuggestionAccess key={JSON.stringify([target.bid,revision,target.selection.start,target.selection.end])}
        pid={pid} bid={target.bid} revision={revision} selection={target.selection} isCurrent={isCurrent} withStress={withStress} />
    </>}
  </div>;
}

function ProposalReview({target,proposal,limit,busy,review,change,retry,save,withStress}: {
  target:IpaSuggestionTarget;proposal:Suggestions;limit:number;busy:boolean;withStress:boolean;retry:(choices:IpaStressChoice[])=>void;save:(marks:IpaDraft[])=>void;
  review:ReviewState;change:(fn:(state:ReviewState)=>ReviewState)=>void;
}) {
  const {t} = useTranslation();
  const {words,applied,show,readingsChanged}=review;
  const saved = target.saved?.annotations ?? [];
  const rows = proposal.pieces.filter(p=>p.status !== "gap");
  const candidate = (p:IpaSuggestionPiece) => permitted(p.status,p.ipa) ? p.ipa : p.status === "conflict" ? p.options?.[words[p.start]?.alternative ?? -1]?.ipa : undefined;
  const available = (p: typeof rows[number]) => !!candidate(p) && !saved.some(a=>annotationOverlaps(p,a));
  const update = (at:number, fn:(word:WordReview)=>WordReview) => change(v=>({...v,words:{...v.words,[at]:fn(v.words[at] ?? {})}}));
  const marks = rows.flatMap(p => !available(p) || !words[p.start]?.checked ? [] : [{...anchorOf(p),ipa:words[p.start].edit ?? candidate(p)!}]);
  const missing = marks.some(mark=>!mark.ipa.trim());
  const decisions = rows.flatMap(p=>{
    const vowel=words[p.start]?.choice;
    return vowel !== undefined && p.status === "needs_stress" && p.choices?.includes(vowel) ? [{...anchorOf(p),vowel}] : [];
  });
  const combined = new Map(applied.map(choice=>[choice.start,choice]));
  for (const decision of decisions) combined.set(decision.start, decision);
  const tooManyChoices = combined.size > limit;
  const previewMarks:IpaAnnotation[] = [...saved,...marks.map((draft,i):IpaAnnotation=>({...draft,id:`draft-${i}`,state:"current",language:"ru",notation:"ipa",vowel:null,trial_eligible:false}))];
  const preview = show ? projectIpaMarks(target.source,{source:target.source,annotations:previewMarks}) : [];
  const exceed = saved.length + marks.length > limit;
  return <div className="space-y-2">
    {!rows.length && <p role="status">{t("ipaSuggest.empty")}</p>}
    {readingsChanged && <p role="status">{t("ipaSuggest.recheckChanged")}</p>}
    {rows.length > 0 && <ol aria-label={t("ipaSuggest.review")} className="max-h-64 space-y-2 overflow-y-auto border-y border-[var(--color-border)] py-2">
      {rows.map(p => <li key={p.start} className="space-y-1">
        <div><b>{p.source}</b> · {t("ipaLayer.position", {n:p.start + 1})} · {t(labels[p.status] ?? "ipaSuggest.unsupported")}</div>
        {p.stress_hint && (withStress || p.stress_hint.status !== "unknown") && <StressHintView hint={p.stress_hint} />}
        {p.status === "conflict" && !!p.options?.length && <label>{t("ipaSuggest.alternative")}
          <select className="ml-1 rounded border border-[var(--color-border)]" value={words[p.start]?.alternative ?? ""} disabled={busy}
            onChange={e=>{
              const at=e.target.value;
              update(p.start, w=>({...w,alternative:at === "" ? undefined : Number(at),edit:undefined,checked:false}));
            }}>
            <option value="">{t("ipaSuggest.choose")}</option>
            {p.options.map((a,i)=><option value={i} key={i}>{a.ipa} · {t("ipaSuggest.vowelN",{n:a.vowel+1})}</option>)}
          </select>
        </label>}
        {available(p) && <div className="flex flex-wrap gap-2 items-center">
          <label><input type="checkbox" disabled={busy} checked={!!words[p.start]?.checked} onChange={e=>{
            const keep=e.target.checked;
            update(p.start,w=>({...w,checked:keep}));
          }}/> {t("ipaSuggest.keepWord",{word:p.source})}</label>
          <input type="text" aria-label={t("ipaSuggest.editWord",{word:p.source})} className="min-w-0 flex-1 rounded border border-[var(--color-border)] bg-[var(--color-surface)] p-1"
            spellCheck={false} autoComplete="off" maxLength={96} disabled={busy} value={words[p.start]?.edit ?? candidate(p)} onChange={e=>{
              const value=e.target.value;
              update(p.start,w=>({...w,edit:value}));
            }}/>
        </div>}
        {p.status === "needs_stress" && !!p.choices?.length && <label>{t("ipaSuggest.vowel")}
          <select className="ml-1 rounded border border-[var(--color-border)]" value={words[p.start]?.choice ?? ""} disabled={busy}
            onChange={e=>{
              const at=e.target.value;
              update(p.start,w=>({...w,choice:at === "" ? undefined : Number(at)}));
            }}>
            <option value="">{t("ipaSuggest.choose")}</option>
            {p.choices.map(n=><option value={n} key={n}>{t("ipaSuggest.vowelN",{n:n+1})}</option>)}
          </select>
        </label>}
      </li>)}
    </ol>}
    {tooManyChoices && <p role="alert">{t("ipaSuggest.choiceLimit",{n:limit})}</p>}
    {decisions.length > 0 && <button type="button" {...PERSON_ONLY} className={button} disabled={busy || tooManyChoices}
      onClick={e=>{if(byPerson(e)) retry([...combined.values()].sort((a,b)=>a.start-b.start));}}>{t("ipaSuggest.recheck")}</button>}
    <label className="block"><input type="checkbox" checked={show} onChange={e=>{
      const value=e.target.checked;change(v=>({...v,show:value}));
    }}/> {t("ipaSuggest.show")}</label>
    {show && <IpaReadingText text={target.source} marks={preview} className="text-[14px] leading-relaxed" />}
    {exceed && <p role="alert">{t("ipaSuggest.capacity",{n:limit})}</p>}
    {missing && <p role="alert">{t("ipaSuggest.missing")}</p>}
    <button type="button" {...PERSON_ONLY} className={button} disabled={busy || exceed || missing || !marks.length || decisions.length > 0}
      onClick={e=>{if(byPerson(e)) save(marks);}}>{t("ipaSuggest.confirm",{n:marks.length})}</button>
  </div>;
}

function StressHintView({hint}:{hint:IpaStressHint}) {
  const {t}=useTranslation();
  return <div className="text-[var(--color-muted)]">
    <p>{t(hintLabels[hint.status])}</p>
    {hint.status !== "manual" && hint.candidates.map(({display,vowel,sources},i)=><div key={i}>
      <b>{display}</b> · {vowel === null ? t("ipaSuggest.stressUnspecified") : t("ipaSuggest.vowelN",{n:vowel+1})} · {sources.map(s=>t(sourceLabels[s])).join(", ")}
    </div>)}
  </div>;
}

export function IpaSuggestionsDialog({onClose,children,returnFocus}: {onClose:()=>void; children:ReactNode; returnFocus:RefObject<HTMLButtonElement|null>}) {
  const {t} = useTranslation();
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  useEscapeLayer(onClose);
  useLayoutEffect(()=>{
    const opener=returnFocus.current, dialog=panel.current;
    close.current?.focus({preventScroll:true});
    return ()=>{
      const active=document.activeElement;
      if (opener?.isConnected && (active === document.body || dialog?.contains(active))) opener.focus({preventScroll:true});
    };
  },[returnFocus]);
  return <div className="fixed inset-0 z-50 grid place-items-center glass-scrim" onClick={onClose}>
    <div ref={panel} role="dialog" aria-modal="true" aria-label={t("ipaSuggest.title")} className="w-[min(92vw,620px)] max-h-[88vh] overflow-y-auto rounded-xl glass-panel p-4"
      onClick={e=>e.stopPropagation()} onKeyDown={e=>{
        if (e.key !== "Tab" || e.altKey || e.ctrlKey || e.metaKey) return;
        const controls=[...e.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled):not([type="hidden"]), select:not(:disabled)')]
          .filter(el=>!el.closest("[hidden],[inert]"));
        const first=controls[0], last=controls.at(-1);
        if (e.shiftKey ? e.target === first : e.target === last) {
          e.preventDefault(); (e.shiftKey ? last : first)?.focus();
        }
      }}>
      <div className="mb-2 flex items-center justify-between gap-2">
        <h2 className="font-semibold">{t("ipaSuggest.title")}</h2>
        <button ref={close} type="button" className={button} onClick={onClose}>{t("a11y.close")}</button>
      </div>
      {children}
    </div>
  </div>;
}

export type IpaSuggestionReceipt = {bid:string; result:IpaChangeResult};
