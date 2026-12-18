//! A window-owned candidate for exactly one word, separate from saved takes until selected.
#[cfg(test)]
mod tests;
mod words;

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

use super::{
    drama_ipa::{self, runtime, Mode},
    drama_ipa_provenance as files,
    jobs::{self as speech, SpeechPaths, SR},
    preparation,
    project::{Block, SpeechProject, Take},
    review_montage, storage, text,
};
use crate::{
    app::{AppState, McpCall},
    engines::{self, qwen_tts, supertonic, tts_host},
    jobs,
    text::{markup::Piece, pron_dict},
};

const MAX_SOURCE: usize = 400;
const MAX_SECONDS: usize = 32;
const TTL: Duration = Duration::from_secs(10 * 60);
const MAX_SLOTS: usize = 8;

#[derive(Debug)]
pub(crate) struct Error(StatusCode, &'static str, String);
type Result<T> = std::result::Result<T, Error>;

impl Error {
    fn stale() -> Self {
        Self(
            StatusCode::CONFLICT,
            "stress_audition_changed",
            t!("speech-fragment-edited"),
        )
    }
    fn scope() -> Self {
        Self(
            StatusCode::UNPROCESSABLE_ENTITY,
            "stress_audition_scope",
            t!("stress-audition-scope"),
        )
    }
    fn selection() -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            "stress_audition_selection",
            t!("stress-audition-selection"),
        )
    }
    fn detail(error: String) -> Self {
        Self(
            StatusCode::UNPROCESSABLE_ENTITY,
            "stress_audition_error",
            error,
        )
    }
    fn unavailable() -> Self {
        Self(
            StatusCode::UNPROCESSABLE_ENTITY,
            "stress_audition_engine",
            t!("stress-audition-engine"),
        )
    }
    fn join() -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "stress_audition_error",
            t!("stress-audition-failed"),
        )
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"code":self.1,"detail":self.2})),
        )
            .into_response()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    workspace: PathBuf,
    window: Uuid,
    pid: String,
    bid: String,
}

impl Scope {
    fn from_http(
        st: &AppState,
        headers: &HeaderMap,
        agent: Option<Extension<McpCall>>,
        (pid, bid): (String, String),
    ) -> Result<Self> {
        let window = headers
            .get("x-speech-window")
            .and_then(|v| v.to_str().ok())
            .and_then(|value| Uuid::parse_str(value).ok())
            .filter(|v| !v.is_nil());
        let Some(window) = window.filter(|_| agent.is_none()) else {
            return Err(Error(
                StatusCode::FORBIDDEN,
                "stress_audition_window",
                t!("stress-audition-window"),
            ));
        };
        if !super::project::is_pid(&pid)
            || bid.is_empty()
            || bid.len() > 96
            || !bid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(Error::selection());
        }
        Ok(Self {
            workspace: st.workspace.clone(),
            window,
            pid,
            bid,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    revision: u64,
    take: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    Stress,
    DramaIpa,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preview {
    snapshot: Snapshot,
    selection: words::Selection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Token {
    token: String,
}

fn token(value: &str) -> Result<Uuid> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(Error::selection)
}
#[derive(Clone, PartialEq)]
struct Identity {
    key: String,
    engine: String,
    model: String,
    voice: String,
    voice_tag: String,
    ref_limit: f64,
    params: tts_host::Params,
    method: Method,
}

struct Plan {
    snapshot: Snapshot,
    source: String,
    original_sha: blake3::Hash,
    exact: String,
    lexical: String,
    identity: Identity,
}

#[derive(Clone)]
struct Sound {
    samples: usize,
    seconds: f64,
    tidy: f64,
    flac: Bytes,
}

struct Entry {
    scope: Scope,
    token: Uuid,
    expires: Instant,
    plan: Arc<Plan>,
    started: bool,
    sound: Option<Sound>,
}

static CACHE: LazyLock<Mutex<Vec<Entry>>> = LazyLock::new(Default::default);

fn cache() -> Result<std::sync::MutexGuard<'static, Vec<Entry>>> {
    let mut entries = CACHE.lock().map_err(|_| Error::join())?;
    let now = Instant::now();
    entries.retain(|entry| entry.expires > now);
    Ok(entries)
}

fn entry<'a>(entries: &'a mut [Entry], scope: &Scope, token: Uuid) -> Result<&'a mut Entry> {
    entries
        .iter_mut()
        .find(|entry| &entry.scope == scope && entry.token == token)
        .ok_or_else(Error::stale)
}

fn find<'a>(
    project: &'a SpeechProject,
    scope: &Scope,
    req: Snapshot,
) -> Result<(&'a Block, &'a Take)> {
    let block = project
        .blocks()
        .find(|b| b.id == scope.bid && !b.hidden && b.active == Some(req.take))
        .ok_or_else(Error::stale)?;
    let take = block
        .takes
        .iter()
        .find(|t| t.n == req.take)
        .ok_or_else(Error::stale)?;
    if block.text != take.text || !take.flawed.is_empty() {
        return Err(Error::stale());
    }
    Ok((block, take))
}

fn read_project(p: &SpeechPaths, scope: &Scope, req: Snapshot) -> Result<SpeechProject> {
    let (project, revision) =
        storage::load_with_revision(&p.workspace, &scope.pid).map_err(Error::detail)?;
    if revision != req.revision {
        return Err(Error::stale());
    }
    find(&project, scope, req)?;
    Ok(project)
}

fn provisional_method(p: &SpeechPaths, engine: &str) -> Result<(Method, Option<String>)> {
    match engine {
        supertonic::ENGINE | qwen_tts::ENGINE_STRESS
            if engines::get(engine).is_some_and(|m| m.reads.stress) =>
        {
            Ok((Method::Stress, None))
        }
        engines::models::DRAMA_TTS => {
            let tag = runtime::projected_model(&p.models_root)
                .filter(|t| t.contains(drama_ipa::DLL_EXPERIMENT))
                .ok_or_else(Error::unavailable)?;
            Ok((Method::DramaIpa, Some(tag)))
        }
        _ => Err(Error::unavailable()),
    }
}

fn identity(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    take: &Take,
) -> Result<Identity> {
    if project.settings.drama_ipa_trial.is_some()
        || project.settings.continuation
        || block.own_ref.is_some()
        || block.match_previous
        || !block.direction.trim().is_empty()
        || block.start.is_some()
        || block.end.is_some()
        || take.cut.is_some()
        || super::project::acting::binding(project, block).is_some()
        || block.text.len() > 2 * MAX_SOURCE
        || block.text.chars().count() > MAX_SOURCE
        || !crate::text::stress::is_russian(&block.text, project.lang_of(block))
    {
        return Err(Error::scope());
    }
    let engine = project.engine_of(block);
    let (method, drama_model) = provisional_method(p, engine)?;
    let voice = project
        .voice_of(block)
        .or_else(|| {
            (engine == supertonic::ENGINE)
                .then(|| {
                    engines::get(engine)?
                        .presets
                        .first()
                        .map(|p| p.id.to_owned())
                })
                .flatten()
        })
        .ok_or_else(Error::unavailable)?;
    if engine == supertonic::ENGINE {
        if !engines::get(engine).is_some_and(|m| m.presets.iter().any(|p| p.id == voice)) {
            return Err(Error::unavailable());
        }
    } else {
        crate::voices::require_visible_voice(&p.voices_dir, &voice).map_err(Error::detail)?;
        if crate::voices::read_card(&p.voices_dir, &voice)
            .map_err(Error::detail)?
            .rotate
            || crate::voices::read_transcript(&p.voices_dir, &voice)
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(Error::unavailable());
        }
    }
    let key = speech::block_key(p, project, block).map_err(Error::detail)?;
    let ordinary_model = speech::engine_tag(p, project, engine);
    let model = drama_model.unwrap_or_else(|| ordinary_model.clone());
    if take.key != key
        || take.voice != voice
        || (take.engine != ordinary_model && take.engine != model)
    {
        return Err(Error::stale());
    }
    let mut params = project.params_of(block).clone();
    params.seed_mode = "fixed".into();
    params.seed = take.seed;
    params.temperature = take.temperature;
    params.top_k = take.top_k;
    params.top_p = take.top_p;
    params.max_tokens = take.max_tokens;
    params.checked().map_err(Error::detail)?;
    let ref_limit = speech::synth_ref_limit(p, engine);
    if !ref_limit.is_finite() || !(1.0..=60.0).contains(&ref_limit) {
        return Err(Error::scope());
    }
    let voice_tag = if engine == supertonic::ENGINE {
        String::new()
    } else {
        super::voice_tag(&p.voices_dir, Some(&voice))
    };
    Ok(Identity {
        key,
        model,
        engine: engine.into(),
        voice,
        voice_tag,
        ref_limit,
        params,
        method,
    })
}

fn original(p: &SpeechPaths, scope: &Scope, take: &Take) -> Result<Bytes> {
    let path = review_montage::take_path(p, &scope.pid, take).map_err(|_| Error::stale())?;
    files::audio_bytes(&path, take.bytes)
        .map(Bytes::from)
        .map_err(|_| Error::stale())
}

fn source_audio(
    p: &SpeechPaths,
    scope: &Scope,
    project: &SpeechProject,
    plan: &Plan,
) -> Result<Bytes> {
    let (block, take) = find(project, scope, plan.snapshot)?;
    if block.text != plan.source || identity(p, project, block, take)? != plan.identity {
        return Err(Error::stale());
    }
    let audio = original(p, scope, take)?;
    if blake3::hash(&audio) != plan.original_sha
        || crate::app::revision(&scope.pid) != plan.snapshot.revision
    {
        return Err(Error::stale());
    }
    Ok(audio)
}

fn one_phrase(value: &str, engine: &str) -> Result<String> {
    let [Piece::Say(say)]: [Piece; 1] =
        text::pieces(value).try_into().map_err(|_| Error::scope())?
    else {
        return Err(Error::scope());
    };
    let (wire, _) = text::for_engine(&say, "ru", engine);
    let manifest = engines::get(engine).ok_or_else(Error::unavailable)?;
    let [(phrase, 0)]: [(String, u32); 1] = text::phrases(&wire, manifest.max_chars)
        .try_into()
        .map_err(|_| Error::scope())?
    else {
        return Err(Error::scope());
    };
    Ok(phrase)
}

fn preview(p: &SpeechPaths, scope: Scope, req: Preview) -> Result<Value> {
    let project = read_project(p, &scope, req.snapshot)?;
    let (block, take) = find(&project, &scope, req.snapshot)?;
    let id = identity(p, &project, block, take)?;
    if id.method == Method::DramaIpa
        && runtime::Dll::verify(&p.models_root, Mode::Ipa)
            .map_err(Error::detail)?
            .tag
            != id.model
    {
        return Err(Error::stale());
    }
    let compiled = pron_dict::compiled_with_global(&p.repo_root, &project.dictionary)
        .map_err(Error::detail)?;
    let opts = preparation::opts(
        p,
        &project,
        "ru",
        &id.engine,
        Some(&id.voice),
        &[],
        project.settings.auto_stress,
    );
    let prepared =
        preparation::prepare_compiled(&block.text, &opts, &compiled).map_err(Error::detail)?;
    let baseline = one_phrase(&prepared.text, &id.engine)?;
    let exact = match id.method {
        Method::Stress => {
            let overlay = words::overlay(&block.text, &prepared.text, &req.selection, false)
                .ok_or_else(Error::selection)?;
            one_phrase(&overlay, &id.engine)?
        }
        Method::DramaIpa => words::overlay(&block.text, &baseline, &req.selection, true)
            .ok_or_else(Error::selection)?,
    };
    if exact == baseline {
        return Err(Error::selection());
    }
    let original_sha = blake3::hash(&original(p, &scope, take)?);
    if crate::app::revision(&scope.pid) != req.snapshot.revision {
        return Err(Error::stale());
    }
    let token = Uuid::new_v4();
    let response = json!({"token":token.to_string(),"baseline":baseline,"wire":exact,"mode":id.method,"seed":id.params.seed,
        "voice":id.voice,"revision":req.snapshot.revision,"take":req.snapshot.take});
    let plan = Plan {
        snapshot: req.snapshot,
        source: block.text.clone(),
        original_sha,
        lexical: text::visible(&baseline),
        exact,
        identity: id,
    };
    let mut entries = cache()?;
    entries.retain(|e| e.scope != scope);
    if entries.len() >= MAX_SLOTS {
        entries.remove(0);
    }
    entries.push(Entry {
        scope,
        token,
        expires: Instant::now() + TTL,
        plan: Arc::new(plan),
        started: false,
        sound: None,
    });
    Ok(response)
}

fn synth(p: &SpeechPaths, plan: &Plan) -> std::result::Result<tts_host::Synth, String> {
    let id = &plan.identity;
    let drama = (id.method == Method::DramaIpa)
        .then(|| runtime::Assets::prepare(p, Mode::Ipa, &id.voice, id.ref_limit, &id.params))
        .transpose()?
        .map(Arc::new);
    let mut prepared_ref = None;
    let engine = match id.engine.as_str() {
        engines::models::DRAMA_TTS => {
            let a = drama.as_ref().ok_or_else(|| t!("stress-audition-engine"))?;
            if a.dll.tag != id.model || a.voice_revision != id.voice_tag {
                return Err(t!("speech-fragment-edited"));
            }
            tts_host::drama_for_trial(&p.models_root, Some(a))?
        }
        supertonic::ENGINE => tts_host::supertonic(&p.repo_root, &p.models_root)?,
        qwen_tts::ENGINE_STRESS => {
            let quant = id
                .model
                .strip_prefix(&format!("{}:", id.engine))
                .ok_or_else(|| t!("stress-audition-engine"))?;
            let (wav, transcript) = crate::voices::prepare_reference(
                &p.voices_dir,
                &id.voice,
                id.ref_limit,
                plan.snapshot.take,
            )?;
            prepared_ref = Some((
                wav,
                transcript
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| t!("stress-audition-engine"))?,
            ));
            tts_host::qwen_at(&p.models_root, true, true, Some(quant))?
        }
        _ => return Err(t!("stress-audition-engine")),
    };
    jobs::check_cancelled()?;
    let reference = drama
        .as_ref()
        .map(|a| (a.wav.as_path(), a.transcript.as_str()))
        .or_else(|| {
            prepared_ref
                .as_ref()
                .map(|(wav, tx)| (wav.as_path(), tx.as_str()))
        });
    let recommended = engines::recommended_sampling(&id.engine, &id.params);
    let req = tts_host::Request {
        pace: if id.engine == supertonic::ENGINE {
            tts_host::pace_of(id.params.speed)
        } else {
            1.0
        },
        text: if drama.is_some() {
            &plan.lexical
        } else {
            &plan.exact
        },
        lang: "ru",
        ref_wav: reference.map(|a| a.0),
        ref_text: reference.map(|a| a.1),
        preset: (id.engine == supertonic::ENGINE).then_some(id.voice.as_str()),
        instruct: None,
        params: &id.params,
        recommended: &recommended,
        fresh_seed: id.params.seed,
        live: None,
        operation: "manual-stress-audition",
        phrase_index: 1,
        phrase_count: 1,
    };
    match drama.as_ref() {
        Some(assets) => tts_host::synth_trial(&engine, &req, &plan.exact, assets),
        None => tts_host::synth_once(&engine, &req),
    }
}

fn render(
    p: &SpeechPaths,
    scope: &Scope,
    token: Uuid,
    render: impl FnOnce(&SpeechPaths, &Plan) -> std::result::Result<tts_host::Synth, String>,
) -> Result<Value> {
    let plan = {
        let mut entries = cache()?;
        let entry = entry(&mut entries, scope, token)?;
        if entry.started {
            return Err(Error::stale());
        }
        entry.started = true;
        entry.plan.clone()
    };
    let verify = || {
        let project = read_project(p, scope, plan.snapshot)?;
        source_audio(p, scope, &project, &plan).map(|_| ())
    };
    verify()?;
    jobs::check_cancelled().map_err(Error::detail)?;
    let made = render(p, &plan).map_err(Error::detail)?;
    jobs::check_cancelled().map_err(Error::detail)?;
    if made.flawed.is_some()
        || !(8_000..=192_000).contains(&made.sr)
        || made.samples.is_empty()
        || made.samples.len() > made.sr as usize * MAX_SECONDS
        || made.samples.iter().any(|v| !v.is_finite())
        || made.samples.iter().all(|x| x.abs() < 0.001)
        || made.seed != plan.identity.params.seed
    {
        return Err(Error::detail(t!("stress-audition-failed")));
    }
    let samples = speech::resample_to(made.samples, made.sr);
    let tidy = crate::audio::trim::tidy(&samples, SR).samples.len() as f64 / f64::from(SR);
    let dir = tempfile::tempdir().map_err(|e| Error::detail(e.to_string()))?;
    let tmp = dir.path().join("candidate.flac");
    speech::write_flac(&samples, &tmp).map_err(Error::detail)?;
    let size = tmp
        .metadata()
        .map_err(|e| Error::detail(e.to_string()))?
        .len();
    let flac = files::audio_bytes(&tmp, size)
        .map(Bytes::from)
        .map_err(|e| Error::detail(e.to_string()))?;
    verify()?;
    let mut entries = cache()?;
    let entry = entry(&mut entries, scope, token)?;
    if let Some(job) = jobs::current() {
        job.begin_commit().map_err(Error::detail)?;
    }
    entry.sound = Some(Sound {
        samples: samples.len(),
        seconds: made.seconds,
        tidy,
        flac,
    });
    Ok(json!({"ready":true}))
}

fn ready(scope: &Scope, token: Uuid) -> Result<(Arc<Plan>, Sound)> {
    let mut entries = cache()?;
    let e = entry(&mut entries, scope, token)?;
    Ok((e.plan.clone(), e.sound.clone().ok_or_else(Error::stale)?))
}

fn adopt(p: &SpeechPaths, scope: &Scope, token: Uuid) -> Result<Value> {
    let (plan, sound) = ready(scope, token)?;
    storage::with_writer(&p.workspace, &scope.pid, || {
        let mut project = read_project(p, scope, plan.snapshot)?;
        source_audio(p, scope, &project, &plan)?;
        if plan.identity.method == Method::DramaIpa
            && runtime::Dll::verify(&p.models_root, Mode::Ipa)
                .map_err(Error::detail)?
                .tag
                != plan.identity.model
        {
            return Err(Error::stale());
        }
        let mut entries = cache()?;
        let e = entry(&mut entries, scope, token)?;
        if !Arc::ptr_eq(&e.plan, &plan) || e.sound.is_none() {
            return Err(Error::stale());
        }
        let dir = speech::takes_dir(p, &scope.pid);
        let block = project.block_mut(&scope.bid).ok_or_else(Error::stale)?;
        let number = files::next_number(&dir, block).map_err(Error::detail)?;
        let take = Take {
            n: number,
            file: format!("{}-{number}.flac", block.id),
            created: super::project::now(),
            source: "stress_audition".into(),
            duration: sound.samples as f64 / f64::from(SR),
            tidy: Some(sound.tidy),
            tidy_pauses: Some(sound.tidy),
            synth_secs: sound.seconds,
            seed: plan.identity.params.seed,
            temperature: plan.identity.params.temperature,
            top_k: plan.identity.params.top_k,
            top_p: plan.identity.params.top_p,
            max_tokens: plan.identity.params.max_tokens,
            text: block.text.clone(),
            spoken: plan.lexical.clone(),
            engine: plan.identity.model.clone(),
            voice: plan.identity.voice.clone(),
            key: plan.identity.key.clone(),
            bytes: sound.flac.len() as u64,
            fit_stretch: 1.0,
            inserted_silence: Some(0.0),
            inserted_silence_inner: Some(0.0),
            ..Default::default()
        };
        let installed =
            files::publish_audio(&dir, &take.file, &sound.flac, || false).map_err(Error::detail)?;
        block.takes.push(take.clone());
        block.active = Some(number);
        block.approved_take = Some(number);
        block.approved_take_inferred = false;
        block.review = "approved".into();
        block.pinned = block.pinned.map(|_| number);
        block.error = None;
        let saved = storage::save_checked_revision(
            &p.workspace,
            &scope.pid,
            &project,
            plan.snapshot.revision,
        );
        if let Err(error) = saved {
            let undo = storage::load(&p.workspace, &scope.pid)
                .and_then(|saved| files::retract(&dir, &take, &saved, &installed));
            return Err(Error::detail(match undo {
                Ok(()) => error,
                Err(undo) => format!("{error}; {undo}"),
            }));
        }
        entries.retain(|e| e.token != token);
        Ok(json!({"take":number}))
    })
}

async fn blocking(work: impl FnOnce() -> Result<Value> + Send + 'static) -> Result<Response> {
    let value = tokio::task::spawn_blocking(crate::app::carry(work))
        .await
        .map_err(|_| Error::join())??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}

pub(crate) async fn list_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Snapshot>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let p = super::api::paths(&st);
    blocking(move || {
        let project = read_project(&p, &scope, req)?;
        let (block, take) = find(&project, &scope, req)?;
        let id = identity(&p, &project, block, take)?;
        let words: Vec<_> = words::words(&block.text).ok_or_else(Error::scope)?.into_iter().filter(words::Word::eligible).collect();
        Ok(json!({"mode":id.method,"source":block.text,"words":words,"take":take.n,"revision":req.revision}))
    }).await
}

pub(crate) async fn preview_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Preview>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let p = super::api::paths(&st);
    blocking(move || preview(&p, scope, req)).await
}

pub(crate) async fn render_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Token>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    {
        let mut entries = cache()?;
        if entry(&mut entries, &scope, token)?.started {
            return Err(Error::stale());
        }
    }
    let p = super::api::paths(&st);
    let meta = jobs::JobMeta::new(jobs::JobKind::Synth, Some(&scope.pid));
    let result = st
        .jobs
        .enqueue(
            meta,
            Box::new(move |_| render(&p, &scope, token, synth).map_err(|e| e.2)),
        )
        .await;
    Ok(match result {
        Ok(job_id) => Json(json!({"job_id":job_id})).into_response(),
        Err(e) => crate::app::enqueue_error(e),
    })
}

pub(crate) async fn audio_route(
    State(st): State<AppState>,
    Path((pid, bid, raw_token, side)): Path<(String, String, String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
) -> Result<Response> {
    if !matches!(side.as_str(), "original" | "candidate") {
        return Err(Error::selection());
    }
    let scope = Scope::from_http(&st, &headers, agent, (pid, bid))?;
    let token = token(&raw_token)?;
    let p = super::api::paths(&st);
    let bytes = tokio::task::spawn_blocking(crate::app::carry(move || -> Result<Bytes> {
        let (plan, sound) = ready(&scope, token)?;
        let project = read_project(&p, &scope, plan.snapshot)?;
        let before = source_audio(&p, &scope, &project, &plan)?;
        let mut entries = cache()?;
        entry(&mut entries, &scope, token)?;
        Ok(if side == "original" {
            before
        } else {
            sound.flac
        })
    }))
    .await
    .map_err(|_| Error::join())??;
    Ok((
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_TYPE, "audio/flac"),
        ],
        bytes,
    )
        .into_response())
}

pub(crate) async fn adopt_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Token>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    let p = super::api::paths(&st);
    blocking(move || adopt(&p, &scope, token)).await
}
