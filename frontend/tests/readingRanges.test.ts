import { expect, it } from "vitest";
import { insertReadingRange, readingSelection } from "../src/lib/performance/readingRanges";

it("keeps the original mixed-language anchors in Unicode scalars after emoji and CRLF", () => {
  const text = "Он ответил：😀\r\n明天回来。";
  const dom = text.replace("\r\n", "\n");
  const start = dom.indexOf("明");
  expect(readingSelection(text, dom, start, start + 4)).toEqual({from: 14, to: 18, expected: "明天回来"});
  expect(readingSelection(text, dom, start - 1, start).expected).toBe("\r\n");
});

it("refuses stale, split grapheme, and split surrogate selections", () => {
  expect(() => readingSelection("имя", "другое", 0, 1)).toThrow("stale_source");
  expect(() => readingSelection("a\u0301", "a\u0301", 0, 1)).toThrow("ambiguous_range");
  expect(() => readingSelection("😀", "😀", 0, 1)).toThrow("ambiguous_range");
  expect(() => readingSelection("明", "明", 1, 1)).toThrow("invalid_range");
});

it("keeps reordered, adjacent overrides and rejects overlap, empty edges and drift", () => {
  const text = "Он：明天回来";
  const near = {from: 3, to: 5, expected: "明天", profile: "zh@1"};
  const far = {from: 5, to: 7, expected: "回来", profile: "zh@1"};
  expect(insertReadingRange(text, [far], near)).toEqual([near, far]);
  expect(() => insertReadingRange(text, [far], {...near, to: 6, expected: "明天回"})).toThrow("overlap");
  expect(() => insertReadingRange(text, [far], {...near, expected: "昨天"})).toThrow("stale_source");
});
