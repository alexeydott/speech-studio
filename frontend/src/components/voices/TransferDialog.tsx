import { Fragment, useLayoutEffect, useRef, type ReactNode, type SyntheticEvent } from "react";

const focusable = "button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),summary,a[href],audio[controls],[tabindex]:not([tabindex='-1'])";

/** Inert the sibling trees beneath this overlay. Keep existing portal tooltips visible above it;
 * do not use a native top-layer dialog that would otherwise cover those portal tooltips. */
function coverBackground(overlay: HTMLElement) {
  const changed: HTMLElement[] = [];
  let branch = overlay;
  while (branch.parentElement) {
    for (const other of branch.parentElement.children) {
      if (other !== branch && other instanceof HTMLElement && !other.inert) {
        other.inert = true;
        changed.push(other);
      }
    }
    branch = branch.parentElement;
    if (branch === document.body) break;
  }
  return () => { for (const element of changed) element.inert = false; };
}

export default function TransferDialog({ blind = false, children, onPlay }: {
  blind?: boolean; children: ReactNode; onPlay: (e: SyntheticEvent<HTMLElement>) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const wasBlind = useRef(false);
  useLayoutEffect(() => {
    const el = ref.current!;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const uncover = coverBackground(el.parentElement!);
    const controls = () => [...el.querySelectorAll<HTMLElement>(focusable)]
      .filter(n => n.tabIndex !== -1 && n.getClientRects().length && !n.closest("[inert]"));
    const focusFirst = () => (controls()[0] ?? el).focus({ preventScroll: true });
    const trap = (e: KeyboardEvent) => {
      if (e.key !== "Tab") return;
      const items = controls();
      const current = document.activeElement;
      if (!items.length) { e.preventDefault(); el.focus(); return; }
      // Preserve the browser's native keyboard navigation inside the audio players.
      if ((e.shiftKey && (current === items[0] || current === el || !el.contains(current))) ||
        (!e.shiftKey && (current === items.at(-1) || !el.contains(current)))) {
        e.preventDefault();
        (e.shiftKey ? items.at(-1)! : items[0]).focus();
      }
    };
    const stayInside = (e: FocusEvent) => {
      if (el.isConnected && e.target instanceof Node && !el.contains(e.target)) focusFirst();
    };
    focusFirst();
    document.addEventListener("keydown", trap, true);
    document.addEventListener("focusin", stayInside, true);
    return () => {
      document.removeEventListener("keydown", trap, true);
      document.removeEventListener("focusin", stayInside, true);
      uncover();
      if (opener?.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);
  useLayoutEffect(() => {
    if (blind !== wasBlind.current) {
      ref.current?.querySelector<HTMLElement>(blind ? "[data-transfer-close]" : "[data-transfer-compare]")?.focus();
    }
    wasBlind.current = blind;
  }, [blind]);
  return <div className="fixed inset-0 z-[70] grid place-items-center glass-scrim anim-fade" onClick={e => e.stopPropagation()}>
    <div ref={ref} role="dialog" tabIndex={-1} aria-modal="true" aria-labelledby={blind ? "blind-title" : "voice-transfer-title"}
      onPlayCapture={onPlay} onClick={e => e.stopPropagation()}
      className={`max-h-[90vh] space-y-4 overflow-y-auto rounded-xl glass-panel anim-pop p-5 ${blind ? "w-[min(94vw,680px)] text-xs" : "w-[min(94vw,620px)]"}`}>
      <Fragment key={blind ? "blind" : "transfer"}>{children}</Fragment>
    </div>
  </div>;
}
