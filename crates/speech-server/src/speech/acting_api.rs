//! Acting is deliberately opt-in. No extra recorder or sessions in legacy mode.
use super::{api, project, storage};
use crate::{
    jobs,
    performance::{
        capture::{Capture, Intent, Scope},
        features,
        types::*,
    },
    AppState,
};
use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use uuid::Uuid;
mod agent;
pub(crate) use agent::{run as agent_tool, Proposals};
mod audition;
mod batch;
mod batch_route;
mod line;
mod plans;
mod prosody_cancel;
mod reading;
mod reattest;
mod render;
mod session;
use session::{Replay, Sessions};

struct Runtime {
    sessions: Sessions,
    capture: Capture,
}
impl Drop for Editor {
    fn drop(&mut self) {
        self.capture.close_owner(self.nonce);
    }
}
struct Editor {
    line_enabled: bool,
    closed: Arc<AtomicBool>,
    lifecycle: Mutex<()>,
    capture: Capture,
    nonce: Uuid,
    scope_key: Uuid,
    replay: Replay,
    plans: Mutex<plans::Plans>,
    reading: Mutex<reading::Slot>,
    prosody: prosody_cancel::ProsodyRequests,
    batch: Mutex<batch_route::Slot>,
    ticket: Mutex<Option<render::Ticket>>,
    restored_proof: Mutex<Option<reattest::Proof>>,
    budget: Arc<Mutex<render::Budget>>,
    draft: Mutex<Option<Draft>>,
    advisory_runs: Mutex<std::collections::BTreeSet<String>>,
    line: Mutex<line::Workspace>,
    audition: Mutex<audition::Slot>,
}
struct Draft {
    target: Option<String>,
    revision: u64,
    sample: PerformanceSample,
    wav: Vec<u8>,
    signal: Option<Vec<f32>>,
    style: Option<StyleRevision>,
}
impl Editor {
    fn replace_capture_draft(&self, scope: &Scope, draft: Draft) -> Result<(), String> {
        let old = self.draft.lock().map_err(|_| "sample_state")?.replace(draft);
        self.release_capture_draft(scope, old);
        Ok(())
    }

    fn release_capture_draft(&self, scope: &Scope, old: Option<Draft>) {
        if let Some(old) = old.filter(|d| d.sample.storage == Storage::Session) {
            if let Some(token) = old.sample.asset_id {
                // The previous confirmed source is no longer reachable from
                // this editor's draft. Release only its exact scoped lease;
                // an already expired asset is harmless.
                let old_scope = Scope { expected_revision: old.revision, ..scope.clone() };
                let _ = self.capture.cancel(&old_scope, &token);
            }
        }
    }

    fn live(&self) -> Result<std::sync::MutexGuard<'_, ()>, Error> {
        let guard = self.lifecycle.lock().map_err(|_| Error::Busy)?;
        self.check()?;
        Ok(guard)
    }
    fn revoke(&self) {
        self.revoke_with_batch(true);
    }
    fn expire(&self) {
        self.revoke_with_batch(false);
    }
    fn revoke_with_batch(&self, cancel_batch: bool) {
        self.closed.store(true, Ordering::Release);
        self.clear_audition();
        if cancel_batch {
            if let Ok(batch) = self.batch.lock() {
                batch.cancel()
            }
        }
        let _guard = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        self.capture.close_owner(self.nonce);
        if let Ok(mut proof) = self.restored_proof.lock() {
            *proof = None;
        }
        if let Ok(mut line) = self.line.lock() {
            *line = line::Workspace::default()
        }
        if let Ok(mut reading) = self.reading.lock() {
            *reading = reading::Slot::default();
        }
        if let Ok(mut d) = self.draft.try_lock() {
            *d = None
        }
    }
    fn clear_audition(&self) {
        if let Ok(mut slot) = self.audition.lock() {
            *slot = audition::Slot::default();
        }
    }
    fn check(&self) -> Result<(), Error> {
        if self.closed.load(Ordering::Acquire) {
            Err(Error::Conflict)
        } else {
            Ok(())
        }
    }
    fn new(capture: Capture, line_enabled: bool) -> Self {
        Self {
            line_enabled,
            capture,
            nonce: Uuid::new_v4(),
            scope_key: Uuid::new_v4(),
            closed: Arc::default(),
            lifecycle: Mutex::new(()),
            replay: Replay::default(),
            plans: Mutex::default(),
            reading: Mutex::default(),
            prosody: prosody_cancel::ProsodyRequests::default(),
            batch: Mutex::default(),
            ticket: Mutex::default(),
            restored_proof: Mutex::default(),
            budget: Arc::default(),
            draft: Mutex::new(None),
            advisory_runs: Mutex::default(),
            line: Mutex::default(),
            audition: Mutex::default(),
        }
    }
}
#[derive(Debug, Clone)]
enum Error {
    Forbidden,
    Conflict,
    LeaseExpired,
    Busy,
    Invalid,
    Missing,
    Sample(String),
    Unavailable(&'static str),
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, key) = match &self {
            Self::Forbidden => (StatusCode::FORBIDDEN, "acting_forbidden"),
            Self::Conflict => (StatusCode::CONFLICT, "acting_conflict"),
            Self::LeaseExpired => (StatusCode::CONFLICT, "acting_lease_expired"),
            Self::Invalid => (StatusCode::BAD_REQUEST, "acting_invalid"),
            Self::Missing => (StatusCode::NOT_FOUND, "acting_missing"),
            Self::Unavailable(code) => (StatusCode::SERVICE_UNAVAILABLE, *code),
            Self::Busy => (StatusCode::SERVICE_UNAVAILABLE, "acting_busy"),
            Self::Sample(code) => (StatusCode::UNPROCESSABLE_ENTITY, code.as_str()),
        };
        (status, Json(json!({"error":key}))).into_response()
    }
}
fn sample(e: String) -> Error {
    match e.as_str() {
        "sample_session"
        | "sample_expired"
        | "sample_consumed"
        | "record_busy"
        | "performance: stale project" => Error::Conflict,
        "mic_only_person" => Error::Forbidden,
        "sample_device" | "sample_state" => Error::Busy,
        _ if e.len() <= 64 && e.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') => {
            Error::Sample(e)
        }
        _ => Error::Sample("sample_failed".into()),
    }
}
pub(crate) fn available() -> bool {
    crate::app::acting_settings::startup().acting
}
pub(crate) fn routes(activation: crate::app::acting_settings::Activation) -> Router<AppState> {
    if activation.acting {
        configured(activation.line)
    } else {
        disabled_routes()
    }
}
fn disabled_routes() -> Router<AppState> {
    // The desktop SPA fallback returns index.html (200) for unknown paths.
    Router::new()
        .route("/projects/{pid}/performance", axum::routing::any(disabled))
        .route(
            "/projects/{pid}/performance/{*op}",
            axum::routing::any(disabled),
        )
}
async fn disabled() -> StatusCode {
    StatusCode::NOT_FOUND
}
#[cfg(test)]
fn enabled() -> Router<AppState> {
    configured(crate::app::acting_settings::startup().line)
}
fn configured(line_enabled: bool) -> Router<AppState> {
    let capture = Capture::new();
    configured_runtime(Arc::new(Runtime {
        sessions: Sessions::new(capture.clone(), line_enabled),
        capture,
    }))
}

fn configured_runtime(runtime: Arc<Runtime>) -> Router<AppState> {
    Router::new()
        .route("/projects/{pid}/performance", get(open))
        .route("/projects/{pid}/performance/status", get(status))
        .route(
            "/projects/{pid}/performance/upload",
            post(upload).layer(DefaultBodyLimit::max(
                crate::performance::capture::MAX_BYTES + 65536,
            )),
        )
        .route(
            "/projects/{pid}/performance/{*op}",
            post(command)
                .delete(remove)
                .layer(DefaultBodyLimit::max(128 * 1024)),
        )
        .layer(Extension(runtime))
        .layer(axum::middleware::map_response(
            |mut r: Response| async move {
                r.headers_mut().insert(
                    "cache-control",
                    axum::http::HeaderValue::from_static("no-store"),
                );
                r
            },
        ))
}
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(crate::app::carry(f))
        .await
        .map_err(|_| Error::Busy)?
}
// Agent-visible state is a projection, not an editor lease or a new source of grants.
async fn status(State(st): State<AppState>, Path(pid): Path<String>) -> Result<Json<Value>, Error> {
    if !project::is_pid(&pid) {
        return Err(Error::Invalid);
    }
    blocking(move || {
        let (p, revision) =
            storage::load_with_revision(&st.workspace, &pid).map_err(|_| Error::Missing)?;
        let per = p.performance.as_ref();
        let blocks = per
            .into_iter()
            .flat_map(|x| x.bindings.iter().flatten())
            .map(|b| json!({"block":b.block_id,"mode":b.mode}))
            .collect::<Vec<_>>();
        let takes = per
            .into_iter()
            .flat_map(|x| x.takes.iter().flatten())
            .map(|t| json!({"block":t.block_id,"take":t.take,"qc":t.qc}))
            .collect::<Vec<_>>();
        let styles = per
            .into_iter()
            .flat_map(|x| x.styles.iter().flatten())
            .count();
        Ok(Json(json!({
            "revision":revision,
            "blocks":blocks,
            "takes":takes,
            "styles":styles
        })))
    })
    .await
}

async fn remove(
    State(st): State<AppState>,
    Extension(rt): Extension<Arc<Runtime>>,
    Path((pid, op)): Path<(String, String)>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, Error> {
    let e = rt.sessions.get(&h, &pid, false)?;
    let (s, id) = scope(&e, pid, &v)?;
    let sample_id = op
        .strip_prefix("samples/")
        .filter(|x| !x.contains('/') && !x.is_empty() && x.len() <= 128)
        .ok_or(Error::Missing)?
        .to_owned();
    fields(&v, &["confirmed"])?;
    if v["confirmed"] != true {
        return Err(Error::Forbidden);
    }
    let operation = format!("delete:{op}");
    rt.sessions.claim(&s.pid, &operation, id, &e)?;
    let hash = blake3::hash(&serde_json::to_vec(&v).map_err(|_| Error::Invalid)?);
    blocking(move || {
        let _guard = e.live()?;
        if let Some(r) = e.replay.begin(&operation, id, hash)? {
            return Ok(Json(r));
        }
        let result = storage::delete_sample(&st.workspace, &s.pid, &sample_id, s.expected_revision)
            .map_err(plans::failure)
            .map(|_| json!({"revision":crate::app::revision(&s.pid)}));
        e.replay.finish(operation, id, result).map(Json)
    })
    .await
}
async fn open(
    State(st): State<AppState>,
    Extension(rt): Extension<Arc<Runtime>>,
    Path(pid): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>, Error> {
    let e = rt.sessions.get(&h, &pid, true)?;
    blocking(move || editor_view(&st, &pid, &e)).await
}
fn editor_view(st: &AppState, pid: &str, e: &Editor) -> Result<Json<Value>, Error> {
    let (p, rev) = storage::load_with_revision(&st.workspace, pid).map_err(|_| Error::Missing)?;
    let per = p.performance.as_ref();
    let mut rows = serde_json::Map::new();
    use std::collections::HashMap;
    let roles: HashMap<_, _> = per
        .into_iter()
        .flat_map(|x| x.characters.iter().flatten())
        .map(|c| (c.speaker.as_str(), c))
        .collect();
    let bindings: HashMap<_, _> = per
        .into_iter()
        .flat_map(|x| x.bindings.iter().flatten())
        .map(|r| (r.block_id.as_str(), r))
        .collect();
    let neutral: std::collections::HashSet<_> = per
        .into_iter()
        .flat_map(|x| x.plans.iter().flatten())
        .filter(|plan| {
            plan.provenance
                .get("style_pair_arm")
                .is_some_and(|arm| arm == "neutral")
        })
        .map(|plan| plan.id.as_str())
        .collect();
    let mut frozen_plans = HashMap::new();
    for plan in per.into_iter().flat_map(|x| x.plans.iter().flatten()) {
        frozen_plans.entry((plan.snapshot.block_id.as_str(), plan.id.as_str())).or_insert(plan);
    }
    let mut frozen_takes = HashMap::new();
    let mut takes = HashMap::new();
    for t in per.into_iter().flat_map(|x| x.takes.iter().flatten()) {
        frozen_takes.entry((t.block_id.as_str(), t.take)).or_insert(t.plan_id.as_str());
        takes
            .entry(t.block_id.as_str())
            .or_insert_with(Vec::new)
            .push(t);
    }

    let paths = api::paths(st);
    let source_hints = super::jobs::acting::SourceHints::new(&paths, &p);
    let reading_availability = reading::Availability::new(&p);
    let ticket = e.ticket.lock().map_err(|_| Error::Busy)?.clone();
    for b in p.blocks() {
        if b.hidden {
            continue;
        }
        let role = roles.get(b.speaker.as_str()).copied();
        let binding = bindings.get(b.id.as_str()).copied();
        let (source, previous) = source_hints.hint(b);
        let mut row = json!({"key":format!("{}:{rev}:{}",e.scope_key,b.id),"source":source});
        if let Some(r) = binding {
            row["binding"] = json!(r)
        }
        if reading_availability.available(b, binding) {
            row["readingEnabled"] = json!(true);
        }
        if let Some(style) = role.and_then(|c| c.default_style_rev.as_ref()) {
            row["characterStyle"] = json!(style)
        }
        let effective = match binding.map(|r| r.mode) {
            Some(Mode::Off) => None,
            Some(Mode::Explicit) => binding.and_then(|r| r.style_rev.as_ref()),
            _ => role.and_then(|c| c.default_style_rev.as_ref()),
        };
        if let Some(style) = effective {
            row["effectiveStyle"] = json!(style)
        }
        if let Some(v) = previous {
            row["previous"] = json!(v)
        } else if b.match_previous {
            row["unavailable"] = json!("missing_source")
        }
        let pairs = takes
            .remove(b.id.as_str())
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let mut pair = render::present(
                    &mut row,
                    b,
                    rev,
                    r,
                    ticket.as_ref(),
                    neutral.contains(r.plan_id.as_str()),
                );
                if ticket.as_ref().is_some_and(|t| {
                    t.is_reattested()
                        && t.plan.id == r.plan_id
                        && t.plan.snapshot.block_id == b.id
                        && t.take_number() == r.take
                }) {
                    pair["reattested"] = json!(true);
                } else if !neutral.contains(r.plan_id.as_str())
                    && (b.approved_take.or(b.active)).is_some_and(|n| n != r.take)
                    && super::jobs::acting::reattest_available(
                        &paths,
                        pid,
                        b,
                        r,
                        rev,
                        frozen_takes
                            .get(&(b.id.as_str(), r.take))
                            .and_then(|id| frozen_plans.get(&(b.id.as_str(), *id)))
                            .copied(),
                    )
                {
                    pair["canReattest"] = json!(true);
                }
                pair
            })
            .collect::<Vec<_>>();
        row["pairs"] = json!(pairs);
        rows.insert(b.id.clone(), row);
    }
    e.check()?;
    let mut view = json!({
        "nonce":e.nonce.to_string(),
        "batchEnabled":true,
        "agentProposalsEnabled":true,
        "jevAdvisoryEnabled":true,
        "referenceReviewEnabled":true,
        "revision":rev,
        "styles":per.and_then(|x|x.styles.as_deref()).unwrap_or_default(),
        "blocks":rows
    });
    if e.line_enabled {
        view["lineEnabled"] = json!(true);
        view["linePrivateAuditionEnabled"] = json!(true);
    }
    Ok(Json(view))
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str, Error> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty() && x.len() <= 256)
        .ok_or(Error::Invalid)
}
fn intent(e: &Editor, v: &Value) -> Result<Intent, Error> {
    let i: Intent = serde_json::from_value(v["intent"].clone()).map_err(|_| Error::Invalid)?;
    if i.purpose != Purpose::Style && !(e.line_enabled && i.purpose == Purpose::Line) {
        return Err(Error::Sample("sample_purpose".into()));
    }
    Ok(i)
}
fn scope_fields(v: &Value) -> Result<(Uuid, u64), Error> {
    let id = Uuid::parse_str(field(v, "request_id")?).map_err(|_| Error::Invalid)?;
    if id.is_nil() {
        return Err(Error::Invalid);
    }
    Ok((id, v["expected_revision"].as_u64().ok_or(Error::Invalid)?))
}
fn scope(e: &Editor, pid: String, v: &Value) -> Result<(Scope, Uuid), Error> {
    let (id, expected_revision) = scope_fields(v)?;
    Ok((
        Scope {
            pid,
            owner: e.nonce,
            expected_revision,
        },
        id,
    ))
}
fn current(st: &AppState, s: &Scope) -> Result<project::SpeechProject, Error> {
    let (p, rev) =
        storage::load_with_revision(&st.workspace, &s.pid).map_err(|_| Error::Missing)?;
    if rev != s.expected_revision {
        return Err(Error::Conflict);
    }
    Ok(p)
}
async fn upload(
    State(st): State<AppState>,
    Extension(rt): Extension<Arc<Runtime>>,
    Path(pid): Path<String>,
    h: HeaderMap,
    mut form: Multipart,
) -> Result<Json<Value>, Error> {
    let e = rt.sessions.get(&h, &pid, false)?;
    let mut meta = form
        .next_field()
        .await
        .map_err(|_| Error::Invalid)?
        .ok_or(Error::Invalid)?;
    if meta.name() != Some("meta") {
        return Err(Error::Invalid);
    }
    let mut raw = Vec::new();
    while let Some(part) = meta.chunk().await.map_err(|_| Error::Invalid)? {
        if raw.len() + part.len() > 8192 {
            return Err(Error::Invalid);
        }
        raw.extend_from_slice(&part);
    }
    drop(meta);
    let v: Value = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
    if !e.line_enabled && v.get("target_block").is_some() {
        return Err(Error::Invalid);
    }
    fields(&v, &["intent", "target_block"])?;
    let i = intent(&e, &v)?;
    let (s, id) = scope(&e, pid, &v)?;
    rt.sessions.claim(&s.pid, "upload", id, &e)?;
    let known = e.replay.known("upload", id)?;
    let mut file = form
        .next_field()
        .await
        .map_err(|_| Error::Invalid)?
        .ok_or(Error::Invalid)?;
    if file.name() != Some("file") {
        return Err(Error::Invalid);
    }
    // A replay verifies the entire payload, but owns no additional preview slot.
    if known {
        let mut hash = blake3::Hasher::new();
        hash.update(&raw);
        let mut size = 0;
        while let Some(chunk) = file.chunk().await.map_err(|_| Error::Invalid)? {
            size += chunk.len();
            if size > crate::performance::capture::MAX_BYTES {
                return Err(Error::Invalid);
            }
            hash.update(&chunk);
        }
        drop(file);
        if form
            .next_field()
            .await
            .map_err(|_| Error::Invalid)?
            .is_some()
        {
            return Err(Error::Invalid);
        }
        e.check()?;
        return e
            .replay
            .begin("upload", id, hash.finalize())?
            .map(Json)
            .ok_or(Error::Conflict);
    }
    let permit = {
        let _guard = e.live()?;
        rt.capture.admit(s.clone()).map_err(sample)?
    };
    let bytes = permit.upload(file).await.map_err(sample)?;
    if form
        .next_field()
        .await
        .map_err(|_| Error::Invalid)?
        .is_some()
    {
        return Err(Error::Invalid);
    }
    blocking(move || {
        let mut hash = blake3::Hasher::new();
        hash.update(&raw);
        hash.update(&bytes);
        if let Some(v) = e.replay.begin("upload", id, hash.finalize())? {
            return Ok(Json(v));
        }
        let _guard = e.live()?;
        let result = current(&st, &s).and_then(|_| {
            let target = line::target(&e, &s, &v, &i)?;
            let preview = permit.stage(i, &bytes).map_err(sample)?;
            line::track(&e, &preview.asset_id, target)?;
            Ok(json!(preview))
        });
        e.replay.finish("upload".into(), id, result).map(Json)
    })
    .await
}
// Reject unknown controls before claiming request IDs or reserving a job.
// In particular a candidate cannot carry voice, rate or authority overrides.
fn fields(v: &Value, permitted: &[&str]) -> Result<(), Error> {
    if v.as_object().ok_or(Error::Invalid)?.keys().any(|k| {
        !matches!(k.as_str(), "request_id" | "expected_revision")
            && !permitted.contains(&k.as_str())
    }) {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn envelope<'a>(op: &'a str, v: &Value) -> Result<Option<&'a str>, Error> {
    let permitted: &[&str] = match op {
        "close" | "agent/list" => &[],
        "agent/respond" => &["proposal_id", "decision"],
        "batch/preview" => &["chapter", "selected_ids", "resume"],
        "batch/start" => &["batch_plan_id", "accepted"],
        "batch/status" | "batch/cancel" => &["batch_id"],
        "record/start" => &["intent", "device", "target_block"],
        "record/pulse" => &["session"],
        "record/stop" => &["session", "target_block"],
        "line/reading" => &["block", "profile"],
        "line/rhythm-proposals" => &["block", "style_rev"],
        "prosody/check" => &["block", "take", "comparison"],
        "prosody/preview" => &["block", "take", "comparison", "seam_after", "preview_key", "side"],
        "prosody/cancel" => &["target_request_id"],
        "reading/view" => &["block"],
        "reading/preview" => &["block", "text", "profile", "translation_confirmed", "annotation_only", "segments"],
        "reading/apply" => &["block", "plan_id", "confirmed"],
        "reading/undo" => &["block", "undo_id", "confirmed"],
        "line/analyze" | "line/reopen" => &["block", "profile", "sample_id"],
        "line/result" => &["block", "review"],
        "line/listen" => &["block", "review", "from", "to"],
        "reference/review" => &["block", "reference_mode"],
        "reference/audio" => &["block", "reference_mode", "proof"],
        "line/audition/listen" => &["block", "audition_id"],
        "line/audition/plan" => &["block", "review", "language", "pronunciation"],
        "line/audition/start" => &["block", "plan_id", "accepted_losses", "variant", "budget"],
        "line/recheck" => &["block", "review", "transcript", "timings", "anchors"],
        "line/retain" => &["block", "review", "language", "pronunciation", "confirmed"],
        "line/plan" => &["block", "review", "language", "pronunciation"],
        "line/style-measure" => &["block", "review", "language", "pronunciation", "role", "same_speaker"],
        "record/cancel" => &["token"],
        "listen" => &["asset"],
        "stage" => &["intent", "block", "take", "target_block"],
        "samples" => &["asset", "trim", "consent", "target_block"],
        "suggest" => &["chapter", "block"],
        "plan" if v.get("scenes").is_some() => &["chapter", "scenes"],
        "plan" => &["block", "edit", "variant", "budget", "instruction_language", "reference_mode", "reference_review", "rhythm_trial"],
        "candidate" => &["block", "plan_id", "accepted_losses", "variant", "budget"],
        "apply" if v.get("undo_id").is_some() => &["undo_id"],
        "apply" => &["plan_id", "selected_ids", "accepted_losses"],
        "reattest" | "reattest/compare" => &["block", "plan_id", "candidate_take"],
        "accept" => &[
            "block",
            "plan_id",
            "candidate_take",
            "approved_take",
            "selection",
            "confirmed",
            "mode",
            "fingerprint",
            "comparison",
            "restored_proof",
        ],
        "evidence" => &[
            "advisory",
            "view",
            "block",
            "plan_id",
            "candidate_take",
            "approved_take",
            "selection",
            "confirmed",
            "mode",
            "fingerprint",
            "comparison",
            "restored_proof",
        ],
        _ => {
            let token = op
                .strip_prefix("samples/")
                .and_then(|o| o.strip_suffix("/analyze"))
                .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .ok_or(Error::Missing)?;
            fields(v, &[])?;
            return Ok(Some(token));
        }
    };
    fields(v, permitted)?;
    if op == "evidence" {
        match v.get("advisory") {
            Some(advisory)
                if (advisory == "jev" || advisory == "jev_auto")
                    && v["view"] == "assisted"
                    && v.get("selection").is_none()
                    && v.get("confirmed").is_none() => {}
            None if v.get("view").is_none() => {}
            _ => return Err(Error::Invalid),
        }
    }
    Ok(None)
}
fn reference_for_editor(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    v: &Value,
    audio: bool,
) -> Result<Response, Error> {
    use super::jobs::acting::{proof_format, reviewed_reference, source_hint};
    e.check()?;
    let p = current(st, s)?;
    let id = field(v, "block")?;
    let b = p.blocks().find(|b| b.id == id && !b.hidden).ok_or(Error::Missing)?;
    let mode: Requested = serde_json::from_value(v["reference_mode"].clone()).map_err(|_| Error::Invalid)?;
    if mode == Requested::Auto {
        return Err(Error::Invalid);
    }
    let proof = if audio {
        Some(field(v, "proof")?).filter(|proof| proof_format(proof)).ok_or(Error::Invalid)?
    } else {
        ""
    };
    let engine = p.engine_of(b);
    let voice = p.voice_of(b).ok_or_else(|| Error::Sample("missing_voice".into()))?;
    let paths = super::api::paths(st);
    if !matches!(engine, "qwen3-tts" | "qwen3-tts-ru")
        || crate::engines::get(engine).is_none_or(|model| model.presets.iter().any(|entry| entry.id == voice))
        || source_hint(&paths, &p, b).0 != crate::performance::types::Source::Library
    {
        return Err(Error::Sample("unsupported_mode".into()));
    }
    let result = reviewed_reference(&paths, &voice, mode, engine)
        .map_err(|error| if audio { Error::Conflict } else { plans::failure(error) })?;
    let _guard = e.live()?;
    current(st, s)?;
    if audio {
        if result.proof != proof {
            return Err(Error::Conflict);
        }
        Ok(([("content-type", "audio/wav")], result.audio).into_response())
    } else {
        let mut reply = json!({
            "proof": result.proof,
            "audioRevision": result.audio_revision,
            "voice": voice,
            "language": result.language.effective
        });
        if let Some(text) = result.transcript {
            reply["transcript"] = json!(text);
        }
        Ok(Json(reply).into_response())
    }
}

async fn command(
    State(st): State<AppState>,
    Extension(rt): Extension<Arc<Runtime>>,
    Path((pid, op)): Path<(String, String)>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Response, Error> {
    if op.starts_with("line/") && !rt.sessions.supports_line() {
        return Err(Error::Missing);
    }
    if matches!(op.as_str(), "batch/status" | "batch/cancel") {
        envelope(&op, &v)?;
        let (_, revision) = scope_fields(&v)?;
        let id = field(&v, "batch_id")?;
        let active = rt.sessions.batch_receipt(&h, &pid, id)?;
        return Ok(Json(active.status(revision, op == "batch/cancel")?).into_response());
    }
    if op == "close" {
        envelope(&op, &v)?;
        scope_fields(&v)?;
        blocking(move || rt.sessions.close_scope(&h, &pid)).await?;
        return Ok(Json(json!({})).into_response());
    }
    let e = if op == "agent/list" {
        rt.sessions.peek(&h, &pid)?
    } else {
        rt.sessions.get(&h, &pid, false)?
    };
    let (s, id) = scope(&e, pid, &v)?;
    if !e.line_enabled && v.get("target_block").is_some() {
        return Err(Error::Invalid);
    }
    let analyze = envelope(&op, &v)?;
    if matches!(op.as_str(), "reference/review" | "reference/audio") {
        return blocking(move || reference_for_editor(&st, &e, &s, &v, op == "reference/audio")).await;
    }
    if op == "prosody/cancel" {
        e.check()?;
        let target = Uuid::parse_str(field(&v,"target_request_id")?).map_err(|_| Error::Invalid)?;
        if target.is_nil() || target == id {
            return Err(Error::Invalid);
        }
        // A cancellation may arrive after a revision changed. Its exact old
        // revision can cancel only that old operation, never current work.
        e.prosody.cancel(s.expected_revision,target)?;
        return Ok(Json(json!({})).into_response());
    }
    if matches!(op.as_str(), "prosody/check" | "prosody/preview") {
        use super::director_review::prosody::{self, EditorAction, Output, PreviewSide};
        let active = e.prosody.begin(s.expected_revision,id)?;
        let listen = op == "prosody/preview";
        let out = blocking(move || {
            e.check()?;
            let bid = field(&v, "block")?;
            let take = v["take"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n != 0).ok_or(Error::Invalid)?;
            let proof = field(&v, "comparison")?;
            let action = if listen {
                let after = v["seam_after"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n != 0).ok_or(Error::Invalid)?;
                let key = field(&v, "preview_key")?;
                if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    return Err(Error::Invalid);
                }
                let side = match field(&v, "side")? {
                    "original" => PreviewSide::Original,
                    "shortened" => PreviewSide::Shortened,
                    _ => return Err(Error::Invalid),
                };
                EditorAction::Preview { after, key, side }
            } else {
                EditorAction::Observe
            };
            let paths = api::paths(&st);
            let report = prosody::run_editor(
                &paths, (&s.pid, bid), s.expected_revision, take, proof, (e.nonce, action),
                || active.is_cancelled() || e.check().is_err(),
            ).map_err(|error| match error.as_str() {
                "prosody_busy" => Error::Busy,
                prosody::PREVIEW_UNAVAILABLE => Error::Unavailable(prosody::PREVIEW_UNAVAILABLE),
                _ => Error::Conflict,
            })?;
            if active.is_cancelled() {
                return Err(Error::Conflict);
            }
            e.check()?;
            Ok(report)
        }).await?;
        return Ok(match out {
            Output::Report(out) => ([( "cache-control", "no-store")], Json(out)).into_response(),
            Output::Wav(wav) => ([( "cache-control", "no-store"), ("content-type", "audio/wav")], wav).into_response(),
        });
    }
    if op == "line/audition/listen" {
        let bytes = blocking(move || audition::listen(&st, &e, &s, &v)).await?;
        return Ok(([("content-type", "audio/flac")], bytes).into_response());
    }
    if op == "line/listen" {
        let bytes = blocking(move || line::listen(&st, &e, &s, &v)).await?;
        return Ok(([("content-type", "audio/wav")], bytes).into_response());
    }
    if matches!(op.as_str(), "line/reading" | "line/rhythm-proposals" | "line/result" | "agent/list" | "reading/view" | "reading/preview") {
        let result = blocking(move || dispatch(&st, &rt, &e, &s, &op, &v, &h)).await?;
        return Ok(Json(result).into_response());
    }
    if op == "evidence" && v.get("advisory").is_none() {
        let result = blocking(move || render::evidence(&st, &e, &s, &v)).await?;
        return Ok(Json(result).into_response());
    }
    if op == "listen" {
        let audio = blocking(move || {
            current(&st, &s)?;
            rt.capture.listen(&s, field(&v, "asset")?).map_err(sample)
        })
        .await?;
        return Ok(([("content-type", "audio/wav")], audio).into_response());
    }
    if op == "record/pulse" {
        return Ok(Json(
            json!({"level":rt.capture.pulse(&s,field(&v,"session")?).map_err(sample)?}),
        )
        .into_response());
    }
    rt.sessions.claim(&s.pid, &op, id, &e)?;
    let digest = blake3::hash(&serde_json::to_vec(&v).map_err(|_| Error::Invalid)?);
    if let Some(r) = e.replay.begin(&op, id, digest)? {
        // A ready preview describes live, replaceable audition authority, not
        // a completed edit. A retry must not advertise it or rebuild a plan
        // implicitly. A new request ID prepares a fresh preview as usual.
        if op == "plan" && r["canAudition"] == true {
            return Ok((StatusCode::CONFLICT, Json(json!({"error":"acting_plan_refresh_required"}))).into_response());
        }
        if matches!(op.as_str(), "line/audition/plan" | "line/audition/start") {
            let plan = r
                .get("plan")
                .and_then(|p| p["id"].as_str())
                .or_else(|| v.get("plan_id").and_then(Value::as_str))
                .ok_or(Error::Conflict)?
                .to_owned();
            let block = field(&v, "block")?.to_owned();
            blocking(move || {
                current(&st, &s)?;
                let lease =
                    e.audition
                        .lock()
                        .map_err(|_| Error::Busy)?
                        .lookup(&s, &block, Some(&plan))?;
                lease.verify(&s)?;
                e.check()
            })
            .await?;
            return Ok(Json(r).into_response());
        }
        if op == "line/style-measure" {
            let result = r.clone();
            blocking(move || line::check_style_replay(&st, &e, &s, &v, &result)).await?;
            return Ok(Json(r).into_response());
        }
        if matches!(op.as_str(), "line/plan" | "line/recheck") {
            let result = blocking(move || line::replay(&st, &e, &s, &op, &v, r)).await?;
            return Ok(Json(result).into_response());
        }
        return Ok(Json(r).into_response());
    }
    let editor = e.clone();
    let name = op.clone();
    let result = if matches!(op.as_str(), "candidate" | "line/audition/start") {
        render::candidate(st, editor, s, v, op == "line/audition/start").await
    } else if op == "reattest/compare" {
        reattest::compare(st, editor, s, v).await
    } else if matches!(op.as_str(), "line/analyze" | "line/reopen") {
        line::analyze(st, editor, s, v, op == "line/reopen").await
    } else if op == "batch/start" {
        let pid = s.pid.clone();
        let nonce = e.nonce;
        batch_route::start(st, editor, s, v, |active| rt.sessions.store_batch(&h, &pid, nonce, active)).await
    } else if op == "evidence" {
        render::jev_advisory(st, editor, s, v).await
    } else if op == "suggest" {
        suggest(st, editor, s, v).await
    } else if let Some(token) = analyze {
        let job = analysis(st.clone(), s.clone(), editor, token.to_owned());
        st.jobs
            .enqueue(
                jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&s.pid)),
                job,
            )
            .await
            .map(|j| json!({"job_id":j}))
            .map_err(|_| Error::Busy)
    } else {
        blocking(move || dispatch(&st, &rt, &editor, &s, &name, &v, &h)).await
    };
    Ok(Json(e.replay.finish(op, id, result)?).into_response())
}
async fn suggest(st: AppState, e: Arc<Editor>, s: Scope, v: Value) -> Result<Value, Error> {
    use super::scene_director::{suggest, CueError};
    let chapter = field(&v, "chapter")?.to_owned();
    let bid = field(&v, "block")?.to_owned();
    let pid = s.pid;
    let state = st.clone();
    let meta = jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&pid));
    let job: jobs::JobFn = Box::new(move |_| {
        e.check().map_err(|_| "acting_conflict")?;
        jobs::check_cancelled()?;
        let cue =
            suggest(&state, &pid, &chapter, s.expected_revision, &bid).map_err(
                |err| match err {
                    CueError::Invalid => "acting_invalid",
                    CueError::Stale => "acting_conflict",
                    CueError::Inapplicable => "scene_inapplicable",
                    CueError::Unavailable => "missing_model",
                },
            )?;
        e.check().map_err(|_| "acting_conflict")?;
        jobs::check_cancelled()?;
        Ok(json!({"cue":cue}))
    });
    st.jobs
        .enqueue(meta, job)
        .await
        .map(|j| json!({"job_id":j}))
        .map_err(|_| Error::Busy)
}
fn dispatch(
    st: &AppState,
    rt: &Runtime,
    e: &Editor,
    s: &Scope,
    op: &str,
    v: &Value,
    h: &HeaderMap,
) -> Result<Value, Error> {
    let c = &rt.capture;
    if op == "record/cancel" {
        e.clear_audition();
        c.cancel(s, field(v, "token")?).map_err(sample)?;
        return Ok(json!({}));
    }
    e.check()?;
    let p = current(st, s)?;
    // Keep admission and publication inside the same editor lifetime as close.
    let _guard = e.live()?;
    Ok(match op {
        o if o.starts_with("line/") => line::dispatch(st, e, s, o, v)?,
        o if o.starts_with("reading/") => reading::dispatch(st, e, s, o, v, &p)?,
        "plan" => plans::plan(st, e, s, v)?,
        "batch/preview" => batch_route::preview(st, e, s, v)?,
        "agent/list" | "agent/respond" => agent::person(st, e, s, op, v)?,
        "reattest" => reattest::attach(st, e, s, v)?,
        "accept" => render::accept(st, e, s, v)?,
        "apply" => plans::apply(st, e, s, v)?,
        "record/start" => {
            if v.get("device")
                .is_some_and(|device| !device.is_string() && !device.is_null())
            {
                return Err(Error::Invalid);
            }
            let device = v["device"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let i = intent(e, v)?;
            let target = line::target(e, s, v, &i)?;
            let session = c.start(s.clone(), i, device, h).map_err(sample)?;
            line::track(e, &session, target)?;
            json!({"session":session})
        }
        "record/stop" => {
            let session = field(v, "session")?;
            let target = line::check_target(e, session, v)?;
            let preview = c.stop(s, session).map_err(sample)?;
            line::track(e, &preview.asset_id, target)?;
            json!(preview)
        }
        "stage" => {
            let i = intent(e, v)?;
            let target = line::target(e, s, v, &i)?;
            let bid = field(v, "block")?;
            let n = v["take"].as_u64().ok_or(Error::Invalid)?;
            let b = p.blocks().find(|b| b.id == bid).ok_or(Error::Missing)?;
            let take = b
                .takes
                .iter()
                .find(|t| u64::from(t.n) == n)
                .ok_or(Error::Missing)?;
            let permit = c.admit(s.clone()).map_err(sample)?;
            let paths = api::paths(st);
            let (samples, rate) =
                super::acting::raw_take::decode_kept_take(&paths, &s.pid, take).map_err(sample)?;
            let wav = crate::audio::wavio::encode_wav(&samples, rate as i32, 1);
            e.check()?;
            let preview = permit.stage(i, &wav).map_err(sample)?;
            line::track(e, &preview.asset_id, target)?;
            json!(preview)
        }
        "samples" => {
            let target = line::check_target(e, field(v, "asset")?, v)?;
            let trim = serde_json::from_value(v["trim"].clone()).map_err(|_| Error::Invalid)?;
            c.confirm(
                s,
                field(v, "asset")?,
                trim,
                v["consent"] == true,
                |sample, wav, signal| {
                    if (sample.purpose == Purpose::Line) != target.is_some() {
                        return Err("sample_purpose".into());
                    }
                    let mut line = e.line.lock().map_err(|_| "sample_state")?;
                    e.clear_audition();
                    line.draft = target.as_ref().map(|b| (s.expected_revision, b.clone(), sample.id.clone()));
                    line.pending = None;
                    e.replace_capture_draft(s, Draft {
                        target,
                        revision: s.expected_revision,
                        sample: sample.clone(),
                        wav: wav.to_owned(),
                        signal: Some(signal.to_owned()),
                        style: None,
                    })?;
                    Ok(json!({"sample_id":sample.id}))
                },
            )
            .map_err(sample)?
        }
        _ => return Err(Error::Missing),
    })
}
fn analysis(st: AppState, s: Scope, e: Arc<Editor>, id: String) -> jobs::JobFn {
    Box::new(move |_| {
        jobs::check_cancelled()?;
        current(&st, &s).map_err(|_| "acting_conflict")?;
        let (pcm, lang) = {
            let mut draft = e.draft.lock().map_err(|_| "acting_busy")?;
            let d = draft
                .as_mut()
                .filter(|d| {
                    d.revision == s.expected_revision
                        && d.sample.id == id
                        && d.sample.purpose == Purpose::Style
                })
                .ok_or("acting_conflict")?;
            (
                d.signal.take().ok_or("sample_consumed")?,
                d.sample.sample_lang.clone(),
            )
        };
        let tone = match lang
            .split('-')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "ru" | "en" | "fr" | "es" | "pt" => features::Tone::NonTonal,
            _ => features::Tone::Review,
        };
        let a = features::analyze_until(&pcm, 16000, || {
            jobs::cancelled() || e.closed.load(Ordering::Acquire)
        });
        jobs::check_cancelled()?;
        let a = a.map_err(|_| "sample_analysis")?;
        let report = a.style(&id, tone, true).map_err(|_| "sample_analysis")?;
        let (rhythm, rhythm_unavailable) = match a.rhythm_preview() {
            Ok(preview) => (Some(preview), None),
            Err(reason) => (None, Some(reason)),
        };
        let analysis_report = json!({
            "unavailable": report.unavailable,
            "pitchMissing": report.pitch_missing,
            "rhythmPreview": rhythm,
            "rhythmUnavailable": rhythm_unavailable,
            "tempo": "requires_reviewed_reading_and_neutral",
            "pauseCharacter": "requires_reviewed_phrase_boundaries"
        });
        if report.features.is_empty() {
            return Err("sample_analysis".into());
        }
        let style = StyleRevision {
            id: Uuid::new_v4().simple().to_string(),
            rev: 1,
            name: format!("{} · {}", lang, &id[..6]),
            sample_lang: lang,
            purpose: Purpose::Style,
            features: report.features,
            analyzer_version: features::VERSION.into(),
        };
        current(&st, &s).map_err(|_| "acting_conflict")?;
        let mut draft = e.draft.lock().map_err(|_| "acting_busy")?;
        let d = draft
            .as_mut()
            .filter(|d| d.sample.id == id)
            .ok_or("acting_conflict")?;
        jobs::check_cancelled()?;
        e.check().map_err(|_| "acting_conflict")?;
        d.style = Some(style.clone());
        Ok(json!({"style":style,"analysis":analysis_report}))
    })
}
#[cfg(test)]
mod tests;
