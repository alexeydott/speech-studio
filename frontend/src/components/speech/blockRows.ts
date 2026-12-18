import { flash } from "../../lib/mcpBridge";

/** From this many blocks a project draws only the rows near the screen. */
export const LAZY_FROM = 200;

export const rowId = (id: string) => `block-${id}`;

/** The attribute of the area the block list scrolls in. */
export const SCROLLER = "data-block-scroll";
export type BlockTextFocus = { preventScroll?:boolean; selection?:{from:number; to:number; expected?:string} };
export type ShowBlockRowOptions = {smooth?:boolean; focus?:boolean; selection?:BlockTextFocus["selection"]};
const sourceEditors = new WeakMap<HTMLTextAreaElement,(intent:BlockTextFocus)=>void>();
/** HTML's textarea contract, not a rewrite of the saved project source. */
export const blockInputText = (literal:string):string => literal.includes("\r") ? literal.replace(/\r\n?/gu,"\n") : literal;

/** The same source caret request works for an open text field and for the ruby reading view hiding that field. */
export function registerSourceEditor(field:HTMLTextAreaElement, show:(intent:BlockTextFocus)=>void): () => void {
  sourceEditors.set(field,show);
  return () => { if (sourceEditors.get(field) === show) sourceEditors.delete(field); };
}

export function putBlockCaret(field:HTMLTextAreaElement, intent:BlockTextFocus) {
  field.focus({preventScroll:intent.preventScroll});
  const pick=intent.selection;
  if (!pick) return;
  if (pick.expected !== undefined && blockInputText(pick.expected) !== field.value) return;
  const at=(offset:number)=>pick.expected === undefined ? offset : blockInputText(pick.expected.slice(0,offset)).length;
  field.setSelectionRange(at(pick.from),at(pick.to));
}

export function focusBlockSource(field:HTMLTextAreaElement, intent:BlockTextFocus = {}): boolean {
  if (!field.hidden) { putBlockCaret(field,intent); return true; }
  const reveal=sourceEditors.get(field);
  if (!reveal) return false;
  reveal(intent);
  return true;
}

const ROW_BASE = 22;
const ROW_LINE = 21;
/** Letters a line of a row holds, between what the drawn rows have shown: the most a line was seen to hold and the
 * least that was seen to need another line. */
let lineHolds = 60;
let lineBreaksAt = Infinity;

/** A drawn row teaches how many letters fit a line at this width. */
export function learnRow(chars: number, height: number) {
  const lines = Math.max(1, Math.round((height - ROW_BASE) / ROW_LINE));
  if (lines > 6 || chars < 20) return;
  lineHolds = Math.max(lineHolds, chars / lines);
  if (lines > 1) lineBreaksAt = Math.min(lineBreaksAt, chars / (lines - 1));
}

/** A row's height before it is drawn, by how much text it holds. */
export function guessRow(chars: number): number {
  const perLine = Number.isFinite(lineBreaksAt) && lineBreaksAt > lineHolds ? (lineHolds + lineBreaksAt) / 2 : lineHolds * 1.2;
  return ROW_BASE + Math.max(1, Math.ceil(chars / perLine)) * ROW_LINE;
}

/** Brings a block's row into view, marks it and, with `focus`, puts the cursor in its text — once the row is drawn;
 * the rows drawn around it may differ from their guessed heights, so the row is brought to the middle again then. */
export function showBlockRow(id: string, how: ShowBlockRowOptions = {}) {
  document.getElementById(rowId(id))?.scrollIntoView({ block: "center", behavior: how.smooth ? "smooth" : "auto" });
  let tries = 0;
  const settle = () => {
    const row = document.getElementById(rowId(id));
    const field = row?.querySelector<HTMLTextAreaElement>("textarea[data-block-source]") ?? row?.querySelector<HTMLTextAreaElement>("textarea");
    if (!field && tries++ < 40) {
      requestAnimationFrame(settle);
      return;
    }
    if (!how.smooth) row?.scrollIntoView({ block: "center" });
    flash(row);
    if (how.focus && field && !focusBlockSource(field,{preventScroll:true,selection:how.selection}) && tries++ < 40) requestAnimationFrame(settle);
  };
  requestAnimationFrame(settle);
}
