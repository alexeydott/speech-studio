//! Owner action: insert fresh blocks and their private IPA notes together,
//! without transferring takes or granting any private surface to project_update.
use std::collections::HashSet;

use axum::{
    body::to_bytes,
    extract::{Path, Request, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    api, ipa_annotations,
    project::{new_id, Block, BlockSeed, SpeechProject},
    storage,
    stress_audition::Scope,
};
use crate::app::{AppState, McpCall};

// A practical large selection without accepting whole-book payloads.
// Saved source IDs are opaque, including older projects' non-ASCII IDs.
const MAX_SELECTION: usize = 4096;
const MAX_BODY_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Duplicate {
    revision: u64,
    ids: Vec<String>,
}

#[derive(Debug)]
enum Error {
    Changed,
    Invalid,
    TooLarge,
    Notes,
    Save,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, detail) = match self {
            Self::Changed => (StatusCode::CONFLICT, "block_clone_changed", t!("speech-fragment-edited")),
            Self::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "block_clone_selection", t!("speech-clone-selection")),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "block_clone_limit", t!("speech-clone-limit")),
            Self::Notes => (StatusCode::UNPROCESSABLE_ENTITY, "block_clone_notes", t!("speech-clone-notes")),
            Self::Save => (StatusCode::INTERNAL_SERVER_ERROR, "block_clone_error", t!("speech-clone-error")),
        };
        (status, [(header::CACHE_CONTROL, "no-store")], Json(json!({"error":code,"detail":detail}))).into_response()
    }
}

fn block_copy(original: &Block, id: String) -> Block {
    Block {
        id,
        takes: Vec::new(),
        active: None,
        pinned: None,
        approved_take: None,
        approved_take_inferred: false,
        error: None,
        note: String::new(),
        marker: String::new(),
        start: None,
        end: None,
        ab: Vec::new(),
        review: String::new(),
        mix: Default::default(),
        cut_previous: false,
        match_previous: false,
        // The old desktop copy went through generic PUT, which made a
        // missing legacy seed on a new ID follow the project.
        seed_override: if original.seed_override.is_legacy() { BlockSeed::Project } else { original.seed_override },
        ..original.clone()
    }
}

fn duplicate(project: &mut SpeechProject, ids: &[String]) -> Result<Vec<String>, Error> {
    let requested: HashSet<_> = ids.iter().map(String::as_str).collect();
    if requested.is_empty() || requested.len() != ids.len() {
        return Err(Error::Invalid);
    }
    // Include dormant IPA IDs (e.g. from Undo), to never replace their notes.
    let mut used: HashSet<_> = project.blocks().map(|b| b.id.clone())
        .chain(project.pronunciation_annotations.keys().cloned()).collect();
    let mut seen = HashSet::new();
    for b in project.blocks().filter(|b| requested.contains(b.id.as_str())) {
        if !seen.insert(b.id.as_str()) {
            return Err(Error::Changed);
        }
    }
    if seen.len() != requested.len() {
        return Err(Error::Changed);
    }
    let mut created = Vec::with_capacity(ids.len());
    for chapter in &mut project.chapters {
        if !chapter.blocks.iter().any(|b| requested.contains(b.id.as_str())) {
            continue;
        }
        let old = std::mem::take(&mut chapter.blocks);
        chapter.blocks.reserve(old.len());
        for b in old {
            let copy = if requested.contains(b.id.as_str()) {
                let id = loop {
                    let candidate = new_id();
                    if used.insert(candidate.clone()) {
                        break candidate;
                    }
                };
                if let Some(notes) = project.pronunciation_annotations.get(&b.id).filter(|v| !v.is_empty()) {
                    let independent = ipa_annotations::duplicate_notes(notes);
                    project.pronunciation_annotations.insert(id.clone(), independent);
                }
                created.push(id.clone());
                Some(block_copy(&b, id))
            } else {
                None
            };
            chapter.blocks.push(b);
            chapter.blocks.extend(copy);
        }
    }
    ipa_annotations::validate(project).map_err(|_| Error::Notes)?;
    Ok(created)
}

pub(crate) async fn route(
    State(st): State<AppState>,
    Path(pid): Path<String>,
    agent: Option<Extension<McpCall>>,
    request: Request,
) -> Response {
    // Check the existing author-window boundary before consuming the body.
    if let Err(e) = Scope::from_http(&st, request.headers(), agent, (pid.clone(), "_".into())) {
        return e.into_response();
    }
    let content_type = request.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !content_type.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json")) {
        return Error::Invalid.into_response();
    }
    // The application allows unbounded bodies for streaming routes. This
    // small JSON action has its own cap instead.
    let Ok(bytes) = to_bytes(request.into_body(), MAX_BODY_BYTES).await else {
        return Error::TooLarge.into_response();
    };
    let Ok(request) = serde_json::from_slice::<Duplicate>(&bytes) else {
        return Error::Invalid.into_response();
    };
    if request.ids.len() > MAX_SELECTION {
        return Error::TooLarge.into_response();
    }
    if request.ids.iter().any(String::is_empty) {
        return Error::Invalid.into_response();
    }
    let p = api::paths(&st);
    let result = tokio::task::spawn_blocking(crate::app::carry(move || -> Result<Value, Error> {
        storage::with_writer(&p.workspace, &pid, || {
            let (mut project, rev) = storage::load_with_revision(&p.workspace, &pid).map_err(|_| Error::Changed)?;
            if request.revision != rev {
                return Err(Error::Changed);
            }
            let created = duplicate(&mut project, &request.ids)?;
            storage::save_checked_revision(&p.workspace, &pid, &project, rev).map_err(|err| {
                if err.starts_with(crate::app::PROJECT_CHANGED) || err == "performance: stale project" {
                    Error::Changed
                } else {
                    tracing::warn!(project=%pid, "could not save duplicate blocks");
                    Error::Save
                }
            })?;
            Ok(json!({"ids":created,"project":api::shown_to(&p,&pid,&project,false)}))
        })
    })).await.unwrap_or(Err(Error::Save));
    match result {
        Ok(body) => ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests;
