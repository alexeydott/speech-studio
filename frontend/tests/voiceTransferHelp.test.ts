import { readFileSync } from "node:fs";
import { createElement as h, useState } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import HelpModal from "../src/components/shell/HelpModal";
import TransferDialog from "../src/components/voices/TransferDialog";
import { api } from "../src/lib/api";
import { useEscapeLayer } from "../src/lib/escape";
import type { HelpPage } from "../src/lib/settingsNav";
import { act_ } from "./support/mount";

const locale = vi.hoisted(() => ({ language: "en" }));
vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, args?: { returnObjects?: boolean }) => args?.returnObjects ? [] : key,
    i18n: locale,
  }),
}));
vi.mock("../src/components/shell/EngineTable", () => ({ default: () => null }));

const languages = ["en", "ru", "es", "fr", "pt", "zh"] as const;
const docs = (lang: string) => readFileSync(new URL(
  "../../docs/VOICE-TRANSFER" + (lang === "en" ? "" : "-" + lang.toUpperCase()) + ".md", import.meta.url), "utf8");
const button = (key: string) => [...document.querySelectorAll("button")].find(n => n.textContent === key)!;

function Help({ fromTransfer = false }: { fromTransfer?: boolean }) {
  const [page, setPage] = useState<HelpPage>(fromTransfer ? "voice-transfer" : "overview");
  return h(HelpModal, { page, fromTransfer, onPage: setPage, onClose: () => {} });
}

async function withRoot(run: (root: ReturnType<typeof createRoot>, node: HTMLDivElement) => Promise<void>) {
  const node = document.createElement("div");
  document.body.append(node);
  const root = createRoot(node);
  try { await run(root, node); } finally {
    await act_(() => root.unmount());
    node.remove();
    vi.restoreAllMocks();
  }
}

it.each(languages)("opens the offline %s article through general Help, with semantic content and no repo language links", async lang => {
  locale.language = lang;
  const guide = docs(lang);
  const get = vi.spyOn(api, "voiceTransferGuide").mockResolvedValue({ lang, text: guide });
  await withRoot(async root => {
    await act_(() => root.render(h(Help, {})));
    expect(document.querySelector("article")).toBeNull();
    expect(get).not.toHaveBeenCalled();
    await act_(() => button("voices.transfer").click());
    expect(get).toHaveBeenCalledOnce();
    expect(get).toHaveBeenCalledWith(lang, expect.any(AbortSignal));
    const article = document.querySelector("article")!;
    expect(article.lang).toBe(lang);
    expect(article.querySelector("h3")?.textContent).toBe(guide.split(/\r?\n/)[0].slice(2));
    expect(article.querySelectorAll("h4")).toHaveLength(guide.match(/^## /gm)!.length);
    expect(article.querySelector("ol li strong")).toBeTruthy();
    expect(article.querySelector("code")?.textContent?.length).toBeGreaterThan(0);
    expect(article.querySelectorAll("table")).toHaveLength(lang === "ru" ? 2 : 0);
    expect(article.textContent).not.toContain("VOICE-TRANSFER-ZH.md");
    expect(article.querySelector("a")).toBeNull();
    expect(article.textContent).not.toMatch(/\*\*|## /);
    await act_(() => button("help.backToOverview").click());
    expect(document.querySelector("article")).toBeNull();
    expect(button("voices.transfer")).toBeTruthy();
  });
});

it("retains the same editor and its draft under transfer Help, restores focus, and Escape does not close the editor", async () => {
  locale.language = "en";
  const get = vi.spyOn(api, "voiceTransferGuide").mockResolvedValue({
    lang: "en", text: "# Guide\n\nA **strong label** and literal <b>text</b>.\n\n[Source notes](../example.md)",
  });
  const editorEscape = vi.fn();
  function Stacked() {
    const [open, setOpen] = useState(false);
    useEscapeLayer(editorEscape);
    return h("section", {},
      h(TransferDialog, { onPlay: () => {}, children: [
        h("h2", { key: "title", id: "voice-transfer-title" }, "Transfer"),
        h("textarea", { key: "draft", defaultValue: "My separate edited draft" }),
        h("input", { key: "chosen", type: "radio", defaultChecked: true }),
        h("button", { key: "help", type: "button", onClick: () => setOpen(true) }, "Open the article"),
      ] }),
      open && h(HelpModal, { page: "voice-transfer", fromTransfer: true, onPage: () => {}, onClose: () => setOpen(false) }),
    );
  }
  await withRoot(async (root, node) => {
    await act_(() => root.render(h(Stacked)));
    const draft = node.querySelector("textarea")!;
    const selected = node.querySelector("input")!;
    const transfer = node.querySelector<HTMLElement>('[role="dialog"]')!;
    const opener = button("Open the article");
    opener.focus();
    await act_(() => opener.click());
    const article = document.querySelector("article")!;
    expect(get).toHaveBeenCalledOnce();
    expect(transfer.closest("[inert]")).toBeTruthy();
    expect(document.activeElement).toBe(document.querySelector("#help-title"));
    expect(article.querySelector("strong")?.textContent).toBe("strong label");
    expect(article.querySelector("b")).toBeNull();
    expect(article.querySelector("a")).toBeNull();
    expect(article.textContent).toContain("literal <b>text</b>");
    expect(article.textContent).toContain("Source notes");
    await act_(() => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true })); });
    expect(document.querySelector("article")).toBeNull();
    expect(document.activeElement).toBe(opener);
    expect(transfer.closest("[inert]")).toBeNull();
    expect(node.querySelector("textarea")).toBe(draft);
    expect(draft.value).toBe("My separate edited draft");
    expect(node.querySelector("input")).toBe(selected);
    expect(selected.checked).toBe(true);
    expect(editorEscape).not.toHaveBeenCalled();
  });
});

it("shows a local loading error and retries only on an explicit request", async () => {
  locale.language = "fr";
  const get = vi.spyOn(api, "voiceTransferGuide").mockRejectedValueOnce(new Error("Unavailable"))
    .mockResolvedValueOnce({ lang: "fr", text: "# Guide français\n\nMode d’emploi." });
  await withRoot(async root => {
    await act_(() => root.render(h(Help, { fromTransfer: true })));
    expect(document.querySelector('[role="alert"]')?.textContent).toContain("voices.transferGuideError");
    expect(get).toHaveBeenCalledOnce();
    await act_(() => button("voices.transferRetry").click());
    expect(get).toHaveBeenCalledTimes(2);
    expect(document.querySelector("article")?.textContent).toContain("Guide français");
  });
});
