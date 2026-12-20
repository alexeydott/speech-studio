//! A window-owned candidate for exactly one word, separate from saved takes until selected.
#[cfg(all(test, windows))]
mod tests;
pub(crate) mod agent;
pub(crate) mod jev;
mod words;
mod mandarin;
pub(crate) mod pinyin_receipt;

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
    engines::{self, supertonic, tts_host},
    jobs,
    text::{markup::Piece, pron_dict},
};

const MAX_SOURCE: usize = 400;
const MAX_SECONDS: usize = 32;
const PREVIEW_TTL: Duration = Duration::from_secs(3 * 60);
const READY_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_SLOTS: usize = 8;

#[derive(Debug)]
pub(crate) struct Error(pub(super) StatusCode, &'static str, String);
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
    fn scope_for(lang:&str)->Self {
        if lang=="zh" { Self(StatusCode::UNPROCESSABLE_ENTITY,"mandarin_pinyin_scope",t!("mandarin-pinyin-scope")) } else { Self::scope() }
    }
    fn selection() -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            "stress_audition_selection",
            t!("stress-audition-selection"),
        )
    }
    fn mandarin_selection() -> Self {
        Self(StatusCode::BAD_REQUEST, "mandarin_pinyin_selection", t!("mandarin-pinyin-selection"))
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
    fn busy() -> Self {
        Self(
            StatusCode::TOO_MANY_REQUESTS,
            "stress_audition_busy",
            t!("stress-audition-busy"),
        )
    }
    fn forbidden() -> Self {
        Self(StatusCode::FORBIDDEN, "stress_audition_window", t!("stress-audition-window"))
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"error":self.1,"detail":self.2})),
        )
            .into_response()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Scope {
    workspace: PathBuf,
    window: Uuid,
    pid: String,
    bid: String,
}

impl Scope {
    pub(super) fn project_block(&self) -> (&str, &str) {
        (&self.pid, &self.bid)
    }

    pub(super) fn same_project_block(&self, other: &Self) -> bool {
        self.workspace == other.workspace && self.pid == other.pid && self.bid == other.bid
    }

    pub(super) fn from_http(
        st: &AppState,
        headers: &HeaderMap,
        agent: Option<Extension<McpCall>>,
        path: (String, String),
    ) -> Result<Self> {
        let window = headers
            .get("x-speech-window")
            .and_then(|v| v.to_str().ok())
            .and_then(|value| Uuid::parse_str(value).ok())
            .filter(|v| !v.is_nil());
        let Some(window) = window.filter(|_| agent.is_none() && !headers.contains_key("x-speech-agent")) else {
            return Err(Error(
                StatusCode::FORBIDDEN,
                "stress_audition_window",
                t!("stress-audition-window"),
            ));
        };
        Self::new(st, window, path)
    }

    fn new(st: &AppState, window: Uuid, (pid, bid): (String, String)) -> Result<Self> {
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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    revision: u64,
    take: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WordQuery {
    revision: Option<u64>,
    take: Option<u32>,
    #[serde(default)]
    verify_available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    Stress,
    DramaIpa,
    DramaPinyin,
}

impl Method {
    fn native(self) -> Option<Mode> {
        match self { Self::DramaIpa => Some(Mode::Ipa), Self::DramaPinyin => Some(Mode::MandarinPinyin), Self::Stress => None }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Selection {
    Russian(words::Selection),
    Mandarin(mandarin::Selection),
}
impl Selection {
    fn overlay(&self, method: Method, source: &str, prepared: &str) -> Result<String> {
        match (self,method) {
            (Self::Russian(s), Method::Stress | Method::DramaIpa) => words::overlay(source, prepared, s, method == Method::DramaIpa),
            (Self::Mandarin(s), Method::DramaPinyin) => s.overlay(source,prepared),
            _ => None,
        }.ok_or_else(|| if method == Method::DramaPinyin { Error::mandarin_selection() } else { Error::selection() })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preview {
    snapshot: Snapshot,
    selection: Selection,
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
    language: String,
    preparation_voice: Option<String>,
    voice: String,
    voice_tag: String,
    ref_limit: f64,
    params: tts_host::Params,
    method: Method,
}

impl Identity {
    fn render_language(&self) -> &str {
        if self.language == "auto" {
            ""
        } else {
            &self.language
        }
    }
}

struct Plan {
    snapshot: Snapshot,
    source: String,
    original_sha: blake3::Hash,
    exact: String,
    baseline: String,
    lexical: String,
    identity: Identity,
    listening: Option<words::ListeningTarget>,
    selection: Selection,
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
    expires: Option<Instant>,
    plan: Arc<Plan>,
    started: bool,
    sound: Option<Sound>,
    result: Option<tokio::sync::oneshot::Receiver<std::result::Result<Value, String>>>,
    advisory: Option<jev::Advisory>,
    grant: Option<agent::Grant>,
}

static CACHE: LazyLock<Mutex<Vec<Entry>>> = LazyLock::new(Default::default);

fn cache() -> Result<std::sync::MutexGuard<'static, Vec<Entry>>> {
    let mut entries = CACHE.lock().map_err(|_| Error::join())?;
    prune(&mut entries, Instant::now());
    Ok(entries)
}

fn prune(entries: &mut Vec<Entry>, now: Instant) {
    entries.retain_mut(|entry| {
        if let Some(result) = &mut entry.result {
            use tokio::sync::oneshot::error::TryRecvError;
            match result.try_recv() {
                Ok(Ok(_)) => entry.result = None,
                Ok(Err(_)) | Err(TryRecvError::Closed) => return false,
                Err(TryRecvError::Empty) => {}
            }
        }
        jev::prune(&mut entry.advisory);
        entry.expires.is_none_or(|end| end > now)
    });
}

fn store_preview(entries: &mut Vec<Entry>, next: Entry) -> Result<()> {
    if entries
        .iter()
        .any(|entry| entry.scope == next.scope && entry.expires.is_none())
    {
        return Err(Error::busy());
    }
    entries.retain(|entry| entry.scope != next.scope);
    if entries.len() >= MAX_SLOTS {
        return Err(Error::busy());
    }
    entries.push(next);
    Ok(())
}

struct Reservation {
    scope: Scope,
    token: Uuid,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut entries) = CACHE.lock() {
            entries.retain(|entry| {
                !(entry.token == self.token && entry.scope == self.scope && entry.sound.is_none())
            });
        }
    }
}

fn reserve(scope: Scope, token: Uuid, lease: Option<&agent::Lease>) -> Result<Reservation> {
    let mut entries = cache()?;
    let e = entry(&mut entries, &scope, token)?;
    agent::check(e, lease)?;
    if e.started {
        return Err(Error::stale());
    }
    e.started = true;
    e.expires = None;
    Ok(Reservation { scope, token })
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

fn provisional_method(p: &SpeechPaths, engine: &str, lang: &str) -> Result<(Method, Option<String>)> {
    if !cfg!(windows) {
        return Err(Error::unavailable());
    }
    match engine {
        supertonic::ENGINE if lang != "zh" && engines::get(engine).is_some_and(|m| m.reads.stress) => {
            Ok((Method::Stress, None))
        }
        engines::models::DRAMA_TTS => {
            let (method, mode) = if lang == "zh" { (Method::DramaPinyin, Mode::MandarinPinyin) } else { (Method::DramaIpa, Mode::Ipa) };
            let tag = runtime::projected_model(&p.models_root, mode).ok_or_else(Error::unavailable)?;
            Ok((method, Some(tag)))
        }
        _ => Err(Error::unavailable()),
    }
}

fn linked_successor(project: &SpeechProject, bid: &str) -> bool {
    project
        .chapters
        .iter()
        .find_map(|chapter| {
            let at = chapter.blocks.iter().position(|b| b.id == bid)?;
            Some(
                chapter.blocks[at + 1..]
                    .iter()
                    .find(|b| !b.hidden)
                    .is_some_and(|b| {
                        b.match_previous && project.engine_of(b) == engines::models::DRAMA_TTS
                    }),
            )
        })
        .unwrap_or(false)
}

fn resolve_trial_inventory(p: &SpeechPaths, engine: &str) -> Result<()> {
    if engine == engines::models::DRAMA_TTS {
        runtime::resolve_for_audition(&p.models_root).map_err(Error::detail)?;
    }
    Ok(())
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
        || block.text.len() > (if project.lang_of(block) == "zh" { 4 } else { 2 }) * MAX_SOURCE
        || block.text.chars().count() > MAX_SOURCE
        || (project.lang_of(block) != "zh" && !crate::text::stress::is_russian(&block.text, project.lang_of(block)))
    {
        return Err(Error::scope_for(project.lang_of(block)));
    }
    let engine = project.engine_of(block);
    let (method, drama_model) = provisional_method(p, engine, project.lang_of(block))?;
    let language = project.lang_of(block).to_owned();
    if method == Method::DramaIpa && language != "ru" {
        return Err(Error::detail(t!("stress-audition-language")));
    }
    if method.native().is_some() && linked_successor(project, &block.id) {
        return Err(Error::detail(t!("stress-audition-linked")));
    }
    let preparation_voice = project.voice_of(block);
    let voice = preparation_voice
        .clone()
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
        return Err(Error::scope_for(project.lang_of(block)));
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
        language,
        preparation_voice,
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

fn one_phrase(value: &str, engine: &str, lang: &str) -> Result<String> {
    let [Piece::Say(say)]: [Piece; 1] =
        text::pieces(value).try_into().map_err(|_| Error::scope_for(lang))?
    else {
        return Err(Error::scope_for(lang));
    };
    let (wire, _) = text::for_engine(&say, lang, engine);
    let manifest = engines::get(engine).ok_or_else(Error::unavailable)?;
    let [(phrase, 0)]: [(String, u32); 1] = text::phrases(&wire, manifest.max_chars)
        .try_into()
        .map_err(|_| Error::scope_for(lang))?
    else {
        return Err(Error::scope_for(lang));
    };
    Ok(phrase)
}

fn prepare_preview(p: &SpeechPaths, scope: &Scope, req: Preview, drama_only: bool) -> Result<Plan> {
    let project = read_project(p, scope, req.snapshot)?;
    let (block, take) = find(&project, scope, req.snapshot)?;
    resolve_trial_inventory(p, project.engine_of(block))?;
    let id = identity(p, &project, block, take)?;
    if drama_only && id.method != Method::DramaIpa {
        return Err(Error::unavailable());
    }
    if let Some(mode) = id.method.native() {
        if runtime::Dll::verify(&p.models_root, mode).map_err(Error::detail)?.tag != id.model {
            return Err(Error::stale());
        }
    }
    let (prepared, baseline) = baseline_of(p, &project, block, &id)?;
    let overlay_input = if id.method == Method::Stress { &prepared } else { &baseline };
    let overlay = req.selection.overlay(id.method, &block.text, overlay_input)?;
    let exact = if id.method == Method::Stress { one_phrase(&overlay, &id.engine, id.render_language())? } else { overlay };
    let listening = match &req.selection {
        Selection::Russian(s) => Some(words::listening_target(&block.text, s).ok_or_else(Error::selection)?),
        Selection::Mandarin(_) => None, // Russian syllable stress scoring is not a Mandarin tone judge.
    };
    if exact == baseline {
        return Err(Error::selection());
    }
    let original_sha = blake3::hash(&original(p, scope, take)?);
    if crate::app::revision(&scope.pid) != req.snapshot.revision {
        return Err(Error::stale());
    }
    Ok(Plan {
        snapshot: req.snapshot,
        source: block.text.clone(),
        original_sha,
        lexical: text::visible(&baseline),
        baseline,
        exact,
        identity: id,
        listening,
        selection: req.selection,
    })
}

fn store_prepared_preview(scope: Scope, plan: Plan) -> Result<Value> {
    let token = Uuid::new_v4();
    let mut response = json!({"token":token.to_string(),"current_preparation":plan.baseline,"wire":plan.exact,"original_audio_origin":"saved_take","mode":plan.identity.method,
        "seed":plan.identity.params.seed,"voice":plan.identity.voice,"revision":plan.snapshot.revision,"take":plan.snapshot.take});
    if let Selection::Mandarin(selected) = &plan.selection {
        response["pronunciation"] = selected.evidence(&plan.source);
    }
    let mut entries = cache()?;
    store_preview(
        &mut entries,
        Entry {
            scope,
            token,
            expires: Some(Instant::now() + PREVIEW_TTL),
            plan: Arc::new(plan),
            started: false,
            sound: None,
            result: None,
            advisory: None,
            grant: None,
        },
    )?;
    Ok(response)
}

fn preview(p: &SpeechPaths, scope: Scope, req: Preview) -> Result<Value> {
    let plan = prepare_preview(p, &scope, req, false)?;
    store_prepared_preview(scope, plan)
}

pub(super) fn ipa_annotation_vowel(literal: &str, ipa: &str) -> Option<usize> {
    words::ipa_vowel(literal, ipa)
}

pub(super) fn ipa_annotation_trial_shape(literal: &str, ipa: &str) -> bool {
    words::ipa_note_has_admitted_trial(literal,ipa)
}

#[derive(Default)]
pub(super) struct IpaAnnotationCapability {
    pub(super) manual_annotation: bool,
    pub(super) trial: bool,
}

pub(super) fn ipa_annotation_capability(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
) -> IpaAnnotationCapability {
    if project.engine_of(block) != engines::models::DRAMA_TTS || project.lang_of(block) != "ru" {
        return IpaAnnotationCapability::default();
    }
    // A note belongs to the script, not a historical take. Verify the actual
    // local profile once here (an explicit pane read, never a writer or list).
    let Ok(dll) = runtime::Dll::verify(&p.models_root, Mode::Ipa) else {
        return IpaAnnotationCapability::default();
    };
    let mut capability = IpaAnnotationCapability { manual_annotation: true, trial: false };
    let Some(take) = block.active.and_then(|n| block.takes.iter().find(|take| take.n == n)) else {
        return capability;
    };
    if block.text != take.text || !take.flawed.is_empty() {
        return capability;
    }
    let Ok(id) = identity(p, project, block, take) else { return capability; };
    if id.method != Method::DramaIpa || dll.tag != id.model {
        return capability;
    }
    capability.trial = baseline_of(p, project, block, &id).is_ok_and(|(_, baseline)| {
        words::compatible(&block.text, &baseline)
            && words::words(&block.text).is_some_and(|list| list.iter().any(words::Word::eligible))
    });
    capability
}

pub(super) fn ipa_annotation_preview(
    p: &SpeechPaths,
    scope: Scope,
    revision: u64,
    take: u32,
    (start, end, vowel): (usize, usize, usize),
    ipa: String,
    create_plan: bool,
) -> Result<Value> {
    let req = Preview {
        snapshot: Snapshot { revision, take },
        selection: Selection::Russian(words::Selection { start, end, vowel, ipa: Some(ipa.clone()) }),
    };
    let plan = prepare_preview(p, &scope, req, true)?;
    if !create_plan {
        return Ok(json!({"wire":plan.exact,"current_preparation":plan.baseline}));
    }
    let mut view = store_prepared_preview(scope, plan)?;
    view["selection"] = json!({"start":start,"end":end,"vowel":vowel,"ipa":ipa});
    Ok(view)
}

fn baseline_of(p: &SpeechPaths, project: &SpeechProject, block: &Block, id: &Identity) -> Result<(String, String)> {
    let compiled = pron_dict::compiled_with_global(&p.repo_root, &project.dictionary).map_err(Error::detail)?;
    let opts = preparation::opts(p, project, &id.language, &id.engine, id.preparation_voice.as_deref(), &[], project.settings.auto_stress);
    let prepared = preparation::prepare_compiled(&block.text, &opts, &compiled).map_err(Error::detail)?.text;
    let baseline = one_phrase(&prepared, &id.engine, id.render_language())?;
    Ok((prepared, baseline))
}

fn synth(p: &SpeechPaths, plan: &Plan) -> std::result::Result<tts_host::Synth, String> {
    let id = &plan.identity;
    let drama = id.method.native()
        .map(|mode| runtime::Assets::prepare(p, mode, &id.voice, id.ref_limit, &id.params))
        .transpose()?
        .map(Arc::new);
    let engine = match id.engine.as_str() {
        engines::models::DRAMA_TTS => {
            let a = drama.as_ref().ok_or_else(|| t!("stress-audition-engine"))?;
            if a.dll.tag != id.model || a.voice_revision != id.voice_tag {
                return Err(t!("speech-fragment-edited"));
            }
            tts_host::drama_for_trial(&p.models_root, Some(a))?
        }
        supertonic::ENGINE => tts_host::supertonic(&p.repo_root, &p.models_root)?,
        _ => return Err(t!("stress-audition-engine")),
    };
    jobs::check_cancelled()?;
    let reference = drama
        .as_ref()
        .map(|a| (a.wav.as_path(), a.transcript.as_str()));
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
        lang: id.render_language(),
        ref_wav: reference.map(|a| a.0),
        ref_text: reference.map(|a| a.1),
        preset: (id.engine == supertonic::ENGINE).then_some(id.voice.as_str()),
        instruct: None,
        params: &id.params,
        recommended: &recommended,
        fresh_seed: id.params.seed,
        live: None,
        operation: if id.method == Method::DramaPinyin { "manual-pinyin-audition" } else { "manual-stress-audition" },
        phrase_index: 1,
        phrase_count: 1,
    };
    match drama.as_ref() {
        Some(assets) => tts_host::synth_trial(&engine, &req, &plan.exact, assets),
        None => tts_host::synth_once(&engine, &req),
    }
}

fn render_reserved(
    p: &SpeechPaths,
    reserved: Reservation,
    lease: Option<&agent::Lease>,
    render: impl FnOnce(&SpeechPaths, &Plan) -> std::result::Result<tts_host::Synth, String>,
) -> Result<Value> {
    let scope = &reserved.scope;
    let token = reserved.token;
    let plan = {
        let mut entries = cache()?;
        let entry = entry(&mut entries, scope, token)?;
        agent::check(entry, lease)?;
        if !entry.started || entry.expires.is_some() {
            return Err(Error::stale());
        }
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
    agent::check(entry, lease)?;
    if let Some(job) = jobs::current() {
        job.begin_commit().map_err(Error::detail)?;
    }
    entry.sound = Some(Sound {
        samples: samples.len(),
        seconds: made.seconds,
        tidy,
        flac,
    });
    entry.expires = Some(Instant::now() + READY_TTL);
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
        if let Some(mode) = plan.identity.method.native() {
            if runtime::Dll::verify(&p.models_root, mode).map_err(Error::detail)?.tag != plan.identity.model {
                return Err(Error::stale());
            }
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
            source: if plan.identity.method == Method::DramaPinyin { "pinyin_audition" } else { "stress_audition" }.into(),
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
        if let Selection::Mandarin(selection) = &plan.selection {
            // Metadata and the new take share one revision-checked, atomic project save.
            project.pinyin_receipts.entry(scope.bid.clone()).or_default().insert(number,
                pinyin_receipt::Record::new(selection,&plan,&sound,&take.file));
        }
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
    Json(query): Json<WordQuery>,
) -> Result<Response> {
    let agent_read = agent.is_some();
    let scope = if agent_read {
        Scope::new(&st, Uuid::nil(), path)?
    } else {
        Scope::from_http(&st, &headers, None, path)?
    };
    let p = super::api::paths(&st);
    let response = blocking(move || {
        let (project, revision) = storage::load_with_revision(&p.workspace, &scope.pid).map_err(Error::detail)?;
        let req = match (query.revision, query.take) {
            (Some(rev), Some(take)) if rev == revision => Snapshot { revision, take },
            (Some(_), Some(_)) => return Err(Error::stale()),
            (None, None) if agent_read => Snapshot { revision, take: project.blocks()
                .find(|b| b.id == scope.bid && !b.hidden).and_then(|b| b.active).ok_or_else(Error::stale)? },
            _ => return Err(Error::selection()),
        };
        let (block, take) = find(&project, &scope, req)?;
        if query.verify_available || agent_read {
            resolve_trial_inventory(&p, project.engine_of(block))?;
        }
        let id = identity(&p, &project, block, take)?;
        if let Some(mode) = id.method.native().filter(|_| query.verify_available || id.method == Method::DramaPinyin) {
            if runtime::Dll::verify(&p.models_root, mode).map_err(Error::detail)?.tag != id.model {
                return Err(Error::stale());
            }
            let (_, baseline) = baseline_of(&p, &project, block, &id)?;
            let fits = if id.method == Method::DramaPinyin { block.text.trim() == baseline } else { words::compatible(&block.text, &baseline) };
            if !fits {return Err(Error::scope_for(&id.language));}
            original(&p, &scope, take)?;
            if crate::app::revision(&scope.pid) != req.revision {return Err(Error::stale());}
        }
        if id.method == Method::DramaPinyin {
            let words = mandarin::options(&block.text);
            return Ok(json!({"mode":id.method,"source":block.text,"words":words,"take":take.n,"revision":req.revision}));
        }
        let words: Vec<_> = words::words(&block.text).ok_or_else(Error::scope)?.into_iter().filter(words::Word::eligible).collect();
        Ok(json!({"mode":id.method,"source":block.text,"words":words,"take":take.n,"revision":req.revision}))
    }).await;
    // The ordinary MCP discovery call does not need local project/voice I/O errors.
    if agent_read {response.map_err(agent::private_error)} else {response}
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
    let p = super::api::paths(&st);
    enqueue_render(&st, p, scope, token, None).await
}

async fn enqueue_render(st: &AppState, p: SpeechPaths, scope: Scope, token: Uuid, lease: Option<agent::Lease>) -> Result<Response> {
    let meta = jobs::JobMeta::new(jobs::JobKind::Synth, Some(&scope.pid));
    let owner = scope.clone();
    let reserved = reserve(scope, token, lease.as_ref())?;
    let worker = lease.clone();
    let result = st
        .jobs
        .enqueue_awaitable(
            meta,
            Box::new(move |_| render_reserved(&p, reserved, worker.as_ref(), synth).map_err(|e| {
                if worker.is_some() { agent::job_error(e) } else { e.2 }
            })),
        )
        .await;
    Ok(match result {
        Ok((job_id, result)) => {
            // Queued cancellation resolves this receipt immediately, even
            // while another project's job still owns the native worker.
            {
                let mut entries = cache()?;
                if let Ok(entry) = entry(&mut entries, &owner, token) {
                    entry.result = Some(result);
                }
            }
            if let Some(lease) = &lease {
                lease.attach_job(&st.jobs, &job_id, agent::Work::Render).await?;
            }
            ([(header::CACHE_CONTROL, "no-store")], Json(json!({"job_id":job_id}))).into_response()
        }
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
