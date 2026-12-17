import { afterEach, expect, it, vi } from "vitest";
import { actingTransport } from "../src/lib/performance/transport";
import { api, projectRev, WINDOW_ID } from "../src/lib/api";
import { followJob } from "../src/lib/followJob";
import i18n from "../src/lib/i18n";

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

it("closes only the exact editor lease with a keepalive request", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValue(json({}));
  await actingTransport.close(initial);
  const [url, init] = request.mock.calls[0];
  expect(url).toMatch(/\/performance\/close$/);
  expect(init?.keepalive).toBe(true);
  expect(new Headers(init?.headers).get("x-acting-nonce")).toBe("nonce");
  expect(new Headers(init?.headers).get("x-acting-editor")).toBe("editor");
  expect(JSON.parse(String(init?.body))).toMatchObject({expected_revision:4,request_id:expect.any(String)});
});

it("uses a scoped read-only scene preview, sends only selected scene IDs, and undoes via receipt", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json({revision:4,plan_id:"p",rows:[]}))
    .mockResolvedValueOnce(json({revision:5,undo_id:"u"})).mockResolvedValueOnce(json({revision:6}));
  const refresh = vi.fn();
  const scenes = actingTransport.scenes(initial,vi.fn(),refresh);
  await scenes.preview("chapter", [], new AbortController().signal);
  const body = (i: number) => JSON.parse(String(request.mock.calls[i][1]!.body));
  expect(body(0)).toMatchObject({chapter:"chapter",scenes:[],expected_revision:4});
  expect(refresh).not.toHaveBeenCalled();
  const result = await scenes.apply("p",["s2"]);
  expect(body(1)).toMatchObject({plan_id:"p",selected_ids:["s2"],accepted_losses:[],expected_revision:4});
  const next = actingTransport.scenes({ ...initial,revision:result.revision },vi.fn(),refresh);
  await next.undo(result.undo_id);
  expect(body(2)).toMatchObject({undo_id:"u",expected_revision:5});
  expect(body(2)).not.toHaveProperty("plan_id");
  expect(refresh).toHaveBeenCalledTimes(2);
});

it("requests K8 cues without staging or applying, and rejects a cue from a stale revision", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockImplementation(async () => json({job_id:"cue-job"}));
  const cue = {
    blockId:"b",characterId:"role",context:"scope",revision:4,language:"ru",
    evidence:{from:0,to:1,expected:"А"},action:"ask",addressee:null,strength:0.7,
  };
  vi.mocked(followJob).mockResolvedValueOnce({cue}).mockResolvedValueOnce({cue:{...cue,revision:3}});
  const refresh = vi.fn(), scene = actingTransport.scenes(initial,vi.fn(),refresh);
  const signal = new AbortController().signal;
  await expect(scene.suggest("chapter","b",signal)).resolves.toEqual(cue);
  await expect(scene.suggest("chapter","b",signal)).rejects.toThrow();
  expect(refresh).not.toHaveBeenCalled();
  expect(request.mock.calls.every(([url]) => String(url).endsWith("/performance/suggest"))).toBe(true);
});

it("submits evidence as a read-only action with fresh neighboring proof, never as accept", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValue(json({evidence:{status:"unmatchedControls",sides:[],authorizesAdoption:false}}));
  const refresh = vi.fn();
  const s = actingTransport.bind(initial,"b",{...dto,pairs:[{take:2,planId:"p"}]},[],vi.fn(),refresh,false);
  const c = {mode:"neighbors",candidate_take:2,reference_take:1,approved_take:null,comparison:"proof",fingerprint:"fp",text_changed:false,sides:[{reference:true}]} as import("../src/lib/directorReview").Comparison;
  const read = s.pairs!.get(2)!.evidence!;
  const op = new AbortController().signal;
  await expect(read({...c,mode:"line"},op)).rejects.toThrow();
  await expect(read(c,op)).resolves.toMatchObject({authorizesAdoption:false});
  expect(request).toHaveBeenCalledOnce();
  expect(request.mock.calls[0][0]).toMatch(/\/performance\/evidence$/);
  expect(JSON.parse(String(request.mock.calls[0][1]!.body))).toMatchObject({plan_id:"p",comparison:"proof",fingerprint:"fp",approved_take:1});
  expect(refresh).not.toHaveBeenCalled();
});

it("asks for two renders only with explicit pair mode and returns typed listening metadata", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json({plan:{id:"p"},blocked:[],canAudition:true}))
    .mockResolvedValueOnce(json({job_id:"p"}));
  vi.mocked(followJob).mockResolvedValueOnce({candidate_take:2,neutral_take:3,style_pair_mode:"matched",renders:2});
  const signal = new AbortController().signal;
  const s = make();
  await s.preview({target:"block",mode:"inherit",unlink:false},signal,true);
  await expect(s.audition("p",[],signal)).resolves.toEqual({candidate:2,neutral:3,mode:"matched",renders:2});
  for (const [,init] of request.mock.calls) expect(JSON.parse(String(init!.body))).toMatchObject({variant:"pair",budget:2});
});

it("binds line capture only for explicit flagged capability and uses the source/target wire shape", async () => {
  const request = vi.spyOn(globalThis,"fetch")
    .mockResolvedValueOnce(json({reading:{reading:{id:"read",rev:1,digest:"test"},languages:{speechLang:{effective:"ru"}}},voiceFingerprint:"voice"}))
    .mockResolvedValueOnce(json({assetId:"asset"})).mockResolvedValueOnce(json({sample_id:"draft"}))
    .mockResolvedValueOnce(json({job_id:"private"})).mockResolvedValueOnce(json({id:"review-1"}))
    .mockResolvedValueOnce(json({revision:5}));
  vi.mocked(followJob).mockResolvedValueOnce({review:"review-1"});
  const refresh = vi.fn();
  expect(actingTransport.bind(initial,"b",dto,[],vi.fn(),refresh,false).openLine).toBeUndefined();
  const session = actingTransport.bind(initial,"b",dto,[],vi.fn(),refresh,false,true);
  const controller = new AbortController();
  const line = await session.openLine!("ru@1",controller.signal);
  const intent = {purpose:"line",sampleLang:"ru",consent:true,storage:"project",reading:line.reading.reading} as const;
  await line.capture.stage(intent,{block:"different-source",take:1});
  await line.capture.saveSample("asset",[0,11],true);
  await expect(line.analyze(controller.signal)).resolves.toEqual({id:"review-1"});
  await expect(line.preview("review-1",{language:true,pronunciation:true},controller.signal)).rejects.toThrow();
  expect(line.audition).toBeUndefined();
  expect(refresh).not.toHaveBeenCalled();
  await line.retain!("review-1",controller.signal);
  const calls = request.mock.calls.map(([url,init]) => [new URL(String(url),window.location.href).pathname, JSON.parse(String(init?.body))]);
  expect(calls).toEqual([
    ["/projects/book/performance/line/reading",expect.objectContaining({block:"b",profile:"ru@1"})],
    ["/projects/book/performance/stage",expect.objectContaining({target_block:"b",block:"different-source",take:1,intent})],
    ["/projects/book/performance/samples",expect.objectContaining({target_block:"b",asset:"asset",trim:[0,11],consent:true})],
    ["/projects/book/performance/line/analyze",expect.objectContaining({block:"b",profile:"ru@1",sample_id:"draft"})],
    ["/projects/book/performance/line/result",expect.objectContaining({block:"b",review:"review-1"})],
    ["/projects/book/performance/line/retain",expect.objectContaining({block:"b",review:"review-1",confirmed:true,language:true,pronunciation:true})],
  ]);
  expect(refresh).toHaveBeenCalledOnce();
});

it("reopens a retained line and only renders its explicit server plan via variant line and budget one", async () => {
  const request = vi.spyOn(globalThis,"fetch")
    .mockResolvedValueOnce(json({reading:{reading:{id:"read",rev:1,digest:"test"},languages:{speechLang:{effective:"zh"}}},voiceFingerprint:"voice"}))
    .mockResolvedValueOnce(json({job_id:"reopen"})).mockResolvedValueOnce(json({id:"review-2"}))
    .mockResolvedValueOnce(json({plan:{id:"line-plan",route:"tts_line"},canAudition:true,limitations:[]}))
    .mockResolvedValueOnce(json({job_id:"line-job"}));
  vi.mocked(followJob).mockResolvedValueOnce({review:"review-2"}).mockResolvedValueOnce({candidate_take:3});
  const line = await actingTransport.bind({...initial,revision:5},"b",{...dto,binding:{schema:1,blockId:"b",mode:"inherit",sample:{id:"retained",purpose:"line"}}},
    [],vi.fn(),vi.fn(),false,true).openLine!("zh@1",new AbortController().signal);
  const signal = new AbortController().signal;
  await expect(line.audition!("guessed",[],signal)).rejects.toThrow();
  await line.analyze(signal);
  expect(JSON.parse(String(request.mock.calls[1][1]?.body))).toMatchObject({block:"b",profile:"zh@1",sample_id:"retained",expected_revision:5});
  expect(request.mock.calls[1][0]).toMatch(/\/line\/reopen$/);
  await line.preview("review-2",{language:true,pronunciation:true},signal);
  await expect(line.audition!("line-plan",[],signal)).resolves.toBe(3);
  expect(request.mock.calls[4][0]).toMatch(/\/candidate$/);
  expect(JSON.parse(String(request.mock.calls[4][1]?.body))).toMatchObject({block:"b",variant:"line",budget:1,plan_id:"line-plan",accepted_losses:[]});
});

it("uses exact chapter batch proof and ordered losses, retries one UUID, polls across revision bumps", async () => {
  const preview = {batch_plan_id:"proof",revision:4,rows:[
    {blockId:"b",staleHistory:true,outcome:{status:"ready",plan_id:"render",losses:["loss-b","loss-a"],cost:1}},
    {blockId:"c",staleHistory:false,outcome:{status:"blocked",reason:"protected"}},
  ]};
  const terminal = {running:false,cancel_requested:true,outcome:{
    stop:"cancelled",revision:5,published:[{blockId:"b",planId:"render",take:2,revision:5}],alreadyCurrent:[],nextBlock:"c",
  }};
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json(preview))
    .mockRejectedValueOnce(new TypeError("network"))
    .mockResolvedValueOnce(json({batch_id:"opaque"}))
    .mockResolvedValueOnce(json({running:true,cancel_requested:false,outcome:null})).mockResolvedValueOnce(json(terminal));
  const guard = vi.fn(), refresh = vi.fn(), actions = actingTransport.batch(initial,guard,refresh);
  const signal = new AbortController().signal;
  const shown = await actions.preview("chapter",["b","c"],"b",signal);
  await expect(actions.start(shown,[{block:"b",losses:["loss-a","loss-b"]}])).rejects.toThrow();
  await expect(actions.start(shown,[{block:"c",losses:[]}])).rejects.toThrow();
  const accepted = [{block:"b",losses:["loss-b","loss-a"]}];
  await expect(actions.start(shown,accepted)).rejects.toThrow("network");
  const run = await actions.start(shown,accepted);
  guard.mockImplementation(() => { throw new Error("old revision"); });
  await expect(run.status(signal)).resolves.toMatchObject({running:true});
  await expect(run.cancel(signal)).resolves.toEqual(terminal);
  const bodies = request.mock.calls.map(([,init]) => JSON.parse(String(init?.body)));
  expect(request.mock.calls.map(([url]) => String(url).split("/").at(-1))).toEqual(["preview","start","start","status","cancel"]);
  expect(bodies[0]).toMatchObject({chapter:"chapter",selected_ids:["b","c"],resume:"b",expected_revision:4});
  expect(bodies[1]).toEqual(bodies[2]);
  expect(bodies[2]).toMatchObject({batch_plan_id:"proof",accepted,expected_revision:4});
  expect(bodies[3]).toMatchObject({batch_id:"opaque",expected_revision:4});
  expect(bodies[4].request_id).not.toBe(bodies[3].request_id);
  expect(new Headers(request.mock.calls[4][1]?.headers).get("x-acting-nonce")).toBe("nonce");
  expect(refresh).toHaveBeenCalledOnce();
});

it("does not call batch routes for empty, duplicate or unbounded selections", async () => {
  const request = vi.spyOn(globalThis,"fetch");
  const actions = actingTransport.batch(initial,vi.fn(),vi.fn());
  const signal = new AbortController().signal;
  await expect(actions.preview("chapter",[],undefined,signal)).rejects.toThrow();
  await expect(actions.preview("chapter",["same","same"],undefined,signal)).rejects.toThrow();
  await expect(actions.preview("chapter",Array.from({length:33},(_,i)=>String(i)),undefined,signal)).rejects.toThrow();
  expect(request).not.toHaveBeenCalled();
});

it("restores only a server-eligible take and forwards the opaque proof only for the fresh object", async () => {
  const historical = {mode:"neighbors",candidate_take:2,reference_take:1,approved_take:1,can_accept:true,
    text_changed:false,comparison:"fresh",fingerprint:"finger",sides:[{take:1,reference:true},{take:2,reference:false}]} as import("../src/lib/directorReview").Comparison;
  const request = vi.spyOn(globalThis,"fetch")
    .mockResolvedValueOnce(json({plan_id:"p",take:2,restored:true}))
    .mockResolvedValueOnce(json({job_id:"compare-job"}))
    .mockResolvedValueOnce(json({evidence:{status:"unmatchedControls",sides:[],authorizesAdoption:false}}));
  vi.mocked(followJob).mockResolvedValueOnce({...historical,restored_proof:"opaque"});
  const ordinary = actingTransport.bind(initial,"b",{...dto,pairs:[{take:2,planId:"p",reason:"acting_conflict"}]},[],vi.fn(),vi.fn(),false).pairs!.get(2)!;
  expect(ordinary.reattestCompare).toBeUndefined();
  expect(ordinary.approve).toBeUndefined();
  const pair = actingTransport.bind(initial,"b",{...dto,pairs:[{take:2,planId:"p",reason:"acting_conflict",canReattest:true}]},
    [],vi.fn(),vi.fn(),false).pairs!.get(2)!;
  const signal = new AbortController().signal;
  expect(() => pair.approve!(historical,signal)).toThrow();
  const fresh = await pair.reattestCompare!(signal);
  expect(fresh).not.toHaveProperty("restored_proof");
  expect(fresh.can_accept).toBe(true);
  expect(() => pair.approve!({...fresh},signal)).toThrow();
  await pair.evidence!(fresh,signal);
  const routes = request.mock.calls.map(([url]) => String(url).split("/performance")[1]);
  expect(routes).toEqual(["/reattest","/reattest/compare","/evidence"]);
  expect(JSON.parse(String(request.mock.calls[2][1]?.body))).toMatchObject({restored_proof:"opaque",comparison:"fresh",candidate_take:2});
  pair.clearReattestation!();
  expect(() => pair.approve!(fresh,signal)).toThrow();
  expect(request).toHaveBeenCalledTimes(3);
});

it("leaves a reattached take listen-only if its fresh comparison has no proof", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json({plan_id:"p",take:2,restored:true}))
    .mockResolvedValueOnce(json({job_id:"compare-job"}));
  vi.mocked(followJob).mockResolvedValueOnce({mode:"neighbors",candidate_take:2,reference_take:1,approved_take:1,can_accept:true,
    text_changed:false,comparison:"fresh",fingerprint:"finger",sides:[{take:1,reference:true},{take:2,reference:false}]});
  const pair = actingTransport.bind(initial,"b",{...dto,pairs:[{take:2,planId:"p",reattested:true}]},
    [],vi.fn(),vi.fn(),false).pairs!.get(2)!;
  const signal = new AbortController().signal;
  const fresh = await pair.reattestCompare!(signal);
  expect(fresh.can_accept).toBe(false);
  expect(() => pair.approve!(fresh,signal)).toThrow();
  expect(request).toHaveBeenCalledTimes(2);
  expect(request.mock.calls[1][0]).toMatch(/\/reattest\/compare$/);
});

it("renders only a flagged private Session audition and fetches FLAC without publishing any take", async () => {
  const request = vi.spyOn(globalThis,"fetch")
    .mockResolvedValueOnce(json({reading:{reading:{id:"selected",rev:1,digest:"hash"},languages:{speechLang:{effective:"ru"}}},voiceFingerprint:"voice"}))
    .mockResolvedValueOnce(json({assetId:"raw"})).mockResolvedValueOnce(json({sample_id:"draft"}))
    .mockResolvedValueOnce(json({plan:{id:"private",route:"tts_line",engine:"higgs",voiceId:"voice",commands:[],losses:["loss"]},limitations:[],canAudition:true,listenOnly:true}))
    .mockResolvedValueOnce(json({job_id:"local"})).mockResolvedValueOnce(new Response("flac",{headers:{"Content-Type":"audio/flac"}}));
  vi.mocked(followJob).mockResolvedValueOnce({audition_id:"opaque",listen_only:true});
  const signal = new AbortController().signal, refresh = vi.fn();
  const line = await actingTransport.bind(initial,"b",dto,[],vi.fn(),refresh,false,true,true).openLine!("ru@1",signal);
  const trial = line.privateAudition!;
  await expect(trial.preview("review",signal)).rejects.toThrow();
  await line.capture.stage({purpose:"line",reading:line.reading.reading,sampleLang:"ru",consent:true,storage:"session"},{block:"b",take:1});
  await line.capture.saveSample("raw",[0,10],true);
  const preview = await trial.preview("review",signal);
  await expect(trial.audition({...preview},["loss"],signal)).rejects.toThrow();
  await expect(trial.audition(preview,[],signal)).rejects.toThrow();
  await expect(trial.audition(preview,["loss"],signal)).resolves.toMatchObject({type:"audio/flac",size:4});
  const calls = request.mock.calls.map(([url,init]) => [String(url).split("/performance").at(-1),JSON.parse(String(init?.body))]);
  expect(calls.slice(3)).toEqual([
    ["/line/audition/plan",expect.objectContaining({block:"b",review:"review",language:true,pronunciation:true})],
    ["/line/audition/start",expect.objectContaining({block:"b",plan_id:"private",accepted_losses:["loss"],variant:"line",budget:1})],
    ["/line/audition/listen",expect.objectContaining({block:"b",audition_id:"opaque"})],
  ]);
  expect(refresh).not.toHaveBeenCalled();
  expect(line.audition).toBeUndefined();
});

it("requires a distinct capability and disallows a Project draft from using private playback", async () => {
  const m = vi.spyOn(globalThis,"fetch");
  const reading = {reading:{reading:{id:"selected",rev:1,digest:"hash"},languages:{speechLang:{effective:"ru"}}},voiceFingerprint:"voice"};
  m.mockResolvedValueOnce(json(reading)).mockResolvedValueOnce(json(reading))
    .mockResolvedValueOnce(json({assetId:"raw"})).mockResolvedValueOnce(json({sample_id:"draft"}));
  const signal = new AbortController().signal;
  const base = actingTransport.bind(initial,"b",dto,[],vi.fn(),vi.fn(),false,true);
  expect((await base.openLine!("ru@1",signal)).privateAudition).toBeUndefined();
  const flagged = actingTransport.bind(initial,"b",dto,[],vi.fn(),vi.fn(),false,true,true);
  const line = await flagged.openLine!("ru@1",signal);
  await line.capture.stage({purpose:"line",reading:line.reading.reading,sampleLang:"ru",consent:true,storage:"project"},{block:"b",take:1});
  await line.capture.saveSample("raw",[0,10],true);
  await expect(line.privateAudition!.preview("review",signal)).rejects.toThrow();
  expect(m).toHaveBeenCalledTimes(4);
});

it("requires an exact proposal decision receipt and never calls an operation target", async () => {
  const row = {proposal_id:"9d1527f4-d24b-47cc-8701-afdfa0677895",mode:"style" as const,bid:"b"};
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json({requests:[row]}))
    .mockResolvedValueOnce(json({status:"awaiting_user",request:{...row,bid:"other"}}))
    .mockResolvedValueOnce(json({status:"awaiting_user",request:row}))
    .mockResolvedValueOnce(json({status:"opened",request:null}));
  const guard = vi.fn(), signal = new AbortController().signal;
  const proposal = actingTransport.proposals(initial,guard);
  await expect(proposal.list(signal)).resolves.toEqual([row]);
  await expect(proposal.respond(row,"open",signal)).rejects.toThrow();
  await expect(proposal.respond(row,"open",signal)).resolves.toEqual(row);
  await expect(proposal.acknowledgeOpen(row,signal)).resolves.toBeUndefined();
  expect(request.mock.calls.map(([url]) => String(url).split("/performance")[1])).toEqual(["/agent/list","/agent/respond","/agent/respond","/agent/respond"]);
  const payload = JSON.parse(String(request.mock.calls[2][1]?.body));
  expect(payload).toMatchObject({proposal_id:row.proposal_id,decision:"prepare_open",expected_revision:4});
  const ack = JSON.parse(String(request.mock.calls[3][1]?.body));
  expect(ack).toMatchObject({proposal_id:row.proposal_id,decision:"ack_open",expected_revision:4});
  expect(ack).not.toHaveProperty("bid");
  expect(payload).not.toHaveProperty("bid");
  expect(new Headers(request.mock.calls[2][1]?.headers).get("x-acting-nonce")).toBe("nonce");
});

it("a missing proposal listing stays quiet instead of claiming an operation", async () => {
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json({},404));
  await expect(actingTransport.proposals(initial,vi.fn()).list(new AbortController().signal)).resolves.toBeNull();
  expect(request).toHaveBeenCalledOnce();
});

it("sends the author's explicit Russian-language confirmation only on the current style preview", async () => {
  const planned = { plan:{id:"p"}, blocked:[], canAudition:true };
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json(planned))
    .mockResolvedValueOnce(json({job_id:"audition"})).mockResolvedValueOnce(json(planned));
  vi.mocked(followJob).mockResolvedValueOnce({candidate_take:2});
  const signal = new AbortController().signal;
  const scope = make();
  const edit = {target:"block", mode:"inherit", intent:"Говорить спокойно", unlink:false} as const;
  await scope.preview(edit,signal,undefined,"ru");
  await expect(scope.audition("p",[],signal)).resolves.toBe(2);
  await scope.preview(edit,signal);
  const body = (index:number) => JSON.parse(String(request.mock.calls[index][1]!.body));
  expect(body(0)).toMatchObject({instruction_language:"ru",expected_revision:4,edit});
  expect(body(1)).toMatchObject({plan_id:"p",expected_revision:4});
  expect(body(1)).not.toHaveProperty("instruction_language");
  expect(body(2)).not.toHaveProperty("instruction_language");
});

it("sends the keyed prosody cancellation on the same lease, and ignores a late successful receipt", async () => {
  const indicator = {
    fingerprint:"fingerprint",comparison:"a".repeat(64),approved_take:1,candidate_take:2,reference_take:1,
    mode:"line" as const,approved_inferred:false,duration_delta:0,text_changed:false,can_accept:true,baseline_chapter:null,
    prosody_ready:true as const,sides:[{take:1,audio_url:"",duration:1,playback_duration:1,anchor:0,qc:null,reference:true}],
  };
  let complete!: (value:Response)=>void;
  const request=vi.spyOn(globalThis,"fetch")
    .mockReturnValueOnce(new Promise(resolve => { complete=resolve; }))
    .mockResolvedValueOnce(json({}));
  const controller=new AbortController();
  const s=make();
  const pending=s.checkProsody!(1,indicator,controller.signal);
  const denied=expect(pending).rejects.toThrow();
  controller.abort();
  const [check,cancel]=request.mock.calls;
  const id=JSON.parse(String(check[1]?.body)).request_id;
  expect(String(check[0])).toMatch(/\/prosody\/check$/);
  expect(check[1]?.signal).toBeUndefined();
  expect(String(cancel[0])).toMatch(/\/prosody\/cancel$/);
  expect(cancel[1]?.keepalive).toBe(true);
  expect(new Headers(cancel[1]?.headers).get("x-acting-nonce")).toBe(initial.nonce);
  expect(JSON.parse(String(cancel[1]?.body))).toEqual({request_id:expect.any(String),target_request_id:id,expected_revision:4});
  complete(json({schema:1,status:"ready",snapshot:{projectId:"book",blockId:"b",take:1,revision:4}}));
  await denied;
});

it("sends prosody only for the indicated comparison and keeps its receipt out of global jobs",async () => {
  const s=make();
  const comparison = {
    fingerprint:"comparison fingerprint",comparison:"a".repeat(64),approved_take:1,candidate_take:2,reference_take:1,
    mode:"line" as const,approved_inferred:false,duration_delta:0,text_changed:false,can_accept:true,baseline_chapter:null,
    prosody_ready:true as const,sides:[{take:2,audio_url:"",duration:1,playback_duration:1,anchor:0,qc:null,reference:false}],
  };
  const receipt = {schema:1,status:"unavailable",reason:"freshTimingRequired",
    snapshot:{projectId:"book",blockId:"b",take:2,revision:4}};
  const request=vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(json(receipt))
    .mockResolvedValueOnce(json({...receipt,snapshot:{...receipt.snapshot,revision:3}}));
  const signal=new AbortController().signal;
  await expect(s.checkProsody!(2,{...comparison,prosody_ready:undefined},signal)).rejects.toThrow();
  await expect(s.checkProsody!(3,comparison,signal)).rejects.toThrow();
  expect(request).not.toHaveBeenCalled();
  const jobs=vi.mocked(followJob).mock.calls.length;
  await expect(s.checkProsody!(2,comparison,signal)).resolves.toEqual(receipt);
  await expect(s.checkProsody!(2,comparison,signal)).rejects.toThrow();
  const [url,init]=request.mock.calls[0];
  expect(url).toMatch(/\/projects\/book\/performance\/prosody\/check$/);
  expect(new Headers(init?.headers).get("x-acting-nonce")).toBe(initial.nonce);
  expect(JSON.parse(String(init?.body))).toEqual({block:"b",take:2,comparison:comparison.comparison,
    request_id:expect.any(String),expected_revision:4});
  expect(followJob).toHaveBeenCalledTimes(jobs);
});

it("requests an exact quiet-gap preview without timings or adoption and rejects a late WAV", async () => {
  const comparison = {
    fingerprint:"fp",comparison:"a".repeat(64),approved_take:1,candidate_take:2,reference_take:1,
    mode:"line" as const,approved_inferred:false,duration_delta:0,text_changed:false,can_accept:true,baseline_chapter:null,
    prosody_ready:true as const,sides:[{take:2,audio_url:"",duration:1,playback_duration:1,anchor:0,qc:null,reference:false}],
  };
  const wav = () => new Response("fake wav",{headers:{"content-type":"audio/wav","cache-control":"no-store"}});
  let complete!: (response:Response)=>void;
  const request = vi.spyOn(globalThis,"fetch").mockResolvedValueOnce(wav())
    .mockResolvedValueOnce(wav()).mockReturnValueOnce(new Promise(resolve => { complete=resolve; }))
    .mockResolvedValueOnce(json({}));
  const refresh = vi.fn();
  const s = actingTransport.bind(initial,"b",dto,[],vi.fn(),refresh,false);
  const controller = new AbortController(), key = "d".repeat(64);
  await expect(s.previewProsody!(2,{...comparison,mode:"neighbors"},13,key,"shortened",controller.signal)).rejects.toThrow();
  await expect(s.previewProsody!(2,comparison,13,"wrong","original",controller.signal)).rejects.toThrow();
  await expect(s.previewProsody!(2,comparison,13,key,"other" as "original",controller.signal)).rejects.toThrow();
  expect(request).not.toHaveBeenCalled();
  await expect(s.previewProsody!(2,comparison,13,key,"original",controller.signal)).resolves.toBeInstanceOf(Blob);
  await expect(s.previewProsody!(2,comparison,13,key,"shortened",controller.signal)).resolves.toBeInstanceOf(Blob);
  const pending = s.previewProsody!(2,comparison,13,key,"shortened",controller.signal);
  const denied = expect(pending).rejects.toThrow();
  controller.abort();
  const [success, shortened, late, cancel] = request.mock.calls;
  expect(String(success[0])).toMatch(/\/projects\/book\/performance\/prosody\/preview$/);
  expect(success[1]?.signal).toBe(controller.signal);
  expect(late[1]?.signal).toBe(controller.signal);
  expect(new Headers(success[1]?.headers).get("x-acting-nonce")).toBe(initial.nonce);
  expect(JSON.parse(String(success[1]?.body))).toEqual({
    block:"b",take:2,comparison:comparison.comparison,seam_after:13,preview_key:key,side:"original",
    expected_revision:4,request_id:expect.any(String),
  });
  expect(shortened[0]).toBe(success[0]);
  expect(JSON.parse(String(shortened[1]?.body))).toEqual({
    block:"b",take:2,comparison:comparison.comparison,seam_after:13,preview_key:key,side:"shortened",
    expected_revision:4,request_id:expect.any(String),
  });
  expect(String(cancel[0])).toMatch(/\/prosody\/cancel$/);
  expect(cancel[1]?.signal).toBeUndefined();
  expect(JSON.parse(String(cancel[1]?.body)).target_request_id).toBe(JSON.parse(String(late[1]?.body)).request_id);
  complete(wav());
  await denied;
  expect(request).toHaveBeenCalledTimes(4);
  request.mockResolvedValueOnce(json({error:"prosody_preview_unavailable"},503))
    .mockResolvedValueOnce(json({error:"stale_comparison"},409));
  const next = new AbortController().signal;
  await expect(s.previewProsody!(2,comparison,13,key,"shortened",next)).rejects.toThrow(i18n.t("directorProsody.gapUnavailable"));
  await expect(s.previewProsody!(2,comparison,13,key,"shortened",next)).rejects.toThrow(i18n.t("speech.deliveryChanged"));
  expect(refresh).not.toHaveBeenCalled();
});
