import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { ArrowDown, ArrowUp, AudioLines, ChevronDown, Combine, Eye, EyeOff, GripVertical, Loader2, Pause, PenLine, Pin, Play, Plus, RefreshCw, Scale, Scissors, SlidersHorizontal, SpellCheck, Square, Trash2, X } from "lucide-react";
import { activeTake, cueTime, MARKERS, speechApi, withCase, type Block, type BlockState, type DramaIpaEvidence, type Marker, type NextBlockSeed, type QcCheck, type SpeechParams, type StressWord, type Take } from "../../lib/speech";
import { askCloneTerms } from "../../lib/cloudConsent";
import { named } from "../../lib/a11y";
import { cancelRowRelease, registerRowPanel, rowHoldsFocus, scheduleRowRelease } from "../../lib/rowRetention";
import { useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import VoicePicker from "./VoicePicker";
import VoiceVariants, { type BlockVoiceVariants } from "./VoiceVariants";
import { targetReferenceLanguage } from "../../lib/voices";
import { useActing } from "../../lib/performance/editor";
import { useActingHelp } from "../../lib/performance/actingHelp";
import { ActingHelpNotes } from "../performance/ActingHelp";
import { ActingSource } from "../performance/StyleEditor";
import OwnParams from "./OwnParams";
import { LANG_CHOICES } from "./langs";
import EngineSelect from "./EngineSelect";
import TagPalette from "./TagPalette";
import BlockVoiceFx from "./BlockVoiceFx";
import { useEngines } from "../../lib/engines";
import PrepareView, { type DramaIpaBlockScope } from "./PrepareView";
import type { StressAuditionScope } from "./StressAudition";
import { DramaIpaBlockNote } from "./DramaIpaNotes";
import RefTrim from "../voices/RefTrim";
import HeardDiff from "./HeardDiff";
import { cues, spans, withoutCue, type Cue } from "../../lib/prosody";
import { wordAt, wordTimes } from "../../lib/readAlong";
import { ipaProseSelection, projectIpaMarks, type IpaMark, type IpaProjection, type IpaTrial } from "../../lib/ipaAnnotations";
import IpaReadingText from "./IpaReadingText";
import IpaAnnotationsPanel, { type IpaEditorScope } from "./IpaAnnotationsPanel";
import { blockInputText, focusBlockSource, putBlockCaret, registerSourceEditor, type BlockTextFocus } from "./blockRows";
import { textareaSourceRange } from "../../lib/textareaSource";
import Hint, { Tip } from "../Hint";

/** A click that lands on one of these belongs to the control, not to the row's empty space: the row only moves its
 * panel to it. The voice list's options are divs portaled out of the row, so the roles carry them like the tag name does
 * the row's own controls. */
const ROW_CONTROLS = "input, textarea, button, a, select, summary, label, [contenteditable='true'], [role='option'], [role='listbox']";

const STATE_DOT: Record<BlockState | "rendering", string> = {
  pending: "bg-[var(--color-muted)]",
  ready: "bg-[var(--color-accent)]",
  stale: "bg-[var(--color-warn)]",
  failed: "bg-[#ff6b6b]",
  skipped: "bg-transparent border border-[var(--color-border)]",
  rendering: "bg-[var(--color-accent)] animate-pulse",
};

export type BlockActions = {
  setText: (text: string) => void;
  patch: (change: Partial<Block>) => void;
  split: (at: number) => void;
  mergeNext: () => void;
  insertAfter: () => void;
  move: (dir: -1 | 1) => void;
  remove: () => void;
  synth: (force: boolean) => void;
  /** Stops the voicing run this block is part of: the button that starts it becomes the stop button while it runs. */
  cancel: () => void;
  play: () => void;
  /** Plays take n, or switches between it and the active take from the same moment while this block plays. */
  ab: (n: number) => void;
  playFrom: () => void;
  /** Selects this block; `range` keeps what lies between it and the last clicked block, `toggle` adds or drops it. */
  select: (range: boolean, toggle: boolean) => void;
  stress: () => void;
  pick: (w: StressWord, value: string) => void;
  /** Opens or closes this block's panel; only one is open at a time. */
  panel: (open: boolean) => void;
  /** The user is in this block: an open side panel moves to it. */
  focus: () => void;
  /** The user left this block: its row may leave the filter's view again. */
  release: () => void;
  /** Uploads a clip as this block's own reference, optionally keeping the recording as a take. */
  ownRef: (file: File, whole: boolean, keep: boolean) => Promise<void>;
  /** Opens the blind comparison of two engines on this block. */
  compare: () => void;
  /** Opens the director's comparison with the last approved take. */
  directorReview: () => void;
  delivery?: () => void;
  roleStyles?: () => void;
  /** Opens this block's actions menu at the pointer. */
  menu: (x: number, y: number) => void;
  /** Voices again only the phrase selected in the block's text. */
  fragment: () => void;
};

/** A/B of two takes: the button switches between the active take and the chosen one from the same moment. */
/** Recognition heard the take otherwise than its text: a clean match says nothing the block's status does not. */
const heardOff = (qc: QcCheck) => qc.text_checked !== false && qc.inserted + qc.deleted + qc.substituted > 0;

function TakeCompare({ block, active, playingTake, onAB }: { block: Block; active: number; playingTake: number | null; onAB: (n: number) => void }) {
  const { t } = useTranslation();
  const others = block.takes.filter((tk) => tk.n !== active).reverse();
  const [chosen, setChosen] = useState<number | null>(null);
  const other = others.find((tk) => tk.n === chosen)?.n ?? others[0].n;
  return (
    <label className="text-[11px] text-[var(--color-muted)]">{t("speech.abWith")} <Hint text={t("hint.abWith")} />
      <div className="mt-1 flex items-center gap-1">
        <select value={other} onChange={(e) => setChosen(Number(e.target.value))} aria-label={t("speech.abWith")}
          className="flex-1 min-w-0 bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]">
          {others.map((tk) => <option key={tk.n} value={tk.n}>#{tk.n} · {tk.duration.toFixed(1)}{t("settings.sec")}{tk.qc ? ` · ${t("speech.takeWer", { wer: Math.round(tk.qc.wer * 100) })}` : ""}</option>)}
        </select>
        <button onClick={() => onAB(other)} aria-pressed={playingTake != null}
          className={`px-2 py-1 rounded-md border text-[11px] font-semibold tabnum ${playingTake != null ? "border-[var(--color-accent)] text-[var(--color-accent)]" : "border-[var(--color-border)] text-[var(--color-text)] hover:border-[var(--color-accent)]"}`}
          {...named(t("speech.abHint", { a: active, b: other }))}>{playingTake == null ? t("speech.ab") : `#${playingTake}`}</button>
      </div>
    </label>
  );
}

/** The word of the block sounding now, while `active`: followed frame by frame, the row redrawn only when it changes. */
function useSpokenWord(audio: React.RefObject<HTMLAudioElement | null> | undefined, text: string, take: Take | null, active: boolean): [number, number] | null {
  const [word, setWord] = useState<[number, number] | null>(null);
  const times = useMemo(() => (take && (!take.text || take.text === text) ? wordTimes(text, take.duration, take.qc?.timed) : []), [text, take]);
  useEffect(() => {
    if (!active || !audio || !times.length) return;
    let frame = 0;
    let last = "";
    const tick = () => {
      const at = audio.current ? wordAt(times, audio.current.currentTime) : null;
      const k = at ? at.join(":") : "";
      if (k !== last) { last = k; setWord(at); }
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [active, audio, times]);
  return active && audio && times.length ? word : null;
}

function AutoText({ value, onCommit, label, inputRef, stale, locked, reading, found, foundHere, ipa, readingRef }: {
  value: string; onCommit: (v: string) => void; label: string; inputRef: React.RefObject<HTMLTextAreaElement | null>;
  stale: boolean; locked: boolean; reading: [number, number] | null; found: RegExp | null; foundHere: boolean;
  ipa?: readonly IpaMark[]; readingRef: React.RefObject<HTMLDivElement | null>;
}) {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  if (value !== seen) { setSeen(value); setDraft(value); }
  const showIpa = !!ipa?.length && draft === value;
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el || showIpa) return;
    const fit = () => { el.style.height = "auto"; el.style.height = `${el.scrollHeight}px`; };
    fit();
    let width = el.clientWidth;
    let nextFrame: number | undefined;
    const watch = new ResizeObserver(() => {
      if (!el.isConnected || el.hidden || el.clientWidth === width) return;
      width = el.clientWidth;
      if (nextFrame !== undefined) cancelAnimationFrame(nextFrame);
      // Changing height in the same ResizeObserver delivery can feed back into the block scroller's width.
      nextFrame = requestAnimationFrame(() => { nextFrame = undefined; fit(); });
    });
    watch.observe(el);
    return () => {
      watch.disconnect();
      if (nextFrame !== undefined) cancelAnimationFrame(nextFrame);
    };
  }, [draft, inputRef, showIpa]);
  // The row is redrawn while a listen plays, and the commit callback changes with every draw: the debounce reads the
  // newest one through a ref, or a redraw would keep moving the commit past the typing it is waiting for.
  const commit = useRef(onCommit);
  useEffect(() => { commit.current = onCommit; });
  useEffect(() => {
    if (locked || draft === value || blockInputText(draft) === blockInputText(value)) return;
    const timer = window.setTimeout(() => commit.current(draft), 700);
    return () => window.clearTimeout(timer);
  }, [draft, value, locked]);
  const marks = useMemo(() => [
    ...cues(draft),
    ...(reading && draft === value ? [{ kind: "read" as const, from: reading[0], to: reading[1] }] : []),
    ...(found ? [...draft.matchAll(found)].filter((m) => m[0].length > 0).map((m) => ({ kind: "found" as const, from: m.index ?? 0, to: (m.index ?? 0) + m[0].length })) : []),
  ], [draft, value, reading, found]);
  const staleStyle = stale ? "underline decoration-dotted decoration-[var(--color-warn)] underline-offset-4" : "";
  const area = (
    <textarea ref={inputRef} value={draft} rows={1} aria-label={label} spellCheck readOnly={locked} hidden={showIpa} data-block-source=""
      onChange={(e) => {
        if (!locked) setDraft(e.currentTarget.value === blockInputText(value) ? value : e.currentTarget.value);
      }} onBlur={(e) => {
        const typed = e.currentTarget.value;
        if (!locked && typed !== blockInputText(value)) onCommit(typed);
      }}
      className={`relative ${showIpa ? "hidden" : "block"} w-full resize-none overflow-hidden bg-transparent text-[14px] leading-relaxed focus:outline-none placeholder:text-[var(--color-muted)] ${staleStyle}`} />
  );
  const paint = (text: string, from: number, to: number) => {
    if (!marks.length || from === to) return text;
    const local = (from === 0 && to === draft.length) ? marks : marks
      .filter(m => m.from < to && m.to > from)
      .map(m => ({...m, from:Math.max(from, m.from) - from, to:Math.min(to, m.to) - from}));
    if (!local.length) return text;
    return spans(text, local).map((s, k) => {
      if (s.kinds.includes("read")) return <span key={k} className="rounded-sm" style={{ background: "color-mix(in srgb, var(--color-accent) 35%, transparent)" }}>{s.text}</span>;
      if (s.kinds.includes("found")) return <span key={k} className={`rounded-sm ${foundHere ? "bg-[color-mix(in_oklab,var(--color-warn)_45%,transparent)]" : "bg-[color-mix(in_oklab,var(--color-warn)_20%,transparent)]"}`}>{s.text}</span>;
      const kind = s.kinds[s.kinds.length - 1];
      return kind
        ? <span key={k} className="rounded-sm underline decoration-2 underline-offset-[5px]" style={{ textDecorationColor: `var(--color-cue-${kind})`, background: `color-mix(in srgb, var(--color-cue-${kind}) 20%, transparent)` }}>{s.text}</span>
        : s.text;
    });
  };
  return (
    <div className="relative">
      {showIpa && ipa ? <IpaReadingText readingRef={readingRef} text={draft} marks={ipa}
        shareSource className={`text-[14px] leading-relaxed ${staleStyle}`} piece={(from, to) => paint(draft.slice(from, to), from, to)} /> :
        marks.length > 0 && <div aria-hidden className="absolute inset-0 pointer-events-none whitespace-pre-wrap [overflow-wrap:break-word] text-[14px] leading-relaxed text-transparent">
        {paint(draft, 0, draft.length)}
        {"​"}
      </div>}
      {area}
    </div>
  );
}

/** The block's prosody cues under its text, coloured as in the text: a click selects what a cue covers, × takes it off. */
function CueList({ text, value, locked, onChange, selectSource }: {
  text: React.RefObject<HTMLTextAreaElement | null>; value: string; locked: boolean; onChange: (v: string) => void; selectSource: (from: number, to: number) => void;
}) {
  const { t } = useTranslation();
  const list = useMemo(() => cues(value), [value]);
  if (!list.length) return null;
  const excerpt = (c: Cue) => {
    const s = value.slice(c.from, c.to).replace(/\[[^\]]*\]|<[^<>]*>|\*\*/g, "").replace(/\s+/g, " ").trim();
    return s.length > 28 ? `${s.slice(0, 27)}…` : s;
  };
  return (
    <ul aria-label={t("prosody.title")} className="mt-1 flex flex-wrap gap-1 text-[11px]">
      {list.map((c, k) => (
        <li key={`${c.kind}-${c.from}-${k}`} className="inline-flex items-center gap-1 rounded-md border border-[var(--color-border)] pl-1.5 pr-0.5 py-0.5">
          <span className="w-2 h-2 rounded-sm shrink-0" style={{ background: `var(--color-cue-${c.kind})` }} />
          <button onClick={() => { if (text.current?.value === value) selectSource(c.from, c.to); }} className="text-left hover:text-[var(--color-accent)]">
            {t(`prosody.${c.key}`, { value: c.value })}{c.kind !== "pause" && excerpt(c) ? ` «${excerpt(c)}»` : ""}
          </button>
          {!locked && <button onClick={() => onChange(withoutCue(value, c))} className="p-0.5 rounded text-[var(--color-muted)] hover:text-[var(--color-warn)]" {...named(t("prosody.remove"))}><X size={11} /></button>}
        </li>
      ))}
    </ul>
  );
}

/** A director's turn on a take: what to change, added to the direction the take was made with, makes the next take. */
function RetakeNote({ take, busy, onRun }: { take: Take; busy: boolean; onRun: (note: string) => void }) {
  const { t } = useTranslation();
  const [note, setNote] = useState("");
  const run = () => { const n = note.trim(); if (!n || busy) return; onRun(n); setNote(""); };
  return (
    <div className="text-[11px] text-[var(--color-muted)]">
      <label className="block">{t("speech.retakeNote", { n: take.n })}
        <div className="mt-1 flex items-center gap-1">
          <input value={note} onChange={(e) => setNote(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter") run(); }} placeholder={t("speech.retakeNoteHint")}
            className="flex-1 min-w-0 bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]" />
          <button onClick={run} disabled={!note.trim() || busy} className="px-2 py-1 rounded-md border border-[var(--color-border)] text-[11px] text-[var(--color-text)] hover:border-[var(--color-accent)] disabled:opacity-40">{t("speech.retakeRun")}</button>
        </div>
      </label>
      {take.direction.trim() && <span className="mt-0.5 block italic">{t("speech.retakeChain", { n: take.n, text: take.direction })}</span>}
    </div>
  );
}

function supportsStressAudition(engine: string, lang: string): boolean {
  return ["", "auto", "ru"].includes(lang) && ["drama3", "supertonic"].includes(engine);
}

export default function BlockRow({ pid, engine, projectEngine, projectLang, speakerEngine, voice, block, index, state, fit, rendering, playing, playingTake, playhead, simple, variants, inheritedParams, projectParams, nextSeed, oneVoice, tint, stressing, doubts, selected, selecting, open, side, managedTakes, dramaIpaScope, dramaIpaEvidence, stressAuditionScope, ipaProjection, ipaScope, ipaHandoff, consumeIpaHandoff, showIpa = true, a, found = null, foundHere = false }: {
  /** The project search's pattern, highlighted in the text; foundHere: the block the search last went to. */
  found?: RegExp | null;
  foundHere?: boolean;
  pid: string;
  /** The engine that voices this block (its own, its speaker's or the project's). */
  engine: string;
  projectEngine: string;
  /** The project's language: a block without its own speaks it. */
  projectLang: string;
  speakerEngine: string | null;
  /** The voice this block speaks with, its own or inherited. */
  voice: string | null;
  selected: boolean;
  selecting: boolean;
  /** Whether this block's panel (voice, engine, takes, tags) is open. */
  open: boolean;
  /** Where the open panel goes on a wide screen; null keeps it under the block. */
  side: HTMLElement | null;
  fit?: "fits" | "tight" | "impossible";
  block: Block;
  dramaIpaScope?: DramaIpaBlockScope;
  dramaIpaEvidence?: DramaIpaEvidence;
  stressAuditionScope?: StressAuditionScope;
  ipaProjection?: IpaProjection;
  ipaScope?: IpaEditorScope;
  ipaHandoff?: IpaTrial;
  consumeIpaHandoff?: (trial:IpaTrial)=>void;
  showIpa?: boolean;
  managedTakes?: ReadonlySet<number>;
  stressing: boolean;
  doubts: StressWord[];
  index: number;
  state: BlockState;
  rendering: boolean;
  playing: boolean;
  /** The take sounding now while this block plays. */
  playingTake: number | null;
  /** The player this block sounds in while it plays, to follow the word being read. */
  playhead?: React.RefObject<HTMLAudioElement | null>;
  /** The beginner's mode: the panel keeps what voicing a block needs and leaves out notes, review, tags and own refs. */
  simple: boolean;
  /** The sampling the block gets from its speaker or the project when it has none of its own. */
  inheritedParams: SpeechParams;
  projectParams: SpeechParams;
  nextSeed?: NextBlockSeed;
  oneVoice: boolean;
  /** The character's variants this block can speak with: its base voice, the voice it gets from its speaker, and each variant. */
  variants: BlockVoiceVariants | null;
  tint: string;
  a: BlockActions;
}) {
  const { t } = useTranslation();
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({ id: block.id });
  const acting = useActing(pid, block.id);
  const actingHelp = useActingHelp("source", "style");
  const [howRead, setHowRead] = useState(false);
  const [ipaTrial, setIpaTrial] = useState<IpaTrial>();
  const [seenHandoff,setSeenHandoff] = useState<IpaTrial>();
  if (ipaHandoff && ipaHandoff !== seenHandoff) {
    setSeenHandoff(ipaHandoff);
    setIpaTrial(ipaHandoff);
    setHowRead(true);
  }
  const [editSource, setEditSource] = useState(false);
  const prepSummary = useRef<HTMLElement>(null);
  useLayoutEffect(()=>{
    if (!ipaHandoff) return;
    prepSummary.current?.focus({preventScroll:true});
    consumeIpaHandoff?.(ipaHandoff);
  },[ipaHandoff,consumeIpaHandoff]);
  const text = useRef<HTMLTextAreaElement>(null);
  const prose = useRef<HTMLDivElement>(null);
  const focusSource = useRef<BlockTextFocus|null>(null);
  const marks = useMemo(() => projectIpaMarks(block.text, ipaProjection), [block.text, ipaProjection]);
  const annotate = showIpa && !editSource && !!marks.length;
  const hasIpa = !!ipaProjection?.annotations.length;
  const staleIpa = (ipaProjection?.annotations.length ?? 0) > marks.length;
  const protectedBlock = block.review === "approved" || block.approved_take != null || !!acting?.protectedBlock;
  const admittedTrial = ipaTrial?.revision === stressAuditionScope?.revision && ipaTrial?.take === stressAuditionScope?.take ? ipaTrial : undefined;
  const openIpaTrial = (trial: IpaTrial) => {
    setIpaTrial(trial); setHowRead(true);
    prepSummary.current?.focus({ preventScroll:true });
  };
  const revealSource = useCallback((intent:BlockTextFocus) => {
    focusSource.current=intent;
    setEditSource(true);
  },[]);
  useLayoutEffect(()=> text.current ? registerSourceEditor(text.current,revealSource) : undefined,[revealSource]);
  const selectSource = (from?:number, to?:number, expected?:string) => {
    const el = text.current;
    if (el) focusBlockSource(el,{preventScroll:true,selection:from !== undefined && to !== undefined ? {from,to,expected} : undefined});
  };
  const readingSelection = () => prose.current ? ipaProseSelection(prose.current,window.getSelection()) : null;
  const openSourceEditing = () => {
    const picked=readingSelection();
    selectSource(picked?.from,picked?.to,block.text);
  };
  const activateTagSource = () => {
    const el=text.current;
    if (!el || blockInputText(el.value) !== blockInputText(block.text)) return false;
    const picked=readingSelection();
    const dom=(i:number)=>blockInputText(block.text.slice(0,i)).length;
    el.setSelectionRange(dom(picked?.from ?? 0),dom(picked?.to ?? 0));
    setEditSource(true);
    return true;
  };
  const selectedWords = () => {
    const el=text.current;
    if (!el) return "";
    if (!el.hidden) return el.value.slice(el.selectionStart,el.selectionEnd);
    const picked=readingSelection();
    return picked ? block.text.slice(picked.from,picked.to) : "";
  };
  const splitAt = () => {
    const el=text.current;
    if (!el || protectedBlock) return;
    let from: number | undefined;
    try {
      // A hidden input can hold an old caret. A real textarea has LF offsets even in a saved CRLF edition.
      from=el.hidden ? readingSelection()?.from : textareaSourceRange(block.text,el.value,el.selectionStart,el.selectionEnd)[0];
    } catch { return; } // A draft or stale DOM selection is not a split position in the saved text.
    if (from === undefined || from === 0 || from >= block.text.length ||
        new Intl.Segmenter(undefined,{granularity:"grapheme"}).segment(block.text).containing(from)?.index !== from) return;
    a.split(from);
  };
  useLayoutEffect(() => {
    const el = text.current, pending = focusSource.current;
    if (!el || annotate || !pending) return;
    focusSource.current = null;
    putBlockCaret(el,pending);
  }, [annotate]);
  // The panel is portaled to `side` on a wide screen: its controls are still this row's, and its focus boundary is the
  // row's too. The editor checks that boundary when it gives a row up, so the panel's element is registered with it.
  const panelEl = useRef<HTMLDivElement | null>(null);
  const mountPanel = useCallback((el: HTMLDivElement | null) => {
    panelEl.current = el;
    registerRowPanel(block.id, el);
  }, [block.id]);
  const take = activeTake(block);
  const controlledNumbers = useMemo(() => {
    const ids = new Set(managedTakes);
    for (const tk of block.takes) {
      if (tk.source === "acting" || tk.source === "acting_candidate") ids.add(tk.n);
    }
    return ids;
  }, [block.takes, managedTakes]);
  const controlledActive = block.active != null && controlledNumbers.has(block.active);
  const controlledTakes = controlledNumbers.size > 0;
  const cannotPin = block.active == null || (controlledActive && block.pinned !== block.active);
  const sounding = (playingTake != null ? block.takes.find((tk) => tk.n === playingTake) : null) ?? take;
  const reading = useSpokenWord(playhead, block.text, sounding, playing);
  const caps = useEngines()?.find((e) => e.id === engine);
  const shown: BlockState | "rendering" = rendering ? "rendering" : state;
  const icon = "p-1.5 rounded-md text-[var(--color-muted)] hover:text-[var(--color-text)] hover:bg-[var(--color-surface-2)] disabled:opacity-30";
  const panel = (
    <div ref={mountPanel} data-mcp-row={side ? `panel of block ${index + 1} ${block.speaker || "-"}` : undefined} className={`@container space-y-2 ${side ? "p-3" : "mx-2 mb-2 sm:ml-[10.25rem] rounded-lg bg-[var(--color-surface-2)]/60 border border-[var(--color-border)] p-2.5"}`}>
      {side && (
        <div className="flex items-center gap-2 pb-1 border-b border-[var(--color-border)]">
          <span className="text-[12px] tabnum text-[var(--color-muted)]">{t("speech.blockN", { n: index + 1 })}</span>
          <span className="text-[12px] font-semibold truncate" style={{ color: tint }}>{block.speaker}</span>
          <button onClick={() => a.panel(false)} className={`${icon} ml-auto`} {...named(t("a11y.close"))}><X size={14} /></button>
        </div>
      )}
      {a.delivery && <button type="button" {...(acting ? actingHelp.control("style") : {})}
        className="rounded-md border border-[var(--color-border)] px-2 py-1 text-xs hover:border-[var(--color-accent)] disabled:opacity-50"
        disabled={block.review === "approved" && !acting && !(ipaScope && hasIpa) && !(engine === "drama3" && (block.lang || projectLang) === "zh")} onClick={a.delivery}>
        {t("speech.deliveryMenu")}
      </button>}
      <div className="grid gap-2 @md:grid-cols-2 @2xl:grid-cols-4">
        <label className="text-[11px] text-[var(--color-muted)]">{t("speech.blockVoice")}
          <VoicePicker engine={engine} value={block.voice} onChange={(v) => a.patch({ voice: v })} inherit={t("speech.voiceAsCast")} label={t("speech.blockVoice")} roleStyles={a.roleStyles ? { speaker: block.speaker, open: a.roleStyles } : undefined}
            className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]" />
        </label>
        <label className="text-[11px] text-[var(--color-muted)]">{t("speech.blockEngine")}
          <EngineSelect value={block.engine ?? null} projectEngine={projectEngine} inheritEngine={speakerEngine ?? projectEngine} voice={voice} lang={block.lang || projectLang} onChange={(e, v) => a.patch(v === undefined ? { engine: e } : { engine: e, voice: v })}
            inherit={speakerEngine ? t("speech.engineAsSpeaker") : t("speech.engineAsProject")} label={t("speech.blockEngine")}
            className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]" />
        </label>
        <label className="text-[11px] text-[var(--color-muted)]">{t("speech.blockLang")} <Hint text={t("hint.blockLang")} />
          <select value={block.lang ?? ""} onChange={(e) => a.patch({ lang: e.target.value })} aria-label={t("speech.blockLang")}
            className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]">
            <option value="">{t("speech.blockLangProject")}</option>
            {LANG_CHOICES.filter((l) => l !== "auto").map((l) => <option key={l} value={l}>{l.toUpperCase()}</option>)}
          </select>
        </label>
        <BlockVoiceFx value={block.fx} onChange={(fx) => a.patch({ fx })} />
        <label className="text-[11px] text-[var(--color-muted)]">{t("speech.pauseAfter")} <Hint text={t("hint.pauseAfter")} />
          <input type="number" step={50} min={-2000} max={10000} value={block.pause_ms ?? ""} placeholder={t("speech.pauseAuto")}
            onChange={(e) => a.patch({ pause_ms: e.target.value === "" ? null : Math.max(-2000, Math.min(10000, Number(e.target.value))) })}
            className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px] mono" />
        </label>
        <label className="text-[11px] text-[var(--color-muted)]">{t("speech.takes")} <Hint text={t("hint.takes")} />
          <div className="mt-1 flex items-center gap-1">
            <select value={block.active ?? ""} onChange={(e) => {
              const active = e.target.value ? Number(e.target.value) : null;
              if (active !== block.active && (active == null || !controlledNumbers.has(active))) a.patch({ active });
            }} disabled={!block.takes.length} aria-label={t("speech.takes")}
              className="flex-1 min-w-0 bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]">
              {!block.takes.length && <option value="">—</option>}
              {[...block.takes].reverse().map((tk) => <option key={tk.n} value={tk.n} disabled={tk.n !== block.active && controlledNumbers.has(tk.n)}>#{tk.n} · {tk.duration.toFixed(1)}{t("settings.sec")}{tk.qc ? ` · ${t("speech.takeWer", { wer: Math.round(tk.qc.wer * 100) })}` : ""}{tk.n === block.pinned ? ` · ${t("speech.pinned")}` : ""}</option>)}
            </select>
            <button onClick={() => { if (!cannotPin) a.patch({ pinned: block.pinned === block.active ? null : block.active }); }} disabled={cannotPin} aria-pressed={block.pinned != null && block.pinned === block.active}
              className={`p-1 rounded-md ${block.pinned != null && block.pinned === block.active ? "text-[var(--color-accent)]" : "text-[var(--color-muted)]"} hover:text-[var(--color-text)] disabled:opacity-30`} {...named(t("speech.pinTake"))}><Pin size={13} /></button>
          </div>
        </label>
        {controlledTakes && <div className="col-span-full text-[11px] text-[var(--color-muted)]">
          <span>{t(acting ? "review.managedTake" : "review.managedTakeOff")}</span>
          {simple && <button type="button" className="ml-1 underline" onClick={a.directorReview} disabled={!block.text.trim()}>{t("directorReview.openCompare")}</button>}
        </div>}
        {variants && caps?.clone !== "none" && <VoiceVariants choices={variants} voice={voice} language={targetReferenceLanguage(block.lang, projectLang)}
          hasOwnReference={!!block.match_previous || !!block.own_ref?.file} needsTranscript={!!caps?.ref_text_required} onSelect={(name) => a.patch({ voice: name })} />}
        {!simple && (
          <div className="col-span-full">
            <OwnParams engine={engine} value={block.params} inherited={inheritedParams} label={t("speech.ownParamsBlock")}
              onChange={(v) => a.patch(v ? { params: v } : { params: null, seed_override: null })}
              blockSeed={{ value: block.seed_override, project: projectParams,
                next: nextSeed, nextForVisibleBlock: !block.hidden,
                locked: dramaIpaScope ? "trial" : oneVoice ? "oneVoice" : undefined,
                onChange: (seed) => a.patch({ seed_override: seed }) }} />
          </div>
        )}
        {block.takes.length > 1 && take && <TakeCompare block={block} active={take.n} playingTake={playingTake} onAB={a.ab} />}
        {!simple && (
          <div className="col-span-full">
            <div className="flex flex-wrap gap-1.5">
              <Tip text={t("ab.hint")}><button onClick={a.compare} disabled={!block.text.trim()} className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border border-[var(--color-border)] text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40"><Scale size={13} />{t("ab.open")}</button></Tip>
              <Tip text={t("hint.directorOpenCompare")}><button onClick={a.directorReview} disabled={!block.text.trim()} className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border border-[var(--color-border)] text-[12px] hover:border-[var(--color-accent)] disabled:opacity-40"><Scale size={13} />{t("directorReview.openCompare")}</button></Tip>
              {block.approved_take != null && <span className="self-center text-[11px] text-[var(--color-muted)]">{t("directorReview.referenceTake", { n: block.approved_take })}</span>}
              {(block.approved_take != null || (block.review === "approved" && block.active != null)) && <button title={t("hint.directorClearApproval")} onClick={() => a.patch({ approved_take: null, review: "" })} className="self-center text-[11px] text-[var(--color-muted)] hover:text-[var(--color-warn)]">{t("directorReview.clearApproval")}</button>}
            </div>
          </div>
        )}
      </div>
      {!simple && <div className="flex flex-wrap items-end gap-2">
        <label className="flex-1 min-w-48 text-[11px] text-[var(--color-muted)]">{t("speech.note")}
          <input value={block.note} onChange={(e) => a.patch({ note: e.target.value })} placeholder={t("speech.noteHint")}
            className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]" />
        </label>
        <div role="radiogroup" aria-label={t("speech.marker")} className="flex items-center gap-1 pb-1">
          <button role="radio" aria-checked={!block.marker} onClick={() => a.patch({ marker: "" })} className={`w-4 h-4 rounded-sm border ${!block.marker ? "border-[var(--color-text)]" : "border-[var(--color-border)]"}`} {...named(t("speech.markerNone"))} />
          {(Object.keys(MARKERS) as Marker[]).map((m) => (
            <button key={m} role="radio" aria-checked={block.marker === m} onClick={() => a.patch({ marker: m })} {...named(t(`speech.marker_${m}`))}
              className={`w-4 h-4 rounded-sm border-2 ${block.marker === m ? "border-[var(--color-text)]" : "border-transparent"}`} style={{ background: MARKERS[m] }} />
          ))}
        </div>
      </div>}
      <label className="block text-[11px] text-[var(--color-muted)]">{t("speech.direction")} <Hint text={t("hint.direction")} />
        <input value={block.direction} onChange={(e) => a.patch({ direction: e.target.value })} placeholder={t("speech.directionHint")}
          className="mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]" />
        {caps && block.direction.trim() && !caps.direction && <span className="mt-0.5 block text-[var(--color-warn)]">{t("speech.directionIgnored", { engine: caps.name })}</span>}
        {caps && block.direction.trim() && caps.direction && caps.direction_presets_only && voice !== null && !caps.presets.some((p) => p.id === voice) && <span className="mt-0.5 block text-[var(--color-warn)]">{t("speech.directionPresetsOnly", { engine: caps.name })}</span>}
      </label>
      {caps?.direction && take && <RetakeNote take={take} busy={rendering} onRun={(note) => { a.patch({ direction: [take.direction.trim(), note].filter(Boolean).join("; ") }); a.synth(true); }} />}
      {!simple && <>
      <div role="radiogroup" aria-label={t("review.title")} className="flex flex-wrap items-center gap-1 text-[11px]">
        <span className="text-[var(--color-muted)] mr-1">{t("review.title")} <Hint text={t("hint.review")} /></span>
        {(["", "approved", "fix"] as const).map((r) => (
          <button key={r || "none"} role="radio" aria-checked={(block.review ?? "") === r} disabled={r === "approved" && controlledActive} onClick={() => { if (r !== "approved" || !controlledActive) a.patch({ review: r }); }}
            className={`px-2 py-0.5 rounded-md border ${(block.review ?? "") === r ? "border-[var(--color-accent)] text-[var(--color-text)]" : "border-[var(--color-border)] text-[var(--color-muted)] hover:text-[var(--color-text)]"}`}>{t(r ? `review.${r}` : "review.none")}</button>
        ))}
      </div>
      <WordNoteField block={block} a={a} selectedWords={selectedWords} />
      {acting && <>
        <ActingHelpNotes help={actingHelp} visible={block.match_previous ? "source" : undefined} />
        <p className="text-xs">{t("styleEditor.title")} · {acting.effectiveStyle ?? t("styleEditor.off")}</p>
        <ActingSource source={acting.source} previous={acting.previous} masked={!!block.match_previous && !!block.own_ref?.file} reason={acting.unavailable} />
        {block.match_previous && <p className="text-xs">{t("styleEditor.unlinkHint")}</p>}
      </>}
      {(engine === "drama3" || block.match_previous) && (
        <label className="flex items-center gap-1.5 text-xs">
          <input type="checkbox" {...(acting ? actingHelp.control("source") : {})} className="accent-[var(--color-accent)]" disabled={!!acting} checked={!!block.match_previous}
            onChange={(e) => a.patch({ match_previous: e.target.checked })} />
          {t("directorReview.followPrevious")} <Hint text={t("directorReview.followPreviousHint")} />
        </label>
      )}
      {!block.match_previous && <OwnRefField block={block} a={a} />}
      {take && (
        <details className="rounded-md border border-[var(--color-border)] px-2 py-1.5">
          <summary className="cursor-pointer text-[11px] text-[var(--color-muted)]">{take.cut ? t("speech.takeEdgesSet", { n: take.n, a: take.cut[0].toFixed(1), z: take.cut[1].toFixed(1) }) : t("speech.takeEdges", { n: take.n })} <Hint text={t("hint.takeEdges")} /></summary>
          <div className="mt-2">
            <RefTrim url={speechApi.takeUrl(pid, take.file)} initial={take.cut ?? null} busy={false}
              onApply={(a0, z) => a.patch({ takes: block.takes.map((tk) => (tk.n === take.n ? { ...tk, cut: [Math.round(a0 * 100) / 100, Math.round(z * 100) / 100] as [number, number] } : tk)) })}
              onReset={() => a.patch({ takes: block.takes.map((tk) => (tk.n === take.n ? { ...tk, cut: null } : tk)) })} />
          </div>
        </details>
      )}
      </>}
      {(!simple || ipaScope || dramaIpaScope || (stressAuditionScope && supportsStressAudition(engine, block.lang || projectLang))) && <details open={howRead} onToggle={(e) => {
        setHowRead(e.currentTarget.open);
        if (!e.currentTarget.open) setIpaTrial(undefined);
      }} className="rounded-md border border-[var(--color-border)] px-2 py-1.5">
        <summary ref={prepSummary} className="cursor-pointer text-[11px] text-[var(--color-muted)]">{t("speech.howRead")} <Hint text={t("hint.howRead")} /></summary>
        {howRead && <div className="mt-2 space-y-2">
          {ipaScope && a.delivery && <button type="button" className="rounded border border-[var(--color-border)] px-2 py-1 text-[11px] disabled:opacity-50"
            disabled={protectedBlock && !hasIpa} onClick={a.delivery}>{t("ipaLayer.openDelivery")}</button>}
          {ipaScope && block.active != null && ipaProjection?.annotations.some(a=>a.state === "current" && a.trial_eligible) &&
            <IpaAnnotationsPanel auditionOnly pid={pid} bid={block.id} source={block.text} engine={engine} input={text} scope={ipaScope}
              activeTake={block.active} openTrial={openIpaTrial} />}
          <PrepareView pid={pid} block={block.id} text={block.text} engine={engine}
            trial={dramaIpaScope} stressAudition={supportsStressAudition(engine, block.lang || projectLang) ? stressAuditionScope : undefined}
            initialIpaTrial={admittedTrial} />
        </div>}
      </details>}
      {!simple && <details className="rounded-md border border-[var(--color-border)] px-2 py-1.5">
        <summary className="cursor-pointer text-[11px] text-[var(--color-muted)]">{t("speech.tagsTitle")} <Hint text={t("hint.tags")} /></summary>
        <div className="mt-2"><TagPalette engine={engine} input={text} onChange={a.setText} activateSource={activateTagSource} /></div>
      </details>}
      <div className="flex flex-wrap gap-1">
        <button onMouseDown={e=>{ if(annotate) e.preventDefault(); }} onClick={splitAt} disabled={protectedBlock} className={icon + " inline-flex items-center gap-1 text-[11px]"}><Scissors size={12} />{t("speech.split")}</button>
        <button onClick={a.mergeNext} className={icon + " inline-flex items-center gap-1 text-[11px]"}><Combine size={12} />{t("speech.mergeNext")}</button>
        <button onClick={a.insertAfter} className={icon + " inline-flex items-center gap-1 text-[11px]"}><Plus size={12} />{t("speech.insertAfter")}</button>
        <Tip text={t("speech.stressAllHint")}><button onClick={a.stress} disabled={stressing} className={icon + " inline-flex items-center gap-1 text-[11px]"}>
          {stressing ? <Loader2 size={12} className="animate-spin" /> : <SpellCheck size={12} />}{t("speech.stressBlock")}
        </button></Tip>
        <button onClick={() => a.move(-1)} className={icon} {...named(t("speech.moveUp"))}><ArrowUp size={12} /></button>
        <button onClick={() => a.move(1)} className={icon} {...named(t("speech.moveDown"))}><ArrowDown size={12} /></button>
        <button onClick={() => a.patch({ hidden: !block.hidden })} className={icon + " inline-flex items-center gap-1 text-[11px]"}>{block.hidden ? <Eye size={12} /> : <EyeOff size={12} />}{block.hidden ? t("speech.show") : t("speech.hide")}</button>
        <button onClick={a.playFrom} disabled={!take} className={icon + " inline-flex items-center gap-1 text-[11px]"}><Play size={12} />{t("speech.playFromHere")}</button>
        <button onClick={a.remove} className={icon + " ml-auto inline-flex items-center gap-1 text-[11px] hover:text-[var(--color-warn)]"}><Trash2 size={12} />{t("speech.deleteBlock")}</button>
      </div>
    </div>
  );
  return (
    <li id={`block-${block.id}`} ref={setNodeRef} onFocus={() => { cancelRowRelease(block.id); a.focus(); }}
      onMouseDown={(e) => {
        // A Shift-click takes a range of rows: without this the browser selects the text from the previous click to
        // this one first, and that selection would swallow the range gesture before the click handler sees it.
        const target = e.target as HTMLElement;
        if (e.shiftKey && !target.closest(ROW_CONTROLS)) e.preventDefault();
      }}
      onBlur={(e) => {
        const to = e.relatedTarget as Node | null;
        // Focus moving inside the portaled panel has not left this block: the panel is drawn in `side`, outside the
        // row's own subtree, so its controls are checked against the panel itself.
        if (to && (e.currentTarget.contains(to) || panelEl.current?.contains(to))) return;
        scheduleRowRelease(block.id, () => {
          if (!panelEl.current && !rowHoldsFocus(block.id)) a.release();
        });
      }}
      onClick={(e) => {
        // A click on the row's own empty space selects it; Ctrl or Cmd adds or drops it from the selection, Shift
        // selects between it and the last clicked block. A click into a field, a button, an option of the voice list, or
        // on a text selection only moves the panel here.
        const target = e.target as HTMLElement;
        // The open side panel is portaled out of the row's DOM but its clicks still bubble through React: a control
        // inside it (the close button included) must not re-enter the row's focus-retention path.
        if (panelEl.current?.contains(target)) return;
        if (target.closest(ROW_CONTROLS)) {
          a.focus();
          // A control that removes itself on its click — a cue or a word note taken off, a stress choice that settles
          // its word — takes the row's focus with it and its unmount emits no blur: the row would stay retained with
          // nothing focused in it. The release goes through the shared pointer-completion lifecycle, so a new press
          // suspends it instead of unmounting the row before that press's click lands; once the click has committed, the
          // row gives its retention up unless the focus survives in the row, in its portaled panel, or the panel is open.
          scheduleRowRelease(block.id, () => {
            if (panelEl.current || rowHoldsFocus(block.id)) return;
            a.release();
          });
          return;
        }
        const picked = window.getSelection();
        if (picked && !picked.isCollapsed && picked.toString().trim()) { a.focus(); return; }
        a.select(e.shiftKey, e.ctrlKey || e.metaKey);
      }}
      onContextMenu={(e) => {
        // The app menu opens on the row's own space; a field keeps the browser's menu for cutting and pasting text,
        // and a selection of text keeps it too.
        const target = e.target as HTMLElement;
        // A field keeps the browser's menu, a text selection keeps it too, and the voice list's portaled options do not
        // open the block menu over themselves.
        if (target.closest("input, textarea, select, [contenteditable], [role='listbox'], [role='option']")) return;
        const picked = window.getSelection();
        if (picked && !picked.isCollapsed && picked.toString().trim()) return;
        e.preventDefault();
        a.menu(e.clientX, e.clientY);
      }}
      data-mcp-row={`block ${index + 1} ${block.speaker || "-"} ${shown}${take ? ` ${take.duration.toFixed(1)}s` : ""}${block.hidden ? " hidden" : ""}: ${block.text.slice(0, 60)}`} style={{ transform: CSS.Transform.toString(transform), transition }}
      className={`group rounded-xl border transition-colors ${playing ? "border-[var(--color-accent)]" : selected ? "border-[var(--color-accent)]/60 bg-[color-mix(in_oklab,var(--color-accent)_6%,transparent)]" : "border-transparent hover:border-[var(--color-border)]"} ${block.hidden ? "opacity-50" : ""} ${isDragging ? "relative z-10 bg-[var(--color-surface)] shadow-lg" : ""}`}>
      <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] gap-x-3 gap-y-1 px-2 py-2 sm:flex sm:gap-3">
        <div className="flex flex-col items-center gap-1 pt-1 -mr-1">
          <button type="button" ref={setActivatorNodeRef} {...attributes} {...listeners} aria-label={t("speech.drag")} title={t("speech.drag")}
            className="cursor-grab touch-none rounded text-[var(--color-muted)] pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 focus-visible:opacity-100"><GripVertical size={13} /></button>
          <input type="checkbox" checked={selected} onChange={() => undefined} onClick={(e) => a.select(e.shiftKey, true)} {...named(t("speech.selectBlock"))}
            className={`w-3.5 h-3.5 accent-[var(--color-accent)] ${selecting || selected ? "" : "pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 focus-visible:opacity-100"}`} />
        </div>
        <div className="min-w-0 pt-0.5 flex flex-wrap items-center gap-x-2.5 gap-y-1 sm:block sm:w-36 sm:shrink-0 sm:space-y-1">
          <div className="flex items-baseline gap-1.5 min-w-0">
            <span aria-hidden className="w-7 shrink-0 text-right text-[12px] mono tabnum text-[var(--color-muted)]">{index + 1}</span>
            <input list="speech-speakers" value={block.speaker} onChange={(e) => a.patch({ speaker: e.target.value })} aria-label={t("speech.speaker")}
              className="min-w-0 w-32 sm:w-full bg-transparent text-[12px] font-semibold truncate focus:outline-none rounded px-1 -mx-1 focus:bg-[var(--color-surface-2)]" style={{ color: tint }} />
            {showIpa && !!marks.length && <button type="button" className={`${icon} shrink-0`}
              onMouseDown={e => { if (annotate) e.preventDefault(); }}
              onClick={() => {
                if (editSource) { setEditSource(false); return; }
                openSourceEditing();
              }} {...named(t(editSource ? "ipaLayer.show" : "ipaLayer.editSource"))}>{editSource ? <Eye size={13} /> : <PenLine size={13} />}</button>}
          </div>
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 sm:pl-[2.125rem] text-[10px] text-[var(--color-muted)]">
            <span className={`w-2 h-2 rounded-full shrink-0 ${STATE_DOT[shown]}`} title={t(`speech.state_${shown}`)} />
            <span>{t(`speech.state_${shown}`)}</span>
            {block.review && <span className={`px-1 rounded ${block.review === "approved" ? "text-[var(--color-accent)]" : "text-[var(--color-warn)]"}`} title={t(`review.${block.review}Hint`)}>{t(`review.${block.review}`)}</span>}
            {take && <span className="mono tabnum ml-auto">{take.duration.toFixed(1)}{t("settings.sec")}</span>}
          </div>
          {block.start != null && block.end != null && (
            <Tip text={t("speech.cueHint")} className="flex"><div className="flex items-center gap-1 sm:pl-[2.125rem] text-[10px] mono tabnum text-[var(--color-muted)]">
              <span>{cueTime(block.start)}–{cueTime(block.end)}</span>
              {fit && fit !== "fits" && <span className={`px-1 rounded ${fit === "tight" ? "text-[var(--color-warn)]" : "text-[#ff8f8f]"}`} title={t(`speech.fit_${fit}`)}>{fit === "tight" ? "≈" : "!"}</span>}
            </div></Tip>
          )}
          {(block.marker || block.note) && (
            <div className="flex items-center gap-1 sm:pl-[2.125rem] text-[10px] text-[var(--color-muted)]" title={block.note || undefined}>
              {block.marker && <span className="w-2 h-2 rounded-sm shrink-0" style={{ background: MARKERS[block.marker] }} />}
              {block.note && <span className="truncate italic">{block.note}</span>}
            </div>
          )}
        </div>
        <div className="col-span-3 order-last min-w-0 sm:order-none sm:flex-1">
          <AutoText value={block.text} onCommit={a.setText} label={t("speech.blockText", { n: index + 1 })} inputRef={text} stale={state === "stale"} locked={block.review === "approved"} reading={reading} found={found} foundHere={foundHere} ipa={annotate ? marks : undefined} readingRef={prose} />
          <CueList text={text} value={block.text} locked={block.review === "approved"} onChange={a.setText} selectSource={selectSource} />
          {staleIpa && <p className="mt-0.5 text-[11px] text-[var(--color-warn)]">{t("ipaLayer.staleInline")}</p>}
          {!!marks.length && engine !== "drama3" && <p className="mt-0.5 text-[11px] text-[var(--color-muted)]">{t("ipaLayer.notSent")}</p>}
          {dramaIpaEvidence && <DramaIpaBlockNote evidence={dramaIpaEvidence} />}
          {doubts.length > 0 && (
            <div className="mt-1 flex flex-wrap items-center gap-1 text-[11px]">
              <span className="text-[var(--color-muted)]">{t("speech.stressCheck")}</span>
              {doubts.map((w) => (
                <span key={`${w.start}-${w.word}`} title={w.doubt ? t("speech.stressDoubt") : undefined}
                  className={`inline-flex items-center gap-0.5 rounded-md border px-1 py-0.5 ${w.doubt || w.yo_choice ? "border-[var(--color-warn)]/60" : "border-[var(--color-border)]"}`}>
                  {w.yo_choice ? (
                    <>
                      <button onClick={() => a.pick(w, w.word)} className="px-1 rounded hover:text-[var(--color-accent)]" title={t("speech.stressKeep")}>{w.word}</button>
                      <span className="text-[var(--color-muted)]">/</span>
                      <button onClick={() => a.pick(w, w.yo_choice!)} className="px-1 rounded hover:text-[var(--color-accent)]">{w.yo_choice}</button>
                    </>
                  ) : (w.variants ?? []).map(([v, p], k) => {
                    const shown = withCase(w.word, v);
                    return (
                      <span key={v} className="inline-flex items-center">
                        {k > 0 && <span className="text-[var(--color-muted)] px-0.5">/</span>}
                        <button onClick={() => a.pick(w, shown)} aria-pressed={shown === w.word}
                          className={`px-1 rounded mono hover:text-[var(--color-accent)] ${shown === w.word ? "text-[var(--color-accent)]" : ""}`}>{shown} <span className="text-[var(--color-muted)] tabnum">{Math.round(p * 100)}%</span></button>
                      </span>
                    );
                  })}
                </span>
              ))}
            </div>
          )}
          {take && take.text && take.text !== block.text && (
            <p className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--color-muted)]">
              <span className="truncate max-w-[60ch]" title={take.text}>{t("speech.takeText", { n: take.n, text: take.text })}</span>
              <button onClick={() => a.patch({ text: take.text, direction: take.direction })} className="px-1.5 rounded border border-[var(--color-border)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]">{t("speech.takeTextRestore")}</button>
            </p>
          )}
          {take && (take.fit_stretch > 1.001 || take.fit_lead > 0.001 || take.fit_over) && (
            <p className={`mt-0.5 text-[11px] ${take.fit_over ? "text-[#ff8f8f]" : "text-[var(--color-muted)]"}`}>
              {[take.fit_lead > 0.001 && t("speech.fitLead", { s: take.fit_lead.toFixed(1) }), take.fit_stretch > 1.001 && t("speech.fitStretch", { k: take.fit_stretch.toFixed(2) }), take.fit_over && t("speech.fitOver")].filter(Boolean).join(" · ")}
            </p>
          )}
          {take?.qc && (heardOff(take.qc) || take.qc.similarity != null || (take.qc.issues ?? []).length > 0) && (
            <p className={`mt-0.5 text-[11px] ${take.qc.passed && take.qc.similar !== false && !(take.qc.issues ?? []).length ? "text-[var(--color-muted)]" : "text-[var(--color-warn)]"}`} title={take.qc.heard || undefined}>
              {[heardOff(take.qc) && t("speech.qcLine", { wer: Math.round(take.qc.wer * 100), ins: take.qc.inserted, del: take.qc.deleted, sub: take.qc.substituted }),
                take.qc.similarity != null && t("speech.qcSimilarity", { s: take.qc.similarity.toFixed(2) }), ...(take.qc.issues ?? []).map((i) => t(`speech.qcIssue_${i}`))].filter(Boolean).join(" · ")}
            </p>
          )}
          {take?.qc?.notes?.length ? <p className="mt-0.5 text-[11px] text-[var(--color-muted)]">{t("speech.qcNotes", { list: take.qc.notes.map((n) => t(`speech.qcNote_${n}`)).join(", ") })}</p> : null}
          {take?.qc && take.qc.text_checked !== false && <HeardDiff off={take.qc.off} className="mt-0.5" />}
          {(block.word_notes?.length ?? 0) > 0 && (
            <ul aria-label={t("speech.wordNotes")} className="mt-1 flex flex-wrap gap-1 text-[11px]">
              {block.word_notes!.map((w, k) => (
                <li key={k} className="inline-flex items-center gap-1 rounded-md border border-[var(--color-border)] pl-1.5 pr-0.5 py-0.5">
                  {w.marker && <span className="w-2 h-2 rounded-sm shrink-0" style={{ background: MARKERS[w.marker] }} />}
                  <button onClick={() => { const at = text.current?.value.indexOf(w.quote) ?? -1; if (at >= 0) selectSource(at, at + w.quote.length); }}
                    className="text-left hover:text-[var(--color-accent)]">«{w.quote}» {w.note}</button>
                  <button onClick={() => a.patch({ word_notes: block.word_notes!.filter((_, i) => i !== k) })} className="p-0.5 rounded text-[var(--color-muted)] hover:text-[var(--color-warn)]" {...named(t("speech.wordNoteRemove"))}><X size={11} /></button>
                </li>
              ))}
            </ul>
          )}
          {block.error && state === "failed" && <p role="alert" className="mt-1 text-[11px] text-[#ff8f8f] break-words">{block.error.text}</p>}
          {block.direction && !open && <p className="mt-0.5 text-[11px] text-[var(--color-muted)] italic truncate">{t("speech.directionShort", { text: block.direction })}</p>}
        </div>
        <div className="flex items-start gap-0.5 shrink-0 opacity-70 group-hover:opacity-100 focus-within:opacity-100">
          <button onClick={a.play} disabled={!take} className={icon} {...named(playing ? t("speech.stopPlaying") : t("speech.play"))}>{playing ? <Pause size={14} /> : <Play size={14} />}</button>
          {take && (state === "ready" || state === "failed") && <button onClick={a.fragment} disabled={rendering} className={icon} {...named(t("speech.fragmentRevoice"))}><AudioLines size={14} /></button>}
          <button onClick={() => (rendering ? a.cancel() : a.synth(state === "ready"))} disabled={!rendering && state === "skipped"}
            className={`${icon} ${rendering ? "text-[var(--color-warn)]" : ""}`}
            {...named(rendering ? t("speech.stopVoice") : state === "ready" ? t("speech.newTake") : t("speech.voiceBlock"))}>
            {rendering ? <Square size={14} /> : <RefreshCw size={14} />}
          </button>
          <button onClick={() => a.panel(!open)} aria-expanded={open} className={icon} {...named(t("speech.blockPanel"))}>{open ? <ChevronDown size={14} className="rotate-180" /> : <SlidersHorizontal size={14} />}</button>
        </div>
      </div>
      {open && !side && panel}
      {open && side && createPortal(panel, side)}
    </li>
  );
}

/** The block's own reference instead of a voice: a clip with its text; "whole" continues the clip's speech. */
function OwnRefField({ block, a }: { block: Block; a: BlockActions }) {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const [whole, setWhole] = useState(false);
  const [keep, setKeep] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const r = block.own_ref;
  const upload = async (f: File) => {
    if (!(await askCloneTerms())) return;
    setBusy(true);
    setError(null);
    try { await a.ownRef(f, whole, keep); } catch (e) { setError(e instanceof Error ? e.message : String(e)); } finally { setBusy(false); }
  };
  const field = "mt-1 w-full bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]";
  return (
    <fieldset className="rounded-md border border-[var(--color-border)] px-2 py-1.5 space-y-1.5">
      <legend className="px-1 text-[11px] text-[var(--color-muted)]">{t("speech.ownRef")} <Hint text={t("speech.ownRefHint")} /></legend>
      {r && (
        <>
          <div className="flex items-center gap-2 text-[12px]">
            <span className="mono truncate flex-1" title={r.file}>{r.file}</span>
            <button onClick={() => a.patch({ own_ref: null })} className="px-1.5 rounded border border-[var(--color-border)] text-[11px] hover:border-[var(--color-warn)] hover:text-[var(--color-warn)]">{t("speech.ownRefClear")}</button>
          </div>
          <label className="block text-[11px] text-[var(--color-muted)]">{t("speech.ownRefText")}
            <textarea value={r.text} rows={2} onChange={(e) => a.patch({ own_ref: { ...r, text: e.target.value } })} className={`${field} resize-y`} />
          </label>
          <label className="flex items-center gap-1.5 text-[11px]">
            <input type="checkbox" checked={r.whole} onChange={(e) => a.patch({ own_ref: { ...r, whole: e.target.checked } })} className="accent-[var(--color-accent)]" />{t("speech.ownRefWhole")} <Hint text={t("hint.ownRefWhole")} />
          </label>
        </>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <button onClick={() => input.current?.click()} disabled={busy} className="inline-flex items-center gap-1 px-2 py-1 rounded-md border border-[var(--color-border)] text-[11px] hover:border-[var(--color-accent)] disabled:opacity-40">
          {busy ? <Loader2 size={12} className="animate-spin" /> : <Plus size={12} />}{t("speech.ownRefUpload")}
        </button>
        <label className="flex items-center gap-1.5 text-[11px]">
          <input type="checkbox" checked={keep} onChange={(e) => setKeep(e.target.checked)} className="accent-[var(--color-accent)]" />{t("speech.ownRefKeep")} <Hint text={t("hint.ownRefKeepHint")} />
        </label>
        <label className="flex items-center gap-1.5 text-[11px]">
          <input type="checkbox" checked={whole} onChange={(e) => setWhole(e.target.checked)} className="accent-[var(--color-accent)]" />{t("speech.ownRefWhole")} <Hint text={t("hint.ownRefWhole")} />
        </label>
        <input ref={input} type="file" accept="audio/*,video/*" hidden onChange={(e) => { const f = e.target.files?.[0]; e.target.value = ""; if (f) void upload(f); }} />
      </div>
      {error && <p role="alert" className="text-[11px] text-[var(--color-warn)] break-words">{error}</p>}
    </fieldset>
  );
}

/** A note on the words selected in the block's text, with a marker colour. */
function WordNoteField({ block, a, selectedWords }: { block: Block; a: BlockActions; selectedWords:()=>string }) {
  const { t } = useTranslation();
  const [quote, setQuote] = useState("");
  const [note, setNote] = useState("");
  const [marker, setMarker] = useState<Marker | "">("");
  const take = () => setQuote(selectedWords().trim());
  const add = () => {
    if (!quote) return;
    a.patch({ word_notes: [...(block.word_notes ?? []), { quote, note: note.trim(), marker }] });
    setQuote("");
    setNote("");
    setMarker("");
  };
  const field = "bg-[var(--color-surface)] border border-[var(--color-border)] rounded-md px-2 py-1 text-[12px]";
  return (
    <fieldset className="rounded-md border border-[var(--color-border)] px-2 py-1.5 space-y-1.5">
      <legend className="px-1 text-[11px] text-[var(--color-muted)]">{t("speech.wordNotes")} <Hint text={t("hint.wordNotes")} /></legend>
      <div className="flex flex-wrap items-center gap-1.5">
        <button onMouseDown={(e) => e.preventDefault()} onClick={take} className="px-2 py-1 rounded-md border border-[var(--color-border)] text-[11px] hover:border-[var(--color-accent)]">{t("speech.wordNoteTake")}</button>
        <input value={quote} onChange={(e) => setQuote(e.target.value)} placeholder={t("speech.wordNoteNone")} aria-label={t("speech.wordNoteQuote")} className={`${field} flex-1 min-w-40`} />
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <input value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("speech.wordNotePlaceholder")} aria-label={t("speech.wordNotes")} className={`${field} flex-1 min-w-40`} />
        <div role="radiogroup" aria-label={t("speech.wordNoteMarker")} className="flex items-center gap-1">
          <button role="radio" aria-checked={!marker} onClick={() => setMarker("")} className={`w-4 h-4 rounded-sm border ${!marker ? "border-[var(--color-text)]" : "border-[var(--color-border)]"}`} {...named(`${t("speech.wordNoteMarker")}: ${t("speech.markerNone")}`)} />
          {(Object.keys(MARKERS) as Marker[]).map((m) => (
            <button key={m} role="radio" aria-checked={marker === m} onClick={() => setMarker(m)} {...named(`${t("speech.wordNoteMarker")}: ${t(`speech.marker_${m}`)}`)}
              className={`w-4 h-4 rounded-sm border-2 ${marker === m ? "border-[var(--color-text)]" : "border-transparent"}`} style={{ background: MARKERS[m] }} />
          ))}
        </div>
        <button onClick={add} disabled={!quote} className="px-2 py-1 rounded-md bg-[var(--color-accent)] text-[var(--color-on-accent)] text-[11px] font-semibold disabled:opacity-40">{t("speech.wordNoteAdd")}</button>
      </div>
    </fieldset>
  );
}
