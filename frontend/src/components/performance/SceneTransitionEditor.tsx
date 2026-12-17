import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SceneActions, SceneCue } from "../../lib/performance/editor";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import type { Block } from "../../lib/speech";
import type { CharacterProfile, SceneAction, ScenePlan } from "../../lib/performance/types";
import { removeTransition, setTransition, transitionWindow } from "../../lib/performance/sceneTransitions";
import { reviewButton } from "../speech/directorReviewUi";

const actions = ["hide", "persuade", "interrupt", "ask", "exclaim", "unknown"] as const;

export default function SceneTransitionEditor({ scene, lines, profiles, onEdit, suggest }: {
  scene: ScenePlan; lines: Block[]; profiles: CharacterProfile[]; onEdit: (scene: ScenePlan) => void; suggest?: SceneActions["suggest"];
}) {
  const help = useActingHelp("cue");
  const { t } = useTranslation();
  const group = useId();
  const [blockId, setBlock] = useState("");
  const [until, setUntil] = useState("");
  const [steps, setSteps] = useState(1);
  const [immediate, setImmediate] = useState(true);
  const [action, setAction] = useState<SceneAction>("unknown");
  const [strength, setStrength] = useState(0.5);
  const [suggestion, setSuggestion] = useState<SceneCue | null>();
  const [suggestionError, setSuggestionError] = useState("");
  const [waiting, setWaiting] = useState(false);
  const pending = useRef<AbortController | null>(null);
  useEffect(() => () => { pending.current?.abort(); }, []);
  const [addressee, setAddressee] = useState("");
  const selected = scene.changes.find(c => c.blockId === blockId);
  const start = lines.findIndex(l => l.id === scene.firstBlock);
  const end = lines.findIndex(l => l.id === scene.lastBlock);
  const inScene = start >= 0 && end >= start ? lines.slice(start,end + 1)
    .filter(line => profiles.some(p => p.speaker === line.speaker && scene.participants.includes(p.id))) : [];
  const role = selected?.characterId ?? profiles.find(p => p.speaker === inScene.find(l => l.id === blockId)?.speaker)?.id;
  const recipients = profiles.filter(p => scene.participants.includes(p.id) || scene.addressees.includes(p.id));
  const window = transitionWindow(scene, lines, blockId, until || undefined);
  const allowedEnds = transitionWindow(scene, lines, blockId).ends;
  const count = immediate ? 1 : steps;
  const valid = !!selected && !!window.own && Number.isInteger(count) && count > 0 && count <= window.own &&
    (!addressee || recipients.some(p => p.id === addressee));

  function pick(id: string) {
    pending.current?.abort();
    pending.current = null;
    setWaiting(false);
    setSuggestion(undefined);
    setSuggestionError("");
    const stored = scene.transitionDetails?.find(d => d.blockId === id);
    setBlock(id);
    setUntil(stored?.untilBlock ?? "");
    setSteps(stored?.steps ?? 1);
    setImmediate(!stored || stored.steps === 1);
    setAction(stored?.action ?? "unknown");
    setStrength(stored?.strength ?? 0.5);
    setAddressee(stored?.addressee ?? "");
  }

  async function reviewSuggestion() {
    if (!suggest || !role || pending.current) return;
    const op = new AbortController();
    pending.current = op;
    setSuggestion(undefined);
    setSuggestionError("");
    setWaiting(true);
    try {
      const cue = await suggest(scene.chapter, blockId, op.signal);
      if (op.signal.aborted) return;
      if (cue && (cue.characterId !== role || (cue.addressee && !recipients.some(p => p.id === cue.addressee)))) {
        throw new Error(t("speech.deliveryChanged"));
      }
      setSuggestion(cue);
    } catch (e) {
      if (!op.signal.aborted) setSuggestionError(errorText(e));
    } finally {
      if (pending.current === op) { pending.current = null; setWaiting(false); }
    }
  }

  return <fieldset className="grid gap-2 rounded border p-2">
    <legend>{t("actingScenes.transition")}</legend>
    <ActingHelpNotes help={help} visible="cue" />
    <label>{t("actingScenes.cue")} <select {...help.control("cue")} value={blockId} onChange={e => pick(e.target.value)}>
      <option value="">—</option>
      {inScene.filter(line => suggest || scene.changes.some(c => c.blockId === line.id))
        .map(line => <option key={line.id} value={line.id}>{line.text.slice(0,64)}</option>)}
    </select></label>
    {!!role && <>
      {suggest && <button {...help.control("cue")} type="button" {...PERSON_ONLY} className={reviewButton} disabled={waiting}
        onClick={e => { if (byPerson(e)) void reviewSuggestion(); }}>{t("actingScenes.suggest")}</button>}
      {suggestionError && <p role="alert">{suggestionError}</p>}
      {suggestion === null && <p role="status">{t("actingScenes.noSuggestion")}</p>}
      {suggestion && <div className="rounded border p-2">
        <p>{suggestion.language} · {t(`actingScenes.${suggestion.action}`)} · {Math.round(suggestion.strength * 100)}%</p>
        <q>{suggestion.evidence.expected}</q>
        <button {...help.control("cue")} type="button" {...PERSON_ONLY} className={reviewButton} onClick={e => {
          if (!byPerson(e)) return;
          setAction(suggestion.action);
          setStrength(suggestion.strength);
          setAddressee(suggestion.addressee ?? "");
          setSuggestion(undefined);
        }}>{t("actingScenes.copySuggestion")}</button>
      </div>}
      {selected && <p>{t("styleEditor.mood")}: {selected.moodId ?? t("actingScenes.reset")}</p>}
      <label>{t("actingScenes.action")} <select {...help.control("cue")} value={action} onChange={e => setAction(e.target.value as SceneAction)}>
        {actions.map(a => <option key={a} value={a}>{t(`actingScenes.${a}`)}</option>)}
      </select></label>
      <label>{t("actingScenes.strength")} {Math.round(strength * 100)}% <input {...help.control("cue")} type="range" min={0} max={1} step={0.05}
        value={strength} onChange={e => setStrength(e.target.valueAsNumber)} /></label>
      <label>{t("styleEditor.addressee")} <select {...help.control("cue")} value={addressee} onChange={e => setAddressee(e.target.value)}>
        <option value="">—</option>{recipients.map(p => <option key={p.id} value={p.id}>{p.speaker}</option>)}
      </select></label>
      <label>{t("actingScenes.until")} <select {...help.control("cue")} value={until} onChange={e => setUntil(e.target.value)}>
        <option value="">{t("actingScenes.noEnd")}</option>
        {allowedEnds.map(l => <option key={l.id} value={l.id}>{l.text.slice(0,64)}</option>)}
      </select></label>
      <label><input {...help.control("cue")} type="radio" name={group} checked={immediate} onChange={() => setImmediate(true)} /> {t("actingScenes.now")}</label>
      <label><input {...help.control("cue")} type="radio" name={group} checked={!immediate} onChange={() => {setImmediate(false);setSteps(Math.min(window.own, Math.max(2, steps)));}} /> {t("actingScenes.gradual")}</label>
      {!immediate && <label>{t("actingScenes.ownLines")} <input {...help.control("cue")} type="number" min={1} max={window.own} value={Number.isNaN(steps) ? "" : steps}
        onChange={e => setSteps(e.target.valueAsNumber)} /></label>}
      <p role="status">{t("actingScenes.ownLines")}: {window.own}</p>
      <button {...help.control("cue")} type="button" className={reviewButton} disabled={!valid} onClick={() => onEdit(setTransition(scene, {
        id: scene.transitionDetails?.find(d => d.blockId === blockId)?.id ?? crypto.randomUUID(),
        blockId, action, strength, steps: count, addressee: addressee || undefined, untilBlock: until || undefined,
      }))}>{t("actingScenes.stageTransition")}</button>
    </>}
    {scene.transitionDetails?.map(detail => <p key={detail.id}>
      {detail.blockId} · {t(`actingScenes.${detail.action}`)} · {detail.steps} · {Math.round(detail.strength * 100)}%
      {" "}<button {...help.control("cue")} type="button" className={reviewButton} onClick={() => onEdit(removeTransition(scene,detail.id))}>{t("actingScenes.removeTransition")}</button>
    </p>)}
  </fieldset>;
}
