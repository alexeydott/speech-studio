//! Authored pronunciation notes. Script text and the ordinary synthesis path
//! never read this layer; one saved note can explicitly seed a private audition.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    api,
    jobs::SpeechPaths,
    project::{Block, SpeechProject},
    storage,
    stress_audition::{
        ipa_annotation_capability, ipa_annotation_preview, ipa_annotation_trial_shape,
        ipa_annotation_vowel, Scope,
    },
};
use crate::app::{AppState, McpCall};

pub(crate) mod dictionary_download;
pub(crate) mod suggestions;
#[cfg(test)]
mod tests;

const PER_BLOCK: usize = 16;
const PER_PROJECT: usize = 4096;
const MAX_LINE_BYTES: usize = 64 * 1024;
const MAX_LITERAL_BYTES: usize = 192;
const PROFILE: &str = "drama3-local-ru-ipa-trial/v1";
const UNDO_LIMIT: usize = 64;
const UNDO_TTL: Duration = Duration::from_secs(20 * 60);
pub(crate) const PRIVATE_KEYS: [&str; 6] = [
    "pinyin_receipts",
    "pinyinReceipts",
    "pronunciation_annotations",
    "pronunciationAnnotations",
    "ipa_annotations",
    "ipaAnnotations",
];

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Language {
    #[default]
    Ru,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Notation {
    #[default]
    Ipa,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(try_from = "String", into = "String")]
struct Id(Uuid);

impl TryFrom<String> for Id {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Uuid::parse_str(&value)
            .ok()
            .filter(|id| !id.is_nil())
            .map(Self)
            .ok_or("invalid annotation identifier")
    }
}

impl From<Id> for String {
    fn from(id: Id) -> String {
        id.0.to_string()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Annotation {
    id: Id,
    start: usize,
    end: usize,
    source: String,
    ipa: String,
    language: Language,
    notation: Notation,
    line_hash: String,
}

pub(crate) type Layer = BTreeMap<String, Vec<Annotation>>;

/// Independent owner notes for an exact block copy. Keep the original line
/// hash and character offsets: stale notes stay stale, even on a repeat word.
pub(super) fn duplicate_notes(notes: &[Annotation]) -> Vec<Annotation> {
    notes.iter().map(|note| Annotation { id: Id(Uuid::new_v4()), ..note.clone() }).collect()
}

fn line_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

/// Find a *whole* word in the unmodified UTF-8 source. Markup elsewhere is
/// allowed in the author layer, but a target inside a directive is not speech.
fn occurrence(text: &str, start: usize, end: usize, literal: &str) -> bool {
    if text.len() > MAX_LINE_BYTES || literal.len() > MAX_LITERAL_BYTES || start >= end {
        return false;
    }
    let mut offsets = text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([text.len()]);
    let Some(a) = offsets.nth(start) else {
        return false;
    };
    let Some(b) = offsets.nth(end - start - 1) else {
        return false;
    };
    if text.get(a..b) != Some(literal) || !speech_ipa_proposal::is_complete_token(text, a..b) {
        return false;
    }
    // Also fail closed inside a bracketed/angle directive not recognized by the
    // shared pause parser. Source quoting with Russian «» is unaffected.
    let mut brackets = 0usize;
    let mut angles = 0usize;
    for ch in text[..a].chars() {
        match ch {
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            '<' => angles += 1,
            '>' => angles = angles.saturating_sub(1),
            _ => {}
        }
    }
    if brackets != 0 || angles != 0 {
        return false;
    }
    let mut visible = crate::text::markup::visible_chars(text)
        .into_iter()
        .filter(|(_, i)| *i >= start && *i < end);
    for (index, ch) in literal.chars().enumerate() {
        // A literal existing + is preserved by the annotation. It is not
        // converted into IPA; the author separately provided that transcription.
        if ch != '+' && visible.next() != Some((ch, start + index)) {
            return false;
        }
    }
    visible.next().is_none()
}

impl Annotation {
    fn current_vowel(&self, text: &str, hash: &str) -> Option<usize> {
        if self.line_hash != hash || !occurrence(text, self.start, self.end, &self.source) {
            return None;
        }
        ipa_annotation_vowel(&self.source, &self.ipa)
    }
}

fn view(text: &str, notes: &[Annotation]) -> Vec<Value> {
    let hash = line_hash(text);
    notes.iter().map(|note| {
        let vowel = note.current_vowel(text, &hash);
        json!({"id":note.id,"start":note.start,"end":note.end,"source":note.source,"ipa":note.ipa,
            "language":note.language,"notation":note.notation,"vowel":vowel,
            "trial_eligible":vowel.is_some() && ipa_annotation_trial_shape(&note.source,&note.ipa),
            "state":if vowel.is_some() {"current"} else {"needs_reanchor"}})
    }).collect()
}

fn only_block<'a>(project: &'a SpeechProject, bid: &str) -> Option<&'a Block> {
    let mut found = project.blocks().filter(|b| b.id == bid);
    let block = found.next()?;
    (found.next().is_none() && !block.hidden).then_some(block)
}

fn notes<'a>(project: &'a SpeechProject, bid: &str) -> &'a [Annotation] {
    project
        .pronunciation_annotations
        .get(bid)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// Sparse editor projection. Candidate phonemes and source guards are not
/// ordinary project metadata for MCP. Avoid hashing non-annotated blocks.
pub(super) fn editor_projection(project: &SpeechProject) -> Option<Value> {
    if project.pronunciation_annotations.is_empty() {
        return None;
    }
    let mut result = serde_json::Map::new();
    let mut seen = HashSet::new();
    for block in project.blocks() {
        let list = notes(project, &block.id);
        if list.is_empty() {
            continue;
        }
        if !seen.insert(block.id.as_str()) {
            result.remove(&block.id);
        } else if !block.hidden {
            result.insert(
                block.id.clone(),
                json!({"source":block.text,"annotations":view(&block.text, list)}),
            );
        }
    }
    (!result.is_empty()).then_some(Value::Object(result))
}

/// Validates the persisted shape, including stale notes whose original complete
/// text is no longer present. A stale note is never resumed on a guessed word.
pub(super) fn validate(project: &SpeechProject) -> Result<(), String> {
    let mut total = 0usize;
    for (bid, records) in &project.pronunciation_annotations {
        if bid.is_empty()
            || bid.len() > 96
            || !bid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(t!("stress-audition-selection"));
        }
        total += records.len();
        if records.len() > PER_BLOCK || total > PER_PROJECT {
            return Err(t!("stress-audition-busy"));
        }
        let mut ids = HashSet::new();
        for (i, note) in records.iter().enumerate() {
            if note.id.0.is_nil()
                || !ids.insert(note.id)
                || note.start >= note.end
                || note.end > MAX_LINE_BYTES
                || note.source.len() > MAX_LITERAL_BYTES
                || note.end - note.start != note.source.chars().count()
                || note.line_hash.len() != 64
                || !note
                    .line_hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || ipa_annotation_vowel(&note.source, &note.ipa).is_none()
                || records[..i].iter().any(|other| {
                    other.line_hash == note.line_hash
                        && other.start < note.end
                        && note.start < other.end
                })
            {
                return Err(t!("stress-audition-selection"));
            }
        }
    }
    Ok(())
}

pub(super) fn retain_existing(project: &mut SpeechProject) {
    if project.pronunciation_annotations.is_empty() {
        return;
    }
    let mut occurrences = HashMap::new();
    for block in project.chapters.iter().flat_map(|chapter| &chapter.blocks) {
        if project.pronunciation_annotations.contains_key(&block.id) {
            *occurrences.entry(block.id.as_str()).or_insert(0usize) += 1;
        }
    }
    project
        .pronunciation_annotations
        .retain(|bid, list| !list.is_empty() && occurrences.get(bid.as_str()) == Some(&1));
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Error {
    Changed,
    Selection,
    Unsupported,
    Busy,
    Unavailable,
    Failed,
}

type ResultOf<T> = Result<T, Error>;

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, detail) = match self {
            Self::Changed => (
                StatusCode::CONFLICT,
                "ipa_annotations_changed",
                t!("speech-fragment-edited"),
            ),
            Self::Selection => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "ipa_annotations_selection",
                t!("stress-audition-selection"),
            ),
            Self::Unsupported => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "ipa_annotations_unsupported",
                t!("stress-audition-engine"),
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                "ipa_annotations_busy",
                t!("stress-audition-busy"),
            ),
            Self::Unavailable => (
                StatusCode::NOT_FOUND,
                "ipa_annotations_unavailable",
                t!("stress-audition-scope"),
            ),
            Self::Failed => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "ipa_annotations_error",
                t!("stress-audition-failed"),
            ),
        };
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"error":code,"detail":detail})),
        )
            .into_response()
    }
}

fn reply(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

async fn work(task: impl FnOnce() -> ResultOf<Value> + Send + 'static) -> ResultOf<Response> {
    tokio::task::spawn_blocking(crate::app::carry(task))
        .await
        .map_err(|_| Error::Failed)?
        .map(reply)
}

fn current_project(
    workspace: &std::path::Path,
    pid: &str,
    expected: Option<u64>,
) -> ResultOf<(SpeechProject, u64)> {
    let (project, revision) =
        storage::load_with_revision(workspace, pid).map_err(|_| Error::Unavailable)?;
    if expected.is_some_and(|value| revision != value) {
        return Err(Error::Changed);
    }
    Ok((project, revision))
}

fn capability(p: &SpeechPaths, project: &SpeechProject, block: &Block) -> Value {
    let capability = ipa_annotation_capability(p, project, block);
    json!({"status":if capability.trial {"experimental_trial"} else {"unsupported"},
        "manual_annotation":capability.manual_annotation,
        "profile":capability.manual_annotation.then_some(PROFILE),"language":Language::Ru,"notation":Notation::Ipa})
}

fn snapshot(project: &SpeechProject, block: &Block, revision: u64) -> Value {
    json!({"revision":revision,"source":block.text,"annotations":view(&block.text,notes(project,&block.id))})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    revision: u64,
    start: usize,
    end: usize,
    source: String,
    ipa: String,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    notation: Notation,
}

fn authored(
    project: &SpeechProject,
    block: &Block,
    id: Id,
    (start, end): (usize, usize),
    source: String,
    ipa: String,
    language: Language,
    notation: Notation,
) -> ResultOf<(Annotation, usize)> {
    let lang = project.lang_of(block);
    if !matches!(lang, "ru" | "auto" | "") || !crate::text::stress::is_russian(&source, "auto") {
        return Err(Error::Unsupported);
    }
    if !occurrence(&block.text, start, end, &source) {
        return Err(Error::Selection);
    }
    let vowel = ipa_annotation_vowel(&source, &ipa).ok_or(Error::Selection)?;
    Ok((
        Annotation {
            id,
            start,
            end,
            source,
            ipa,
            language,
            notation,
            line_hash: line_hash(&block.text),
        },
        vowel,
    ))
}

pub(crate) async fn get(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let p = api::paths(&st);
    work(move || {
        let (pid, bid) = scope.project_block();
        let (project, revision) = current_project(&p.workspace, pid, None)?;
        let block = only_block(&project, bid).ok_or(Error::Unavailable)?;
        let mut result = snapshot(&project, block, revision);
        result["capability"] = capability(&p, &project, block);
        result["proposal"] = suggestions::availability(&project, block);
        if crate::app::revision(pid) != revision {
            return Err(Error::Changed);
        }
        Ok(result)
    })
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

pub(crate) async fn preview(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Draft>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let p = api::paths(&st);
    work(move || {
        let (pid,bid) = scope.project_block();
        let (project,revision) = current_project(&p.workspace,pid,Some(req.revision))?;
        let block = only_block(&project,bid).ok_or(Error::Unavailable)?;
        let (note,vowel) = authored(&project,block,Id(Uuid::nil()),(req.start,req.end),req.source,req.ipa,req.language,req.notation)?;
        let mut result = json!({"revision":revision,"source":note.source,"start":note.start,"end":note.end,
            "ipa":note.ipa,"vowel":vowel,"language":note.language,"notation":note.notation,"status":"linguistic_only"});
        if project.engine_of(block) == crate::engines::models::DRAMA_TTS && project.lang_of(block) == "ru"
            && ipa_annotation_trial_shape(&note.source,&note.ipa)
        {
            if let Some(take) = block.active {
                // A draft must not change the existing A/B cache or reserve a job.
                match ipa_annotation_preview(&p,scope.clone(),revision,take,(note.start,note.end,vowel),note.ipa,false) {
                    Ok(exact) => {
                        result["status"]=json!("experimental_trial");
                        result["profile"]=json!(PROFILE);
                        result["wire"]=exact["wire"].clone();
                        result["current_preparation"]=exact["current_preparation"].clone();
                    }
                    Err(_) => {}
                }
            }
        }
        if crate::app::revision(pid) != revision { return Err(Error::Changed); }
        Ok(result)
    }).await.unwrap_or_else(IntoResponse::into_response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trial {
    revision: u64,
    id: Id,
    take: u32,
}

pub(crate) async fn trial(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Trial>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let p = api::paths(&st);
    work(move || {
        let (pid, bid) = scope.project_block();
        let (project, revision) = current_project(&p.workspace, pid, Some(req.revision))?;
        let block = only_block(&project, bid).ok_or(Error::Unavailable)?;
        let note = notes(&project, bid)
            .iter()
            .find(|n| n.id == req.id)
            .ok_or(Error::Unavailable)?;
        let vowel = note
            .current_vowel(&block.text, &line_hash(&block.text))
            .ok_or(Error::Changed)?;
        if project.engine_of(block) != crate::engines::models::DRAMA_TTS
            || project.lang_of(block) != "ru"
            || !ipa_annotation_trial_shape(&note.source, &note.ipa)
        {
            return Err(Error::Unsupported);
        }
        ipa_annotation_preview(
            &p,
            scope,
            revision,
            req.take,
            (note.start, note.end, vowel),
            note.ipa.clone(),
            true,
        )
        .map_err(|e| match e.0 {
            StatusCode::CONFLICT => Error::Changed,
            StatusCode::TOO_MANY_REQUESTS => Error::Busy,
            _ => Error::Unsupported,
        })
    })
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Undo,
    Redo,
}

#[derive(Clone)]
struct Receipt {
    token: Id,
    direction: Direction,
    scope: Scope,
    line_hash: String,
    from: Vec<Annotation>,
    to: Vec<Annotation>,
    expires: Instant,
}

static RECEIPTS: LazyLock<Mutex<Vec<Receipt>>> = LazyLock::new(Default::default);

fn receipts() -> std::sync::MutexGuard<'static, Vec<Receipt>> {
    let mut entries = RECEIPTS.lock().unwrap_or_else(|p| p.into_inner());
    entries.retain(|r| r.expires > Instant::now());
    entries
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewMark {
    start: usize,
    end: usize,
    source: String,
    ipa: String,
    #[serde(default)]
    language: Language,
    #[serde(default)]
    notation: Notation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Op {
    Set {
        id: Option<Id>,
        start: usize,
        end: usize,
        source: String,
        ipa: String,
        #[serde(default)]
        language: Language,
        #[serde(default)]
        notation: Notation,
    },
    Remove {
        id: Id,
    },
    SetBatch {
        marks: Vec<NewMark>,
    },
    Undo {
        token: Id,
    },
    Redo {
        token: Id,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    revision: u64,
    change: Op,
}

/// Pure author data save/readback, owning neither a model root nor an engine.
/// In particular no runtime digest or preparation runs while holding a writer.
fn change_project(workspace: &std::path::Path, scope: Scope, req: Change) -> ResultOf<Value> {
    let (pid, bid) = scope.project_block();
    storage::with_writer(workspace, pid, || {
        let (mut project, revision) = current_project(workspace, pid, Some(req.revision))?;
        let block = only_block(&project, bid).ok_or(Error::Unavailable)?;
        let hash = line_hash(&block.text);
        let before = notes(&project, bid).to_vec();
        let mut after = before.clone();
        let undo = matches!(&req.change, Op::Undo { .. });
        let (consumed, direction) = match req.change {
            Op::Set {
                id,
                start,
                end,
                source,
                ipa,
                language,
                notation,
            } => {
                let updating = id.is_some();
                let id = id.unwrap_or_else(|| Id(Uuid::new_v4()));
                let (annotation, _) = authored(
                    &project,
                    block,
                    id,
                    (start, end),
                    source,
                    ipa,
                    language,
                    notation,
                )?;
                if let Some(old) = after.iter_mut().find(|n| n.id == id) {
                    *old = annotation;
                } else if updating {
                    return Err(Error::Changed);
                } else {
                    after.push(annotation);
                }
                (None, Direction::Undo)
            }
            Op::Remove { id } => {
                let at = after
                    .iter()
                    .position(|n| n.id == id)
                    .ok_or(Error::Changed)?;
                after.remove(at);
                (None, Direction::Undo)
            }
            Op::SetBatch { marks } => {
                if marks.is_empty() || marks.len().saturating_add(after.len()) > PER_BLOCK {
                    return Err(Error::Selection);
                }
                for mark in marks {
                    let (annotation, _) = authored(
                        &project,
                        block,
                        Id(Uuid::new_v4()),
                        (mark.start, mark.end),
                        mark.source,
                        mark.ipa,
                        mark.language,
                        mark.notation,
                    )?;
                    after.push(annotation);
                }
                (None, Direction::Undo)
            }
            Op::Undo { token } | Op::Redo { token } => {
                let requested = if undo {
                    Direction::Undo
                } else {
                    Direction::Redo
                };
                let entry = receipts()
                    .iter()
                    .find(|r| r.token == token && r.scope == scope && r.direction == requested)
                    .cloned()
                    .ok_or(Error::Changed)?;
                if entry.line_hash != hash || entry.from != before {
                    return Err(Error::Changed);
                }
                after = entry.to;
                (
                    Some(token),
                    if requested == Direction::Undo {
                        Direction::Redo
                    } else {
                        Direction::Undo
                    },
                )
            }
        };
        if before == after {
            return Ok(snapshot(&project, block, revision));
        }
        if after.is_empty() {
            project.pronunciation_annotations.remove(bid);
        } else {
            after.sort_by_key(|n| (n.start, n.end, n.id));
            project
                .pronunciation_annotations
                .insert(bid.into(), after.clone());
        }
        validate(&project).map_err(|_| Error::Selection)?;
        storage::save_checked_revision(workspace, pid, &project, revision).map_err(|e| {
            if e == "performance: stale project" || e.starts_with(crate::app::PROJECT_CHANGED) {
                Error::Changed
            } else {
                Error::Failed
            }
        })?;
        let next = Id(Uuid::new_v4());
        let mut entries = receipts();
        entries.retain(|entry| {
            consumed != Some(entry.token)
                && (entry.scope == scope || !entry.scope.same_project_block(&scope))
        });
        if entries.len() >= UNDO_LIMIT {
            entries.remove(0);
        }
        entries.push(Receipt {
            token: next,
            direction,
            scope: scope.clone(),
            line_hash: hash,
            from: after,
            to: before,
            expires: Instant::now() + UNDO_TTL,
        });
        drop(entries);
        let committed = only_block(&project, bid).ok_or(Error::Unavailable)?;
        let mut result = snapshot(&project, committed, revision + 1);
        result[if direction == Direction::Undo {
            "undo_token"
        } else {
            "redo_token"
        }] = json!(next);
        Ok(result)
    })
}

pub(crate) async fn change(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Change>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    work(move || change_project(&st.workspace, scope, req))
        .await
        .unwrap_or_else(IntoResponse::into_response)
}
