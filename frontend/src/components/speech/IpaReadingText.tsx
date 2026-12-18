import { Fragment, type ReactNode, type Ref } from "react";
import { ipaProseSelection, type IpaMark } from "../../lib/ipaAnnotations";
import { MCP_PRIVATE_RUBY } from "../../lib/mcpBridge";

/** A normal-flow reading view. The separate, native textarea is still the editor for the exact same source. */
export default function IpaReadingText({ text, marks, readingRef, className = "", piece, shareSource = false }: {
  text: string; marks: readonly IpaMark[]; readingRef?: Ref<HTMLDivElement>; className?: string;
  piece?: (from: number, to: number) => ReactNode; shareSource?: boolean;
}) {
  const read = piece ?? ((from: number, to: number) => text.slice(from, to));
  return (
    <div ref={readingRef} data-mcp-prose={shareSource ? "" : undefined} className={`ipa-prose select-text whitespace-pre-wrap [overflow-wrap:anywhere] ${className}`}
      onCopy={e => {
        const range = ipaProseSelection(e.currentTarget, window.getSelection());
        if (!range) return;
        e.clipboardData.setData("text/plain", text.slice(range.from, range.to));
        e.preventDefault();
      }}>
      {marks.map(({from, to, ipa}, i) => <Fragment key={from}>
          {read(marks[i - 1]?.to ?? 0, from)}
          <ruby>{read(from, to)}<rt {...MCP_PRIVATE_RUBY} aria-hidden="true" data-ipa={ipa} /></ruby>
        </Fragment>)}
      {read(marks.at(-1)?.to ?? 0, text.length)}
    </div>
  );
}
