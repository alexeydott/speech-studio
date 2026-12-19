import {useEffect,useRef,useState,useSyncExternalStore} from "react";
import {useTranslation} from "react-i18next";
import {postCoded} from "../../lib/api";
import {MCP_PRIVATE} from "../../lib/mcpBridge";
import {PERSON_ONLY,byPerson} from "../../lib/person";
import {speechApi} from "../../lib/speech";
import {errorText} from "../../lib/voices";
import type {StressAuditionScope} from "./StressAudition";

type Receipt = {start:number;end:number;literal:string;source:string;requested_pinyin:string;lexical_hint:string|null;
  heard_pinyin:string|null;heard_tone:number|null;assessment:"not_listened"|"listener_uncertain"|"listener_reported";take:number};

export default function PinyinReceipt({pid,bid,file,scope}:{pid:string;bid:string;file:string;scope:StressAuditionScope}){
  const {t}=useTranslation();
  const [record,setRecord]=useState<Receipt|null>();
  const [heard,setHeard]=useState("");
  const [played,setPlayed]=useState(false);
  const [saving,setSaving]=useState(false);
  const [error,setError]=useState("");
  const active=useRef(true);
  const {revision,take,activity}=scope;
  const busy=useSyncExternalStore(activity.subscribe,activity.read,activity.read).busy;
  const path="/projects/"+encodeURIComponent(pid)+"/blocks/"+encodeURIComponent(bid)+"/stress-audition";
  useEffect(()=>{
    active.current=true;
    const request=new AbortController();
    if(revision!==undefined && take && !busy) {
      postCoded<Receipt|null>(path+"/pinyin-receipt",{revision,take},request.signal).then(r=>{
        if(!request.signal.aborted && (!r || r.take===take)) setRecord(r);
      },e=>{if (!request.signal.aborted) setError(errorText(e));});
    }
    return ()=>{active.current=false;request.abort();};
  },[revision,take,path,busy]);
  const save=async(kind:"reading"|"uncertain"|"clear")=>{
    if(!record || !take || !scope.saveHearing || !scope.isCurrent() || busy || saving || !played) return;
    setSaving(true);setError("");
    try {
      await scope.saveHearing(()=>postCoded(path+"/pinyin-heard",{snapshot:{revision,take},
        heard:kind==="reading"?{kind,pinyin:heard}:{kind}}));
    }catch(e){if(active.current)setError(errorText(e));}
    finally{if(active.current)setSaving(false);}
  };
  const btn="rounded border border-[var(--color-border)] px-2 py-1 disabled:opacity-50";
  const lock=!played || busy || saving || !scope.isCurrent();
  const chars=Array.from(record?.source??"");
  return <div {...MCP_PRIVATE} className="space-y-1 rounded border border-[var(--color-border)] p-2 text-xs">
    <h4>{t("pinyinTrial.record")}</h4>
    {error && <p role="alert">{error}</p>}
    {record===null && <p role="status">{t("pinyinTrial.missing")}</p>}
    {record && <>
      <p className="whitespace-pre-wrap">{chars.slice(0,record.start).join("")}<strong>{record.literal}</strong>{chars.slice(record.end).join("")}</p>
      <p>{t("pinyinTrial.requested",{requested:record.requested_pinyin,lexical:record.lexical_hint??"—"})}</p>
      <p role="status">{record.assessment==="listener_reported" ? t("pinyinTrial.heard",{reading:record.heard_pinyin}) :
        t(record.assessment==="listener_uncertain"?"pinyinTrial.uncertain":"pinyinTrial.notHeard")}</p>
      <audio controls preload="none" src={speechApi.takeUrl(pid,file)} onEnded={()=>setPlayed(true)} aria-label={t("pinyinTrial.record")} />
      <label className="block">{t("pinyinTrial.reportHint")}
        <input {...PERSON_ONLY} type="text" autoCapitalize="off" spellCheck={false} value={heard} maxLength={12} disabled={lock}
          className="ml-1 rounded border border-[var(--color-border)] px-1" onChange={e=>setHeard(e.target.value)} />
      </label>
      <button {...PERSON_ONLY} className={btn} type="button" disabled={lock || !heard} onClick={e=>{if(byPerson(e))void save("reading");}}>{t("pinyinTrial.saveHeard")}</button>
      <button {...PERSON_ONLY} className={btn} type="button" disabled={lock} onClick={e=>{if(byPerson(e))void save("uncertain");}}>{t("pinyinTrial.uncertain")}</button>
      <button {...PERSON_ONLY} className={btn} type="button" disabled={lock || record.assessment==="not_listened"} onClick={e=>{if(byPerson(e))void save("clear");}}>{t("pinyinTrial.clear")}</button>
    </>}
  </div>;
}
