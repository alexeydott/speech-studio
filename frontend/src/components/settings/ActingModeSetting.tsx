import { useEffect, useRef, useState } from "react";
import { AudioLines } from "lucide-react";
import { useTranslation } from "react-i18next";
import { actingModeSetting, type ActingModeStatus } from "../../lib/actingModeSetting";
import SettingSwitch from "./SettingSwitch";

const failureKey = {
  unavailable: "actingModeSetting.unavailable",
  save: "actingModeSetting.saveFailed",
} as const;
type Failure = typeof failureKey[keyof typeof failureKey];

export default function ActingModeSetting() {
  const { t } = useTranslation();
  const [value,setValue] = useState<ActingModeStatus>();
  const [pending,setPending] = useState(true);
  const [error,setError] = useState<Failure>();
  const lifetime = useRef<AbortController>(null);
  const writing = useRef(false);

  useEffect(() => {
    const controller = new AbortController();
    lifetime.current = controller;
    void actingModeSetting.get(controller.signal).then(result => {
      if (!controller.signal.aborted) setValue(result);
    }, () => {
      if (!controller.signal.aborted) setError(failureKey.unavailable);
    }).finally(() => {
      if (!controller.signal.aborted) setPending(false);
    });
    return () => { controller.abort(); };
  }, []);

  async function toggle() {
    const stillHere = lifetime.current?.signal;
    if (!value?.canWrite || pending || writing.current || !stillHere || stillHere.aborted) return;
    writing.current = true;
    setPending(true);
    setError(undefined);
    try {
      const result = await actingModeSetting.set(!value.enabled);
      if (!stillHere.aborted) setValue(result);
    } catch {
      if (!stillHere.aborted) setError(failureKey.save);
    } finally {
      writing.current = false;
      if (!stillHere.aborted) setPending(false);
    }
  }

  const hint = t("actingModeSetting.hint");
  return <div data-settings-part="acting">
    <SettingSwitch icon={AudioLines} label={t("actingModeSetting.title")} hint={hint} tip={hint}
      on={value?.enabled ?? false} busy={pending} disabled={pending || !value?.canWrite}
      personOnly onToggle={() => void toggle()} />
    {value && !value.canWrite && <p className="px-3 pb-2 text-xs text-[var(--color-muted)]">{t("actingModeSetting.desktopOnly")}</p>}
    {value?.partial && <p className="px-3 pb-2 text-xs text-[var(--color-muted)]">{t("actingModeSetting.partial")}</p>}
    {value?.restartRequired && <p role="status" className="px-3 pb-2 text-xs text-[var(--color-warn)]">{t("actingModeSetting.restart")}</p>}
    {error && <p role="alert" className="px-3 pb-2 text-xs text-[var(--color-warn)]">{t(error)}</p>}
  </div>;
}
