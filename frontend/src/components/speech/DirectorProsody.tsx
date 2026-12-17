import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { CompoundEvidence, ProsodySpan, TakeProsody } from "../../lib/directorReview";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import { reviewButton } from "./directorReviewUi";

type Props = {pid:string;bid:string;take:number;revision:number;flush:()=>Promise<void>;inspect:(signal:AbortSignal)=>Promise<TakeProsody>};
export default function DirectorProsody({pid,bid,take,revision,flush,inspect}: Props) {
  const {t,i18n} = useTranslation();
  const [result,setResult] = useState<TakeProsody>();
  const [busy,setBusy] = useState(false);
  const [cancelling,setCancelling] = useState(false);
  const [error,setError] = useState("");
  const operation = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => {
    operation.current?.abort();
    operation.current = null;
  }, []);
  const number = new Intl.NumberFormat(i18n.language,{maximumFractionDigits:2});
  const percent = new Intl.NumberFormat(i18n.language,{style:"percent",maximumFractionDigits:0});
  const current = result && result.snapshot.revision === revision && result.snapshot.projectId === pid &&
    result.snapshot.blockId === bid && result.snapshot.take === take ? result : undefined;

  async function run() {
    if (operation.current) return;
    const active = new AbortController();
    operation.current = active;
    setBusy(true); setCancelling(false); setError(""); setResult(undefined);
    try {
      await flush();
      active.signal.throwIfAborted();
      const value = await inspect(active.signal);
      active.signal.throwIfAborted();
      if (value?.schema !== 1 || value.snapshot?.projectId !== pid || value.snapshot.blockId !== bid ||
          value.snapshot.take !== take || value.snapshot.revision !== revision) throw new Error(t("directorProsody.stale"));
      setResult(value);
    } catch (e) {
      if (!active.signal.aborted) setError(errorText(e));
    } finally {
      if (operation.current === active) {
        operation.current = null;
        setBusy(false);
      }
    }
  }

  function time(e?: CompoundEvidence) {
    if (!e) return "";
    const from = e.quietFromMs ?? e.asrFromMs, to = e.quietToMs ?? e.asrToMs;
    if (!Number.isFinite(from) || !Number.isFinite(to) || from < 0 || to < from) return "";
    return t("directorProsody.interval",{from:number.format(from/1000),to:number.format(to/1000)});
  }

  const showCompound = current?.status === "ready" && current.compound?.schema === 1 ? current.compound : undefined;
  const observation = current?.status === "ready" ? current.acoustic : null;
  const acoustic = observation?.time_basis === "kept_pcm" && observation.sample_rate === 16000 &&
    (observation.version === "prosody-qc-relative-v1" || observation.version === "prosody-qc-relative-v2") ? observation : undefined;
  function span(value: ProsodySpan) {
    const {start_sample: from,end_sample: to} = value;
    if (!acoustic || !Number.isSafeInteger(from) || !Number.isSafeInteger(to) ||
        from < 0 || to <= from || to > acoustic.sample_count) return "";
    return t("directorProsody.interval",{from:number.format(from/acoustic.sample_rate),to:number.format(to/acoustic.sample_rate)});
  }
  const rhythm = acoustic?.rhythm?.status === "measured" ? acoustic.rhythm.metrics : undefined;
  const pitch = acoustic?.pitch?.status === "measured" ? acoustic.pitch.metrics : undefined;
  const movement = pitch?.local_movement;
  const coverage = acoustic?.pitch?.voiced_coverage;
  return <div className="space-y-1 text-xs">
    <button type="button" title={t("directorProsody.hint")} className={reviewButton} {...PERSON_ONLY}
      onClick={e => { if (byPerson(e)) void run(); }} disabled={busy}>
      {t("directorProsody.check")}
    </button>
    {busy && <button type="button" className={reviewButton} title={t("hint.cancelWork")} disabled={cancelling} onClick={() => {
      setCancelling(true);
      operation.current?.abort();
    }}>{t("audioTools.cancel")}</button>}
    {error && <p role="alert">{error}</p>}
    {result && !current && <p role="status">{t("directorProsody.stale")}</p>}
    {current?.status === "unavailable" && <p role="status">{t(current.reason === "ineligibleTake"
      ? "directorProsody.ineligibleTake" : "directorProsody.freshTimingRequired")}</p>}
    {current?.status === "ready" && <div role="status" className="space-y-2">
      <p>{t("directorProsody.words",{count:current.checkedWords})}</p>
      {current.language === "ru" && !showCompound && <p>{t("directorProsody.compounds")}: {t("directorProsody.notMeasured")}</p>}
      {showCompound && <div className="space-y-1">
        <p className="font-medium">{t("directorProsody.compounds")}</p>
        {showCompound.seams.length ? <ul>{showCompound.seams.map((row,index) => <li key={row.after}>
          {t("directorProsody.boundary",{index:index+1})} {t(`directorProsody.${row.status}`)} {time(row.evidence)}
        </li>)}</ul> : <p>{t("directorProsody.noCompounds")}</p>}
        {showCompound.punctuation.length > 0 && <>
          <p className="font-medium">{t("directorProsody.punctuation")}</p>
          <ul>{showCompound.punctuation.map((row,index) => <li key={row.after}>
            {t("directorProsody.boundary",{index:index+1})} {time(row.evidence) || t("directorProsody.unverified")}
          </li>)}</ul>
        </>}
      </div>}
      <div className="space-y-1">
        <p className="font-medium">{t("directorProsody.rhythm")}</p>
        {rhythm ? <>
          {rhythm.active_span && <p>{t("directorProsody.activeSpan")} {span(rhythm.active_span)}</p>}
          <p>{t("directorProsody.stableQuiet",{count:rhythm.stable_quiet_count})}</p>
          {rhythm.stable_quiet.length > 0 && <ul>{rhythm.stable_quiet.map(row => <li key={row.span.start_sample}>{span(row.span)}</li>)}</ul>}
          {rhythm.thresholds_disagree && <p>{t("directorProsody.thresholdSensitive")}</p>}
        </> : <p>{t("directorProsody.notMeasured")}</p>}
        <p className="font-medium">{t("directorProsody.pitch")}</p>
        {pitch && Number.isFinite(pitch.span_p10_p90_st) ? <>
          <p>{t("directorProsody.pitchSpan",{value:number.format(pitch.span_p10_p90_st)})}</p>
          {typeof coverage === "number" && Number.isFinite(coverage) && coverage >= 0 && coverage <= 1 &&
            <p>{t("directorProsody.voicedCoverage",{value:percent.format(coverage)})}</p>}
          {movement && movement.jump_count > 0 && <>
            <p>{t("directorProsody.motion",{count:movement.jump_count})}</p>
            <ul>{movement.jumps.map(jump => <li key={jump.span.start_sample}>{span(jump.span)} {t("directorProsody.shift",{value:number.format(jump.delta_st)})}</li>)}</ul>
          </>}
        </> : <p>{t("directorProsody.notMeasured")}</p>}
        {!acoustic && <p>{t("directorProsody.acousticLimit")}</p>}
        <p>{t("directorProsody.noIntent")}</p>
      </div>
      <p>{t("directorProsody.listen",{take})}</p>
    </div>}
  </div>;
}
