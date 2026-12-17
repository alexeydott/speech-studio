import { useId, useMemo, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { activeTake, type Block, type SpeechProject, type WordOp } from "../../lib/speech";
import type { ProjectSnapshotActivity } from "../../lib/useSpeechProject";
import HeardDiff from "./HeardDiff";

const ROW_LIMIT = 20;
const EXAMPLE_LIMIT = 3;
const OP_SCAN_LIMIT = 64;
const TOKEN_LIMIT = 48;
const HIDDEN_CHARACTER = /[\p{Cc}\p{Cf}]/u;
const subscribeNone = () => () => {};
const idleActivity = { busy: false };
const noActivity = () => idleActivity;

type Row = { block: string; number: number; take: number; examples: WordOp[]; partial: boolean };

/** A bounded, plain-text fragment of an already displayed recognition operation, never the transcript. */
function fragment(value: string | null): string | null {
  if (typeof value !== "string") return null;
  let excerpt = "";
  let read = 0;
  let length = 0;
  let cut = false;
  for (const c of value) {
    if (++read > 2 * TOKEN_LIMIT) { cut = true; break; }
    if (HIDDEN_CHARACTER.test(c)) continue;
    if (++length > TOKEN_LIMIT) { cut = true; break; }
    excerpt += c;
  }
  return excerpt.trim() ? `${excerpt.trim()}${cut ? "…" : ""}` : null;
}

function savedSubstitutions(blocks: Block[], status: NonNullable<SpeechProject["status"]>) {
  const rows: Row[] = [];
  for (const [index, block] of blocks.entries()) {
    const state = status[block.id];
    if (block.hidden || state?.state !== "ready" || !state.key) continue;
    const take = activeTake(block);
    if (!take || take.key !== state.key || take.text !== block.text) continue;
    const qc = take.qc;
    // The normal report already shows failed takes. This read-only view highlights substitutions it accepted.
    if (!qc || qc.text_checked !== true || qc.passed !== true || qc.similar === false || qc.issues.length || !(qc.substituted > 0)) continue;
    if (rows.length === ROW_LIMIT) return { rows, truncated: true };

    const examples: WordOp[] = [];
    const off = qc.off ?? [];
    for (let i = 0; i < Math.min(off.length, OP_SCAN_LIMIT) && examples.length < EXAMPLE_LIMIT; i++) {
      const op = off[i];
      if (op?.op !== "substituted") continue;
      const expected = fragment(op.expected);
      const heard = fragment(op.heard);
      if (expected && heard && expected !== heard) examples.push({ op: "substituted", expected, heard });
    }
    rows.push({ block: block.id, number: index + 1, take: take.n, examples, partial: qc.substituted > examples.length });
  }
  return { rows, truncated: false };
}

/** Only the person opening diagnostics sees these hints. No recognizer, project write or network request is involved. */
export default function RecognitionAdvisory({ blocks, status, activity, isCurrent, onJump }: {
  blocks: Block[]; status: SpeechProject["status"]; activity?: ProjectSnapshotActivity; isCurrent?: () => boolean;
  onJump: (block: string) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const [open, setOpen] = useState(false);
  const tracker = open ? activity : undefined;
  const { busy } = useSyncExternalStore(tracker?.subscribe ?? subscribeNone, tracker?.read ?? noActivity, noActivity);
  const usable = open && !busy && (isCurrent?.() ?? true) ? status : undefined;
  const found = useMemo(() => usable ? savedSubstitutions(blocks, usable) : null, [blocks, usable]);
  return (
    <section className="rounded-lg border border-[var(--color-border)] px-3 py-2 text-[12px]">
      <button type="button" aria-expanded={open} aria-controls={id} onClick={() => setOpen((current) => !current)}
        title={t("quality.recognitionAdvisoryHint")} className="font-medium rounded hover:underline focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2">
        {t("quality.recognitionAdvisory")}
      </button>
      <div id={id} hidden={!open}>
        {open && <>
          <p className="my-2 text-[var(--color-muted)]">{t("quality.recognitionAdvisoryHint")}</p>
          {!found ? <p role="status">{t("quality.recognitionAdvisoryUnavailable")}</p> : found.rows.length === 0 ?
            <p>{t("quality.recognitionAdvisoryNone")}</p> : <>
              <ul className="space-y-2">
                {found.rows.map((row) => (
                  <li key={row.block} className="border-t border-[var(--color-border)] pt-2">
                    <button type="button" onClick={() => { if (!(activity?.isBusy() ?? false) && (isCurrent?.() ?? true)) onJump(row.block); }}
                      className="rounded text-[var(--color-accent)] underline focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2">
                      {t("quality.recognitionAdvisoryJump", { block: row.number, take: row.take })}
                    </button>
                    <HeardDiff off={row.examples} className="mt-1" wrap />
                    {row.partial && <p className="text-[11px] text-[var(--color-muted)]">{t(row.examples.length ?
                      "quality.recognitionAdvisoryPartial" : "quality.recognitionAdvisoryNoExamples")}</p>}
                  </li>
                ))}
              </ul>
              {found.truncated && <p className="mt-2 text-[var(--color-muted)]">{t("quality.recognitionAdvisoryLimit", { n: ROW_LIMIT })}</p>}
            </>}
        </>}
      </div>
    </section>
  );
}
