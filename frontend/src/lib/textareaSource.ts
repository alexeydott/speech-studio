/** HTML's textarea contract, not a rewrite of the saved project source. */
export const textareaText = (literal: string): string => literal.includes("\r") ? literal.replace(/\r\n?/gu, "\n") : literal;

/** Move DOM UTF-16 offsets back into the exact literal edition, including a collapsed caret. */
export function textareaSourceRange(text: string, value: string, start: number, end: number): [number, number] {
  if (value !== textareaText(text)) throw new RangeError("stale_source");
  if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || start > end || end > value.length) {
    throw new RangeError("invalid_range");
  }
  let raw = 0;
  const advance = () => { raw += text[raw] === "\r" && text[raw + 1] === "\n" ? 2 : 1; };
  for (let dom = 0; dom < start; dom++) advance();
  const from = raw;
  for (let dom = start; dom < end; dom++) advance();
  return [from, raw];
}
