import { useTranslation } from "react-i18next";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import Hint from "../Hint";
import { reviewButton } from "../speech/directorReviewUi";

export default function StyleUndoNotice({ notice }: { notice: {
  ready: boolean; stale: boolean; error?: string; undo(): Promise<void>; dismiss(): void;
} }) {
  const { t } = useTranslation();
  return <section aria-label={t("styleEditor.undo")} className="fixed bottom-24 left-1/2 z-[85] flex max-w-[90vw] -translate-x-1/2 items-center gap-2 rounded-lg border border-[var(--color-border)] bg-[var(--color-overlay)] p-3 text-xs shadow-xl">
    {notice.error ? <span role="alert">{notice.error}</span> : <>
      <span role="status">{t(notice.stale ? "styleEditor.undoStale" : "styleEditor.applied")}</span>
      <Hint text={t("styleEditor.undoHint")} />
      <button type="button" className={reviewButton} {...PERSON_ONLY} disabled={!notice.ready}
        title={t("styleEditor.undoHint")} onClick={e => { if (byPerson(e)) void notice.undo(); }}>{t("styleEditor.undo")}</button>
    </>}
    <button type="button" className={reviewButton} onClick={notice.dismiss}>{t("a11y.close")}</button>
  </section>;
}
