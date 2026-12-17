import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "./ActingHelp";
import { useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { AuditionPair } from "../../lib/performance/editor";
import { speechApi, type Block } from "../../lib/speech";
import { reviewButton } from "../speech/directorReviewUi";

export default function ControlPair({ actingLeaseNotice, pid, block, pair, close, compare }: {
  actingLeaseNotice?: ReactNode;
  pid: string; block: Block; pair: AuditionPair; close: () => void; compare: () => void;
}) {
  const help = useActingHelp("pair", "approve");
  const { t } = useTranslation();
  const [choice, setChoice] = useState<number | "tie" | "bad">();
  const [order] = useState(() => pair.mode === "reused" ? [pair.candidate] :
    Math.random() < 0.5 ? [pair.neutral, pair.candidate] : [pair.candidate, pair.neutral]);
  const players = useRef<Array<HTMLAudioElement | null>>([]);
  const ready = order.every(n => block.takes.some(take => take.n === n));
  function decide(value: typeof choice) {
    players.current.forEach(el => el?.pause());
    setChoice(value);
  }
  return <div role="dialog" aria-modal="true" aria-labelledby="acting-pair-title" className="fixed inset-0 z-50 grid place-items-center bg-black/50 p-3">
    <section className="w-full max-w-3xl max-h-[90vh] overflow-y-auto rounded-xl border border-[var(--color-border)] bg-[var(--color-surface)] p-4 space-y-3">
      <h2 id="acting-pair-title">{t("actingPair.title")}</h2>
      {actingLeaseNotice}
    <ActingHelpNotes help={help} visible="pair" />
      <p>{t(`actingPair.${pair.mode}`)}</p>
      {!ready && <p role="status">{t("actingPair.wait")}</p>}
      {ready && order.map((number, index) => {
        const take = block.takes.find(candidate => candidate.n === number)!;
        const side = t(index === 0 ? "directorReview.sideA" : "directorReview.sideB");
        return <section key={number} className="space-y-1">
          <p>{side} {choice != null && "· " + t(number === pair.neutral ? "actingPair.neutral" : "actingPair.managed")}</p>
          <audio {...help.control("pair")} controls ref={el => { players.current[index] = el; }} preload="none"
            aria-label={side} src={speechApi.takeUrl(pid,take.file)} onPlay={() => players.current.forEach((el,i) => { if (i !== index) el?.pause(); })} />
          {choice == null && pair.mode !== "reused" && <button {...help.control("pair")} type="button" className={reviewButton} onClick={() => decide(number)}>
            {t("styleEditor.prefer",{side})}
          </button>}
        </section>;
      })}
      {ready && choice == null && pair.mode !== "reused" && <div className="flex gap-2">
        <button {...help.control("pair")} type="button" className={reviewButton} onClick={() => decide("tie")}>{t("directorReview.equivalent")}</button>
        <button {...help.control("pair")} type="button" className={reviewButton} onClick={() => decide("bad")}>{t("styleEditor.bothBad")}</button>
      </div>}
      <p>{t("actingPair.listenOnly")}</p>
      <div className="flex gap-2">
        <button {...help.control("pair")} type="button" className={reviewButton} onClick={close}>{t("a11y.close")}</button>
        <button {...help.control("approve")} type="button" className={reviewButton} disabled={!ready || (pair.mode !== "reused" && choice !== pair.candidate)}
          onClick={compare}>{t("actingPair.reviewBook")}</button>
      </div>
    </section>
  </div>;
}
