import { fromSelection, toSelection } from "./ranges";
import type { Focus } from "./types";

/**
 * A textarea reports UTF-16 offsets after HTML normalizes CRLF and lone CR to LF.
 * Translate those offsets back to the user's exact edition before using the shared
 * grapheme-aware scalar converter. Never rewrite the text to make an anchor fit.
 */
export function readingSelection(text: string, value: string, start: number, end: number): Focus {
  if (value !== text.replace(/\r\n?/gu, "\n")) throw new RangeError("stale_source");
  if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || start >= end || end > value.length) {
    throw new RangeError("invalid_range");
  }
  let raw = 0;
  let left = 0;
  for (let dom = 0; dom < end; dom++) {
    if (dom === start) left = raw;
    raw += text[raw] === "\r" && text[raw + 1] === "\n" ? 2 : 1;
  }
  return fromSelection(text, left, raw);
}

/** Return a stable scalar-sorted copy; no write on an ambiguous or overlapping anchor. */
export function insertReadingRange<T extends Focus>(text: string, saved: readonly T[], next: T): T[] {
  toSelection(text, next);
  if (saved.some(range => next.from < range.to && range.from < next.to)) throw new RangeError("overlap");
  return [...saved, next].sort((a, b) => a.from - b.from);
}
