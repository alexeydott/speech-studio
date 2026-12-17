import type { Focus } from './types'

/** DOM selections use UTF-16. Preserve CRLF and reject offsets inside a scalar or grapheme. */
export function fromSelection(text: string, start: number, end: number): Focus {
  if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || start >= end || end > text.length) {
    throw new RangeError('invalid_range')
  }
  if (/\p{Surrogate}/u.test(text)) throw new RangeError('invalid_scalar')
  const segments = new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(text)
  if (segments.containing(start)?.index !== start || (end < text.length && segments.containing(end)?.index !== end)) {
    throw new RangeError('ambiguous_range')
  }
  const expected = text.slice(start, end)
  const from = Array.from(text.slice(0, start)).length
  return { from, to: from + Array.from(expected).length, expected }
}

export function toSelection(text: string, focus: Focus): [number, number] {
  const scalars = Array.from(text)
  const { from, to, expected } = focus
  if (!Number.isInteger(from) || !Number.isInteger(to) || from < 0 || from >= to || to > scalars.length) {
    throw new RangeError('invalid_range')
  }
  const start = scalars.slice(0, from).join('').length
  const end = start + scalars.slice(from, to).join('').length
  if (fromSelection(text, start, end).expected !== expected) throw new RangeError('stale_source')
  return [start, end]
}
