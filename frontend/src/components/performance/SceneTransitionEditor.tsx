import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Block } from "../../lib/speech";
import type { CharacterProfile, SceneAction, ScenePlan } from "../../lib/performance/types";
import { removeTransition, setTransition, transitionWindow } from "../../lib/performance/sceneTransitions";
import { reviewButton } from "../speech/directorReviewUi";

const actions = ["hide", "persuade", "interrupt", "ask", "exclaim", "unknown"] as const;

export default function SceneTransitionEditor({ scene, lines, profiles, onEdit }: {
  scene: ScenePlan; lines: Block[]; profiles: CharacterProfile[]; onEdit: (scene: ScenePlan) => void;
}) {
  const { t } = useTranslation();
  const group = useId();
  const [blockId, setBlock] = useState("");
  const [until, setUntil] = useState("");
  const [steps, setSteps] = useState(1);
  const [immediate, setImmediate] = useState(true);
  const [action, setAction] = useState<SceneAction>("unknown");
  const [strength, setStrength] = useState(0.5);
  const [addressee, setAddressee] = useState("");
  const selected = scene.changes.find(c => c.blockId === blockId);
  const recipients = profiles.filter(p => scene.participants.includes(p.id) || scene.addressees.includes(p.id));
  const window = transitionWindow(scene, lines, blockId, until || undefined);
  const allowedEnds = transitionWindow(scene, lines, blockId).ends;
  const count = immediate ? 1 : steps;
  const valid = !!selected && !!window.own && Number.isInteger(count) && count > 0 && count <= window.own &&
    (!addressee || recipients.some(p => p.id === addressee));

  function pick(id: string) {
    const stored = scene.transitionDetails?.find(d => d.blockId === id);
    setBlock(id);
    setUntil(stored?.untilBlock ?? "");
    setSteps(stored?.steps ?? 1);
    setImmediate(!stored || stored.steps === 1);
    setAction(stored?.action ?? "unknown");
    setStrength(stored?.strength ?? 0.5);
    setAddressee(stored?.addressee ?? "");
  }

  return <fieldset className="grid gap-2 rounded border p-2">
    <legend>{t("actingScenes.transition")}</legend>
    <label>{t("actingScenes.cue")} <select value={blockId} onChange={e => pick(e.target.value)}>
      <option value="">—</option>
      {scene.changes.map(c => <option key={c.blockId} value={c.blockId}>
        {lines.find(l => l.id === c.blockId)?.text.slice(0,64) ?? c.blockId}
      </option>)}
    </select></label>
    {selected && <>
      <p>{t("styleEditor.mood")}: {selected.moodId ?? t("actingScenes.reset")}</p>
      <label>{t("actingScenes.action")} <select value={action} onChange={e => setAction(e.target.value as SceneAction)}>
        {actions.map(a => <option key={a} value={a}>{t(`actingScenes.${a}`)}</option>)}
      </select></label>
      <label>{t("actingScenes.strength")} {Math.round(strength * 100)}% <input type="range" min={0} max={1} step={0.05}
        value={strength} onChange={e => setStrength(e.target.valueAsNumber)} /></label>
      <label>{t("styleEditor.addressee")} <select value={addressee} onChange={e => setAddressee(e.target.value)}>
        <option value="">—</option>{recipients.map(p => <option key={p.id} value={p.id}>{p.speaker}</option>)}
      </select></label>
      <label>{t("actingScenes.until")} <select value={until} onChange={e => setUntil(e.target.value)}>
        <option value="">{t("actingScenes.noEnd")}</option>
        {allowedEnds.map(l => <option key={l.id} value={l.id}>{l.text.slice(0,64)}</option>)}
      </select></label>
      <label><input type="radio" name={group} checked={immediate} onChange={() => setImmediate(true)} /> {t("actingScenes.now")}</label>
      <label><input type="radio" name={group} checked={!immediate} onChange={() => {setImmediate(false);setSteps(Math.min(window.own, Math.max(2, steps)));}} /> {t("actingScenes.gradual")}</label>
      {!immediate && <label>{t("actingScenes.ownLines")} <input type="number" min={1} max={window.own} value={Number.isNaN(steps) ? "" : steps}
        onChange={e => setSteps(e.target.valueAsNumber)} /></label>}
      <p role="status">{t("actingScenes.ownLines")}: {window.own}</p>
      <button type="button" className={reviewButton} disabled={!valid} onClick={() => onEdit(setTransition(scene, {
        id: scene.transitionDetails?.find(d => d.blockId === blockId)?.id ?? crypto.randomUUID(),
        blockId, action, strength, steps: count, addressee: addressee || undefined, untilBlock: until || undefined,
      }))}>{t("actingScenes.stageTransition")}</button>
    </>}
    {scene.transitionDetails?.map(detail => <p key={detail.id}>
      {detail.blockId} · {t(`actingScenes.${detail.action}`)} · {detail.steps} · {Math.round(detail.strength * 100)}%
      {" "}<button type="button" className={reviewButton} onClick={() => onEdit(removeTransition(scene,detail.id))}>{t("actingScenes.removeTransition")}</button>
    </p>)}
  </fieldset>;
}
