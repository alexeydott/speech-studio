import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { QuietGapPreview } from "../../lib/directorReview";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import { errorText } from "../../lib/voices";
import { reviewButton } from "./directorReviewUi";

export type GapAudition = {
  originalUrl: string;
  claim: (discard: () => void) => () => void;
  makeCopy: (after: number, key: string, signal: AbortSignal) => Promise<Blob>;
};

type Player = {src: string; kind: "original" | "copy"};
const PREROLL_SECONDS = 0.3;

/** One private player, intentionally separate from the A/B timeline. */
export default function ShorterGapAudition({gap, observed, after, audition}: {
  gap: QuietGapPreview; observed?: {fromMs: number; toMs: number}; after: number; audition: GapAudition;
}) {
  const {t, i18n} = useTranslation();
  const hint = useId();
  const [media, setMedia] = useState<Player>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const running = useRef<AbortController | null>(null);
  const release = useRef<(() => void) | null>(null);
  const blobUrl = useRef<string | null>(null);
  const player = useRef<HTMLAudioElement | null>(null);
  const detach = useCallback((node: HTMLAudioElement | null) => {
    if (player.current !== node) player.current?.pause();
    player.current = node;
    // React audio typings omit this reflected boolean attribute.
    node?.setAttribute("disableremoteplayback", "");
  }, []);
  const dispose = useCallback(() => {
    running.current?.abort(); running.current = null;
    player.current?.pause();
    if (blobUrl.current) URL.revokeObjectURL(blobUrl.current);
    blobUrl.current = null;
    release.current?.(); release.current = null;
  }, []);
  const discard = useCallback(() => {
    dispose(); setMedia(undefined); setBusy(false); setError("");
  }, [dispose]);
  useLayoutEffect(() => {
    const whenHidden = () => { if (document.hidden) discard(); };
    document.addEventListener("visibilitychange", whenHidden);
    window.addEventListener("pagehide", discard);
    return () => {
      document.removeEventListener("visibilitychange", whenHidden);
      window.removeEventListener("pagehide", discard);
      dispose();
    };
  }, [discard,dispose]);
  const open = async (kind: Player["kind"]) => {
    if (running.current || document.hidden) return;
    discard();
    release.current = audition.claim(discard);
    if (kind === "original") {
      setMedia({src:audition.originalUrl,kind});
      return;
    }
    const active = new AbortController();
    running.current = active;
    setBusy(true);
    try {
      const wav = await audition.makeCopy(after, gap.key, active.signal);
      if (running.current !== active || active.signal.aborted || document.hidden) return;
      const src = URL.createObjectURL(wav);
      blobUrl.current = src;
      setMedia({src,kind});
    } catch (e) {
      if (running.current === active && !active.signal.aborted) setError(errorText(e));
    } finally {
      if (running.current === active) { running.current = null; setBusy(false); }
    }
  };
  const number = new Intl.NumberFormat(i18n.language,{maximumFractionDigits:3});
  return <div className="my-1 space-y-1 rounded border border-[var(--color-border)] p-2">
    <p>{observed ? t("directorProsody.gapWarning",{
      from:number.format(observed.fromMs/1000),to:number.format(observed.toMs/1000),
      ms:number.format(Math.round(observed.toMs-observed.fromMs)),
    }) : t("directorProsody.gapWarningUntimed")}</p>
    <p>{t("directorProsody.gapRemoval",{
      from:number.format(gap.fromMs/1000),to:number.format(gap.toMs/1000),
      ms:number.format(Math.round(gap.toMs-gap.fromMs)),
    })}</p>
    <p id={hint}>{t("directorProsody.gapCopyHint")}</p>
    <div className="flex flex-wrap gap-1">
      <button type="button" className={reviewButton} {...PERSON_ONLY} disabled={busy} aria-describedby={hint}
        onClick={e => { if (byPerson(e)) void open("original"); }}>{t("directorProsody.gapOriginal")}</button>
      <button type="button" className={reviewButton} {...PERSON_ONLY} disabled={busy} aria-describedby={hint}
        onClick={e => { if (byPerson(e)) void open("copy"); }}>{t("directorProsody.gapCopy")}</button>
      {(busy || media) && <button type="button" className={reviewButton} onClick={discard}>
        {t(busy ? "audioTools.cancel" : "directorProsody.gapDiscard")}
      </button>}
    </div>
    {busy && <p role="status">{t("directorProsody.gapPreparing")}</p>}
    {error && <p role="alert">{error}</p>}
    {media && <audio key={media.kind} ref={detach} {...PERSON_ONLY} controls controlsList="nodownload noremoteplayback"
      preload="metadata" src={media.src}
      aria-label={t(media.kind === "copy" ? "directorProsody.gapCopyPlayer" : "directorProsody.gapOriginalPlayer")}
      onLoadedMetadata={event => {
        const target = event.currentTarget;
        if (Number.isFinite(target.duration) && target.duration > 0) {
          // The whole break can start well before the excision. Cue before
          // the observed break to keep the preceding speech on both players.
          const cueStart = (observed?.fromMs ?? gap.fromMs) / 1000;
          target.currentTime = Math.min(Math.max(0, target.duration - 0.001),
            Math.max(0, cueStart - PREROLL_SECONDS));
        }
      }} />}
  </div>;
}
