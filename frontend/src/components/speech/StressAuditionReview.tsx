import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, JobCancelledError, postCoded } from "../../lib/api";
import { followJob } from "../../lib/followJob";
import { byPerson, PERSON_ONLY } from "../../lib/person";

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
type Stress = "matches" | "different" | "unsure" | "no_data";
type Observation = "clear" | "weak" | "unclear" | "concern" | "unsure" | "not_applicable" | "no_data";
type Side = {
  issue: "unavailable" | "overlong" | null;
  stress: Stress;
  heard_syllable: number | null;
  prominence: Observation;
  clarity: Observation;
  surroundings: Observation;
};
type Report = { original: Side; candidate: Side };
type Reply = { token: string; run: string; revision: number; take: number; report: Report };
type Start = {status: "unavailable"} | {status: "queued"; job_id: string; run: string} | {status: "ready"; run: string};
type Flight = { controller: AbortController; job?: string };
type Review = "clear" | "worse" | "unsure" | "";

function cancelServer(job: string) {
  void api.cancelJob(job).catch(() => {
    // A finished job may be uncancellable. Its private result is discarded locally.
  });
}

function stopFlight(active: Flight | null) {
  if (!active || active.controller.signal.aborted) return;
  active.controller.abort();
  if (active.job) cancelServer(active.job);
}

type Props = {
  endpoint: string;
  token: string;
  revision: number;
  take: number;
  playable: boolean;
  busy: boolean;
  isCurrent: () => boolean;
  onAdopt: () => void;
};

export default function StressAuditionReview({endpoint, token, revision, take, playable, busy, isCurrent, onAdopt}: Props) {
  const {t, i18n} = useTranslation();
  const [report, setReport] = useState<Report>();
  const [pending, setPending] = useState(false);
  const [state, setState] = useState<"unavailable" | "stopped" | "">("");
  const [rest, setRest] = useState<Review>("");
  const [confirmWorse, setConfirmWorse] = useState(false);
  const flight = useRef<Flight | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      stopFlight(flight.current);
    };
  }, []);
  useEffect(() => {
    if (!playable) stopFlight(flight.current);
  }, [playable]);

  const ask = async () => {
    if (flight.current || !isCurrent()) return;
    const active: Flight = {controller: new AbortController()};
    flight.current = active;
    const valid = () => mounted.current && flight.current === active && !active.controller.signal.aborted && isCurrent();
    setPending(true);
    setState("");
    setReport(undefined);
    try {
      // Wait for the queue acknowledgement even when the editor closes; it contains the ID to cancel.
      const start = await postCoded<Start>(endpoint, {token});
      if (!valid()) {
        if (start.status === "queued") cancelServer(start.job_id);
        return;
      }
      if (start.status === "unavailable") {
        setState("unavailable");
        return;
      }
      if (start.status === "queued") {
        active.job = start.job_id;
        const done = await followJob(start.job_id, "analyze") as {ready?: boolean};
        if (!valid()) return;
        if (!done?.ready) { setState("unavailable"); return; }
      }
      const reply = await postCoded<Reply>(endpoint + "/result", {token, run: start.run}, active.controller.signal);
      if (!valid()) return;
      if (reply.token === token && reply.run === start.run && reply.revision === revision && reply.take === take && reply.report?.original && reply.report.candidate) {
        setReport(reply.report);
      } else {
        setState("unavailable");
      }
    } catch (e) {
      if (valid()) setState(e instanceof JobCancelledError ? "stopped" : "unavailable");
    } finally {
      if (flight.current === active) flight.current = null;
      if (mounted.current) setPending(false);
    }
  };

  const label = (value: Observation) => t(`stressAudition.heard_${value}` as const);
  const number = new Intl.NumberFormat(i18n.language, {useGrouping: false});
  const showSide = (side: Side, name: "original" | "candidate") => <div className="space-y-1 rounded border border-[var(--color-border)] p-2">
    <p className="font-semibold">{t(`stressAudition.${name}` as const)}</p>
    {side.issue && <p>{t(side.issue === "overlong" ? "stressAudition.jevOverlong" : "stressAudition.jevSideUnavailable")}</p>}
    <dl className="grid grid-cols-2 gap-x-2 gap-y-1">
      <dt>{t("stressAudition.jevStress")}</dt>
      <dd>{t(`stressAudition.jevStress_${side.stress}` as const, {syllable: number.format(side.heard_syllable ?? 0)})}</dd>
      <dt>{t("stressAudition.jevProminence")}</dt><dd>{label(side.prominence)}</dd>
      <dt>{t("stressAudition.jevWordClarity")}</dt><dd>{label(side.clarity)}</dd>
      <dt>{t("stressAudition.jevOtherWords")}</dt><dd>{label(side.surroundings)}</dd>
    </dl>
  </div>;
  const worse = rest === "worse";
  const mayAdopt = playable && !busy && (!worse || confirmWorse);
  return <div className="space-y-2">
    <button type="button" {...PERSON_ONLY} className={button} disabled={!playable || busy || pending} title={t("stressAudition.jevHint")}
      onClick={e => { if (byPerson(e)) void ask(); }}>{t("stressAudition.jevStart")}</button>
    {pending && <>
      <p role="status">{t("stressAudition.jevPending")}</p>
      <button type="button" className={button} disabled={state === "stopped"} onClick={() => {stopFlight(flight.current); setState("stopped");}}>
        {t("stressAudition.jevStop")}
      </button>
    </>}
    {state && <p role="status">{t(state === "stopped" ? "stressAudition.jevStopped" : "stressAudition.jevUnavailable")}</p>}
    {playable && report && <div className="space-y-1" aria-label={t("stressAudition.jevResults")}>
      <p className="text-[var(--color-muted)]">{t("stressAudition.jevHint")}</p>
      {showSide(report.original, "original")}
      {showSide(report.candidate, "candidate")}
      {report.candidate.surroundings === "concern" && report.original.surroundings !== "concern" &&
        <p role="status">{t("stressAudition.jevCheckOthers")}</p>}
    </div>}
    <label className="block">
      {t("stressAudition.restOfLine")}
      <select {...PERSON_ONLY} className="w-full rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1"
        value={rest} disabled={!playable || busy} title={t("stressAudition.restHint")}
        onChange={e => {if (byPerson(e)) {setRest(e.target.value as Review); setConfirmWorse(false);}}}>
        <option value="">{t("stressAudition.restUnchecked")}</option>
        <option value="clear">{t("stressAudition.restClear")}</option>
        <option value="unsure">{t("stressAudition.heard_unsure")}</option>
        <option value="worse">{t("stressAudition.restWorse")}</option>
      </select>
    </label>
    {rest === "unsure" && <p role="status">{t("stressAudition.restUnsure")}</p>}
    {worse && <>
      <p role="alert" className="text-[var(--color-warn)]">{t("stressAudition.restWarning")}</p>
      <label className="flex items-start gap-1">
        <input type="checkbox" {...PERSON_ONLY} checked={confirmWorse} disabled={!playable || busy}
          onChange={e => { if (byPerson(e)) setConfirmWorse(e.target.checked); }} />
        {t("stressAudition.restConfirm")}
      </label>
    </>}
    <button type="button" {...PERSON_ONLY} className={button} disabled={!mayAdopt} title={t("stressAudition.adoptHint")}
      onClick={e => { if (byPerson(e) && mayAdopt && isCurrent()) onAdopt(); }}>{t("stressAudition.adopt")}</button>
  </div>;
}
