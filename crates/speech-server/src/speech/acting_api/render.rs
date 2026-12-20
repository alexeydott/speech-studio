//! One active editor preview plus one in-flight/retained adoption ticket.
//! Authorization is ephemeral, never reconstructed from client-posted plan data.
use super::*;
use crate::engines::{acpp, models, qwen_tts};
use crate::performance::compile::Evidence;
use crate::speech::{
    acting::{language, style},
    director_review,
    jobs::acting as engine,
};
use std::path::Path;
pub(super) type Ticket = Arc<engine::Prepared>;

/// Bound all plans for the same editor and block, not just each HTTP retry.
/// A new project revision resets the budget; older queued requests stay stale.
#[derive(Default)]
pub(super) struct Budget {
    revision: Option<u64>,
    blocks: std::collections::HashMap<String, Vec<(String, u32)>>,
}
impl Budget {
    fn reserve(&mut self, revision: u64, bid: &str, plan: &str, cost: u32) -> Result<(), Error> {
        if self.revision.is_some_and(|r| r > revision) {
            return Err(Error::Conflict);
        }
        if self.revision != Some(revision) {
            self.blocks.clear();
            self.revision = Some(revision)
        }
        let calls = self.blocks.entry(bid.to_string()).or_default();
        if calls.iter().any(|(k, _)| k == plan) {
            return Err(Error::Conflict);
        }
        if calls.iter().map(|(_, n)| n).sum::<u32>() + cost > 3 {
            return Err(Error::Sample("render_budget".into()));
        }
        calls.push((plan.to_string(), cost));
        Ok(())
    }
}
pub(super) fn variant(v: &Value) -> Result<(&'static str, u32), Error> {
    match (v.get("variant"), v.get("budget")) {
        (None, None) => Ok(("style", 1)),
        (Some(a), Some(n)) if a == "pair" && n.as_u64() == Some(2) => Ok(("pair", 2)),
        _ => Err(Error::Invalid),
    }
}
// This one-revision attestation comes only from the checked local editor
// plan action. Never persist or accept it in a recipe, candidate or MCP body.
fn check_instruction(
    engine_id: &str,
    binding: &BlockBinding,
    saved_intent: Option<&str>,
    language: Option<&str>,
) -> Result<bool, Error> {
    let cue = binding.intent.as_deref();
    if language.is_none() {
        return if cue.is_some()
            && cue != saved_intent
            && binding.mode != Mode::Off
            && binding.intensity.unwrap_or(1.) > 0.
        {
            Err(Error::Sample("unverified_instruction_language".into()))
        } else {
            Ok(false)
        };
    }
    let p = binding
        .language_plan
        .as_ref()
        .ok_or_else(|| Error::Sample("instruction_language_mismatch".into()))?;
    let speech = &p.speech_lang;
    let russian = |lang: &Language| {
        lang.effective
            .split('-')
            .next()
            .is_some_and(|x| x.eq_ignore_ascii_case("ru"))
            && lang.source != LanguageSource::Unknown
    };
    if language != Some("ru")
        || engine_id != "drama3"
        || !russian(speech)
        || speech.engine_code.as_deref() != Some("ru")
        || p.segments.iter().any(|s| !russian(&s.speech_lang))
    {
        return Err(Error::Sample("instruction_language_mismatch".into()));
    }
    let cue = cue.ok_or_else(|| Error::Sample("instruction_text_invalid".into()))?;
    let is_ru = |c: char| matches!(c, 'А'..='Я' | 'а'..='я' | 'Ё' | 'ё');
    if cue.chars().count() > 120
        || !cue.chars().any(is_ru)
        || cue
            .chars()
            .any(|c| !is_ru(c) && !c.is_ascii_digit() && !" ,.!?:;–—-()".contains(c))
        || binding.mode == Mode::Off
        || binding.intensity.unwrap_or(1.) == 0.
    {
        return Err(Error::Sample("instruction_text_invalid".into()));
    }
    Ok(true)
}

pub(super) fn prepare(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    preview: &style::Preview,
    variant: &str,
    instruction_language: Option<&str>,
    (mode, reference): (Option<Requested>, Option<(Requested, &engine::ReferenceReview)>),
) -> Result<Ticket, Error> {
    let p = current(st, s)?;
    let mut binding = preview.binding.clone();
    if mode == Some(Requested::Auto) {
        binding.reference_mode = None;
    }
    let b = p
        .blocks()
        .find(|b| b.id == binding.block_id && !b.hidden)
        .ok_or(Error::Missing)?;
    binding.language_plan = Some(
        language::resolve(
            &p,
            b,
            &binding,
            preview.style.as_ref().map(|r| r.sample_lang.as_str()),
        )
        .map_err(plans::failure)?,
    );
    let checked = check_instruction(
        p.engine_of(b),
        &binding,
        crate::speech::project::acting::binding(&p, b).and_then(|saved| saved.intent.as_deref()),
        instruction_language,
    )?;
    if checked {
        let plan = binding.language_plan.as_mut().ok_or(Error::Invalid)?;
        plan.direction_lang = Some(plan.speech_lang.clone());
    }
    let native_cue = checked.then(|| {
        format!(
            "instruction:{}",
            binding.intent.as_deref().unwrap_or_default()
        )
    });
    binding.reading.get_or_insert_with(|| Reading {
        original: preview.original.clone(),
        selected: preview.original.clone(),
        approved: true,
        requires_translation: false,
        prepared_digest: preview.original.digest.clone(),
    });
    let opts = engine::Options {
        draft: Some(engine::Draft {
            character: preview.character.clone(),
            style: preview.style.clone(),
        }),
        binding,
        previous: None,
        evidence: Evidence::Trial,
        instruction_language_checked: checked,
        version: format!("{}:acting-v1", env!("CARGO_PKG_VERSION")),
        seed: None,
        variant: variant.into(),
    };
    let paths = api::paths(st);
    let mut prepared = if let Some((mode, review)) = reference {
        engine::preview_reference(&paths, &s.pid, &b.id, s.expected_revision, opts, mode, review)
    } else {
        engine::preview(&paths, &s.pid, &b.id, s.expected_revision, opts)
    }.map_err(plans::failure)?;
    if native_cue.as_ref().is_some_and(|command| {
        prepared
            .plan
            .provenance
            .get("axis:direction")
            .map(String::as_str)
            != Some("native")
            || !prepared.plan.commands.contains(command)
    }) {
        return Err(Error::Sample("instruction_not_native".into()));
    }
    check_similarity(&paths.models_root, &p, &prepared)?;
    e.check()?;
    prepared.lease = Some(e.closed.clone());
    Ok(Arc::new(prepared))
}
pub(super) fn checked(e: &Editor, bid: &str, v: &Value) -> Result<Ticket, Error> {
    let id = field(v, "plan_id")?;
    e.check()?;
    let ticket = e.ticket.lock().map_err(|_| Error::Busy)?;
    ticket
        .as_ref()
        .filter(|t| t.plan.id == id && t.plan.snapshot.block_id == bid)
        .cloned()
        .ok_or(Error::Conflict)
}
fn server_present(repo: &Path, choice: &str) -> bool {
    acpp::build_for(choice).is_ok_and(|build| {
        acpp::exe(repo, build).is_file()
            && (std::env::var_os("SPEECH_STUDIO_AUDIOCPP_SERVER").is_some()
                || acpp::missing_libraries(repo, build).is_empty())
    })
}

// Mirror the selected host, not just the model name. Qwen preset voices use
// the native library; the base talker and stress adapter require audio.cpp.
fn tts_present(repo: &Path, root: &Path, engine: &str, voice_kind: VoiceKind) -> bool {
    let weights = match engine {
        "drama3" => return models::drama_installed(root),
        "higgs" => acpp::higgs_gguf(root).is_ok_and(|f| f.is_file()),
        "supertonic" => crate::engines::supertonic::installed(root),
        "audio8" => crate::engines::audio8::installed(root),
        "voxcpm2" => {
            crate::engines::voxcpm::installed(root) && models::voxcpm_lora_source(root).is_ok()
        }
        "qwen3-tts" | "qwen3-tts-ru" => {
            let stress = engine == qwen_tts::ENGINE_STRESS;
            let base = voice_kind != VoiceKind::Preset || stress;
            let ok = qwen_tts::installed(root, &models::qwen_quant(root), base, stress);
            if !base {
                return ok;
            }
            ok
        }
        _ => false,
    };
    weights && server_present(repo, models::server_choice(root, "tts_backend"))
}

// This is an installed-only path, never the legacy synthesis/setup path.
// Require ASR and VAD before spending an audition or starting a model.
pub(super) fn check_recognizer(
    repo: &std::path::Path,
    models: &std::path::Path,
    lang: &str,
) -> Result<(), Error> {
    let asr = crate::app::recognition::choice_of(repo, models, lang, "performance", "")
        .map_err(|_| Error::Unavailable("acting_asr_unavailable"))?;
    if let models::AsrChoice::Server { choice, .. }
    | models::AsrChoice::CrisperWhisper { choice, .. } = &asr
    {
        if !server_present(repo, choice) {
            return Err(Error::Unavailable("acting_asr_unavailable"));
        }
    }
    Ok(())
}
fn check_components(repo: &Path, models: &Path, lang: &str) -> Result<(), Error> {
    check_recognizer(repo, models, lang)?;
    if !crate::engines::vad::installed(models) {
        return Err(Error::Unavailable("acting_vad_unavailable"));
    }
    Ok(())
}
pub(super) const MISSING_WESPEAKER: &str = "acting_wespeaker_unavailable";
pub(super) const MISSING_SIMILARITY_REFERENCE: &str = "acting_similarity_reference_required";

pub(super) fn check_wespeaker(models: &Path, enabled: bool) -> Result<(), Error> {
    if !enabled {
        return Ok(());
    }
    // Same local file as the renderer and the Settings setup marker. Do not
    // call setup or load an ONNX session to decide whether to offer an audition.
    let path = dub_faces::wespeaker_path(models);
    static MARKER: std::sync::OnceLock<Option<crate::setup::Marker>> = std::sync::OnceLock::new();
    let marker = MARKER.get_or_init(|| {
        crate::setup::manifest()
            .into_iter()
            .find(|c| c.id == "wespeaker")
            .and_then(|c| c.markers.first().copied())
    });
    if !marker.is_some_and(|m| {
        m.rel.strip_prefix("models/").is_some_and(|rel| models.join(rel) == path)
            && std::fs::metadata(&path)
                .is_ok_and(|f| f.is_file() && m.expect > 0 && f.len() == m.expect)
    }) {
        return Err(Error::Unavailable(MISSING_WESPEAKER));
    }
    Ok(())
}

pub(super) fn check_similarity(
    models: &Path,
    project: &project::SpeechProject,
    ticket: &engine::Prepared,
) -> Result<(), Error> {
    require_similarity(models, project.settings.qc.similarity, ticket.has_similarity_reference())
}

fn require_similarity(models: &Path, enabled: bool, reference: bool) -> Result<(), Error> {
    if enabled && !reference {
        return Err(Error::Sample(MISSING_SIMILARITY_REFERENCE.into()));
    }
    check_wespeaker(models, enabled)
}

pub(super) fn check_installed(
    paths: &crate::speech::SpeechPaths,
    plan: &PerformancePlan,
) -> Result<(), Error> {
    let lang = plan
        .snapshot
        .language_plan
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or(Error::Invalid)?;
    check_components(&paths.repo_root, &paths.models_root, lang)?;
    if !tts_present(
        &paths.repo_root,
        &paths.models_root,
        &plan.engine,
        plan.voice_kind,
    ) {
        return Err(Error::Unavailable("missing_model"));
    }
    Ok(())
}
pub(super) fn job_error(msg: String) -> String {
    match msg.as_str() {
        jobs::CANCELLED
        | "acting_asr_failed"
        | "acting_vad_failed"
        | "acting_qc_failed"
        | "acting_qc_normalization_failed"
        | "acting_voice_check_failed"
        | "acting_alignment_failed"
        | "acting_store_failed" => return msg,
        _ => {}
    }
    if let Some(mut f) = msg
        .strip_prefix("performance: ")
        .and_then(|s| serde_json::from_str::<Failure>(s).ok())
    {
        f.block_id = None;
        f.range = None;
        return format!("performance: {}", json!(f));
    }
    "acting_render_failed".into()
}
pub(super) async fn candidate(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
    private: bool,
) -> Result<Value, Error> {
    let bid = field(&v, "block")?.to_owned();
    let ticket = checked(&e, &bid, &v)?;
    if ticket.is_reattested() {
        return Err(Error::Conflict);
    }
    if ticket.is_private_session() != private {
        return Err(Error::Forbidden);
    }
    let losses: Vec<String> =
        serde_json::from_value(v["accepted_losses"].clone()).map_err(|_| Error::Invalid)?;
    if ticket.plan.snapshot.revision != s.expected_revision || losses != ticket.plan.losses {
        return Err(Error::Conflict);
    }
    let (variant, budget) = if ticket.plan.route == Route::TtsLine {
        if !e.line_enabled || v["variant"] != "line" || v["budget"].as_u64() != Some(1) {
            return Err(Error::Invalid);
        }
        ("line", 1)
    } else {
        variant(&v)?
    };
    if (variant == "pair") != ticket.plan.provenance.contains_key("style_pair_mode") {
        return Err(Error::Conflict);
    }
    let req = Candidate {
        request_id: field(&v, "request_id")?.into(),
        expected_revision: s.expected_revision,
        performance: CandidatePerformance {
            plan_id: ticket.plan.id.clone(),
            route: ticket.plan.route,
            variant: variant.into(),
            seed: None,
            budget,
        },
        check: Some(true),
        voice: None,
        rate: None,
        match_previous: None,
    };
    req.check(&ticket.plan).map_err(|_| Error::Invalid)?;
    let work = worker(st.clone(), WorkerAuthority::Editor(e), s.clone(), ticket, req, losses).await?;
    st.jobs
        .enqueue(jobs::JobMeta::new(jobs::JobKind::Synth, Some(&s.pid)), work)
        .await
        .map(|job_id| json!({"job_id":job_id}))
        .map_err(|_| Error::Busy)
}
pub(super) enum WorkerAuthority {
    Editor(Arc<Editor>),
    Batch(super::batch::Cancel, Arc<Mutex<Budget>>),
}

pub(super) async fn worker(
    st: AppState,
    authority: WorkerAuthority,
    s: Scope,
    ticket: Ticket,
    req: Candidate,
    losses: Vec<String>,
) -> Result<jobs::JobFn, Error> {
    let (e, batch, reserve) = match authority {
        WorkerAuthority::Editor(editor) => (Some(editor.clone()), None, editor.budget.clone()),
        WorkerAuthority::Batch(cancel, budget) => (None, Some(cancel), budget),
    };
    let bid = ticket.plan.snapshot.block_id.clone();
    if ticket.is_reattested() {
        return Err(Error::Conflict);
    }
    let budget = req.performance.budget;
    let paths = api::paths(&st);
    let private = ticket.is_private_session();
    if private && batch.is_some() {
        return Err(Error::Forbidden);
    }
    let expected = s.clone();
    let selected = ticket.clone();
    let checked_state = st.clone();
    let admission_editor = e.clone();
    let paths = blocking(move || {
        let project = current(&checked_state, &expected)?;
        check_similarity(&paths.models_root, &project, &selected)?;
        check_installed(&paths, &selected.plan)?;
        if private {
            let admission_editor = admission_editor.as_ref().ok_or(Error::Forbidden)?;
            let bid = &selected.plan.snapshot.block_id;
            let lease = admission_editor
                .audition
                .lock()
                .map_err(|_| Error::Busy)?
                .lookup(&expected, bid, Some(&selected.plan.id))?;
            lease.verify(&expected)?;
            selected
                .verify_session_audition(&paths, &expected.pid, bid)
                .map_err(plans::failure)?;
            admission_editor.check()?;
        }
        Ok(paths)
    })
    .await?;
    let pid = s.pid.clone();
    Ok(Box::new(move |_| {
        jobs::check_cancelled()?;
        let live = if let Some(cancel) = &batch {
            if cancel.requested() {
                return Err(jobs::CANCELLED.into());
            }
            ticket
                .lease
                .as_ref()
                .is_some_and(|lease| Arc::ptr_eq(lease, cancel.flag()))
        } else {
            let e = e.as_ref().ok_or("acting_conflict")?;
            e.check().map_err(|_| "acting_conflict")?;
            e.ticket
                .lock()
                .map_err(|_| "acting_busy")?
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(t, &ticket))
        };
        if !live {
            return Err("acting_conflict".into());
        }
        let project = current(&st, &s).map_err(|_| "acting_conflict")?;
        check_similarity(&paths.models_root, &project, &ticket).map_err(|error| match error {
            Error::Sample(code) => code,
            Error::Unavailable(code) => code.into(),
            _ => "acting_conflict".into(),
        })?;
        if batch.is_some() || private {
            check_installed(&paths, &ticket.plan).map_err(|_| "acting_components_unavailable")?;
        }
        reserve
            .lock()
            .map_err(|_| "acting_busy")?
            .reserve(req.expected_revision, &bid, &ticket.plan.id, budget)
            .map_err(|err| {
                if matches!(err, Error::Conflict) {
                    "acting_conflict"
                } else {
                    "render_budget"
                }
            })?;
        if !private {
            return engine::candidate(&paths, &pid, &bid, &ticket, &req, &losses)
                .map_err(job_error);
        }
        let err = |_: Error| "acting_conflict".to_owned();
        let e = e.as_ref().ok_or("acting_conflict")?;
        let lease = e
            .audition
            .lock()
            .map_err(|_| "acting_busy")?
            .lookup(&s, &bid, Some(&ticket.plan.id))
            .map_err(err)?;
        lease.verify(&s).map_err(err)?;
        e.audition
            .lock()
            .map_err(|_| "acting_busy")?
            .consume(&s, &lease)
            .map_err(err)?;
        let result = engine::session_candidate(&paths, &pid, &bid, &ticket, &req, &losses)
            .map_err(job_error)?;
        ticket
            .verify_session_audition(&paths, &pid, &bid)
            .map_err(job_error)?;
        if !result.duration.is_finite() || result.duration <= 0.0 {
            return Err("acting_render_failed".into());
        }
        lease.verify(&s).map_err(err)?;
        jobs::check_cancelled()?;
        if let Some(job) = jobs::current() {
            job.begin_commit()?;
        }
        let mut slot = e.audition.lock().map_err(|_| "acting_busy")?;
        e.check().map_err(err)?;
        let id = slot.publish(&s, &lease, result.bytes).map_err(err)?;
        Ok(json!({"audition_id":id.to_string(),"listen_only":true}))
    }))
}
pub(super) fn accept(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let ticket = checked(e, bid, v)?;
    if ticket.is_private_session() {
        return Err(Error::Forbidden);
    }
    let mut body = v.clone();
    body.as_object_mut().ok_or(Error::Invalid)?.remove("block");
    body.as_object_mut()
        .ok_or(Error::Invalid)?
        .remove("restored_proof");
    let req: Accept = serde_json::from_value(body).map_err(|_| Error::Invalid)?;
    super::reattest::check(e, &ticket, &req, v.get("restored_proof"))?;
    if !req.confirmed {
        return Err(Error::Forbidden);
    }
    let p = api::paths(st);
    engine::accept(
        &p,
        &s.pid,
        bid,
        &ticket,
        &req,
        |project, block, candidate, proof| {
            director_review::verify_performance_pair(&p, &s.pid, project, block, candidate, proof)
        },
    )
    .map_err(plans::failure)
}
pub(super) fn present(
    row: &mut Value,
    b: &project::Block,
    rev: u64,
    meta: &TakePerformance,
    ticket: Option<&Ticket>,
    neutral: bool,
) -> Value {
    let mut pair = json!({"take":meta.take,"planId":meta.plan_id});
    if neutral {
        pair["reason"] = json!("neutral_listen_only");
        return pair;
    }
    let active = ticket.is_some_and(|t| {
        t.plan.id == meta.plan_id
            && t.plan.snapshot.block_id == b.id
            && t.plan.snapshot.revision.checked_add(1) == Some(rev)
    });
    if !active {
        pair["reason"] = json!("acting_conflict")
    } else if !b
        .takes
        .iter()
        .find(|t| t.n == meta.take)
        .is_some_and(director_review::performance_qc)
    {
        pair["reason"] = json!("failed_qc")
    }
    if active
        && b.active.is_none()
        && b.approved_take.is_none()
        && b.pinned.is_none()
        && b.review != "approved"
    {
        row["first"] = pair.clone();
        pair["reason"] = json!("first_use_only");
    }
    pair
}

fn verified_evidence<'a>(
    e: &Editor,
    s: &Scope,
    v: &'a Value,
    assisted: bool,
) -> Result<(&'a str, Ticket, Accept), Error> {
    let bid = field(v, "block")?;
    let ticket = checked(e, bid, v)?;
    if ticket.is_private_session() {
        return Err(Error::Forbidden);
    }
    let mut body = v.clone();
    body.as_object_mut().ok_or(Error::Invalid)?.remove("block");
    body.as_object_mut()
        .ok_or(Error::Invalid)?
        .remove("restored_proof");
    body.as_object_mut()
        .ok_or(Error::Invalid)?
        .remove("advisory");
    if assisted {
        if v["view"] != "assisted"
            || body.get("selection").is_some()
            || body.get("confirmed").is_some()
        {
            return Err(Error::Forbidden);
        }
        let body = body.as_object_mut().ok_or(Error::Invalid)?;
        body.remove("view");
        // A comparison identity only. This receipt cannot pass K7 adoption.
        body.insert("selection".into(), json!("listen_only"));
        body.insert("confirmed".into(), json!(false));
    }
    let proof: Accept = serde_json::from_value(body).map_err(|_| Error::Invalid)?;
    super::reattest::check(e, &ticket, &proof, v.get("restored_proof"))?;
    if !assisted && (!proof.confirmed || proof.selection != Selection::Approve) {
        return Err(Error::Forbidden);
    }
    if ticket.plan.snapshot.revision.checked_add(1) != Some(s.expected_revision) {
        return Err(Error::Conflict);
    }
    Ok((bid, ticket, proof))
}

/// Only the authenticated editor schedules this. It shares the existing
/// comparison proof, but does not run standard analysis or write anything.
pub(super) async fn jev_advisory(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
) -> Result<Value, Error> {
    let (bid, ticket, proof) = verified_evidence(&e, &s, &v, true)?;
    let bid = bid.to_owned();
    let paths = api::paths(&st);
    let pid = s.pid.clone();
    let rev = s.expected_revision;
    let automatic = v["advisory"] == "jev_auto";
    let comparison = proof.comparison.clone().ok_or(Error::Invalid)?;
    {
        let mut runs = e.advisory_runs.lock().map_err(|_| Error::Busy)?;
        if runs.len() >= 64 || !runs.insert(comparison.clone()) {
            return Err(Error::Conflict);
        }
    }
    let editor = e.clone();
    let work: jobs::JobFn = Box::new(move |_| {
        let run = || -> Result<Value, Error> {
            e.check()?;
            super::reattest::check(&e, &ticket, &proof, v.get("restored_proof"))?;
            let report =
                director_review::acting_jev_advisory(&paths, &pid, &bid, rev, &proof, automatic)
                    .map_err(plans::failure)?;
            e.check()?;
            super::reattest::check(&e, &ticket, &proof, v.get("restored_proof"))?;
            Ok(json!({"advisory":report}))
        };
        jobs::check_cancelled()?;
        run().map_err(|e| {
            match e {
                Error::Conflict | Error::Forbidden | Error::Missing => "acting_conflict",
                _ => "acting_jev_unavailable",
            }
            .into()
        })
    });
    match st
        .jobs
        .enqueue(
            jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&s.pid)),
            work,
        )
        .await
    {
        Ok(id) => Ok(json!({"job_id":id})),
        Err(_) => {
            editor
                .advisory_runs
                .lock()
                .map_err(|_| Error::Busy)?
                .remove(&comparison);
            Err(Error::Busy)
        }
    }
}
/// A verified listening choice grants inspection only, never selection or approval.
pub(super) fn evidence(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let (bid, ticket, proof) = verified_evidence(e, s, v, false)?;
    let paths = api::paths(st);
    let verify = |p: &project::SpeechProject, measure: bool| -> Result<Value, Error> {
        super::reattest::check(e, &ticket, &proof, v.get("restored_proof"))?;
        let b = p.blocks().find(|b| b.id == bid).ok_or(Error::Conflict)?;
        let candidate = b
            .takes
            .iter()
            .find(|t| t.n == proof.candidate_take)
            .ok_or(Error::Conflict)?;
        let reference = b
            .takes
            .iter()
            .find(|t| Some(t.n) == proof.approved_take)
            .ok_or(Error::Conflict)?;
        if !p
            .performance
            .iter()
            .flat_map(|x| x.takes.iter().flatten())
            .any(|r| r.block_id == bid && r.take == candidate.n && r.plan_id == proof.plan_id)
        {
            return Err(Error::Conflict);
        }
        director_review::verify_performance_pair(&paths, &s.pid, p, b, candidate, &proof)
            .map_err(plans::failure)?;
        e.check()?;
        if !measure {
            return Ok(Value::Null);
        }
        let report = crate::speech::acting::evidence::after_choice(
            &paths, &s.pid, p, b, reference, candidate,
        )
        .map_err(|_| Error::Sample("evidence_unavailable".into()))?;
        Ok(json!({"evidence":report}))
    };
    let result = verify(&current(st, s)?, true)?;
    verify(&current(st, s)?, false)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn similarity_precedes_admission_for_clones_presets_and_private_line() {
        for (preset, private, enabled, expected) in [
            (false, false, true, MISSING_WESPEAKER),
            (true, false, true, MISSING_SIMILARITY_REFERENCE),
            (false, true, true, MISSING_WESPEAKER),
            (false, false, false, "acting_asr_unavailable"),
            (true, false, false, "acting_asr_unavailable"),
        ] {
            let (_dir, st, pid, mut prepared, req) =
                engine::tests::similarity_fixture(preset, private, enabled);
            assert_eq!(prepared.has_similarity_reference(), !preset);
            let editor = Arc::new(Editor::new(Capture::new(), true));
            let scope = Scope { pid, owner: editor.nonce, expected_revision: req.expected_revision };
            let bid = prepared.plan.snapshot.block_id.clone();
            let id = prepared.plan.id.clone();
            let losses = prepared.plan.losses.clone();
            prepared.lease = Some(editor.closed.clone());
            let ticket = Arc::new(prepared);
            *editor.ticket.lock().unwrap() = Some(ticket.clone());
            if private {
                editor.audition.lock().unwrap().arm(super::super::audition::CandidateLease::new(
                    scope.clone(), bid.clone(), id.clone(), Arc::new(AtomicBool::new(true)), || true,
                ));
            }
            let result = worker(st.clone(), WorkerAuthority::Editor(editor.clone()), scope.clone(), ticket.clone(), req, losses).await;
            match result {
                Err(Error::Unavailable(actual)) => assert_eq!(actual, expected),
                Err(Error::Sample(actual)) => assert_eq!(actual, expected),
                Err(other) => panic!("unexpected admission error {other:?}"),
                Ok(_) => panic!("must not create a render job"),
            }
            assert!(editor.budget.lock().unwrap().blocks.is_empty());
            assert!(Arc::ptr_eq(editor.ticket.lock().unwrap().as_ref().unwrap(), &ticket));
            if private {
                let mut slot = editor.audition.lock().unwrap();
                let lease = slot.lookup(&scope, &bid, Some(&id)).unwrap();
                // Still consumable exactly once: preflight did not spend it.
                slot.consume(&scope, &lease).unwrap();
                assert!(slot.consume(&scope, &lease).is_err());
            }
            assert!(st.jobs.list(None).await.is_empty());
        }
    }

    #[test]
    fn we_speaker_marker_is_checked_in_the_effective_models_root() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("custom-model-root");
        let path = dub_faces::wespeaker_path(&models);
        let marker = crate::setup::manifest().into_iter()
            .find(|c| c.id == "wespeaker").unwrap().markers[0];
        let set_len = |n| std::fs::File::create(&path).unwrap().set_len(n).unwrap();
        assert!(require_similarity(&models, false, false).is_ok());
        assert!(!models.exists());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        set_len(marker.expect - 1);
        assert!(matches!(require_similarity(&models, true, true), Err(Error::Unavailable(MISSING_WESPEAKER))));
        set_len(marker.expect);
        assert!(require_similarity(&models, true, true).is_ok());
        assert!(matches!(require_similarity(&models, true, false), Err(Error::Sample(code)) if code == MISSING_SIMILARITY_REFERENCE));
    }

    #[test]
    fn missing_local_recognizer_fails_without_setup_or_renderer() {
        let root = tempfile::tempdir().unwrap();
        let models = root.path().join("models");
        let e = check_components(root.path(), &models, "en").unwrap_err();
        assert!(matches!(e, Error::Unavailable("acting_asr_unavailable")));
        assert_eq!(e.into_response().status(), StatusCode::SERVICE_UNAVAILABLE);
        for engine in [
            "qwen3-tts",
            "qwen3-tts-ru",
            "higgs",
            "voxcpm2",
            "audio8",
            "drama3",
            "supertonic",
            "remote",
        ] {
            assert!(
                !tts_present(root.path(), &models, engine, VoiceKind::Clone),
                "{engine}"
            );
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
    #[test]
    fn job_errors_never_pass_paths_or_transcripts() {
        for id in [
            jobs::CANCELLED,
            "acting_asr_failed",
            "acting_store_failed",
            "acting_vad_failed",
        ] {
            assert_eq!(job_error(id.to_owned()), id);
            assert_eq!(
                job_error(format!("{id}: private audio.flac")),
                "acting_render_failed"
            );
        }
        let f = Failure {
            schema: Version,
            status: Status::Stale,
            reason: Reason::ProtectedBlock,
            block_id: Some("private".into()),
            range: Some([1, 4]),
        };
        let clean = job_error(format!("performance: {}", json!(f)));
        assert!(!clean.contains("private"));
        assert!(clean.contains("protected_block"));
    }
    #[test]
    fn paired_calls_are_explicit_and_rerolls_share_the_block_budget() {
        assert_eq!(variant(&json!({})).unwrap(), ("style", 1));
        assert!(variant(&json!({"budget":2})).is_err());
        assert!(variant(&json!({"variant":"pair","budget":3})).is_err());
        assert_eq!(
            variant(&json!({"variant":"pair","budget":2})).unwrap(),
            ("pair", 2)
        );
        let mut b = Budget::default();
        b.reserve(5, "a", "plan", 2).unwrap();
        assert!(b.reserve(5, "a", "plan", 1).is_err());
        assert!(b.reserve(5, "a", "pair2", 2).is_err());
        b.reserve(5, "a", "other", 1).unwrap();
        b.reserve(5, "b", "other", 2).unwrap();
        b.reserve(6, "a", "new", 2).unwrap();
        assert!(b.reserve(5, "a", "old", 1).is_err());
    }
}
