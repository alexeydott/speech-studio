import { useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { CompoundCheck, CompoundEvidence, ProsodySpan, TakeProsody } from "../../lib/directorReview";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import { reviewButton } from "./directorReviewUi";
import ShorterGapAudition, { type GapAudition } from "./ShorterGapAudition";

// The wire uses Unicode scalar offsets, never JavaScript's UTF-16 indexes.
const MAX_SOURCE_UNITS = 16 * 1024;
const MAX_SIDE_ROWS = 128;
const MAX_COMPOUND_SCALARS = 128;
const HYPHEN = /^[-\u00ad\u2010\u2011]$/u;
const COMPOUND = /^(?:\+?\p{Script=Cyrillic}\p{M}*)+(?:[-\u00ad\u2010\u2011](?:\+?\p{Script=Cyrillic}\p{M}*)+)+$/u;
const WORD_CHAR = /^[-\u00ad\u2010\u2011\p{L}\p{M}\p{N}_]$/u;
const SEAM_STATUSES = new Set(["quietBreak","noExtendedQuiet","unverified"]);

function knownCompoundRows(sourceText: string, receipt: CompoundCheck) {
  if (sourceText.length > MAX_SOURCE_UNITS || /[\uD800-\uDFFF]/u.test(sourceText) ||
      !Array.isArray(receipt.seams) || !Array.isArray(receipt.punctuation) ||
      receipt.seams.length + receipt.punctuation.length > MAX_SIDE_ROWS) return;
  const chars = Array.from(sourceText);
  const byEnd = new Map<number,string>();
  const seen = new Set<number>();
  const seams = receipt.seams.flatMap(row => {
    if (!row || !Array.isArray(row.compound) || row.compound.length !== 2 || !SEAM_STATUSES.has(row.status)) return [];
    const [start,end] = row.compound, after = row.after;
    if (![start,end,after].every(Number.isSafeInteger) || start < 0 || end > chars.length ||
        end-start > MAX_COMPOUND_SCALARS || after <= start || after >= end || seen.has(after) ||
        !HYPHEN.test(chars[after] ?? "") || WORD_CHAR.test(chars[start-1] ?? "") ||
        WORD_CHAR.test(chars[end] ?? "")) return [];
    const text = chars.slice(start,end).join("");
    if (!COMPOUND.test(text)) return [];
    seen.add(after);
    byEnd.set(end,text);
    return [{...row,left:chars.slice(start,after).join(""),right:chars.slice(after,end).join("")}];
  });
  const shownPunctuation = new Set<number>();
  const punctuation = receipt.punctuation.flatMap(row => {
    if (!row || !Number.isSafeInteger(row.after) || shownPunctuation.has(row.after)) return [];
    const compound = byEnd.get(row.after), mark = chars[row.after];
    if (!compound || ![",",":",";"].includes(mark)) return [];
    shownPunctuation.add(row.after);
    return [{...row,label:compound+mark}];
  });
  // An out-of-range result isn't evidence that the reading has no compounds.
  if (receipt.seams.length && !seams.length) return;
  return {seams,punctuation};
}

function originalGap(evidence: CompoundEvidence | undefined, preview: {fromMs: number; toMs: number}) {
  const fromMs = evidence?.quietFromMs, toMs = evidence?.quietToMs;
  if (typeof fromMs === "number" && typeof toMs === "number" &&
      Number.isFinite(fromMs) && Number.isFinite(toMs) &&
      fromMs >= 0 && fromMs <= preview.fromMs && toMs >= preview.toMs) return {fromMs,toMs};
}

type Props = {pid:string;bid:string;take:number;revision:number;sourceText:string;flush:()=>Promise<void>;inspect:(signal:AbortSignal)=>Promise<TakeProsody>;gapAudition?:GapAudition};
export default function DirectorProsody({pid,bid,take,revision,sourceText,flush,inspect,gapAudition}: Props) {
  const [checkedSource,setCheckedSource] = useState<string>();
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
  const current = result && checkedSource === sourceText && result.snapshot.revision === revision && result.snapshot.projectId === pid &&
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
      setCheckedSource(sourceText);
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

  const showCompound = current?.status === "ready" && current.language === "ru" && current.compound?.schema === 1
    ? knownCompoundRows(sourceText,current.compound) : undefined;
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
          {t("directorProsody.boundary",{index:index+1})} <bdi className="font-medium">{row.left}<span
            className="border-l border-[var(--color-muted)] pl-0.5">{row.right}</span></bdi>{" "}
          {t(`directorProsody.${row.status}`)} {time(row.evidence)}
          {gapAudition && row.status === "quietBreak" && row.preview && typeof row.preview.key === "string" &&
            /^[0-9a-f]{64}$/u.test(row.preview.key) &&
            Number.isFinite(row.preview.fromMs) && Number.isFinite(row.preview.toMs) &&
            row.preview.fromMs >= 0 && row.preview.toMs > row.preview.fromMs &&
            <ShorterGapAudition key={row.preview.key} gap={row.preview} observed={originalGap(row.evidence,row.preview)}
              after={row.after} audition={gapAudition} />}
        </li>)}</ul> : <p>{t("directorProsody.noCompounds")}</p>}
        {showCompound.punctuation.length > 0 && <>
          <p className="font-medium">{t("directorProsody.punctuation")}</p>
          <ul>{showCompound.punctuation.map((row,index) => <li key={row.after}>
            {t("directorProsody.boundary",{index:index+1})} <bdi className="font-medium">{row.label}</bdi>{" "}
            {time(row.evidence) || t("directorProsody.unverified")}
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
