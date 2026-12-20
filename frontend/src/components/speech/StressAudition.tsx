import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api, apiFetch, BASE, JobCancelledError, postCoded } from "../../lib/api";
import { followJob } from "../../lib/followJob";
import { DICTIONARY_CHANGED, MCP_PRIVATE, PROJECT_CHANGED, SETTINGS_CHANGED, VOICES_CHANGED, useChanged } from "../../lib/mcpBridge";
import type { ProjectSnapshotActivity } from "../../lib/useSpeechProject";
import { errorText } from "../../lib/voices";
import { byPerson, PERSON_ONLY } from "../../lib/person";
import type { IpaTrial, StressPreview as Preview } from "../../lib/ipaAnnotations";
import StressAuditionReview from "./StressAuditionReview";

type Method = "stress" | "drama_ipa" | "drama_pinyin";
type Snapshot = { revision: number; take: number };
type Word = { start: number; end: number; text: string; vowels?: string[]; suggestion?: string | null };
type Options = Snapshot & { source: string; mode: Method; words: Word[] };
type Pair = { original: string; candidate: string };
type AgentGrant = {token: string; public_id: string};

export type StressAuditionScope = {
  revision?: number;
  take?: number | null;
  activity: ProjectSnapshotActivity;
  isCurrent: () => boolean;
  adopt: (request: () => Promise<unknown>) => Promise<void>;
  saveHearing?: (request: () => Promise<unknown>) => Promise<void>;
};

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
const control = "w-full rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1";

type Props = { pid: string; bid: string; text: string; scope: StressAuditionScope };

// Cyrillic yo already carries stress in the written word.
const isYo = (char: string) => char.toLowerCase().charCodeAt(0) === 0x0451;
function displayStress(text: string, vowel: number) {
  let at = -1;
  return Array.from(text.replaceAll("+", "").replaceAll("\u0301", "").normalize("NFC"), char => {
    if (/[аеёиоуыэюя]/iu.test(char) && ++at === vowel && !isYo(char)) return char + "\u0301";
    return char;
  }).join("");
}

async function revokeAgent(root: string, grant: AgentGrant) {
  const reply = await postCoded<{revoked: boolean}>(root + "/agent/revoke", grant, undefined, true);
  if (!reply.revoked) throw new Error();
}

function HighlightedLine({text, word}: {text: string; word: Word}) {
  const chars = Array.from(text);
  return <p className="whitespace-pre-wrap break-words">
    {chars.slice(0, word.start).join("")}
    <strong className="text-[var(--color-accent)]">{word.text}</strong>
    {chars.slice(word.end).join("")}
  </p>;
}

export default function StressAudition({ pid, bid, text, scope, engine, initialTrial, mandarin=false, selectedHan }: Props & {engine?: string; initialTrial?: IpaTrial; mandarin?:boolean; selectedHan?:number}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(!!initialTrial || mandarin);
  const [epoch, setEpoch] = useState(0);
  const [latest, setLatest] = useState<number>();
  const [selected, setSelected] = useState(false);
  const [verification, setVerification] = useState<{key: string; options?: Options}>();
  const hint = useId();
  const { revision, take, activity } = scope;
  const { busy } = useSyncExternalStore(activity.subscribe, activity.read, activity.read);
  useChanged(DICTIONARY_CHANGED, () => setEpoch(n => n + 1));
  useChanged(SETTINGS_CHANGED, () => setEpoch(n => n + 1));
  useChanged(VOICES_CHANGED, () => setEpoch(n => n + 1));
  useChanged(PROJECT_CHANGED, event => {
    if (event.changed === "everything") {
      setLatest(undefined);
      setEpoch(n => n + 1);
    } else if (event.pid === pid && event.rev !== undefined) {
      const rev = event.rev;
      setLatest(old => Math.max(old ?? rev, rev));
    }
  });
  const current = revision !== undefined && !!take && (latest === undefined || revision >= latest) && !busy && scope.isCurrent();
  const drama = engine === "drama3";
  const key = JSON.stringify([pid, bid, revision, take, epoch, text]);
  useEffect(() => {
    if (!drama || !current) return;
    const request = new AbortController();
    const endpoint = "/projects/" + encodeURIComponent(pid) + "/blocks/" + encodeURIComponent(bid) + "/stress-audition/words";
    postCoded<Options>(endpoint, {revision,take,verify_available:true}, request.signal).then(options => {
      if (request.signal.aborted) return;
      if (options.revision === revision && options.take === take && options.source === text && options.mode === (mandarin ? "drama_pinyin" : "drama_ipa")) {
        setVerification({key,options});
      } else setVerification({key});
    // This status is outside the private comparison. Never display raw paths or
    // voice/dictionary errors in an automatically visible readiness hint.
    }, () => {if (!request.signal.aborted) setVerification({key});});
    return () => request.abort();
  }, [drama, current, key, pid, bid, text, revision, take, mandarin]);
  const checked = current && verification?.key === key ? verification : undefined;
  const prepared = checked?.options;
  // Only reuse the saved annotation's token for the still-current block and take. Never render automatically.
  const passedTrial = epoch === 0 && initialTrial?.revision === revision && initialTrial?.take === take ? initialTrial : undefined;
  if (drama && !selected && (!prepared || !prepared.words.length)) {
    const message = !current ? t("stressAudition.needsTake") : !checked ? t("stressAudition.dramaChecking")
      : mandarin ? t("pinyinTrial.unavailable") : prepared ? t("stressAudition.noWords") : t("stressAudition.dramaUnavailable");
    return <p role="status" className="text-[11px] text-[var(--color-muted)]">{message}</p>;
  }
  return <div className="border-t border-[var(--color-border)] pt-2 space-y-2">
    {drama && !mandarin && prepared && <p id={hint} className="text-[11px] text-[var(--color-muted)]">{t("stressAudition.dramaNext")}</p>}
    {!mandarin && (!drama || prepared) && <button type="button" {...PERSON_ONLY} className={button} aria-expanded={open} aria-describedby={drama ? hint : undefined} title={t("stressAudition.hint")}
      onClick={e => { if (byPerson(e)) {setOpen(!open); setSelected(false);} }}>{t("stressAudition.title")}</button>}
    {selected && <p role="status">{t("stressAudition.selected")}</p>}
    {open && (!current ? <p role="status" className="text-[11px]">{t("stressAudition.needsTake")}</p>
      : (!drama || prepared) && <AuditionForm key={key + ":" + (selectedHan ?? "")} selectedHan={selectedHan} initial={prepared}
          initialTrial={passedTrial} pid={pid} bid={bid} text={text} snapshot={{revision, take}} scope={scope} onSelected={() => setSelected(true)} />)}
  </div>;
}

function AuditionForm({pid, bid, text, snapshot, scope, onSelected, initial, initialTrial, selectedHan}: Props & {
  snapshot: Snapshot; onSelected: () => void; initial?: Options; initialTrial?: IpaTrial; selectedHan?:number;
}) {
  const { t, i18n } = useTranslation();
  const root = "/projects/" + encodeURIComponent(pid) + "/blocks/" + encodeURIComponent(bid) + "/stress-audition";
  const [list, setList] = useState<Options | undefined>(initial);
  const admittedWord = initialTrial && initial?.mode === "drama_ipa" ? initial.words.findIndex(w =>
    w.start === initialTrial.selection.start && w.end === initialTrial.selection.end && w.vowels?.[initialTrial.selection.vowel] !== undefined) : -1;
  const prefill = admittedWord >= 0 ? initialTrial : undefined;
  const mandarin = initial?.mode === "drama_pinyin";
  const han = mandarin ? initial.words.findIndex(w=>w.start === selectedHan) : -1;
  const [wordIndex, setWord] = useState(prefill ? String(admittedWord) : han>=0 ? String(han) : "");
  const [vowelIndex, setVowel] = useState(prefill ? String(prefill.selection.vowel) : "");
  const [ipa, setIpa] = useState(prefill?.selection.ipa ?? (han>=0 ? initial?.words[han]?.suggestion : "") ?? "");
  const [preview, setPreview] = useState<Preview | undefined>(prefill);
  const [pair, setPair] = useState<Pair>();
  const [mediaReady, setMediaReady] = useState({original: false, candidate: false});
  const [mediaError, setMediaError] = useState(false);
  const [busy, setBusy] = useState<"preview" | "render" | "adopt">();
  const [rendered, setRendered] = useState(false);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [jobId, setJobId] = useState<string>();
  const [agentAccess, setAgentAccess] = useState<"unconfirmed" | "confirmed">();
  const [agentOffered, setAgentOffered] = useState(false);
  const [agentRequests, setAgentRequests] = useState<{public_id: string; display_code: string}[]>([]);
  const agentGrant = useRef<AgentGrant | null>(null);
  const live = useRef(true);
  const operation = useRef<AbortController | null>(null);
  const job = useRef<string | null>(null);
  const audioA = useRef<HTMLAudioElement>(null);
  const audioB = useRef<HTMLAudioElement>(null);
  const number = new Intl.NumberFormat(i18n.language, {useGrouping: false});

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      operation.current?.abort();
      const grant = agentGrant.current;
      agentGrant.current = null;
      if (grant) void revokeAgent(root, grant).catch(() => undefined);
      if (job.current) void api.cancelJob(job.current).catch(() => undefined);
    };
  }, [root]);
  useEffect(() => {
    if (initial) return;
    const req = new AbortController();
    postCoded<Options>(root + "/words", { revision: snapshot.revision, take: snapshot.take }, req.signal).then(value => {
      if (!req.signal.aborted && value.revision === snapshot.revision && value.take === snapshot.take && value.source === text) setList(value);
    }).catch((e: unknown) => { if (!req.signal.aborted) setError(errorText(e)); });
    return () => req.abort();
  }, [root, text, snapshot.revision, snapshot.take, initial]);
  useEffect(() => () => {
    if (pair) {
      URL.revokeObjectURL(pair.original);
      URL.revokeObjectURL(pair.candidate);
    }
  }, [pair]);

  const forgetAgent = async (grant = agentGrant.current) => {
    if (!grant) return;
    await revokeAgent(root, grant);
    if (agentGrant.current === grant) {
      agentGrant.current = null;
      if (live.current) setAgentAccess(undefined);
    }
  };
  const reset = () => {
    setAgentOffered(false);
    setAgentRequests([]);
    setPreview(undefined); setPair(undefined); setRendered(false); setError(""); setNotice("");
    void forgetAgent().catch(() => {if (live.current) setError(t("stressAudition.agentRevokeFailed"));});
  };
  const watch = (kind: "preview" | "render" | "adopt"): AbortController | null => {
    if (operation.current || !scope.isCurrent()) return null;
    const req = new AbortController();
    operation.current = req;
    setBusy(kind);
    setError("");
    setNotice("");
    return req;
  };
  const finish = (req: AbortController) => {
    if (operation.current === req) operation.current = null;
    if (live.current) setBusy(undefined);
  };

  const word = list?.words[Number(wordIndex)];
  const keepsYo = word?.vowels?.some(isYo) ?? false;
  const choose = async () => {
    if (!list || !word || wordIndex === "" || (mandarin ? !ipa : vowelIndex === "")) return;
    const req = watch("preview");
    if (!req) return;
    try {
      await forgetAgent();
      setAgentOffered(false);
      setAgentRequests([]);
      setPreview(undefined);
      setPair(undefined);
      setRendered(false);
      const value = await postCoded<Preview>(root + "/preview", {
        snapshot, selection: mandarin ? {start:word.start,end:word.end,literal:word.text,pinyin:ipa} : {start: word.start, end: word.end, vowel: Number(vowelIndex),
          ...(list.mode === "drama_ipa" ? {ipa} : {})},
      }, req.signal);
      if (!req.signal.aborted && scope.isCurrent() && value.mode === list.mode && value.original_audio_origin === "saved_take" &&
          value.revision === snapshot.revision && value.take === snapshot.take) setPreview(value);
    } catch (e) {
      if (!req.signal.aborted) setError(errorText(e));
    } finally { finish(req); }
  };

  const fetchPair = async (plan: Preview, req: AbortController) => {
    const get = async (side: "original" | "candidate") => {
      const response = await apiFetch(BASE + root + "/" + encodeURIComponent(plan.token) + "/audio/" + side, {signal: req.signal});
      if (!response.ok || response.headers.get("content-type") !== "audio/flac") throw new Error(t("stressAudition.audioError"));
      return response.blob();
    };
    const [a, b] = await Promise.all([get("original"), get("candidate")]);
    if (!req.signal.aborted && scope.isCurrent() && live.current) {
      setMediaReady({original:false, candidate:false});
      setMediaError(false);
      setPair({original:URL.createObjectURL(a),candidate:URL.createObjectURL(b)});
    }
  };

  const render = async () => {
    if (!preview) return;
    const req = watch("render");
    if (!req) return;
    setRendered(true);
    let requestedJob: string | undefined;
    setCancelRequested(false);
    try {
      // Do not abort the queue acknowledgement: the job ID is needed for cancellation.
      requestedJob = (await postCoded<{job_id: string}>(root + "/render", {token: preview.token})).job_id;
      if (!live.current || req.signal.aborted || !scope.isCurrent()) {
        await api.cancelJob(requestedJob);
        return;
      }
      job.current = requestedJob;
      setJobId(requestedJob);
      const value = await followJob(requestedJob, "synth") as {ready?: boolean};
      if (!value?.ready || req.signal.aborted || !scope.isCurrent()) return;
      await fetchPair(preview, req);
    } catch (e) {
      if (live.current && !req.signal.aborted && !(e instanceof JobCancelledError)) setError(errorText(e));
    } finally {
      if (job.current === requestedJob) job.current = null;
      if (live.current) {
        if (req.signal.aborted) setNotice(t("stressAudition.stopped"));
        setJobId(undefined);
        setCancelRequested(false);
      }
      finish(req);
    }
  };

  const findAgentRequests = async () => {
    if (!preview) return;
    const req = watch("preview");
    if (!req) return;
    try {
      const result = await postCoded<{requests: typeof agentRequests}>(root + "/agent/pending", {token:preview.token}, req.signal);
      if (req.signal.aborted || !live.current || !scope.isCurrent()) return;
      setAgentRequests(result.requests);
      if (result.requests.length === 0) setNotice(t("stressAudition.agentNoRequests"));
    } catch { if (live.current && !req.signal.aborted) setError(t("stressAudition.agentAllowFailed")); }
    finally { finish(req); }
  };

  const allowAgent = async (publicId: string) => {
    if (!preview || agentGrant.current || pair || rendered) return;
    const req = watch("preview");
    if (!req) return;
    const grant = {token:preview.token, public_id:publicId};
    // The server may act even if this window loses the acknowledgement. Remember
    // which exact request to revoke before sending and retain Retry if revocation fails.
    agentGrant.current = grant;
    setAgentAccess("unconfirmed");
    try {
      const {approved} = await postCoded<{approved:boolean}>(root + "/agent/allow", grant);
      if (!approved) throw new Error();
      if (!live.current || req.signal.aborted || !scope.isCurrent()) {
        throw new Error();
      }
      setAgentAccess("confirmed");
      setAgentOffered(true);
      setAgentRequests([]);
    } catch {
      try {
        await forgetAgent(grant);
        if (live.current) {
          setAgentRequests([]);
          setError(t("stressAudition.agentAllowFailed"));
        }
      } catch {
        if (live.current) setError(t("stressAudition.agentRevokeFailed"));
      }
    }
    finally { finish(req); }
  };

  const loadAgentPair = async () => {
    if (!preview) return;
    const req = watch("preview");
    if (!req) return;
    try {
      const state = await postCoded<{ready:boolean}>(root + "/agent/owner-state", {token:preview.token}, req.signal);
      if (req.signal.aborted || !scope.isCurrent() || !live.current) return;
      if (state.ready) await fetchPair(preview, req);
      else setNotice(t("stressAudition.agentNotReady"));
    } catch (e) { if (live.current && !req.signal.aborted) setError(errorText(e)); }
    finally { finish(req); }
  };

  const cancel = () => {
    setCancelRequested(true);
    operation.current?.abort();
    setPreview(undefined);
    setPair(undefined);
    if (job.current) void api.cancelJob(job.current).catch((e: unknown) => {
      if (live.current) setError(errorText(e));
    });
  };

  const adopt = async () => {
    if (!preview || !pair || mediaError || !mediaReady.original || !mediaReady.candidate) return;
    const req = watch("adopt");
    if (!req) return;
    try {
      await scope.adopt(() => postCoded<{take: number}>(root + "/adopt", {token: preview.token}));
      if (live.current) reset();
      onSelected();
    } catch (e) { if (live.current) setError(errorText(e)); }
    finally { finish(req); }
  };

  const playable = (side: keyof Pair, audio: HTMLAudioElement) => {
    if (Number.isFinite(audio.duration) && audio.duration > 0 && audio.error === null) {
      setMediaReady(old => ({ ...old, [side]: true }));
    }
  };
  const audioFailed = () => setMediaError(true);

  return <div {...MCP_PRIVATE} className="space-y-2 text-[11px]">
    <p className="text-[var(--color-muted)]">{t(mandarin ? "pinyinTrial.hint" : "stressAudition.hint")}</p>
    {error && <p role="alert" className="text-[var(--color-warn)] break-words">{error}</p>}
    {notice && <p role="status">{notice}</p>}
    {!list && !error && <p role="status">{t("dramaIpa.loading")}</p>}
    {list && <>
      {!mandarin && <p>{list.mode === "stress" ? t("stressAudition.mode_stress") : t("stressAudition.mode_drama_ipa")}</p>}
      {list.words.length === 0 ? <p role="status">{t("stressAudition.noWords")}</p> :
        <label className="block">{t(mandarin ? "pinyinTrial.character" : "stressAudition.word")}
          <select className={control} value={wordIndex} disabled={!!busy} title={t(mandarin ? "pinyinTrial.hint" : "stressAudition.wordHint")} onChange={e => {
            setWord(e.target.value); setVowel(""); setIpa(mandarin && e.target.value ? list.words[Number(e.target.value)]?.suggestion ?? "" : ""); reset();
          }}>
            <option value="">{t("stressAudition.choose")}</option>
            {list.words.map((w, i) => <option value={i} key={w.start}>{t("stressAudition.occurrence", {word: w.text, position: number.format(w.start + 1)})}</option>)}
          </select>
        </label>}
      {wordIndex !== "" && word && <>
        {!pair && <HighlightedLine text={text} word={word} />}
        {!mandarin && <label className="block">{t("stressAudition.vowel")}
          <select className={control} value={vowelIndex} disabled={!!busy} title={t("stressAudition.vowelHint")}
            onChange={e => { setVowel(e.target.value); reset(); }}>
            <option value="">{t("stressAudition.choose")}</option>
            {word.vowels?.map((v, i) => <option key={i} value={i} disabled={keepsYo && !isYo(v)}>
              {number.format(i + 1)}. {v} · {displayStress(word.text, i)}
            </option>)}
          </select>
        </label>}
        {mandarin && <label className="block">{t("pinyinTrial.reading")}
          <input className={control} type="text" autoCapitalize="off" autoComplete="off" spellCheck={false} value={ipa}
            maxLength={12} disabled={!!busy} onChange={e=>{setIpa(e.target.value);reset();}} />
          {word.suggestion && <span className="block text-[var(--color-muted)]">{t("pinyinTrial.suggestion",{reading:word.suggestion})}</span>}
        </label>}
        {vowelIndex !== "" && <p role="status">{t("stressAudition.vowelShows", {word:displayStress(word.text, Number(vowelIndex))})}</p>}
        {list.mode === "drama_ipa" && <label className="block">{t("stressAudition.ipa")}
          <input className={control} type="text" value={ipa} aria-required="true" spellCheck={false} autoComplete="off" disabled={!!busy}
            maxLength={96} title={t("stressAudition.ipaHint")} onChange={e => { setIpa(e.target.value); reset(); }} />
          <span className="block text-[var(--color-muted)]">{t("stressAudition.ipaRequired")}</span>
          <span className="block text-[var(--color-muted)]">{t("stressAudition.ipaHint")}</span>
        </label>}
        <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy || (mandarin ? !ipa : vowelIndex === "" || (list.mode === "drama_ipa" && !ipa))}
          onClick={e => { if (byPerson(e)) void choose(); }}>{t("stressAudition.preview")}</button>
      </>}
    </>}
    {preview && <div className="space-y-1">
      <dl className="break-words">
        <dt>{t("stressAudition.baseline")}</dt><dd className="font-mono whitespace-pre-wrap">{preview.current_preparation}</dd>
        <dt>{t("stressAudition.wire")}</dt><dd className="font-mono whitespace-pre-wrap">{preview.wire}</dd>
      </dl>
      <p>{t("stressAudition.settings", {voice: preview.voice, seed: number.format(preview.seed)})}</p>
      <p className="text-[var(--color-muted)]">{t(mandarin ? "pinyinTrial.listen" : "stressAudition.listenLimit")}</p>
      {!pair && <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy || rendered || !!agentAccess}
        onClick={e => { if (byPerson(e)) void render(); }}>{t("stressAudition.render")}</button>}
      {!pair && !rendered && !agentOffered && !agentAccess && <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy} title={t("stressAudition.agentHint")}
        onClick={e => {if (byPerson(e)) void findAgentRequests();}}>{t("stressAudition.agentFind")}</button>}
      {!agentAccess && agentRequests.length > 0 && <div className="space-y-1">
        <p className="text-[var(--color-muted)]">{t("stressAudition.agentHint")}</p>
        {agentRequests.map(req => <button type="button" {...PERSON_ONLY} key={req.public_id} className={button} disabled={!!busy}
          onClick={e => {if (byPerson(e)) void allowAgent(req.public_id);}}>
          {t("stressAudition.agentAllow", {code:req.display_code})}
        </button>)}
      </div>}
      {agentOffered && !pair && <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy}
        onClick={e => { if (byPerson(e)) void loadAgentPair(); }}>{t("stressAudition.agentLoad")}</button>}
    </div>}
    {agentAccess && <>
      <p className="text-[var(--color-muted)]">{t(agentAccess === "confirmed" ? "stressAudition.agentApproved" : "stressAudition.agentUnconfirmed")}</p>
      <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy}
        onClick={e => { if (byPerson(e)) void forgetAgent().then(() => {
          setAgentRequests([]); setError(""); setNotice(t("stressAudition.agentRevoked"));
        }).catch(() => setError(t("stressAudition.agentRevokeFailed"))); }}>
        {t("stressAudition.agentRevoke")}
      </button>
    </>}
    {busy === "render" && <button type="button" className={button} disabled={cancelRequested}
      title={jobId ? t("hint.cancelWork") : t("stressAudition.stopped")} onClick={cancel}>{t("audioTools.cancel")}</button>}
    {pair && preview && word && <>
      <p className="text-[var(--color-muted)]">{t("stressAudition.listen")}</p>
      <HighlightedLine text={text} word={word} />
      <p>{t("stressAudition.original")}</p>
      <audio ref={audioA} className="w-full" controls preload="auto" src={pair.original} aria-label={t("stressAudition.original")}
        onCanPlay={e => playable("original", e.currentTarget)} onError={audioFailed} onPlay={() => audioB.current?.pause()} />
      <p>{t("stressAudition.candidate")}</p>
      <audio ref={audioB} className="w-full" controls preload="auto" src={pair.candidate} aria-label={t("stressAudition.candidate")}
        onCanPlay={e => playable("candidate", e.currentTarget)} onError={audioFailed} onPlay={() => audioA.current?.pause()} />
      {mediaError && <p role="alert" className="text-[var(--color-warn)]">{t("stressAudition.decodeError")}</p>}
      {preview.mode === "drama_ipa" && <p className="text-[var(--color-muted)]">{t("stressAudition.dramaAdoptOnly")}</p>}
      {mandarin ? <button type="button" {...PERSON_ONLY} className={button} disabled={!!busy || mediaError || !mediaReady.original || !mediaReady.candidate}
        onClick={e=>{if(byPerson(e) && scope.isCurrent()) void adopt();}}>{t("stressAudition.adopt")}</button> :
      <StressAuditionReview key={preview.token} endpoint={root + "/jev"} token={preview.token} revision={snapshot.revision} take={snapshot.take}
        playable={!mediaError && mediaReady.original && mediaReady.candidate} busy={!!busy} isCurrent={scope.isCurrent} onAdopt={() => void adopt()} />}
    </>}
  </div>;
}
