//! In-memory authority for a freshly rendered history comparison.
use super::*;
use crate::speech::{director_review, jobs::acting as engine};
use std::sync::Weak;

pub(super) struct Proof {
    ticket: Weak<engine::Prepared>,
    id: Uuid,
    fingerprint: String,
    comparison: String,
    reference: u32,
    candidate: u32,
    revision: u64,
}
fn take(v: &Value) -> Result<u32, Error> {
    v["candidate_take"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or(Error::Invalid)
}
pub(super) fn attach(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let id = field(v, "plan_id")?;
    let n = take(v)?;
    let d = engine::reattest(
        &api::paths(st),
        &s.pid,
        bid,
        s.expected_revision,
        id,
        n,
        e.closed.clone(),
    )
    .map_err(plans::failure)?;
    current(st, s)?;
    e.check()?;
    *e.restored_proof.lock().map_err(|_| Error::Busy)? = None;
    *e.ticket.lock().map_err(|_| Error::Busy)? = Some(Arc::new(d));
    Ok(json!({"plan_id":id,"take":n,"restored":true}))
}
pub(super) async fn compare(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
) -> Result<Value, Error> {
    let bid = field(&v, "block")?.to_owned();
    let number = take(&v)?;
    let ticket = render::checked(&e, &bid, &v)?;
    if !ticket.is_reattested()
        || ticket.take_number() != number
        || ticket.plan.snapshot.revision.checked_add(1) != Some(s.expected_revision)
    {
        return Err(Error::Conflict);
    }
    let meta = jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&s.pid));
    let queue = st.jobs.clone();
    let run: jobs::JobFn = Box::new(move |_| {
        let fail = |_| "acting_conflict".to_owned();
        let paths = api::paths(&st);
        e.check().map_err(fail)?;
        // Recheck full local witness, not just a cached legacy comparison id.
        engine::reattest(
            &paths,
            &s.pid,
            &bid,
            s.expected_revision,
            &ticket.plan.id,
            number,
            e.closed.clone(),
        )
        .map_err(render::job_error)?;
        let mut compared = director_review::acting_neighbors(&paths, &s.pid, &bid, number)
            .map_err(render::job_error)?;
        jobs::check_cancelled()?;
        engine::reattest(
            &paths,
            &s.pid,
            &bid,
            s.expected_revision,
            &ticket.plan.id,
            number,
            e.closed.clone(),
        )
        .map_err(render::job_error)?;
        let _live = e.live().map_err(fail)?;
        let active = render::checked(&e, &bid, &v).map_err(fail)?;
        if !Arc::ptr_eq(&active, &ticket) || compared["can_accept"] != true {
            return Err("acting_conflict".into());
        }
        let proof = Proof {
            ticket: Arc::downgrade(&ticket),
            id: Uuid::new_v4(),
            fingerprint: field(&compared, "fingerprint").map_err(fail)?.into(),
            comparison: field(&compared, "comparison").map_err(fail)?.into(),
            reference: compared["reference_take"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("acting_conflict")?,
            candidate: number,
            revision: s.expected_revision,
        };
        let p = current(&st, &s).map_err(fail)?;
        let block = p.blocks().find(|b| b.id == bid).ok_or("acting_conflict")?;
        let t = block
            .takes
            .iter()
            .find(|t| t.n == number)
            .ok_or("acting_conflict")?;
        let check:Accept=serde_json::from_value(json!({"request_id":v["request_id"],"expected_revision":s.expected_revision,
             "plan_id":ticket.plan.id,"candidate_take":number,"approved_take":proof.reference,"selection":"approve",
             "confirmed":true,"mode":"neighbors","fingerprint":proof.fingerprint,"comparison":proof.comparison}))
            .map_err(|_|"acting_conflict")?;
        director_review::verify_performance_pair(&paths, &s.pid, &p, block, t, &check)
            .map_err(render::job_error)?;
        jobs::check_cancelled()?;
        compared["restored_proof"] = json!(proof.id.to_string());
        e.check().map_err(fail)?;
        *e.restored_proof.lock().map_err(|_| "acting_busy")? = Some(proof);
        Ok(compared)
    });
    queue
        .enqueue(meta, run)
        .await
        .map(|job_id| json!({"job_id":job_id}))
        .map_err(|_| Error::Busy)
}
pub(super) fn check(
    e: &Editor,
    t: &render::Ticket,
    req: &Accept,
    token: Option<&Value>,
) -> Result<(), Error> {
    if !t.is_reattested() {
        return if token.is_none() {
            Ok(())
        } else {
            Err(Error::Invalid)
        };
    }
    e.check()?;
    if !e
        .ticket
        .lock()
        .map_err(|_| Error::Busy)?
        .as_ref()
        .is_some_and(|active| Arc::ptr_eq(active, t))
    {
        return Err(Error::Conflict);
    }
    let id = token
        .and_then(Value::as_str)
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or(Error::Conflict)?;
    if e.restored_proof
        .lock()
        .map_err(|_| Error::Busy)?
        .as_ref()
        .is_some_and(|p| {
            p.id == id
                && p.ticket.upgrade().is_some_and(|v| Arc::ptr_eq(&v, t))
                && req.expected_revision == p.revision
                && req.candidate_take == p.candidate
                && req.approved_take == Some(p.reference)
                && req.fingerprint.as_ref() == Some(&p.fingerprint)
                && req.comparison.as_ref() == Some(&p.comparison)
                && req.mode == Some(crate::performance::types::ComparisonMode::Neighbors)
        })
    {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}
