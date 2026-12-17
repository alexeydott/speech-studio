//! One active editor preview plus one in-flight/retained adoption ticket.
//! Authorization is ephemeral, never reconstructed from client-posted plan data.
use super::*;
use crate::performance::compile::Evidence;
use crate::speech::{
    acting::{language, style},
    director_review,
    jobs::acting as engine,
};
pub(super) type Ticket = Arc<engine::Prepared>;

pub(super) fn prepare(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    preview: &style::Preview,
) -> Result<Ticket, Error> {
    let p = current(st, s)?;
    let mut binding = preview.binding.clone();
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
        instruction_language_checked: false,
        version: format!("{}:acting-v1", env!("CARGO_PKG_VERSION")),
        seed: None,
        variant: "style".into(),
    };
    let mut prepared = engine::preview(&api::paths(st), &s.pid, &b.id, s.expected_revision, opts)
        .map_err(plans::failure)?;
    e.check()?;
    prepared.lease = Some(e.closed.clone());
    Ok(Arc::new(prepared))
}
fn checked(e: &Editor, bid: &str, v: &Value) -> Result<Ticket, Error> {
    let id = field(v, "plan_id")?;
    e.check()?;
    let ticket = e.ticket.lock().map_err(|_| Error::Busy)?;
    ticket
        .as_ref()
        .filter(|t| t.plan.id == id && t.plan.snapshot.block_id == bid)
        .cloned()
        .ok_or(Error::Conflict)
}
pub(super) async fn candidate(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
) -> Result<Value, Error> {
    let bid = field(&v, "block")?.to_owned();
    let ticket = checked(&e, &bid, &v)?;
    let losses: Vec<String> =
        serde_json::from_value(v["accepted_losses"].clone()).map_err(|_| Error::Invalid)?;
    if ticket.plan.snapshot.revision != s.expected_revision || losses != ticket.plan.losses {
        return Err(Error::Conflict);
    }
    let req = Candidate {
        request_id: field(&v, "request_id")?.into(),
        expected_revision: s.expected_revision,
        performance: CandidatePerformance {
            plan_id: ticket.plan.id.clone(),
            route: ticket.plan.route,
            variant: "style".into(),
            seed: None,
            budget: 1,
        },
        check: Some(true),
        voice: None,
        rate: None,
        match_previous: None,
    };
    req.check(&ticket.plan).map_err(|_| Error::Invalid)?;
    let paths = api::paths(&st);
    let pid = s.pid.clone();
    let work: jobs::JobFn = Box::new(move |_| {
        e.check().map_err(|_| "acting_conflict")?;
        jobs::check_cancelled()?;
        engine::candidate(&paths, &pid, &bid, &ticket, &req, &losses).map_err(|msg| {
            if msg == jobs::CANCELLED
                || msg
                    .strip_prefix("performance: ")
                    .and_then(|s| serde_json::from_str::<Failure>(s).ok())
                    .is_some()
            {
                msg
            } else {
                "acting_render_failed".into()
            }
        })
    });
    st.jobs
        .enqueue(jobs::JobMeta::new(jobs::JobKind::Synth, Some(&s.pid)), work)
        .await
        .map(|job_id| json!({"job_id":job_id}))
        .map_err(|_| Error::Busy)
}
pub(super) fn accept(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let ticket = checked(e, bid, v)?;
    let mut body = v.clone();
    body.as_object_mut().ok_or(Error::Invalid)?.remove("block");
    let req: Accept = serde_json::from_value(body).map_err(|_| Error::Invalid)?;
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
) -> Value {
    let mut pair = json!({"take":meta.take,"planId":meta.plan_id});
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

/// A verified listening choice grants inspection only, never selection or approval.
pub(super) fn evidence(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let ticket = checked(e, bid, v)?;
    let mut body = v.clone();
    body.as_object_mut().ok_or(Error::Invalid)?.remove("block");
    let proof: Accept = serde_json::from_value(body).map_err(|_| Error::Invalid)?;
    if !proof.confirmed || proof.selection != Selection::Approve {
        return Err(Error::Forbidden);
    }
    if ticket.plan.snapshot.revision.checked_add(1) != Some(s.expected_revision) {
        return Err(Error::Conflict);
    }
    let paths = api::paths(st);
    let verify = |p: &project::SpeechProject, measure: bool| -> Result<Value, Error> {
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
