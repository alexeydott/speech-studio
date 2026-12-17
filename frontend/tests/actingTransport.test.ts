import { afterEach, expect, it, vi } from "vitest";
import { actingTransport } from "../src/lib/performance/transport";
import { api, projectRev, WINDOW_ID } from "../src/lib/api";
import { followJob } from "../src/lib/followJob";

vi.mock("../src/lib/followJob", () => ({ followJob: vi.fn() }));
const initial = { pid: "book", editor: "editor", nonce: "nonce", revision: 4 };
const dto = { key: "key", source: "library" as const };
const make = (o: Partial<typeof dto> = {}, locked = false) => actingTransport.bind(initial, "b", { ...dto, ...o }, [], () => {}, () => {}, locked);
const json = (value: object, status = 200) => Response.json(value, { status, headers: { "x-project-rev": "5" } });
afterEach(() => vi.restoreAllMocks());

it("uses the real capability GET and 404 keeps legacy mode, not the app fallback", async () => {
  const request = vi.spyOn(globalThis, "fetch").mockResolvedValue(json({}, 404));
  const signal = new AbortController().signal;
  await expect(actingTransport.read("book","editor",signal)).resolves.toBe(null);
  const [url, init] = request.mock.calls[0];
  expect(url).toMatch(/\/projects\/book\/performance$/);
  expect(init?.signal).toBe(signal);
  expect(new Headers(init?.headers).get("x-acting-editor")).toBe("editor");
  expect(new Headers(init?.headers).get("x-speech-window")).toBe(WINDOW_ID);
  request.mockResolvedValueOnce(new Response("<html></html>"));
  await expect(actingTransport.read("book","editor",signal)).rejects.toThrow();
});

it("uploads as multipart, scoped save returns the only valid input to analysis", async () => {
  const request = vi.spyOn(globalThis, "fetch")
    .mockResolvedValueOnce(json({assetId:"a"})).mockResolvedValueOnce(json({sample_id:"s"}))
    .mockResolvedValueOnce(json({job_id:"analyze"}));
  vi.mocked(followJob).mockResolvedValueOnce({style:{id:"s",rev:1}});
  const s = make();
  await s.capture!.stage({purpose:"style", sampleLang:"es", consent:true, storage:"parameters"}, new File(["x"],"test.wav"));
  const body = request.mock.calls[0][1]!.body as FormData;
  expect(JSON.parse(String(body.get("meta")))).toMatchObject({expected_revision:4,intent:{purpose:"style",storage:"parameters"}});
  expect(body.get("file")).toBeInstanceOf(File);
  await s.capture!.saveSample("a",[0,8],true);
  await expect(s.analyze(new AbortController().signal)).resolves.toEqual({id:"s",rev:1});
  expect(request.mock.calls[2][0]).toMatch(/\/samples\/s\/analyze$/);
  expect(new Headers(request.mock.calls[1][1]!.headers).get("x-acting-nonce")).toBe("nonce");
  expect(projectRev("book")).toBeUndefined();
});

it("never applies protected blocks; late candidate job IDs are cancelled", async () => {
  const planned = {plan:{id:"p"}, blocked:[], affected:["b"], canApply:true, canAudition:true};
  const request = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(json(planned));
  let started!: (r: Response) => void;
  request.mockReturnValueOnce(new Promise(resolve => { started = resolve; }));
  const cancel = vi.spyOn(api,"cancelJob").mockResolvedValue(undefined as never);
  const s = make({},true), controller = new AbortController();
  expect((await s.preview({target:"block",mode:"inherit",unlink:false},controller.signal)).canApply).toBe(false);
  await expect(s.apply("p",[],controller.signal)).rejects.toThrow();
  const audition = s.audition("p",[],controller.signal);
  controller.abort();
  started(json({job_id:"late"}));
  await expect(audition).rejects.toThrow();
  expect(cancel).toHaveBeenCalledWith("late");
  expect(request).toHaveBeenCalledTimes(2);
});

it("submits first-use only with confirmation and without approval tokens", async () => {
  const request = vi.spyOn(globalThis, "fetch").mockResolvedValue(json({revision:5}));
  const guard = vi.fn(), refresh = vi.fn();
  const s = actingTransport.bind(initial,"b",{...dto,first:{take:2,planId:"p"}},[],guard,refresh,false);
  await s.first!.use!(new AbortController().signal);
  const data = JSON.parse(String(request.mock.calls[0][1]!.body));
  expect(data).toMatchObject({candidate_take:2,plan_id:"p",expected_revision:4,selection:"use_first",confirmed:true});
  for (const key of ["approved_take","fingerprint","comparison"]) expect(data).not.toHaveProperty(key);
  expect(refresh).toHaveBeenCalledOnce();
});
