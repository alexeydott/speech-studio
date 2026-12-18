import { useEffect, useId, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { readingErrorKey, readingProfiles, isReadingProfile, MAX_READING_SEGMENTS, MAX_READING_TEXT_BYTES, type ReadingActions, type ReadingPreview,
  type ReadingProfileId, type ReadingRange, type ReadingReceipt, type ReadingView } from "../../lib/performance/readingEditor";
import { insertReadingRange, readingSelection } from "../../lib/performance/readingRanges";
import type { BeginEditorWrite } from "../../lib/performance/editor";
import { reviewButton } from "../speech/directorReviewUi";

const field = "w-full rounded-lg border border-[var(--color-border)] bg-[var(--color-surface)] p-2 text-sm";
const muted = "text-[var(--color-muted)]";
const warning = "text-[var(--color-warn)]";
const noticeKind = {undone:"undone",stale:"stale",unconfirmed:"unconfirmed"} as const;
const provenanceKeys = {explicit:"readingEditor.origin.explicit",inherited:"readingEditor.origin.inherited",unresolved:"readingEditor.origin.unresolved"} as const;
const profileKey = (profile: ReadingProfileId) => profile === "ru@1" ? "readingEditor.russian" : "readingEditor.chinese";

export default function ReadingEditor({action, focusOpen, beginWrite, writeBlocked}: {action?: ReadingActions; focusOpen?: boolean; beginWrite?:BeginEditorWrite; writeBlocked?:boolean}) {
  const {t} = useTranslation();
  const [receipt, setReceipt] = useState<ReadingReceipt>();
  const [undoing, setUndoing] = useState(false);
  const [notice, setNotice] = useState<"undone" | "stale" | "unconfirmed">();
  const undoActive = useRef(false);
  const openButton = useRef<HTMLButtonElement>(null);
  const didFocus = useRef(false);
  const viewKey = action?.viewKey;
  useEffect(() => {
    if (focusOpen && !didFocus.current && openButton.current) {
      didFocus.current = true;
      openButton.current.focus();
    }
  }, [focusOpen, viewKey]);
  async function undo() {
    if (!receipt || !action?.canUndo(receipt) || undoActive.current) return;
    const release=beginWrite?.();
    if (beginWrite && !release) return;
    undoActive.current = true;
    setUndoing(true);
    try {
      await action.undo(receipt);
      setNotice(noticeKind.undone);
    } catch { setNotice(noticeKind.stale); }
    finally { release?.(); setReceipt(undefined); setUndoing(false); undoActive.current = false; }
  }
  if (!action && !receipt && !notice) return null;
  const stale = !!action && !!receipt && action.revision >= receipt.revision && !action.canUndo(receipt);
  return <section className="space-y-2 rounded-lg border border-[var(--color-border)] p-3" aria-label={t("readingEditor.title")}>
    <h3 className="font-medium">{t("readingEditor.title")}</h3>
    {receipt && <div className="flex flex-wrap items-center gap-2">
      <span role="status">{t(stale ? "readingEditor.undoStale" : "readingEditor.saved")}</span>
      <button type="button" className={reviewButton} {...PERSON_ONLY} disabled={writeBlocked || undoing || !action?.canUndo(receipt)}
        onClick={e => { if (byPerson(e)) void undo(); }}>{t("readingEditor.undo")}</button>
    </div>}
    {notice && <p role={notice === "unconfirmed" ? "alert" : "status"}>{t(notice === "undone"
      ? "readingEditor.undone" : notice === "stale" ? "readingEditor.undoStale" : "readingEditor.unconfirmed")}</p>}
    {action && <ReadingForm key={action.viewKey} action={action} openButton={openButton} beginWrite={beginWrite} writeBlocked={writeBlocked} onSaved={next => {setNotice(undefined);setReceipt(next);}}
      onUnconfirmed={() => setNotice(noticeKind.unconfirmed)} />}
  </section>;
}

function ReadingForm({action, openButton, onSaved, onUnconfirmed, beginWrite, writeBlocked}: {
  action: ReadingActions; openButton: RefObject<HTMLButtonElement | null>; onSaved: (receipt: ReadingReceipt) => void; onUnconfirmed: () => void; beginWrite?:BeginEditorWrite; writeBlocked?:boolean;
}) {
  const {t} = useTranslation();
  const id = useId();
  const [view, setView] = useState<ReadingView>();
  const [text, setText] = useState("");
  const [profile, setProfile] = useState<ReadingProfileId | "">("");
  const [rangeProfile, setRangeProfile] = useState<ReadingProfileId | "">("");
  const [segments, setSegments] = useState<ReadingRange[]>([]);
  const [confirmed, setConfirmed] = useState(false);
  const [annotationOnly, setAnnotationOnly] = useState(false);
  const [preview, setPreview] = useState<ReadingPreview>();
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const textBox = useRef<HTMLTextAreaElement>(null);
  const pending = useRef<AbortController | null>(null);
  useEffect(() => () => {pending.current?.abort();}, []);

  function clearPreview() {setPreview(undefined);setError("");}
  async function run(work: (signal: AbortSignal) => Promise<void>, mutating = false) {
    if (pending.current || saved) return;
    const release=mutating ? beginWrite?.() : undefined;
    if (mutating && beginWrite && !release) return;
    const op = new AbortController();
    pending.current = op;
    setBusy(true);
    setError("");
    try { await work(op.signal); }
    catch (e) { if (!op.signal.aborted) setError(e instanceof Error && !(e instanceof SyntaxError) && !(e instanceof TypeError) ? e.message : t("readingEditor.unavailable")); }
    finally {
      release?.();
      if (!op.signal.aborted) setBusy(false);
      if (pending.current === op) pending.current = null;
    }
  }

  function load() {
    return run(async signal => {
      const current = await action.view(signal);
      signal.throwIfAborted();
      setView(current);
      setText(current.selectedText);
      setProfile(current.profile ?? "");
      setConfirmed(current.translationConfirmed);
      setSegments(current.segments);
      setAnnotationOnly(current.annotationOnly);
    });
  }

  function changeText(value: string) {
    setText(value);
    setConfirmed(false);
    setAnnotationOnly(false);
    setSegments([]);
    clearPreview();
  }

  function addRange() {
    const input = textBox.current;
    if (!input || !rangeProfile || segments.length >= MAX_READING_SEGMENTS) return;
    clearPreview();
    try {
      const range = readingSelection(text, input.value, input.selectionStart, input.selectionEnd);
      setSegments(insertReadingRange(text, segments, {...range, profile:rangeProfile}));
      setAnnotationOnly(false);
    } catch { setError(t("readingEditor.rangeError")); }
  }

  const alternate = !!view && view.sourceText !== text;
  const tooLong = text.length > MAX_READING_TEXT_BYTES || new TextEncoder().encode(text).length > MAX_READING_TEXT_BYTES;
  const canPreview = !!view && !!profile && !tooLong && text.trim().length > 0 && (!alternate || confirmed);
  function check() {
    if (!view || !profile || !canPreview) return;
    setPreview(undefined);
    return run(async signal => {
      const checked = await action.preview(view.sourceText, {text, profile, segments, translationConfirmed:alternate && confirmed, annotationOnly}, signal);
      signal.throwIfAborted();
      setPreview(checked);
    });
  }
  function apply() {
    if (!preview) return;
    return run(async signal => {
      setPreview(undefined);
      let receipt: ReadingReceipt;
      try { receipt = await action.apply(preview); }
      catch { onUnconfirmed(); return; }
      // A committed write may refresh the context and unmount this form; the
      // receipt belongs to Delivery, never to the unmounted revision's form.
      onSaved(receipt);
      if (!signal.aborted) setSaved(true);
    },true);
  }

  if (!view) return <>
    <p className={muted}>{t("readingEditor.hint")}</p>
    <button ref={openButton} type="button" className={reviewButton} {...PERSON_ONLY} disabled={busy}
      onClick={e => {if (byPerson(e)) void load();}}>{t("readingEditor.open")}</button>
    {error && <p role="alert" className={warning}>{error}</p>}
  </>;
  const unchanged = text === view.selectedText && profile === (view.profile ?? "") &&
    confirmed === view.translationConfirmed && segments === view.segments && annotationOnly === view.annotationOnly;
  const checked = preview ?? (unchanged ? view : undefined);
  const reason = checked?.adapterReason;
  return <fieldset className="space-y-2" disabled={busy || saved}>
    <label className="block font-medium" htmlFor={id+"original"}>{t("readingEditor.original")}</label>
    <textarea id={id+"original"} className={field} rows={2} value={view.sourceText} readOnly />
    <label className="block font-medium" htmlFor={id+"reading"}>{t("readingEditor.selected")}</label>
    <textarea id={id+"reading"} ref={textBox} className={field} rows={3} value={text}
      onChange={e => {if (byPerson(e)) changeText(e.target.value);}} {...PERSON_ONLY} />
    {tooLong && <p role="alert" className={warning}>{t("readingEditor.textLimit")}</p>}
    {alternate && <div className="flex flex-wrap gap-2">
      <label className="flex items-center gap-1">
        <input type="checkbox" checked={confirmed} {...PERSON_ONLY} onChange={e => {
          if (byPerson(e)) {setConfirmed(e.target.checked);clearPreview();}
        }} />{t("readingEditor.confirmTranslation")}
      </label>
      <button type="button" className={reviewButton} {...PERSON_ONLY}
        onClick={e => {if (byPerson(e)) changeText(view.sourceText);}}>{t("readingEditor.useOriginal")}</button>
    </div>}
    <div className="flex flex-wrap items-center gap-2">
      <label htmlFor={id+"profile"}>{t("readingEditor.profile")}</label>
      <select id={id+"profile"} value={profile} {...PERSON_ONLY} onChange={e => {
        if (!byPerson(e)) return;
        setProfile(isReadingProfile(e.target.value) ? e.target.value : "");
        setConfirmed(false);setAnnotationOnly(false);clearPreview();
      }}>
        <option value="">{t("readingEditor.chooseProfile")}</option>
        {readingProfiles.map(p => <option key={p} value={p}>{t(profileKey(p))}</option>)}
      </select>
    </div>
    <div className="space-y-1">
      <p className={muted}>{t("readingEditor.rangeHint")}</p>
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={id+"range-profile"}>{t("readingEditor.rangeProfile")}</label>
        <select id={id+"range-profile"} value={rangeProfile} {...PERSON_ONLY} onChange={e => {
          if (byPerson(e)) setRangeProfile(isReadingProfile(e.target.value) ? e.target.value : "");
        }}>
          <option value="">{t("readingEditor.chooseProfile")}</option>
          {readingProfiles.map(p => <option key={p} value={p}>{t(profileKey(p))}</option>)}
        </select>
        <button type="button" className={reviewButton} disabled={tooLong || !rangeProfile || segments.length >= MAX_READING_SEGMENTS} {...PERSON_ONLY}
          onClick={e => {if (byPerson(e)) addRange();}}>{t("readingEditor.addRange")}</button>
      </div>
      {segments.length >= MAX_READING_SEGMENTS && <p className={muted}>{t("readingEditor.rangeLimit")}</p>}
      {!!segments.length && <ul className="space-y-1">
        {segments.map(row => <li className="flex flex-wrap items-center gap-2" key={row.from}>
          <q className="whitespace-pre-wrap">{row.expected}</q> <span>{t(profileKey(row.profile))}</span>
          <button type="button" className={reviewButton} {...PERSON_ONLY}
            aria-label={t("readingEditor.removeRangeNamed", {text: row.expected})}
            onClick={e => {if (byPerson(e)) {
              setSegments(segments.filter(segment => segment !== row));setAnnotationOnly(false);clearPreview();
            }}}>{t("readingEditor.removeRange")}</button>
        </li>)}
      </ul>}
    </div>
    <label className="flex items-start gap-1">
      <input type="checkbox" checked={annotationOnly} {...PERSON_ONLY} onChange={e => {
        if (byPerson(e)) {setAnnotationOnly(e.target.checked);clearPreview();}
      }} />{t("readingEditor.annotationOnly")}
    </label>
    <dl className="grid grid-cols-[auto_1fr] gap-x-2 gap-y-1">
      <dt>{t("readingEditor.sourceLanguage")}</dt><dd>{language(preview?.sourceLanguage ?? view.sourceLanguage)}</dd>
      {checked && <>
        <dt>{t("readingEditor.effectiveLanguage")}</dt><dd>{language(checked.effectiveLanguage)}</dd>
        <dt>{t("readingEditor.provenance")}</dt><dd>{t(provenanceKeys[checked.profileSource])}</dd>
        <dt>{t("readingEditor.adapter")}</dt><dd>{language(checked.engineCode)}</dd>
      </>}
    </dl>
    {reason && <p className={warning}>{t(readingErrorKey(reason))}</p>}
    {error && <p role="alert" className={warning}>{error}</p>}
    <div className="flex flex-wrap items-center gap-2">
      <button type="button" className={reviewButton} disabled={!canPreview} {...PERSON_ONLY}
        onClick={e => {if (byPerson(e)) void check();}}>{t("readingEditor.preview")}</button>
      {preview && <>
        <span role="status">{t("readingEditor.previewed")}</span>
        <button type="button" className={reviewButton} {...PERSON_ONLY}
          disabled={writeBlocked} onClick={e => {if (byPerson(e)) void apply();}}>{t("readingEditor.apply")}</button>
      </>}
    </div>
  </fieldset>;

  function language(value?: string | null) {
    return !value || value === "und" ? t("readingEditor.unknown") : <bdi>{value}</bdi>;
  }
}
