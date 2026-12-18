import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useEngines } from "../../lib/engines";
import { MAX_RENDER_SEED, readBlockSeed, type Block, type NextBlockSeed, type ParamSpec, type SpeechParams } from "../../lib/speech";
import Hint from "../Hint";

import { PARAM_LABEL } from "./paramLabel";

type BlockSeedControl = {
  value: Block["seed_override"];
  project: SpeechParams;
  next?: NextBlockSeed;
  nextForVisibleBlock?: boolean;
  locked?: "oneVoice" | "trial";
  onChange: (seed: number | null) => void;
};

function BlockSeedField({ seed, base, editable, supported, field }: {
  seed: BlockSeedControl; base: SpeechParams; editable: boolean; supported: boolean; field: string;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  const [rejected, setRejected] = useState(false);
  const project = seed.project;
  const legacy = (seed.value === undefined || seed.value === "legacy") && !seed.locked
    && (base.seed_mode !== project.seed_mode || (base.seed_mode !== "random" && base.seed !== project.seed));
  const inherited = legacy ? base : project;
  const number = inherited.seed_mode === "random" ? t("speech.seed_random") : String(inherited.seed);
  const random = project.seed_mode === "random";
  const blocked = Boolean(seed.locked) || !supported;
  const disabled = !editable || blocked || random;
  const stored = typeof seed.value === "number";
  const manual = stored && !disabled;
  // The inherited numeric value is displayed, but never saved until an edit.
  const inheritedBase = supported && inherited.seed_mode !== "random" ? inherited.seed : undefined;
  const displayedBase = manual ? seed.value : inheritedBase;
  const shown = displayedBase === undefined || displayedBase === null ? "" : String(displayedBase);
  const modes = { fixed: "speech.seed_fixed", random: "speech.seed_random", inc: "speech.seed_inc", dec: "speech.seed_dec" } as const;
  const mode = t(modes[inherited.seed_mode]);
  const stepMode = inherited.seed_mode === "inc" || inherited.seed_mode === "dec";
  const next = draft === null && seed.next?.mode === inherited.seed_mode && seed.next.base === displayedBase ? seed.next : undefined;
  const invalid = draft !== null && readBlockSeed(draft) === undefined;
  const note = !supported ? t("speech.blockSeedUnsupported")
    : seed.locked === "trial" ? t("speech.blockSeedTrial")
    : seed.locked === "oneVoice" ? t("speech.blockSeedOneVoice")
    : legacy ? t("speech.blockSeedLegacy", { value: number, mode })
    : random ? t("speech.blockSeedRandom")
    : t("speech.blockSeedProject", { value: number, mode });
  const reset = () => { setDraft(null); setRejected(false); seed.onChange(null); };
  return (
    <div className="min-w-[9rem] flex-1">
        <label className="flex flex-wrap items-center gap-1">{t("speech.seedValue")} <Hint text={t("hint.blockSeed")} />
          <input aria-label={t("speech.seedValue")} aria-invalid={invalid || undefined}
            type="text" inputMode="numeric" pattern="[0-9]*" disabled={disabled}
            placeholder={supported ? number : "—"} value={disabled ? shown : draft ?? shown}
            onChange={(event) => { setDraft(event.currentTarget.value); setRejected(false); }}
            onBlur={() => {
              if (draft === null || disabled) return;
              const n = readBlockSeed(draft);
              setDraft(null);
              setRejected(n === undefined);
              if (n !== undefined && n !== displayedBase) seed.onChange(n);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") { event.preventDefault(); event.currentTarget.blur(); }
              if (event.key === "Escape") { event.preventDefault(); setDraft(null); setRejected(false); }
            }} className={field + " !w-24 min-w-16 flex-1 disabled:opacity-50"} />
        </label>
        {(invalid || rejected) && !disabled && <p role="status" className="mt-0.5 text-[var(--color-warn)]">{t("speech.blockSeedInvalid", { max: MAX_RENDER_SEED })}</p>}
      <div className="mt-0.5 flex flex-wrap items-center gap-1.5">
        <span>{manual ? t("speech.blockSeedOwn", { mode }) : note}</span>
        {editable && !blocked && (stored || legacy) &&
          <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={reset} className="underline">{t("speech.blockSeedReset")}</button>}
      </div>
      {stepMode && supported && seed.nextForVisibleBlock && seed.locked !== "trial" && (
        <p className="mt-0.5 tabular-nums">{next
          ? t("speech.blockSeedNext", { take: next.take, seed: next.seed })
          : t("speech.blockSeedNextPending")}</p>
      )}
    </div>
  );
}

/** Sampling of a speaker or a block of its own: off, it takes what it inherits; on, it starts from that and changes. */
export default function OwnParams({ engine, value, inherited, onChange, label, blockSeed }: { engine: string; value: SpeechParams | null | undefined; inherited: SpeechParams; onChange: (v: SpeechParams | null) => void; label: string; blockSeed?: BlockSeedControl }) {
  const { t } = useTranslation();
  const manifest = useEngines()?.find((e) => e.id === engine);
  const specs = manifest?.params ?? [];
  if (!specs.length && !blockSeed) return null;
  const supported = manifest?.deterministic_seed === true && manifest.seed_modes.includes("fixed");
  const clamp = (raw: string, spec: ParamSpec) => { const n = Number(raw); const v = Number.isFinite(n) ? Math.min(spec.max, Math.max(spec.min, n)) : spec.default; return spec.kind === "int" ? Math.round(v) : v; };
  const field = "mt-0.5 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-1.5 py-0.5 text-[11px] mono";
  return (
    <div className="text-[11px] text-[var(--color-muted)]">
      <div className="flex flex-wrap items-start gap-x-2 gap-y-1">
      {!!specs.length && <label className="flex items-center gap-1.5 cursor-pointer">
        <input type="checkbox" checked={!!value} onChange={(e) => onChange(e.target.checked ? {
          ...inherited,
          // Toggling on an older block may only be about temperature.
          ...(blockSeed && blockSeed.value !== undefined && blockSeed.value !== "legacy"
            ? { seed: blockSeed.project.seed, seed_mode: blockSeed.project.seed_mode } : {}),
        } : null)} className="w-3.5 h-3.5 accent-[var(--color-accent)]" />
        {label} <Hint text={t("hint.ownParams")} />
      </label>}
        {blockSeed && <BlockSeedField key={[engine, !!value, blockSeed.locked, blockSeed.project.seed_mode].join("/")}
          seed={blockSeed} base={value ?? inherited} editable={!!value} supported={supported} field={field} />}
      </div>
      {value && (
        <div className="mt-1 grid grid-cols-2 gap-1.5">
          {specs.map((spec) => {
            const meta = PARAM_LABEL[spec.key];
            return (
              <label key={spec.key}>{meta.label.startsWith("speech.") ? t(meta.label as "speech.temperature") : meta.label} <Hint text={t(meta.hint as "speech.topKHint")} />
                <input type="number" step={spec.step} min={spec.min} max={spec.max} value={value[spec.key]} onChange={(e) => onChange({ ...value, [spec.key]: clamp(e.target.value, spec) })} className={field} />
              </label>
            );
          })}
        </div>
      )}
    </div>
  );
}
