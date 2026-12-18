import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ApiError } from "../../lib/api";
import { useEscapeLayer } from "../../lib/escape";
import { MCP_PRIVATE } from "../../lib/mcpBridge";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import {
  ipaApi, projectIpaMarks, validateIpaSuggestions,
  type IpaAnchor, type IpaAnnotation, type IpaChange, type IpaChangeResult, type IpaDraft, type IpaPieceState,
  type IpaProjection, type IpaProposalCapability, type IpaStressChoice, type IpaSuggestions as Suggestions,
} from "../../lib/ipaAnnotations";
import IpaReadingText from "./IpaReadingText";
import IpaSuggestionAccess from "./IpaSuggestionAccess";

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
export type IpaSuggestionTarget = { bid:string; n:number; source:string; selection:IpaAnchor; saved?:IpaProjection };
type Props = { pid:string; revision:number; limits:IpaProposalCapability; targets:readonly IpaSuggestionTarget[]; isCurrent:()=>boolean;
  commitSelection:(bid:string, revision:number, change:IpaChange)=>Promise<unknown> };
type Result = { revision:number; targets:IpaSuggestionTarget[]; suggestions:Record<string,Suggestions> };
type ReviewState = {checked:Record<number,boolean>; edits:Record<number,string>; choices:Record<number,number>; alternatives:Record<number,number>; show:boolean};
const emptyReview:ReviewState = {checked:{},edits:{},choices:{},alternatives:{},show:false};
const faults={stale:"ipaSuggest.stale",failed:"ipaSuggest.failed",limit:"ipaSuggest.limit",save:"ipaSuggest.saveFailed"} as const;
const labels = {
  candidate:"ipaSuggest.candidate", lexical_option:"ipaSuggest.lexical", context_option:"ipaSuggest.context",
  conflict:"ipaSuggest.conflict", needs_stress:"ipaSuggest.needsStress", unsupported:"ipaSuggest.unsupported",
  preserved:"ipaSuggest.preserved", gap:"ipaSuggest.gap",
} as const satisfies Record<IpaPieceState,string>;
const permitted = (state:IpaPieceState, ipa?:string) => !!ipa && (state === "candidate" || state === "lexical_option" || state === "context_option");
const annotationOverlaps = (a:IpaAnchor, b:IpaAnnotation) => b.state === "current" && a.start < b.end && b.start < a.end;

export default function IpaSuggestions({pid,revision,limits,targets,isCurrent,commitSelection}:Props) {
  const {t} = useTranslation();
  const [result,setResult] = useState<Result>();
  const [reviews,setReviews] = useState<Record<string,ReviewState>>({});
  const [active,setActive] = useState("");
  const [busy,setBusy] = useState(false);
  const [applying,setApplying] = useState(false);
  const [error,setError] = useState<(typeof faults)[keyof typeof faults]>();
  const request = useRef<AbortController|null>(null);
  const writing = useRef(false);
  useEffect(() => () => request.current?.abort(), []);
  const unchanged = result?.revision === revision && result.targets.length === targets.length && result.targets.every((a,i) =>
    a.bid === targets[i].bid && a.source === targets[i].source && a.selection.start === targets[i].selection.start && a.selection.end === targets[i].selection.end);
  const current = isCurrent();
  const target = unchanged && current ? (targets.find(a=>a.bid === active) ?? targets[0]) : undefined;
  const proposal = target && result?.suggestions[target.bid];

  const ask = async (forTargets:readonly IpaSuggestionTarget[], choices?:IpaStressChoice[]) => {
    if (!isCurrent() || request.current || writing.current || !forTargets.length) return;
    if (forTargets.some(a => !a.selection.source.trim() || new TextEncoder().encode(a.selection.source).length > limits.max_selection_bytes)) {
      setError(faults.limit); return;
    }
    const ctl = new AbortController();
    request.current = ctl;
    setBusy(true); setError(undefined);
    try {
      const next:Record<string,Suggestions> = Object.create(null);
      // Sequential reads keep the request load bounded and all pieces belong to one acknowledged project revision.
      for (const item of forTargets) {
        if (ctl.signal.aborted || !isCurrent()) return;
        const data = await ipaApi.suggest(pid,item.bid,revision,item.selection,ctl.signal,choices);
        if (ctl.signal.aborted || !isCurrent()) return;
        if (!validateIpaSuggestions(data,item.source,item.selection,revision)) { setError(faults.stale); return; }
        next[item.bid] = data;
      }
      const previous = unchanged && choices ? result?.suggestions : undefined;
      setResult({revision,targets:[...targets],suggestions:{...previous,...next}});
      setReviews(old=>previous ? {...old,[forTargets[0].bid]:emptyReview} : {});
      setActive(forTargets[0].bid);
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
      <ProposalReview target={target} proposal={proposal} limit={limits.max_saved_per_block} busy={busy || applying}
        review={reviews[target.bid] ?? emptyReview} change={fn=>setReviews(old=>({...old,[target.bid]:fn(old[target.bid] ?? emptyReview)}))}
        retry={choices=>ask([target],choices)} save={save} />
      <IpaSuggestionAccess key={JSON.stringify([target.bid,revision,target.selection.start,target.selection.end])}
        pid={pid} bid={target.bid} revision={revision} selection={target.selection} isCurrent={isCurrent} />
    </>}
  </div>;
}

function ProposalReview({target,proposal,limit,busy,review,change,retry,save}: {
  target:IpaSuggestionTarget;proposal:Suggestions;limit:number;busy:boolean;retry:(choices:IpaStressChoice[])=>void;save:(marks:IpaDraft[])=>void;
  review:ReviewState;change:(fn:(state:ReviewState)=>ReviewState)=>void;
}) {
  const {t} = useTranslation();
  const {checked,edits,choices,alternatives,show}=review;
  const saved = target.saved?.annotations ?? [];
  const rows = proposal.pieces.filter(p=>p.status !== "gap");
  const candidate = (p: typeof rows[number]) => permitted(p.status,p.ipa) ? p.ipa : p.status === "conflict" ? p.options?.[alternatives[p.start]]?.ipa : undefined;
  const available = (p: typeof rows[number]) => !!candidate(p) && !saved.some(a=>annotationOverlaps(p,a));
  const select = (p: typeof rows[number]) => {const {start,end,source} = p; return {start,end,source};};
  const marks = rows.flatMap(p => !available(p) || !checked[p.start] ? [] : [{...select(p),ipa:edits[p.start] ?? candidate(p)!}]);
  const missing = marks.some(mark=>!mark.ipa.trim());
  const decisions = rows.flatMap(p=>p.status === "needs_stress" && p.choices?.includes(choices[p.start]) ? [{...select(p),vowel:choices[p.start]}] : []);
  const previewMarks:IpaAnnotation[] = [...saved,...marks.map((draft,i):IpaAnnotation=>({...draft,id:`draft-${i}`,state:"current",language:"ru",notation:"ipa",vowel:null,trial_eligible:false}))];
  const preview = show ? projectIpaMarks(target.source,{source:target.source,annotations:previewMarks}) : [];
  const exceed = saved.length + marks.length > limit;
  return <div className="space-y-2">
    {!rows.length && <p role="status">{t("ipaSuggest.empty")}</p>}
    {rows.length > 0 && <ol aria-label={t("ipaSuggest.review")} className="max-h-64 space-y-2 overflow-y-auto border-y border-[var(--color-border)] py-2">
      {rows.map(p => <li key={p.start} className="space-y-1">
        <div><b>{p.source}</b> · {t("ipaLayer.position", {n:p.start + 1})} · {t(labels[p.status] ?? "ipaSuggest.unsupported")}</div>
        {p.status === "conflict" && !!p.options?.length && <label>{t("ipaSuggest.alternative")}
          <select className="ml-1 rounded border border-[var(--color-border)]" value={alternatives[p.start] ?? ""} disabled={busy}
            onChange={e=>{
              const at=e.target.value;
              change(v=>{
                const next={...v.alternatives}, nextEdits={...v.edits};
                if(at === "") delete next[p.start]; else next[p.start]=Number(at);
                delete nextEdits[p.start];
                return {...v,alternatives:next,edits:nextEdits,checked:{...v.checked,[p.start]:false}};
              });
            }}>
            <option value="">{t("ipaSuggest.choose")}</option>
            {p.options.map((a,i)=><option value={i} key={i}>{a.ipa} · {t("ipaSuggest.vowelN",{n:a.vowel+1})}</option>)}
          </select>
        </label>}
        {available(p) && <div className="flex flex-wrap gap-2 items-center">
          <label><input type="checkbox" disabled={busy} checked={!!checked[p.start]} onChange={e=>{
            const keep=e.target.checked;
            change(v=>({...v,checked:{...v.checked,[p.start]:keep}}));
          }}/> {t("ipaSuggest.keepWord",{word:p.source})}</label>
          <input type="text" aria-label={t("ipaSuggest.editWord",{word:p.source})} className="min-w-0 flex-1 rounded border border-[var(--color-border)] bg-[var(--color-surface)] p-1"
            spellCheck={false} autoComplete="off" maxLength={96} disabled={busy} value={edits[p.start] ?? candidate(p)} onChange={e=>{
              const value=e.target.value;
              change(v=>({...v,edits:{...v.edits,[p.start]:value}}));
            }}/>
        </div>}
        {p.status === "needs_stress" && !!p.choices?.length && <label>{t("ipaSuggest.vowel")}
          <select className="ml-1 rounded border border-[var(--color-border)]" value={choices[p.start] ?? ""} disabled={busy}
            onChange={e=>{
              const at=e.target.value;
              change(v=>{const next={...v.choices}; if(at === "") delete next[p.start]; else next[p.start]=Number(at); return {...v,choices:next};});
            }}>
            <option value="">{t("ipaSuggest.choose")}</option>
            {p.choices.map(n=><option value={n} key={n}>{t("ipaSuggest.vowelN",{n:n+1})}</option>)}
          </select>
        </label>}
      </li>)}
    </ol>}
    {decisions.length > 0 && <button type="button" {...PERSON_ONLY} className={button} disabled={busy} onClick={e=>{if(byPerson(e)) retry(decisions);}}>{t("ipaSuggest.recheck")}</button>}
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

export function IpaSuggestionsDialog({onClose,children}: {onClose:()=>void; children:ReactNode}) {
  const {t} = useTranslation();
  useEscapeLayer(onClose);
  return <div className="fixed inset-0 z-50 grid place-items-center glass-scrim" onClick={onClose}>
    <div role="dialog" aria-modal="true" aria-label={t("ipaSuggest.title")} className="w-[min(92vw,620px)] max-h-[88vh] overflow-y-auto rounded-xl glass-panel p-4" onClick={e=>e.stopPropagation()}>
      <div className="mb-2 flex items-center justify-between gap-2">
        <h2 className="font-semibold">{t("ipaSuggest.title")}</h2>
        <button type="button" className={button} onClick={onClose}>{t("a11y.close")}</button>
      </div>
      {children}
    </div>
  </div>;
}

export type IpaSuggestionReceipt = {bid:string; result:IpaChangeResult};
