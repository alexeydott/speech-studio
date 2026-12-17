import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { projectRev } from "../../lib/api";
import { directorApi, type CompoundEvidence, type ProsodySpan, type TakeProsody } from "../../lib/directorReview";
import { reviewButton } from "./directorReviewUi";
import { useDirectorJob } from "./useDirectorJob";

export default function DirectorProsody({pid,bid,take,flush}: {pid:string;bid:string;take:number;flush:()=>Promise<void>}) {
  const {t,i18n} = useTranslation();
  const [result,setResult] = useState<TakeProsody>();
  const job = useDirectorJob();
  const pending = useRef(false);
  const number = new Intl.NumberFormat(i18n.language,{maximumFractionDigits:2});
  const percent = new Intl.NumberFormat(i18n.language,{style:"percent",maximumFractionDigits:0});
  const current = result && result.snapshot.revision === projectRev(pid) && result.snapshot.projectId === pid &&
    result.snapshot.blockId === bid && result.snapshot.take === take ? result : undefined;

  async function inspect() {
    if (pending.current) return;
    pending.current = true;
    setResult(undefined);
    try {
      let revision: number | undefined;
      await job.run<TakeProsody>(async () => {
        await flush();
        revision = projectRev(pid);
        if (revision === undefined) throw new Error(t("directorProsody.stale"));
        return directorApi.prosody(pid,bid,take,revision);
      }, "analyze", (value) => {
        if (value?.schema !== 1 || value.snapshot?.projectId !== pid || value.snapshot.blockId !== bid ||
            value.snapshot.take !== take || value.snapshot.revision !== revision || projectRev(pid) !== revision) {
          throw new Error(t("directorProsody.stale"));
        }
        setResult(value);
      });
    } finally {
      pending.current = false;
    }
  }

  function time(e?: CompoundEvidence) {
    if (!e) return "";
    const from = e.quietFromMs ?? e.asrFromMs, to = e.quietToMs ?? e.asrToMs;
    if (!Number.isFinite(from) || !Number.isFinite(to) || from < 0 || to < from) return "";
    return t("directorProsody.interval",{from:number.format(from/1000),to:number.format(to/1000)});
  }

  const showCompound = current?.status === "ready" && current.compound?.schema === 1 ? current.compound : undefined;
  const acoustic = current?.status === "ready" && current.acoustic?.time_basis === "kept_pcm" &&
    current.acoustic.sample_rate === 16000 && current.acoustic.version === "prosody-qc-relative-v1" ? current.acoustic : undefined;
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
    <button type="button" title={t("directorProsody.hint")} className={reviewButton} onClick={() => void inspect()} disabled={job.busy}>
      {t("directorProsody.check")}
    </button>
    {job.job && <button type="button" className={reviewButton} title={t("hint.cancelWork")} onClick={job.cancel}>{t("audioTools.cancel")}</button>}
    {job.error && <p role="alert">{job.error}</p>}
    {result && !current && <p role="status">{t("directorProsody.stale")}</p>}
    {current?.status === "unavailable" && <p role="status">{t(current.reason === "ineligibleTake"
      ? "directorProsody.ineligibleTake" : "directorProsody.freshTimingRequired")}</p>}
    {current?.status === "ready" && <div role="status" className="space-y-2">
      <p>{t("directorProsody.words",{count:current.checkedWords})}</p>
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
