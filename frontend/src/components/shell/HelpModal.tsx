import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Check, Copy, HelpCircle, Star, X } from "lucide-react";
import { DONATE } from "../../lib/links";
import { named } from "../../lib/a11y";
import { useEscapeLayer } from "../../lib/escape";
import { useDialogFocus } from "../../lib/dialogFocus";
import { openSettings, type HelpPage } from "../../lib/settingsNav";
import VoiceTransferArticle from "./VoiceTransferArticle";
import EngineTable from "./EngineTable";
import { BASE } from "../../lib/api";

function HelpSection({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="mt-4">
      <div className="text-[11px] uppercase tracking-[0.16em] text-[var(--color-muted)] mb-1.5">{title}</div>
      {children}
    </div>
  );
}

function CryptoRow({ coin, addr }: { coin: string; addr: string }) {
  const { t } = useTranslation();
  const [done, setDone] = useState(false);
  return (
    <button title={t("help.copy")}
      onClick={async () => { try { await navigator.clipboard.writeText(addr); setDone(true); setTimeout(() => setDone(false), 1200); } catch { /* clipboard blocked */ } }}
      className="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-lg bg-[var(--color-surface-2)] border border-[var(--color-border)] hover:border-[var(--color-accent)] transition-colors text-left">
      <span className="text-[11px] uppercase tracking-[0.1em] text-[var(--color-muted)] w-[92px] shrink-0">{coin}</span>
      <span className="mono text-[11px] truncate flex-1">{addr}</span>
      {done ? <Check size={13} className="text-[var(--color-accent)] shrink-0" /> : <Copy size={13} className="text-[var(--color-muted)] shrink-0" />}
    </button>
  );
}

export default function HelpModal({ page, fromTransfer, onPage, onClose }: {
  page: HelpPage; fromTransfer: boolean; onPage: (page: HelpPage) => void; onClose: () => void;
}) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const previousPage = useRef(page);
  useEscapeLayer(onClose);
  useDialogFocus(dialog);
  useLayoutEffect(() => {
    if (page === previousPage.current) return;
    previousPage.current = page;
    if (dialog.current) dialog.current.scrollTop = 0;
    title.current?.focus({ preventScroll: true });
  }, [page]);
  const article = page === "voice-transfer";
  const how = t("help.how", { returnObjects: true }) as unknown as string[];
  const features = t("help.features", { returnObjects: true }) as unknown as string[];
  const sections = t("help.sections", { returnObjects: true }) as unknown as string[];
  const pay = "flex items-center justify-center gap-2 px-3 py-2 rounded-lg bg-[var(--color-surface-2)] border border-[var(--color-border)] text-[13px] font-medium text-[var(--color-text)] hover:border-[var(--color-accent)] transition-colors";
  const chip = "inline-flex items-center gap-1 px-2 py-1 rounded-md bg-[var(--color-surface-2)] border border-[var(--color-border)] text-[11px] text-[var(--color-muted)] hover:border-[var(--color-accent)] hover:text-[var(--color-text)] transition-colors";
  const navLink = "text-[13px] text-[var(--color-accent)] underline underline-offset-2 hover:text-[var(--color-text)]";
  return createPortal(
    <div className="fixed inset-0 z-[80] grid place-items-center glass-scrim anim-fade" onClick={e => { e.stopPropagation(); onClose(); }}>
      <div ref={dialog} role="dialog" tabIndex={-1} aria-modal="true" aria-labelledby="help-title" className="w-[min(92vw,760px)] max-h-[86vh] overflow-y-auto rounded-xl glass-panel anim-pop p-5" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center justify-between gap-3 mb-2">
          <h2 ref={title} id="help-title" data-dialog-initial tabIndex={-1} className="flex items-center gap-2 font-semibold"><HelpCircle size={17} className="shrink-0 text-[var(--color-accent)]" />{t(article ? "voices.transferGuide" : "help.title")}</h2>
          <button onClick={onClose} {...named(t("a11y.close"))} className="text-[var(--color-muted)] hover:text-[var(--color-text)]"><X size={16} /></button>
        </div>
        {article ? <>
          {!fromTransfer && <button type="button" className={navLink} onClick={() => onPage("overview")}>{t("help.backToOverview")}</button>}
          <VoiceTransferArticle />
        </> : <>
        <p className="text-[13px] leading-relaxed text-[var(--color-muted)]">{t("help.intro")}</p>
        <button type="button" className={navLink + " mt-2"} onClick={() => onPage("voice-transfer")}>{t("voices.transfer")}</button>

        <HelpSection title={t("help.howTitle")}>
          <ol className="space-y-1.5">
            {how.map((s, i) => (
              <li key={i} className="flex gap-2.5 text-[13px]">
                <span className="grid place-items-center w-5 h-5 shrink-0 rounded-full bg-[var(--color-surface-2)] text-[var(--color-accent)] text-[11px] font-semibold">{i + 1}</span>
                <span className="leading-relaxed">{s}</span>
              </li>
            ))}
          </ol>
        </HelpSection>

        <HelpSection title={t("actingHelpEntry.title")}>
          <div className="space-y-1.5 text-[13px] leading-relaxed">
            <p>{t("actingHelpEntry.enable",{setting:t("actingModeSetting.title"),interface:t("prefs.sections.interface")})}</p>
            <p>{t("actingHelpEntry.route",{menu:t("speech.deliveryMenu")})}</p>
            <p>{t("actingHelpEntry.modes",{style:t("styleEditor.title"),line:t("actingLine.title")})}</p>
          </div>
        </HelpSection>

        <HelpSection title={t("speech.corpusSets.ru_drama_ipa")}>
          <p className="text-[13px] leading-relaxed">{t("dramaIpa.help")}</p>
        </HelpSection>

        <HelpSection title={t("stressAudition.title")}>
          <div className="space-y-1.5 text-[13px] leading-relaxed">
            <p>{t("stressAudition.helpOrdinary", {preview:t("speech.howRead")})}</p>
            <p>{t("stressAudition.helpPath", {preview:t("speech.howRead"), audition:t("stressAudition.title")})}</p>
            <p>{t("stressAudition.ipaExampleMuku")}</p>
          </div>
        </HelpSection>

        <HelpSection title={t("ipaLayer.title")}>
          <div className="space-y-1.5 text-[13px] leading-relaxed">
            <p>{t("ipaLayer.helpManual",{delivery:t("speech.deliveryMenu"),insert:t("ipaLayer.insert")})}</p>
            <p>{t("ipaLayer.helpDelivery",{delivery:t("speech.deliveryMenu"),apply:t("speech.deliveryApply")})}</p>
            <p>{t("ipaLayer.helpReading")}</p>
            <p>{t("ipaLayer.helpEngine")}</p>
            <p>{t("ipaSuggest.help")}</p>
            <p>{t("ipaDictionary.help", { section: t("settings.roleText") })}</p>
            <a className="text-[var(--color-accent)] underline" href={`${BASE}/about/ipa-notices`} target="_blank" rel="noreferrer">{t("ipaSuggest.notices")}</a>
          </div>
        </HelpSection>

        <HelpSection title={t("help.featuresTitle")}>
          <ul className="grid sm:grid-cols-2 gap-x-4 gap-y-1.5">
            {[...features, t("help.blockSeed")].map((f, i) => (
              <li key={i} className="flex gap-2 text-[13px] leading-relaxed"><Check size={14} className="text-[var(--color-accent)] shrink-0 mt-[3px]" /><span>{f}</span></li>
            ))}
          </ul>
        </HelpSection>

        <HelpSection title={t("engineTable.title")}>
          <p className="text-[12px] leading-relaxed text-[var(--color-muted)] mb-2">{t("engineTable.hint")}</p>
          <EngineTable onDownload={() => { onClose(); openSettings("models"); }} />
        </HelpSection>

        <HelpSection title={t("help.sectionsTitle")}>
          <ul className="space-y-1">
            {sections.map((s, i) => <li key={i} className="text-[13px] leading-relaxed text-[var(--color-muted)]">· {s}</li>)}
          </ul>
        </HelpSection>

        <HelpSection title={t("help.donateTitle")}>
          <p className="text-[13px] leading-relaxed text-[var(--color-muted)] mb-3">{t("help.donateIntro")}</p>
          <div className="grid sm:grid-cols-2 gap-2 mb-2.5">
            <a href={DONATE.lava} target="_blank" rel="noreferrer" className={pay}>🌍 {t("help.lava")}</a>
            <a href={DONATE.lavaMonthly} target="_blank" rel="noreferrer" className={pay}>🌍 {t("help.lavaMonthly")}</a>
            <a href={DONATE.dalink} target="_blank" rel="noreferrer" className={pay}>💳 {t("help.card")}</a>
            <a href={DONATE.boosty} target="_blank" rel="noreferrer" className={pay}>🚀 {t("help.boostySub")}</a>
          </div>
          <div className="space-y-1.5">
            {DONATE.crypto.map(([c, a]) => <CryptoRow key={c} coin={c} addr={a} />)}
          </div>
          <div className="mt-4 pt-3 border-t border-[var(--color-border)] text-[12px] leading-relaxed text-[var(--color-muted)]">
            {t("help.madeBy")} <a className="text-[var(--color-text)] hover:text-[var(--color-accent)] transition-colors" href={DONATE.telegram} target="_blank" rel="noreferrer">Nerual Dreming</a> — {t("help.founder")} <a className="text-[var(--color-text)] hover:text-[var(--color-accent)] transition-colors" href="https://artgeneration.me" target="_blank" rel="noreferrer">ArtGeneration.me</a>
            <div className="flex flex-wrap gap-1.5 mt-2">
              <a href="https://t.me/neuroport" target="_blank" rel="noreferrer" className={chip}>Нейро-Софт</a>
              <a href={DONATE.github} target="_blank" rel="noreferrer" className={chip}><Star size={11} />GitHub</a>
              <a href={DONATE.telegram} target="_blank" rel="noreferrer" className={chip}>Telegram</a>
              <a href={DONATE.x} target="_blank" rel="noreferrer" className={chip}>X</a>
            </div>
          </div>
        </HelpSection>
        </>}
      </div>
    </div>,
    document.body,
  );
}
