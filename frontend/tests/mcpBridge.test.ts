import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { WINDOW_ID, acceptDictionaryRevision, getCoded, projectRev } from "../src/lib/api";
import { DICTIONARY_CHANGED, PROJECT_CHANGED, SETTINGS_CHANGED, MCP_PRIVATE_RUBY, maskSecret, readPage, showChosenOptions, startBridge, takeArgs } from "../src/lib/mcpBridge";

const screenshot = vi.hoisted(() => vi.fn(async () => "data:image/jpeg;base64,abc"));
vi.mock("modern-screenshot", () => ({domToJpeg: screenshot}));

/** The stream the studio opens to the page, driven by the test. */
class FakeStream {
  static last: FakeStream | null = null;
  onmessage: ((message: { data: string }) => void | Promise<void>) | null = null;
  onerror: (() => void) | null = null;
  url: string;
  constructor(url: string) {
    this.url = url;
    FakeStream.last = this;
  }
  close() {}
  async send(data: unknown) {
    await this.onmessage?.({ data: JSON.stringify(data) });
  }
}

const posted: Array<{ url: string; body: Record<string, unknown> }> = [];

beforeAll(() => {
  // happy-dom lays nothing out: every element has a size, so the page reads as visible
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ x: 0, y: 0, width: 10, height: 10, top: 0, left: 0, right: 10, bottom: 10, toJSON: () => ({}) });
  vi.stubGlobal("EventSource", FakeStream);
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    posted.push({ url, body: JSON.parse(String(init?.body ?? "null")) });
    return new Response(null, { status: 204 });
  }));
  startBridge();
});

afterAll(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("the page's side of the bridge", () => {
  it("answers a command for its window by the command's id, and ignores another window's", async () => {
    const stream = FakeStream.last!;
    expect(stream.url.endsWith("/mcp/window")).toBe(true);
    await stream.send({ window: 7 });
    document.body.innerHTML = `<button title="Export"><svg></svg></button>`;
    posted.length = 0;
    await stream.send({ id: "w1", window: 8, command: "read_page", args: {} });
    expect(posted.filter((p) => p.url.endsWith("/mcp/window/result"))).toEqual([]);
    await stream.send({ id: "w2", window: 7, command: "read_page", args: {} });
    const answer = posted.find((p) => p.url.endsWith("/mcp/window/result"))!;
    expect(answer.body.id).toBe("w2");
    expect(String((answer.body.result as { text: string }).text)).toContain('button "Export"');
  });

  it("draws a list of the page's copy at the option chosen, not its first", () => {
    const copy = document.createElement("div");
    copy.innerHTML = `<select value="ru"><option value="en" selected>EN</option><option value="ru">RU</option></select>`;
    showChosenOptions(copy);
    const options = Array.from(copy.querySelectorAll("option"));
    expect(options.map((option) => option.hasAttribute("selected"))).toEqual([false, true]);
  });

  it("reads a button's title and caption as separate words", () => {
    document.body.innerHTML = `<button><span>Models</span><span>Local engines and quants</span></button>`;
    expect(readPage()).toContain('button "Models Local engines and quants"');
  });

  it("clicks by label inside an open dialog, not the control of the same name behind it", async () => {
    const stream = FakeStream.last!;
    const clicked: string[] = [];
    document.body.innerHTML = `<button id="behind" title="Delete"><svg></svg></button>
      <div role="alertdialog" aria-modal="true"><button id="cancel">Cancel</button><button id="confirm">Delete</button></div>`;
    for (const id of ["behind", "confirm"]) document.getElementById(id)!.addEventListener("click", () => clicked.push(id));
    posted.length = 0;
    await stream.send({ id: "w9", window: 7, command: "click", args: { text: "Delete" } });
    expect(clicked).toEqual(["confirm"]);
    expect(posted.at(-1)!.body.error).toBeUndefined();
  });

  it("says which command it cannot do on this screen, and refuses a field a command does not take", async () => {
    const stream = FakeStream.last!;
    posted.length = 0;
    await stream.send({ id: "w3", window: 7, command: "editor_segment_split", args: {} });
    expect(String(posted.at(-1)!.body.error)).toContain("cannot do \"editor_segment_split\"");
    await stream.send({ id: "w4", window: 7, command: "read_page", args: { verbose: true } });
    expect(posted.at(-1)!.body).toEqual({ id: "w4", error: "ui_read_page does not take verbose; it takes nothing." });
  });

  it("the real window bridge does not expose a private author comparison, even by a stale ref or labels", async () => {
    const stream = FakeStream.last!;
    document.body.innerHTML = `
      <section data-mcp-private>
        <h2 id="private-title">Not shared prepared speech</h2>
        <label for="public-field">Internal selection name</label>
        <input id="private-ipa" value="Verbatim manual pronunciation" data-mcp-ref="stale-ipa" aria-label="Private IPA">
        <button id="private-approval">Approve a private trial</button>
        <select data-mcp-ref="stale-assessment" aria-label="Private Jev evidence"><option>Private judgement text</option></select>
      </section>
      <h2>Visible editor</h2>
      <button aria-labelledby="private-title">Visible action</button>
      <input id="public-field" placeholder="Ordinary field">
      <button>Public report <span data-mcp-private>Exact engine input</span></button>`;
    const result = async (command: string, args = {}) => {
      await stream.send({id:"private-test",window:7,command,args});
      return posted.at(-1)!.body;
    };
    const click = vi.fn();
    const input = document.querySelector<HTMLInputElement>("#private-ipa")!;
    document.querySelector("#private-approval")!.addEventListener("click", click);
    input.focus();
    let text = JSON.stringify(await result("read_page"));
    expect(text).toContain("Visible editor");
    expect(text).toContain("Visible action");
    expect(text).toContain("Public report");
    expect(text).toContain("Ordinary field");
    for (const marker of ["prepared speech", "Internal selection", "manual pronunciation", "Private IPA", "private trial", "Jev evidence", "judgement text", "Exact engine input", "stale-ipa"]) {
      expect(text).not.toContain(marker);
    }
    expect((await result("screenshot")).error).toContain("private comparison");
    expect(screenshot).not.toHaveBeenCalled();
    expect((await result("click", {text:"Approve a private trial"})).error).toContain("No control");
    expect((await result("type", {ref:"stale-ipa",value:"overwrite"})).error).toContain("private comparison");
    expect((await result("select", {ref:"stale-assessment",value:"fake"})).error).toContain("private comparison");
    expect((await result("press_key", {key:"Enter"})).error).toContain("private comparison");
    expect(click).not.toHaveBeenCalled();
    expect(input.value).toBe("Verbatim manual pronunciation");
    expect(document.querySelector("[data-mcp-private]")?.textContent).toContain("Not shared prepared speech");
    document.querySelectorAll("[data-mcp-private]").forEach(el => el.remove());
    text = JSON.stringify(await result("screenshot"));
    expect(text).toContain('"image":"abc"');
    expect(screenshot).toHaveBeenCalledOnce();
  });

  it("excludes an empty inline IPA ruby note from bridge text and capture without hiding the written word", async () => {
    const stream = FakeStream.last!;
    const marker = Object.keys(MCP_PRIVATE_RUBY).join(" ");
    document.body.innerHTML = `<h2>Current book</h2><div data-mcp-row="The saved original phrase"><button>Play block</button></div>
      <button>Ordinary control: <ruby>муку<rt ${marker} data-mcp-ref="old-ruby" aria-label="Private IPA label" data-ipa="ˈmukʊ"></rt></ruby></button>`;
    const request = async (command:string, args = {}) => {
      await stream.send({id:"ruby-test",window:7,command,args});
      return posted.at(-1)!.body;
    };
    const text = JSON.stringify(await request("read_page"));
    expect(text).toContain("The saved original phrase");
    expect(text).toContain("муку");
    for (const value of ["ˈmukʊ","Private IPA label","old-ruby"]) expect(text).not.toContain(value);
    expect((await request("click",{ref:"old-ruby"})).error).toContain("private comparison");
    let copied: Node | undefined;
    screenshot.mockClear();
    screenshot.mockImplementationOnce(async (...args: unknown[]) => {
      const [root, options] = args as [Element,{filter:(node: Node) => boolean}];
      const clone = (node: Node): Node => {
        const out = node.cloneNode(false);
        for (const child of Array.from(node.childNodes)) if (options.filter(child)) out.appendChild(clone(child));
        return out;
      };
      copied = clone(root);
      return "data:image/jpeg;base64,abc";
    });
    expect(JSON.stringify(await request("screenshot"))).toContain('"image":"abc"');
    expect((copied as Element)?.querySelector("ruby")?.textContent).toBe("муку");
    expect((copied as Element)?.querySelector("rt")).toBeNull();
    expect((copied as Element)?.outerHTML).not.toContain("ˈmukʊ");
    // A nonempty or misplaced 'redactable ruby' is not an allowed capture leaf.
    document.querySelector("rt")!.append("private content");
    expect((await request("screenshot")).error).toContain("private comparison");
    expect(screenshot).toHaveBeenCalledOnce();
    document.body.innerHTML = "";
  });

  it("clicks a control by its label and reports it", async () => {
    const stream = FakeStream.last!;
    const clicked = vi.fn();
    document.body.innerHTML = `<button aria-label="Delete project">x</button>`;
    document.querySelector("button")!.addEventListener("click", clicked);
    posted.length = 0;
    await stream.send({ id: "w5", window: 7, command: "click", args: { text: "delete project" } });
    expect(clicked).toHaveBeenCalledOnce();
    expect(posted.at(-1)!.body).toEqual({ id: "w5", result: { text: "Clicked Delete project." } });
  });

  it("reports the control it clicked by the name it had, with its row, though the click renames it", async () => {
    const stream = FakeStream.last!;
    document.body.innerHTML = `<ul><li data-mcp-row="block 3 Oleg ready: Hi"><button aria-label="Stop">s</button></li></ul>`;
    const button = document.querySelector("button")!;
    button.addEventListener("click", () => button.setAttribute("aria-label", "Play"));
    posted.length = 0;
    await stream.send({ id: "w6", window: 7, command: "click", args: { text: "stop" } });
    expect(posted.at(-1)!.body).toEqual({ id: "w6", result: { text: "Clicked Stop in block 3 Oleg ready: Hi." } });
  });

  it("passes a change on to the screens, but not the window's own list changes", async () => {
    const stream = FakeStream.last!;
    const projects: unknown[] = [];
    const settings: unknown[] = [];
    window.addEventListener(PROJECT_CHANGED, (e) => projects.push((e as CustomEvent).detail));
    window.addEventListener(SETTINGS_CHANGED, (e) => settings.push((e as CustomEvent).detail));
    await stream.send({ changed: "project", pid: "p1", rev: 3, by: "agent" });
    await stream.send({ changed: "settings", by: `window:${WINDOW_ID}` });
    await stream.send({ changed: "settings", by: "agent" });
    expect(projects).toEqual([{ changed: "project", pid: "p1", rev: 3, by: "agent" }]);
    expect(settings).toEqual([{ changed: "settings", by: "agent" }]);
  });

  it("invalidates a saved-block preview when the global dictionary is saved here or in another window", async () => {
    const seen = vi.fn();
    const unchanged = vi.fn();
    window.addEventListener(DICTIONARY_CHANGED, seen);
    window.addEventListener(PROJECT_CHANGED, unchanged);
    try {
      const mine = { changed: "dictionary", pid: null, by: `window:${WINDOW_ID}` };
      const another = { ...mine, by: "window:other" };
      await FakeStream.last!.send(mine);
      await FakeStream.last!.send(another);
      expect(seen.mock.calls.map(([event]) => (event as CustomEvent).detail)).toEqual([mine, another]);
      expect(unchanged).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener(DICTIONARY_CHANGED, seen);
      window.removeEventListener(PROJECT_CHANGED, unchanged);
    }
  });
});

describe("what the agent reads of the page", () => {
  it("lists an open dialog first and a list's row as one line with its fields' values", () => {
    document.body.innerHTML = `
      <div data-mcp-context="segment s1 0:01.0→0:02.0 SPK 1: Hi"><button title="Play"><svg></svg></button><textarea>Привет</textarea></div>
      <div role="dialog" aria-modal="true"><button>Cancel</button><button>Delete project</button></div>`;
    const page = readPage();
    const lines = page.split("\n");
    expect(lines[0]).toContain("A dialog is open");
    expect(lines[1]).toMatch(/button "Cancel"$/);
    const row = lines.find((line) => line.startsWith("segment s1"))!;
    expect(row).toMatch(/: e\d+ open, e\d+ Play, e\d+ textarea="Привет"$/);
  });

  it("names a button by its words before its tooltip, and an icon button by its tooltip", () => {
    document.body.innerHTML = `<button title="Take it off the queue">Edit</button><button title="Play"><svg></svg></button>`;
    const page = readPage();
    expect(page).toMatch(/button "Edit"/);
    expect(page).toMatch(/button "Play"/);
  });

  it("keeps a label's title and its hint apart", () => {
    document.body.innerHTML = `<label><input type="checkbox"><span>Even pauses<span class="block">The mix takes the takes</span></span></label>`;
    expect(readPage()).toMatch(/input checkbox "Even pauses The mix takes the takes"/);
  });

  it("names a list by its label's words, not by the options inside the label", () => {
    document.body.innerHTML = `<label>Engine <select><option value="higgs">Higgs Audio</option><option value="drama3">Drama 3</option></select></label>`;
    expect(readPage()).toMatch(/select "Engine" value="higgs"/);
  });

  it("reads a row that is not a control itself as one line without an open entry, under the page's own title", () => {
    document.body.innerHTML = `
      <main data-mcp-page="Speech: Cafe"><h2>Cast</h2>
        <ul><li data-mcp-row="block 1 Anna ready 3.4s: Hi"><button title="Play"><svg></svg></button><textarea>Hi</textarea></li></ul></main>`;
    const lines = readPage().split("\n");
    expect(lines[0]).toBe("Page: Speech: Cafe");
    expect(lines).toContainEqual(expect.stringMatching(/^block 1 Anna ready 3\.4s: Hi: e\d+ Play, e\d+ textarea="Hi"$/));
  });

  it("never reads out a key or a password the user typed, even one its show button reveals", () => {
    document.body.innerHTML = `
      <input type="password" aria-label="OpenRouter key">
      <input type="text" data-mcp-secret aria-label="Proxy password">
      <input type="password" aria-label="Empty key" placeholder="sk-or-...">
      <input type="text" aria-label="Proxy address">
      <div data-mcp-context="row r1"><input type="password" aria-label="Row key"></div>`;
    const [key, shown, , address] = Array.from(document.querySelectorAll("input"));
    key.value = "sk-or-v1-secret-key";
    shown.value = "proxy-pass-123";
    address.value = "http://127.0.0.1:8080";
    document.querySelector<HTMLInputElement>("[data-mcp-context] input")!.value = "sk-or-row-secret";
    const page = readPage();
    for (const typed of ["sk-or-v1-secret-key", "proxy-pass-123", "sk-or-row-secret"]) expect(page).not.toContain(typed);
    expect(page).toMatch(/input password "OpenRouter key" filled/);
    expect(page).toMatch(/input text "Proxy password" filled/);
    expect(page).toMatch(/input password "Empty key" empty placeholder="sk-or-..."/);
    expect(page).toContain('value="http://127.0.0.1:8080"');
    expect(page).toMatch(/row r1: e\d+ open, e\d+ Row key=filled$/m);
  });

  it("masks a revealed secret field in the window's picture", () => {
    document.body.innerHTML = `<input type="text" data-mcp-secret value="proxy-pass-123"><input type="text" value="visible">`;
    const [secretField, plain] = Array.from(document.querySelectorAll("input")).map((input) => input.cloneNode() as HTMLInputElement);
    maskSecret(secretField);
    maskSecret(plain);
    expect([secretField.type, plain.type]).toEqual(["password", "text"]);
  });

  it("refuses unknown arguments by name", () => {
    expect(() => takeArgs("editor_seek", { secs: 3 }, ["seconds", "segment_id"])).toThrow("editor_seek does not take secs; it takes seconds, segment_id.");
    expect(takeArgs("editor_seek", { seconds: 3 }, ["seconds"])).toEqual({ seconds: 3 });
  });
});

describe("the window meeting a restarted service", () => {
  it("forgets the dictionary revisions the old service sequence named", async () => {
    expect(acceptDictionaryRevision("prestart", 7)).toBe(true);
    vi.mocked(globalThis.fetch).mockImplementationOnce(async () => new Response("{}", { headers: { "x-project-rev": "7" } }));
    await getCoded("/projects/prestart");
    expect(projectRev("prestart")).toBe(7);
    // the service restarts: the open stream closes and the page subscribes again
    const before = FakeStream.last!;
    vi.useFakeTimers();
    before.onerror?.();
    await vi.advanceTimersByTimeAsync(2000);
    vi.useRealTimers();
    const reconnected = FakeStream.last!;
    expect(reconnected).not.toBe(before);
    await reconnected.send({ window: 7 });
    expect(projectRev("prestart")).toBeUndefined();
    // the new service begins its revisions at zero, and the window accepts a list read from it
    expect(acceptDictionaryRevision("prestart", 0)).toBe(true);
    vi.mocked(globalThis.fetch).mockImplementationOnce(async () => new Response("{}", { headers: { "x-project-rev": "0" } }));
    await getCoded("/projects/prestart");
    expect(projectRev("prestart")).toBe(0);
  });
});
