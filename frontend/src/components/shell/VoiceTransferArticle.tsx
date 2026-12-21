import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../../lib/api";

type Block = { kind: "title" | "heading" | "paragraph"; text: string }
  | { kind: "list"; items: string[]; start: number | null }
  | { kind: "table"; head: string[]; rows: string[][] };

const languages = /^\[[^\]]+\]\(VOICE-TRANSFER\.md\)(?:\s*·\s*\[[^\]]+\]\(VOICE-TRANSFER-(?:RU|ES|FR|PT|ZH)\.md\)){5}$/;
const heading = /^(#{1,2}) (.+)$/;
const number = /^(\d+)\.\s+(.+)$/;
const bullet = /^-\s+(.+)$/;
const cells = (line: string) => line.slice(1, -1).split("|").map(cell => cell.trim());
const row = (line: string) => line.startsWith("|") && line.endsWith("|");

// Only the shipped guides' block types are interpreted. The app's locale
// replaces the repository's language links; no article content requests the network.
function blocks(text: string): Block[] {
  const lines = text.split(/\r?\n/).map(line => line.trim());
  const result: Block[] = [];
  for (let i = 0; i < lines.length;) {
    const line = lines[i++];
    if (!line || languages.test(line)) continue;
    const title = heading.exec(line);
    if (title) {
      result.push({ kind: title[1] === "#" ? "title" : "heading", text: title[2] });
      continue;
    }
    const ordered = number.exec(line);
    const unordered = bullet.exec(line);
    if (ordered || unordered) {
      const pattern = ordered ? number : bullet;
      const item = ordered ? 2 : 1;
      const items = [(ordered ?? unordered)![item]];
      for (let next: RegExpExecArray | null; (next = pattern.exec(lines[i] ?? "")); i++) items.push(next[item]);
      result.push({ kind: "list", items, start: ordered ? Number(ordered[1]) : null });
      continue;
    }
    if (row(line) && row(lines[i] ?? "")) {
      const head = cells(line);
      const separators = cells(lines[i]);
      if (head.length === separators.length && separators.every(cell => /^:?-{3,}:?$/.test(cell))) {
        const rows: string[][] = [];
        i++;
        for (; row(lines[i] ?? "") && cells(lines[i]).length === head.length; i++) rows.push(cells(lines[i]));
        result.push({ kind: "table", head, rows });
        continue;
      }
    }
    const paragraph = [line];
    while (lines[i] && !heading.test(lines[i]) && !number.test(lines[i]) && !bullet.test(lines[i]) && !row(lines[i]) && !languages.test(lines[i])) {
      paragraph.push(lines[i++]);
    }
    result.push({ kind: "paragraph", text: paragraph.join(" ") });
  }
  return result;
}

// Render formatting and citation labels to React text nodes. Neither HTML nor
// arbitrary URLs become active in the local Help window. Source documents and
// their original links remain available verbatim to MCP.
function inline(text: string): ReactNode[] {
  const parts: ReactNode[] = [];
  let end = 0;
  const tokens = /\x60([^\x60]+)\x60|\*\*([^*]+)\*\*|\*([^*]+)\*|\[([^\]]+)\]\([^\s)]+\)/g;
  for (const m of text.matchAll(tokens)) {
    const pos = m.index;
    if (pos > end) parts.push(text.slice(end, pos));
    if (m[1]) parts.push(<code key={pos} className="rounded bg-[var(--color-surface-2)] px-1">{m[1]}</code>);
    else if (m[2]) parts.push(<strong key={pos}>{inline(m[2])}</strong>);
    else if (m[3]) parts.push(<em key={pos}>{inline(m[3])}</em>);
    else parts.push(<span key={pos}>{inline(m[4])}</span>);
    end = pos + m[0].length;
  }
  if (end < text.length) parts.push(text.slice(end));
  return parts;
}

function renderBlock(block: Block, key: number) {
  switch (block.kind) {
    case "title": return <h3 key={key} className="text-base font-semibold">{inline(block.text)}</h3>;
    case "heading": return <h4 key={key} className="pt-2 font-semibold">{inline(block.text)}</h4>;
    case "paragraph": return <p key={key}>{inline(block.text)}</p>;
    case "list": {
      const items = block.items.map((item, i) => <li key={i}>{inline(item)}</li>);
      return block.start === null ? <ul key={key} className="list-disc space-y-1.5 pl-5">{items}</ul>
        : <ol key={key} start={block.start} className="list-decimal space-y-1.5 pl-5">{items}</ol>;
    }
    case "table": return <div key={key} className="overflow-x-auto rounded-lg border border-[var(--color-border)]">
      <table className="w-full text-left text-xs">
        <thead className="bg-[var(--color-surface-2)]">
          <tr>{block.head.map((cell, i) => <th key={i} scope="col" className="px-2 py-1.5 align-top">{inline(cell)}</th>)}</tr>
        </thead>
        <tbody>{block.rows.map((row, i) => <tr key={i} className="border-t border-[var(--color-border)]">
          {row.map((cell, j) => <td key={j} className="px-2 py-1.5 align-top">{inline(cell)}</td>)}</tr>)}</tbody>
      </table>
    </div>;
  }
}

export default function VoiceTransferArticle() {
  const { t, i18n } = useTranslation();
  const [result, setResult] = useState<{ requested: string; lang: string; text: string | null } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const lang = i18n.resolvedLanguage ?? i18n.language;
  useEffect(() => {
    const ctrl = new AbortController();
    api.voiceTransferGuide(lang, ctrl.signal).then(r => {
      if (!ctrl.signal.aborted) setResult({ requested: lang, lang: r.lang, text: r.text });
    }, () => {
      if (!ctrl.signal.aborted) setResult({ requested: lang, lang, text: null });
    });
    return () => ctrl.abort();
  }, [lang, attempt]);
  if (result?.requested !== lang) return <p role="status" className="mt-3 text-sm">{t("help.articleLoading")}</p>;
  if (result.text === null) return <p role="alert" className="mt-3 text-sm">
    {t("voices.transferGuideError")}{" "}
    <button type="button" className="text-[var(--color-accent)] underline"
      onClick={() => { setResult(null); setAttempt(n => n + 1); }}>{t("voices.transferRetry")}</button>
  </p>;
  return <article lang={result.lang} className="mt-3 space-y-3 text-[13px] leading-relaxed [overflow-wrap:anywhere]">
    {blocks(result.text).map(renderBlock)}
  </article>;
}
