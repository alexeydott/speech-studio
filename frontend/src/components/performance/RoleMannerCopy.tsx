import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { roleMannerChoices, type SavedRoleManners } from "../../lib/performance/roleStyles";
import type { StyleRevision } from "../../lib/performance/types";

/** Draft-only: the destination role editor still owns Preview and Apply. */
export default function RoleMannerCopy({ roles, speaker, styles, control, onChoose }: {
  roles: readonly SavedRoleManners[];
  speaker: string;
  styles: readonly StyleRevision[];
  control: string;
  onChoose: (styleRef: string) => void;
}) {
  const { t } = useTranslation();
  const hint = useId();
  const [sourceId, setSourceId] = useState("");
  const [slot, setSlot] = useState("");
  const options = roleMannerChoices(roles, speaker, styles);
  const source = options.find(role => role.id === sourceId);
  const choice = source?.choices.find(option => option.slot === slot);
  if (!options.length) return null;

  return <fieldset className="grid gap-2 rounded-md border border-[var(--color-border)] p-2" aria-describedby={hint}>
    <legend className="font-medium">{t("styleEditor.copyRoleTitle")}</legend>
    <p id={hint} className="text-xs text-[var(--color-muted)]">{t("styleEditor.copyRoleHint")}</p>
    <label>{t("styleEditor.copyRoleSource")} <select className={control} value={sourceId} onChange={e => {
      setSourceId(e.target.value); setSlot("");
    }}>
      <option value="">{t("styleEditor.copyRoleChooseSource")}</option>
      {options.map(role => <option key={role.id} value={role.id}>{role.speaker}</option>)}
    </select></label>
    <label>{t("styleEditor.copyRoleSlot")} <select className={control} value={slot} disabled={!source} onChange={e => setSlot(e.target.value)}>
      <option value="">{t("styleEditor.copyRoleChooseSlot")}</option>
      {source?.choices.map(option => <option value={option.slot} key={option.slot}>
        {option.mood === undefined ? t("styleEditor.copyRoleDefault") : t("styleEditor.copyRoleMood", { mood: option.mood })}
        {" · "}{option.styleName} · {option.styleRef}
      </option>)}
    </select></label>
    <button type="button" className={control} disabled={!choice} aria-describedby={hint}
      onClick={() => { if (choice) onChoose(choice.styleRef); }}>{t("styleEditor.copyRoleDraft")}</button>
  </fieldset>;
}
