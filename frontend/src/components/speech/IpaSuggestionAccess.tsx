import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ipaApi, type IpaAgentOffer, type IpaAnchor } from "../../lib/ipaAnnotations";
import { MCP_PRIVATE } from "../../lib/mcpBridge";
import { byPerson, PERSON_ONLY } from "../../lib/person";

const button="rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
const copy={load:"ipaSuggest.agentLoadFailed",none:"ipaSuggest.agentNone",allow:"ipaSuggest.agentAllowFailed",revoke:"ipaSuggest.agentRevokeFailed"} as const;

export default function IpaSuggestionAccess({pid,bid,revision,selection,isCurrent,withStress=false}: {
  pid:string;bid:string;revision:number;selection:IpaAnchor;isCurrent:()=>boolean;withStress?:boolean;
}) {
  const {t}=useTranslation();
  const [offers,setOffers]=useState<IpaAgentOffer[]>([]);
  const [note,setNote]=useState<(typeof copy)[keyof typeof copy]>();
  const [busy,setBusy]=useState(false);
  const [grant,setGrant]=useState<"unknown"|"given">();
  const active=useRef<string|undefined>(undefined);
  const querying=useRef<AbortController|null>(null);
  const working=useRef(false);
  const live=useRef(true);
  const {start,end,source}=selection;
  useEffect(()=>{
    live.current=true;
    return ()=>{
      live.current=false;
      querying.current?.abort();
      if(active.current) void ipaApi.revoke(pid,bid,revision,{start,end,source},active.current).catch(()=>undefined);
    };
  },[pid,bid,revision,start,end,source]);

  const begin=()=>{
    if(working.current || !isCurrent()) return false;
    working.current=true; setBusy(true); setNote(undefined);
    return true;
  };
  const finish=()=>{working.current=false; if(live.current) setBusy(false);};
  const find=async()=>{
    if(!begin()) return;
    const req=new AbortController(); querying.current=req;
    try{
      const r=await ipaApi.pending(pid,bid,revision,selection,req.signal);
      if(req.signal.aborted || !live.current || !isCurrent()) return;
      const checked=Array.isArray(r.requests) ? r.requests.filter(a=>typeof a.public_id === "string" && /^[a-f\d]{8}$/i.test(a.display_code)) : [];
      // Recover an acknowledged grant from this editor without granting a second one. The pending route never reveals
      // the opaque MCP request identifier, a result, or another window's approval.
      const own=checked.find(a=>a.state === "approved");
      if(own) {active.current=own.public_id;setGrant("given");setOffers([]);}
      else {setOffers(checked.filter(a=>a.state === "pending" || a.state === undefined));if(!checked.length) setNote(copy.none);}
    }catch{if(!req.signal.aborted && live.current) setNote(copy.load);}
    finally{querying.current=null;finish();}
  };
  const revoke=async(publicId:string)=>{
    if(!(await ipaApi.revoke(pid,bid,revision,selection,publicId)).revoked) throw new Error();
    if(active.current===publicId) {active.current=undefined;if(live.current) setGrant(undefined);}
  };
  const allow=async(publicId:string)=>{
    if(active.current || !begin()) return;
    active.current=publicId; setGrant("unknown");
    try{
      const r=withStress ? await ipaApi.allow(pid,bid,revision,selection,publicId,true) : await ipaApi.allow(pid,bid,revision,selection,publicId);
      if(!r.approved || !live.current || !isCurrent()) throw new Error();
      setGrant("given");setOffers([]);
    }catch{
      try{await revoke(publicId);if(live.current) {setOffers([]);setNote(copy.allow);}}
      catch{if(live.current) setNote(copy.revoke);}
    }finally{finish();}
  };
  const cancel=async()=>{
    const publicId=active.current;
    if(!publicId || working.current) return;
    working.current=true; setBusy(true);setNote(undefined);
    try{await revoke(publicId);}catch{if(live.current) setNote(copy.revoke);}finally{finish();}
  };
  return <div {...MCP_PRIVATE} className="space-y-1 border-t border-[var(--color-border)] pt-2">
    <p className="text-[var(--color-muted)]">{t("ipaSuggest.agentHint")}</p>
    {!grant && withStress && <p>{t("ipaSuggest.stressAgentScope")}</p>}
    {note && <p role="status">{t(note)}</p>}
    {!grant && <button {...PERSON_ONLY} type="button" className={button} disabled={busy}
      onClick={e=>{if(byPerson(e)) void find();}}>{t("ipaSuggest.agentFind")}</button>}
    {!grant && offers.length>0 && <>
      <p className="max-h-24 overflow-y-auto whitespace-pre-wrap break-words">{selection.source}</p>
      <ul className="space-y-1">{offers.map(offer=><li key={offer.public_id}><button {...PERSON_ONLY} type="button" className={button} disabled={busy}
        onClick={e=>{if(byPerson(e)) void allow(offer.public_id);}}>{t("ipaSuggest.agentAllow",{code:offer.display_code})}</button></li>)}</ul>
    </>}
    {grant && <>
      <p role="status">{t(grant === "given" ? "ipaSuggest.agentAllowed" : "ipaSuggest.agentUnknown")}</p>
      <button {...PERSON_ONLY} type="button" className={button} disabled={busy} onClick={e=>{if(byPerson(e)) void cancel();}}>{t("ipaSuggest.agentRevoke")}</button>
    </>}
  </div>;
}
