import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import type { SpeechProject } from "../../lib/speech";
import type { SceneActions, ScenePreview } from "../../lib/performance/editor";
import type { ScenePlan } from "../../lib/performance/types";
import SceneTransitionEditor from "./SceneTransitionEditor";
import { reviewButton } from "../speech/directorReviewUi";

export default function SceneReview({ project, actions, onJump, initialChapter }: {
  initialChapter?: string; project: SpeechProject; actions?: SceneActions; onJump: (block: string) => void;
}) {
  const help = useActingHelp("scene", "cue");
  const { t } = useTranslation();
  const [chapterId, setChapter] = useState(initialChapter ?? project.chapters[0]?.id ?? "");
  const [draftState, setDraft] = useState<{ value: ScenePlan; revision: number }>();
  const draft = draftState?.revision === actions?.revision ? draftState?.value : undefined;
  const [preview, setPreview] = useState<ScenePreview>();
  const [selected, setSelected] = useState<string[]>([]);
  const [receipt, setReceipt] = useState<{revision: number; undo_id: string}>();
  const [cueBlock, setCueBlock] = useState("");
  const [cueRole, setCueRole] = useState("");
  const [cueMood, setCueMood] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const op = useRef<AbortController | null>(null);
  useEffect(() => () => { op.current?.abort(); }, []);

  const chapter = project.chapters.find(c => c.id === chapterId);
  const lines = chapter?.blocks.filter(b => !b.hidden) ?? [];
  const profiles = project.performance?.characters ?? [];
  const saved = project.performance?.scenes?.filter(s => s.chapter === chapterId) ?? [];
  const view = preview && preview.revision === actions?.revision ? preview : undefined;
  const wanted = view ? [...new Set(view.rows.map(row => row.sceneId))] : [];
  const undo = receipt && receipt.revision === actions?.revision ? receipt.undo_id : undefined;

  function update(value?: ScenePlan) {
    op.current?.abort();
    setPreview(undefined);
    setSelected([]);
    setError("");
    const order = new Map(lines.map((line, index) => [line.id, index]));
    setDraft(value && actions ? { value: { ...value, changes: [...value.changes].sort((a,b) =>
      (order.get(a.blockId) ?? Infinity) - (order.get(b.blockId) ?? Infinity)) }, revision: actions.revision } : undefined);
  }

  function newDraft() {
    if (!lines.length) return;
    update({
      id: crypto.randomUUID(), chapter: chapterId, firstBlock: lines[0].id, lastBlock: lines.at(-1)!.id,
      participants: [], addressees: [], intent: "", changes: [], tempoMarks: [], transitions: [], origin: "user", reset: true,
    });
  }

  async function previewDraft() {
    if (!actions || !draft || busy) return;
    const request = new AbortController();
    op.current = request;
    setPreview(undefined); setSelected([]); setError(""); setBusy(true);
    try {
      const all = [...saved.filter(s => s.id !== draft.id), draft];
      const result = await actions.preview(chapterId, all, request.signal);
      if (!request.signal.aborted) setPreview(result);
    } catch (e) { if (!request.signal.aborted) setError(errorText(e)); }
    finally { if (op.current === request) { op.current = null; setBusy(false); } }
  }

  async function mutate(restore: boolean) {
    if (!actions || busy || (restore ? !undo : !view || !selected.length)) return;
    setBusy(true);
    setError("");
    try {
      if (restore && undo) { await actions.undo(undo); setReceipt(undefined); }
      else if (view) { setReceipt(await actions.apply(view.plan_id, selected)); setDraft(undefined); }
      setPreview(undefined);
      setSelected([]);
    } catch (e) { setError(errorText(e)); setPreview(undefined); setSelected([]); }
    finally { setBusy(false); }
  }

  function blockOptions() {
    return lines.map((line, index) => <option key={line.id} value={line.id}>{index + 1}. {line.speaker}: {line.text.slice(0, 64)}</option>);
  }

  if (!actions) return null;
  return <details open={initialChapter ? true : undefined} className="space-y-2 rounded-md border border-[var(--color-border)] p-2">
    <summary {...help.control("scene")}>{t("actingScenes.title")}</summary>
    <ActingHelpNotes help={help} visible="scene" />
    <fieldset disabled={busy || !actions} className="space-y-2">
      <label>{t("actingScenes.chapter")} <select {...help.control("scene")} className={reviewButton} value={chapterId} onChange={e => { setChapter(e.target.value); update(); }}>
        {project.chapters.map((c, i) => <option key={c.id} value={c.id}>{c.title || i + 1}</option>)}
      </select></label>
      <button {...help.control("scene")} type="button" className={reviewButton} disabled={!lines.length || !profiles.length} onClick={newDraft}>{t("actingScenes.newScene")}</button>
      {saved.map((s, i) => <button {...help.control("scene")} type="button" className={reviewButton} key={s.id} onClick={() => update(s)}>{i + 1}. {s.intent}</button>)}
      {!profiles.length && <p>{t("actingScenes.noRoles")}</p>}
      {draft && <section className="grid gap-2">
        <label>{t("actingScenes.first")} <select {...help.control("scene")} value={draft.firstBlock} onChange={e => update({ ...draft, firstBlock: e.target.value })}>{blockOptions()}</select></label>
        <label>{t("actingScenes.last")} <select {...help.control("scene")} value={draft.lastBlock} onChange={e => update({ ...draft, lastBlock: e.target.value })}>{blockOptions()}</select></label>
        <label>{t("styleEditor.intent")} <input {...help.control("scene")} className={reviewButton} value={draft.intent} onChange={e => update({ ...draft, intent: e.target.value })} /></label>
        <div>{profiles.map(profile => <label key={profile.id} className="mr-2">
          <input {...help.control("scene")} type="checkbox" checked={draft.participants.includes(profile.id)} onChange={e => update({
            ...draft, participants: e.target.checked ? [...draft.participants, profile.id] : draft.participants.filter(id => id !== profile.id),
          })} /> {profile.speaker}</label>)}</div>
        <div>{t("styleEditor.addressee")}: {profiles.filter(p => draft.participants.includes(p.id)).map(profile => <label key={profile.id} className="mr-2">
          <input {...help.control("scene")} type="checkbox" checked={draft.addressees.includes(profile.id)} onChange={e => update({
            ...draft, addressees: e.target.checked ? [...draft.addressees, profile.id] : draft.addressees.filter(id => id !== profile.id),
          })} /> {profile.speaker}</label>)}</div>
        <div className="flex flex-wrap gap-2">
          <label>{t("actingScenes.cue")} <select {...help.control("cue")} value={cueBlock} onChange={e => { setCueBlock(e.target.value); setCueRole(""); setCueMood(""); }}>
            <option value="">—</option>{blockOptions()}
          </select></label>
          <select {...help.control("cue")} aria-label={t("actingScenes.role")} value={cueRole} onChange={e => { setCueRole(e.target.value); setCueMood(""); }}>
            <option value="">—</option>
            {profiles.filter(p => draft.participants.includes(p.id) && lines.find(l => l.id === cueBlock)?.speaker === p.speaker)
              .map(p => <option key={p.id} value={p.id}>{p.speaker}</option>)}
          </select>
          <select {...help.control("cue")} aria-label={t("styleEditor.mood")} value={cueMood} onChange={e => setCueMood(e.target.value)}>
            <option value="">{t("actingScenes.reset")}</option>
            {Object.keys(profiles.find(p => p.id === cueRole)?.moods ?? {}).map(m => <option key={m} value={m}>{m}</option>)}
          </select>
          <button {...help.control("scene")} type="button" className={reviewButton} disabled={!cueBlock || !cueRole || !draft.participants.includes(cueRole)} onClick={() => update({
            ...draft, changes: [...draft.changes.filter(c => c.blockId !== cueBlock || c.characterId !== cueRole),
              { blockId: cueBlock, characterId: cueRole, moodId: cueMood || undefined, reset: !cueMood, origin: "user" }],
          })}>{t("actingScenes.cue")}</button>
        </div>
        {draft.changes.map((c,i) => <button {...help.control("scene")} type="button" className={reviewButton} key={i}
          disabled={draft.transitionDetails?.some(detail => detail.blockId === c.blockId)}
          onClick={() => update({ ...draft, changes: draft.changes.filter((_,j) => i !== j) })}>
          {c.blockId} · {c.moodId || t("actingScenes.reset")} ×</button>)}
        {(!!draft.changes.length || saved.some(scene => scene.id === draft.id)) && <SceneTransitionEditor key={draft.id + "@" + actions.revision} scene={draft} lines={lines} profiles={profiles} onEdit={update}
          suggest={saved.some(scene => scene.id === draft.id) ? actions.suggest : undefined} />}
        <label><input {...help.control("scene")} type="checkbox" checked={draft.reset} onChange={e => update({ ...draft, reset: e.target.checked })} /> {t("actingScenes.reset")}</label>
        <button {...help.control("scene")} type="button" className={reviewButton} disabled={!draft.intent.trim() || !draft.participants.length} onClick={() => void previewDraft()}>{t("styleEditor.preview")}</button>
        <button {...help.control("scene")} type="button" className={reviewButton} onClick={() => update()}>{t("common.cancel")}</button>
      </section>}
      {view && <section className="space-y-2">
        <p>{t("actingScenes.noRender")}</p>
        {wanted.map(id => <fieldset key={id} className="space-y-1 border rounded p-2">
          <legend>{view.rows.find(row => row.sceneId === id)?.intent}</legend>
          <label><input {...help.control("scene")} type="checkbox" checked={selected.includes(id)} onChange={e => setSelected(e.target.checked ? [...selected, id] : selected.filter(x => x !== id))} /> {t("actingScenes.select")}</label>
          <ul>{view.rows.filter(row => row.sceneId === id).map(row => <li key={row.blockId}>
            <button {...help.control("scene")} type="button" className="underline" onClick={() => onJump(row.blockId)}>{row.blockId}</button>
            {" · "}{profiles.find(p => p.id === row.characterId)?.speaker ?? row.characterId}
            {" · "}{row.state.fromStyle ?? "—"} → {row.state.style ?? "—"}
            {row.state.mood && ` · ${row.state.mood}`}
            {Number.isFinite(row.state.fraction) && row.state.fraction < 1 && ` · ${Math.round(row.state.fraction * 100)}%`}
            {row.state.source && ` · ${row.state.source}`}
            {row.protected && ` · ${t("actingScenes.protected")}`}
            {row.manual && ` · ${t("actingScenes.manual")}`}
          </li>)}</ul>
        </fieldset>)}
        <button {...help.control("scene")} type="button" className={reviewButton} {...PERSON_ONLY} disabled={!selected.length} onClick={e => { if (byPerson(e)) void mutate(false); }}>
          {t("styleEditor.apply")}
        </button>
      </section>}
      {undo && <button {...help.control("scene")} type="button" className={reviewButton} {...PERSON_ONLY} onClick={e => { if (byPerson(e)) void mutate(true); }}>{t("actingScenes.undo")}</button>}
    </fieldset>
    {error && <p role="alert">{error}</p>}
  </details>;
}
