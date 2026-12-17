import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { PrivateLineAudition as Driver, PrivateLinePlan } from "../../lib/performance/lineEditor";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import { reviewButton } from "../speech/directorReviewUi";

export default function PrivateLineAudition({ review, driver }: { review: string; driver: Driver }) {
  const help = useActingHelp("privateAudio", "losses");
  const { t } = useTranslation();
  const [plan, setPlan] = useState<PrivateLinePlan>();
  const [approved, setApproved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [url, setUrl] = useState("");
  const token = useRef<AbortController | null>(null);
  const objectUrl = useRef("");
  const player = useRef<HTMLAudioElement | null>(null);

  const attach = useCallback((element: HTMLAudioElement | null) => {
    if (!element && player.current && !player.current.paused) player.current.pause();
    player.current = element;
  }, []);

  const release = useCallback(() => {
    if (player.current && !player.current.paused) player.current.pause();
    if (objectUrl.current) URL.revokeObjectURL(objectUrl.current);
    objectUrl.current = "";
    setUrl("");
  }, []);
  useEffect(() => {
    if (!url) return;
    const timer = window.setTimeout(release,120_000);
    return () => window.clearTimeout(timer);
  }, [url,release]);

  useEffect(() => () => {
    token.current?.abort();
    if (objectUrl.current) URL.revokeObjectURL(objectUrl.current);
  }, []);

  async function run(render: boolean) {
    if (token.current) return;
    if (render && (!plan || (plan.plan.losses.length > 0 && !approved))) return;
    if (render && !document.createElement("audio").canPlayType("audio/flac")) {
      release(); setError(t("actingPrivate.decodeUnavailable")); return;
    }
    const operation = new AbortController();
    token.current = operation;
    release(); setBusy(true); setError(""); setPlan(undefined); setApproved(false);
    try {
      if (!render) {
        const reply = await driver.preview(review,operation.signal);
        if (!operation.signal.aborted) setPlan(reply);
      } else if (plan) {
        const result = await driver.audition(plan,plan.plan.losses,operation.signal);
        if (operation.signal.aborted) return;
        const src = URL.createObjectURL(result);
        objectUrl.current = src;
        setUrl(src);
      }
    } catch (e) {
      if (!operation.signal.aborted) setError(errorText(e));
    } finally {
      if (token.current === operation) { token.current = null; setBusy(false); }
    }
  }

  return <section className="space-y-2 rounded border p-2">
    <ActingHelpNotes help={help} visible="privateAudio" />
    <p>{t("actingPrivate.lifetime")} {t("actingPrivate.browserLifetime")}</p>
    <button {...help.control("privateAudio")} type="button" className={reviewButton} disabled={busy} onClick={() => void run(false)}>{t("actingPrivate.preview")}</button>
    {plan && <div className="space-y-1">
      <p>{plan.plan.engine} · {plan.plan.voiceId}</p>
      <ul>{[...new Set([...plan.limitations,...plan.plan.losses])].map(item => <li key={item}>{item}</li>)}</ul>
      {plan.plan.losses.length > 0 && <label><input {...help.control("losses")} type="checkbox" {...PERSON_ONLY} checked={approved}
        onChange={event => { if (byPerson(event)) setApproved(event.target.checked); }} /> {t("styleEditor.losses")}</label>}
      <button {...help.control("privateAudio")} type="button" {...PERSON_ONLY} className={reviewButton} disabled={busy || (!!plan.plan.losses.length && !approved)}
        onClick={event => { if (byPerson(event)) void run(true); }}>{t("actingPrivate.render")}</button>
    </div>}
    {busy && <button {...help.control("privateAudio")} type="button" className={reviewButton} onClick={() => {
      token.current?.abort(); token.current = null; setBusy(false); release();
    }}>{t("audioTools.cancel")}</button>}
    {url && <audio {...help.control("privateAudio")} ref={attach} controls preload="none" src={url} aria-label={t("actingPrivate.audio")}
      onError={() => { release(); setError(t("actingPrivate.decodeUnavailable")); }} />}
    {error && <p role="alert">{error}</p>}
  </section>;
}
