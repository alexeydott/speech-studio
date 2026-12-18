import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api, apiFetch, BASE, JobCancelledError, postCoded } from "../../lib/api";
import { followJob } from "../../lib/followJob";
import { DICTIONARY_CHANGED, PROJECT_CHANGED, SETTINGS_CHANGED, VOICES_CHANGED, useChanged } from "../../lib/mcpBridge";
import type { ProjectSnapshotActivity } from "../../lib/useSpeechProject";
import { errorText } from "../../lib/voices";

type Method = "stress" | "drama_ipa";
type Snapshot = { revision: number; take: number };
type Word = { start: number; end: number; text: string; vowels: string[] };
type Options = Snapshot & { source: string; mode: Method; words: Word[] };
type Preview = Snapshot & { token: string; current_preparation: string; wire: string; original_audio_origin: "saved_take"; mode: Method; seed: number; voice: string };
type Pair = { original: string; candidate: string };

export type StressAuditionScope = {
  revision?: number;
  take?: number | null;
  activity: ProjectSnapshotActivity;
  isCurrent: () => boolean;
  adopt: (request: () => Promise<unknown>) => Promise<void>;
};

const button = "rounded border border-[var(--color-border)] px-2 py-1 text-[11px] hover:border-[var(--color-accent)] disabled:opacity-50";
const control = "w-full rounded border border-[var(--color-border)] bg-[var(--color-surface)] px-2 py-1";

type Props = { pid: string; bid: string; text: string; scope: StressAuditionScope };

export default function StressAudition({ pid, bid, text, scope }: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [epoch, setEpoch] = useState(0);
  const [latest, setLatest] = useState<number>();
  const [selected, setSelected] = useState(false);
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
  return <div className="border-t border-[var(--color-border)] pt-2 space-y-2">
    <button type="button" className={button} aria-expanded={open} title={t("stressAudition.hint")}
      onClick={() => { setOpen(!open); setSelected(false); }}>{t("stressAudition.title")}</button>
    {selected && <p role="status">{t("stressAudition.selected")}</p>}
    {open && (!current ? <p role="status" className="text-[11px]">{t("stressAudition.needsTake")}</p>
      : <AuditionForm key={JSON.stringify([pid, bid, revision, take, epoch, text])}
          pid={pid} bid={bid} text={text} snapshot={{revision, take}} scope={scope} onSelected={() => setSelected(true)} />)}
  </div>;
}

function AuditionForm({pid, bid, text, snapshot, scope, onSelected}: Props & {snapshot: Snapshot; onSelected: () => void}) {
  const { t, i18n } = useTranslation();
  const root = "/projects/" + encodeURIComponent(pid) + "/blocks/" + encodeURIComponent(bid) + "/stress-audition";
  const [list, setList] = useState<Options>();
  const [wordIndex, setWord] = useState("");
  const [vowelIndex, setVowel] = useState("");
  const [ipa, setIpa] = useState("");
  const [preview, setPreview] = useState<Preview>();
  const [pair, setPair] = useState<Pair>();
  const [mediaReady, setMediaReady] = useState({original: false, candidate: false});
  const [mediaError, setMediaError] = useState(false);
  const [busy, setBusy] = useState<"preview" | "render" | "adopt">();
  const [rendered, setRendered] = useState(false);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [jobId, setJobId] = useState<string>();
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
      if (job.current) void api.cancelJob(job.current).catch((e: unknown) => {
        console.info("Stress audition ended while closing the editor", e);
      });
    };
  }, []);
  useEffect(() => {
    const req = new AbortController();
    postCoded<Options>(root + "/words", { revision: snapshot.revision, take: snapshot.take }, req.signal).then(value => {
      if (!req.signal.aborted && value.revision === snapshot.revision && value.take === snapshot.take && value.source === text) setList(value);
    }).catch((e: unknown) => { if (!req.signal.aborted) setError(errorText(e)); });
    return () => req.abort();
  }, [root, text, snapshot.revision, snapshot.take]);
  useEffect(() => () => {
    if (pair) {
      URL.revokeObjectURL(pair.original);
      URL.revokeObjectURL(pair.candidate);
    }
  }, [pair]);

  const reset = () => { setPreview(undefined); setPair(undefined); setRendered(false); setError(""); setNotice(""); };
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
  const choose = async () => {
    if (!list || !word || wordIndex === "" || vowelIndex === "") return;
    const req = watch("preview");
    if (!req) return;
    setPreview(undefined);
    setPair(undefined);
    setRendered(false);
    try {
      const value = await postCoded<Preview>(root + "/preview", {
        snapshot, selection: {start: word.start, end: word.end, vowel: Number(vowelIndex),
          ...(list.mode === "drama_ipa" ? {ipa} : {})},
      }, req.signal);
      if (!req.signal.aborted && scope.isCurrent() && value.mode === list.mode && value.original_audio_origin === "saved_take" &&
          value.revision === snapshot.revision && value.take === snapshot.take) setPreview(value);
    } catch (e) {
      if (!req.signal.aborted) setError(errorText(e));
    } finally { finish(req); }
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
      const fetchAudio = async (side: "original" | "candidate") => {
        const response = await apiFetch(BASE + root + "/" + encodeURIComponent(preview.token) + "/audio/" + side, {signal: req.signal});
        if (!response.ok || response.headers.get("content-type") !== "audio/flac") throw new Error(t("stressAudition.audioError"));
        return response.blob();
      };
      const [a, b] = await Promise.all([fetchAudio("original"), fetchAudio("candidate")]);
      if (!req.signal.aborted && scope.isCurrent() && live.current) {
        setMediaReady({original: false, candidate: false});
        setMediaError(false);
        setPair({original: URL.createObjectURL(a), candidate: URL.createObjectURL(b)});
      }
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

  return <div className="space-y-2 text-[11px]">
    <p className="text-[var(--color-muted)]">{t("stressAudition.hint")}</p>
    {error && <p role="alert" className="text-[var(--color-warn)] break-words">{error}</p>}
    {notice && <p role="status">{notice}</p>}
    {!list && !error && <p role="status">{t("dramaIpa.loading")}</p>}
    {list && <>
      <p>{list.mode === "stress" ? t("stressAudition.mode_stress") : t("stressAudition.mode_drama_ipa")}</p>
      {list.words.length === 0 ? <p role="status">{t("stressAudition.noWords")}</p> :
        <label className="block">{t("stressAudition.word")}
          <select className={control} value={wordIndex} disabled={!!busy} title={t("stressAudition.wordHint")} onChange={e => {
            setWord(e.target.value); setVowel(""); setIpa(""); reset();
          }}>
            <option value="">{t("stressAudition.choose")}</option>
            {list.words.map((w, i) => <option value={i} key={w.start}>{t("stressAudition.occurrence", {word: w.text, position: number.format(w.start + 1)})}</option>)}
          </select>
        </label>}
      {wordIndex !== "" && word && <>
        <p className="whitespace-pre-wrap break-words">
          {Array.from(text).slice(0, word.start).join("")}
          <strong className="text-[var(--color-accent)]">{word.text}</strong>
          {Array.from(text).slice(word.end).join("")}
        </p>
        <label className="block">{t("stressAudition.vowel")}
          <select className={control} value={vowelIndex} disabled={!!busy} title={t("stressAudition.vowelHint")}
            onChange={e => { setVowel(e.target.value); reset(); }}>
            <option value="">{t("stressAudition.choose")}</option>
            {word.vowels.map((v, i) => <option key={i} value={i}>{number.format(i + 1)}. {v}</option>)}
          </select>
        </label>
        {list.mode === "drama_ipa" && <label className="block">{t("stressAudition.ipa")}
          <input className={control} type="text" value={ipa} spellCheck={false} autoComplete="off" disabled={!!busy}
            maxLength={96} title={t("stressAudition.ipaHint")} onChange={e => { setIpa(e.target.value); reset(); }} />
          <span className="text-[var(--color-muted)]">{t("stressAudition.ipaHint")}</span>
        </label>}
        <button type="button" className={button} disabled={!!busy || vowelIndex === "" || (list.mode === "drama_ipa" && !ipa)}
          onClick={() => void choose()}>{t("stressAudition.preview")}</button>
      </>}
    </>}
    {preview && <div className="space-y-1">
      <dl className="break-words">
        <dt>{t("stressAudition.baseline")}</dt><dd className="font-mono whitespace-pre-wrap">{preview.current_preparation}</dd>
        <dt>{t("stressAudition.wire")}</dt><dd className="font-mono whitespace-pre-wrap">{preview.wire}</dd>
      </dl>
      <p>{t("stressAudition.settings", {voice: preview.voice, seed: number.format(preview.seed)})}</p>
      {!pair && <button type="button" className={button} disabled={!!busy || rendered} onClick={() => void render()}>{t("stressAudition.render")}</button>}
    </div>}
    {busy === "render" && <button type="button" className={button} disabled={cancelRequested}
      title={jobId ? t("hint.cancelWork") : t("stressAudition.stopped")} onClick={cancel}>{t("audioTools.cancel")}</button>}
    {pair && <>
      <p className="text-[var(--color-muted)]">{t("stressAudition.listen")}</p>
      <p>{t("stressAudition.original")}</p>
      <audio ref={audioA} className="w-full" controls preload="auto" src={pair.original} aria-label={t("stressAudition.original")}
        onCanPlay={e => playable("original", e.currentTarget)} onError={audioFailed} onPlay={() => audioB.current?.pause()} />
      <p>{t("stressAudition.candidate")}</p>
      <audio ref={audioB} className="w-full" controls preload="auto" src={pair.candidate} aria-label={t("stressAudition.candidate")}
        onCanPlay={e => playable("candidate", e.currentTarget)} onError={audioFailed} onPlay={() => audioA.current?.pause()} />
      {mediaError && <p role="alert" className="text-[var(--color-warn)]">{t("stressAudition.decodeError")}</p>}
      <button type="button" className={button} disabled={!!busy || mediaError || !mediaReady.original || !mediaReady.candidate} title={t("stressAudition.adoptHint")}
        onClick={() => void adopt()}>{t("stressAudition.adopt")}</button>
    </>}
  </div>;
}
