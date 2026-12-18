import { fromSelection, toSelection } from "./ranges";
import type { Focus } from "./types";
import { textareaSourceRange } from "../textareaSource";

/**
 * A textarea reports UTF-16 offsets after HTML normalizes CRLF and lone CR to LF.
 * Translate those offsets back to the user's exact edition before using the shared
 * grapheme-aware scalar converter. Never rewrite the text to make an anchor fit.
 */
export function readingSelection(text: string, value: string, start: number, end: number): Focus {
  return fromSelection(text, ...textareaSourceRange(text, value, start, end));
}

/** Return a stable scalar-sorted copy; no write on an ambiguous or overlapping anchor. */
export function insertReadingRange<T extends Focus>(text: string, saved: readonly T[], next: T): T[] {
  toSelection(text, next);
  if (saved.some(range => next.from < range.to && range.from < next.to)) throw new RangeError("overlap");
  return [...saved, next].sort((a, b) => a.from - b.from);
}
