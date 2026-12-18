import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import ProjectEditor from "../src/components/speech/ProjectEditor";
import { api } from "../src/lib/api";
import i18n from "../src/lib/i18n";
import * as person from "../src/lib/person";
import type { IpaProjection } from "../src/lib/ipaAnnotations";
import type { SpeechProject } from "../src/lib/speech";
import { block, chapter, speechProject, speechSettings, take } from "./support/factories";
import { act_ } from "./support/mount";

vi.mock("../src/lib/performance/session", () => ({
  useActingSession: () => ({ value: null }),
}));
vi.mock("../src/lib/livePlayback", () => ({ useLivePlayback: () => undefined }));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(),
  useEngines: () => [{ id: "drama3", name: "Drama 3", tags: [], params: [], presets: [], direction: true, sentence_tags: [], glued_tags: [] }],
}));
vi.mock("../src/lib/appVersion", () => ({ appVersion: "test" }));
vi.mock("../src/components/speech/PrepareView", () => ({ default: () => null }));

it("clones the selection through the trusted context menu as one scoping action, then undoes and redoes it", async () => {
  const pid = "ipacloneauthor";
  const source = "муку муку.";
  const projection: IpaProjection = { source, annotations: [
    { id: "first", start: 0, end: 4, source: "муку", ipa: "ˈmukʊ", vowel: 0, language: "ru", notation: "ipa", trial_eligible: true, state: "current" },
    { id: "second", start: 5, end: 9, source: "муку", ipa: "muˈku", vowel: 1, language: "ru", notation: "ipa", trial_eligible: true, state: "current" },
  ] };
  const original = block("a", { text: source, takes: [take(1)], active: 1, approved_take: 1, review: "approved" });
  let book = speechProject({
    settings: speechSettings({ engine: "drama3", lang: "ru" }),
    chapters: [chapter("one", [original, block("b", "Обычная строка.")])],
  });
  const layer: Record<string,IpaProjection> = { a: projection };
  let revision = 5;
  let overLimit = false;
  const calls: Array<{ method: string; path: string; body: unknown }> = [];
  const view = () => ({
    ...book,
    ipa_annotations: Object.fromEntries(book.chapters[0].blocks
      .filter(b => Boolean(layer[b.id])).map(b => [b.id,layer[b.id]])),
  });
  const response = (body: unknown, rev?: number) => new Response(JSON.stringify(body), {headers: {
    "content-type": "application/json", ...(rev === undefined ? {} : { "x-project-rev": String(rev) }),
  }});
  vi.stubGlobal("fetch", (async (input, init) => {
    const raw = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    const path = new URL(raw, "http://localhost").pathname;
    const method = init?.method ?? "GET";
    const body = init?.body ? JSON.parse(String(init.body)) : null;
    if (path.startsWith("/projects/" + pid)) calls.push({method,path,body});
    if (path === "/projects/" + pid + "/duplicate-blocks") {
      expect(method).toBe("POST");
      if (overLimit) return new Response(JSON.stringify({error:"block_clone_limit", detail:"Selection too large"}),
        {status:413, headers:{ "content-type":"application/json" }});
      expect(body).toEqual({ ids: ["a","b"], revision: 5 });
      const [a,b] = book.chapters[0].blocks;
      const ca = block("cloneA", a.text), cb = block("cloneB", b.text);
      book.chapters[0].blocks = [a,ca,b,cb];
      layer.cloneA = { ...projection, annotations: projection.annotations.map(n => ({ ...n, id: "copy-"+n.id })) };
      revision += 1;
      return response({ids:[ca.id,cb.id],project:view()}, revision);
    }
    if (path === "/projects/" + pid) {
      if (method === "PUT") {
        expect(body.ipa_annotations).toBeUndefined();
        expect(new Headers(init?.headers).get("x-project-rev")).toBe(String(revision));
        book = body as SpeechProject;
        revision += 1;
      }
      return response(view(), revision);
    }
    return response({});
  }) as typeof fetch);
  vi.spyOn(api,"jobs").mockResolvedValue({ jobs:[], project_job:null });
  vi.spyOn(api,"voices").mockResolvedValue({ voices:[], broken:[] });
  await i18n.changeLanguage("en");
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const button = (label: string) => [...host.querySelectorAll<HTMLButtonElement>("button")]
    .find(e => e.textContent?.trim() === label || e.getAttribute("aria-label") === label)!;
  const context = (el: Element) => el.dispatchEvent(new MouseEvent("contextmenu", { bubbles:true, cancelable:true }));
  const row = () => host.querySelector<HTMLTextAreaElement>("textarea[data-block-source]")!.closest("li")!;
  try {
    await act_(() => root.render(createElement(ProjectEditor,{pid,onBack:vi.fn()})));
    await act_(() => undefined);
    const a = row();
    const b = a.nextElementSibling!;
    await act_(() => a.dispatchEvent(new MouseEvent("click",{ bubbles:true })));
    await act_(() => b.dispatchEvent(new MouseEvent("click",{ bubbles:true, ctrlKey:true })));
    await act_(() => context(a));
    expect(button(i18n.t("speech.cloneBlock")).hasAttribute("data-person-only")).toBe(true);
    await act_(() => button(i18n.t("speech.cloneBlock")).click());
    expect(calls.some(c => c.path.endsWith("duplicate-blocks"))).toBe(false);

    vi.spyOn(person, "byPerson").mockReturnValue(true);
    await act_(() => button(i18n.t("speech.cloneBlock")).click());
    await act_(() => undefined);
    expect(book.chapters[0].blocks.map(b => b.id)).toEqual(["a","cloneA","b","cloneB"]);
    expect(host.querySelectorAll("ruby rt")).toHaveLength(4);
    expect(book.chapters[0].blocks[0].takes).toEqual(original.takes);
    expect(button(i18n.t("speech.undo")).disabled).toBe(false);
    await act_(() => button(i18n.t("speech.undo")).click());
    expect(book.chapters[0].blocks.map(b => b.id)).toEqual(["a","b"]);
    expect(host.querySelectorAll("ruby rt")).toHaveLength(2);
    await act_(() => button(i18n.t("speech.redo")).click());
    expect(book.chapters[0].blocks.map(b => b.id)).toEqual(["a","cloneA","b","cloneB"]);
    expect(host.querySelectorAll("ruby rt")).toHaveLength(4);
    expect(calls.filter(c => c.method === "POST")).toHaveLength(1);

    // A definitive 413 was not a transport failure and cannot erase Undo.
    overLimit = true;
    const reads = calls.filter(c => c.method === "GET").length;
    const before = revision;
    await act_(() => context(row()));
    await act_(() => button(i18n.t("speech.cloneBlock")).click());
    expect(calls.filter(c => c.method === "POST")).toHaveLength(2);
    expect(calls.filter(c => c.method === "GET")).toHaveLength(reads);
    expect(revision).toBe(before);
    expect(button(i18n.t("speech.undo")).disabled).toBe(false);
  } finally {
    await act_(() => root.unmount());
    host.remove();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});
