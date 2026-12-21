import { Fragment, useLayoutEffect, useRef, type ReactNode, type SyntheticEvent } from "react";

import { useDialogFocus } from "../../lib/dialogFocus";

export default function TransferDialog({ blind = false, children, onPlay }: {
  blind?: boolean; children: ReactNode; onPlay: (e: SyntheticEvent<HTMLElement>) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const wasBlind = useRef(false);
  useDialogFocus(ref);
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
