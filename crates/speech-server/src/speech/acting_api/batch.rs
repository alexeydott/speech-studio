//! Sequential batch supervisor. This future runs outside the speech job queue;
//! every candidate has its own finite cancellation/commit barrier.
use crate::{
    app::RequestContext,
    jobs,
    performance::types::{Failure, Status},
    speech::chapter_batch::{Batch, State},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const MAX_BATCH_JOBS: usize = 32;
pub(super) const MAX_RUNTIME: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stop {
    Finished,
    Cancelled,
    Stale,
    Rejected,
    Failed,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Receipt {
    pub block_id: String,
    pub plan_id: String,
    pub take: u64,
    pub revision: u64,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Outcome {
    pub stop: Stop,
    pub revision: u64,
    pub published: Vec<Receipt>,
    pub already_current: Vec<String>,
    pub next_block: Option<String>,
}

struct RowPermit {
    block: String,
    recipe: String,
    losses: Vec<String>,
}

/// Store/consume inside the authenticated editor. This is never deserialized.
pub(super) struct Proof {
    pid: String,
    actor: String,
    scope: String,
    chapter: String,
    revision: u64,
    rows: Vec<RowPermit>,
}
impl Proof {
    /// Caller has already verified editor, preview ID, project and expected
    /// revision. Every intended candidate and its exact losses is explicit.
    pub(super) fn issue(
        pid: &str,
        actor: &str,
        review: &Batch,
        accept: &[(String, Vec<String>)],
    ) -> Result<Self, Status> {
        if accept.is_empty() || accept.len() > MAX_BATCH_JOBS || pid.is_empty() || actor.is_empty()
        {
            return Err(Status::Invalid);
        }
        let mut confirmed: BTreeMap<_, _> = accept
            .iter()
            .map(|(id, losses)| (id.as_str(), losses))
            .collect();
        if confirmed.len() != accept.len() {
            return Err(Status::Invalid);
        }
        let mut rows = Vec::new();
        for row in &review.rows {
            let Some(accepted) = confirmed.remove(row.block_id.as_str()) else {
                continue;
            };
            let State::Ready {
                losses, cost: 1, ..
            } = &row.outcome
            else {
                return Err(Status::Inapplicable);
            };
            let recipe = review.recipe(&row.block_id).ok_or(Status::Stale)?;
            if accepted != losses {
                return Err(Status::Inapplicable);
            }
            rows.push(RowPermit {
                block: row.block_id.clone(),
                recipe: recipe.into(),
                losses: losses.clone(),
            });
        }
        if !confirmed.is_empty() {
            return Err(Status::Stale);
        }
        Ok(Self {
            pid: pid.into(),
            actor: actor.into(),
            scope: review.scope_key().into(),
            chapter: review.chapter_id.clone(),
            revision: review.revision,
            rows,
        })
    }
}

#[derive(Clone)]
pub(super) struct Cancel(Arc<AtomicBool>, Instant);
impl Cancel {
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::at(Instant::now())
    }
    pub(super) fn at(started: Instant) -> Self {
        Self(Arc::default(), started + MAX_RUNTIME)
    }
    pub(super) fn flag(&self) -> &Arc<AtomicBool> {
        &self.0
    }
    pub(super) fn request(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub(super) fn requested(&self) -> bool {
        self.requested_at(Instant::now())
    }
    pub(super) fn requested_at(&self, now: Instant) -> bool {
        if now >= self.1 {
            self.request();
        }
        self.0.load(Ordering::Acquire)
    }
}

pub(super) struct NextInput {
    pub pid: String,
    pub chapter: String,
    pub block: String,
    pub revision: u64,
}

/// Server-only callback output. The existing editor's single-candidate
/// path constructs the child JobFn (same installed-only gates, lease,
/// checked scopes, K7 plan/attempt budget and job-error sanitizer).
pub(super) struct Refresh {
    pub current: Batch,
    pub child: Option<Child>,
}
pub(super) struct Child {
    pub plan_id: String,
    pub run: jobs::JobFn,
}
struct Dispatch {
    actor: String,
    pid: String,
    child: Child,
}

fn receipt(value: Value, block: &str, plan: &str, before: u64) -> Result<Receipt, Stop> {
    let rev = value["revision"].as_u64().ok_or(Stop::Failed)?;
    if before.checked_add(1) != Some(rev)
        || value["plan_id"] != plan
        || value.get("renders").is_some()
    {
        return Err(Stop::Failed);
    }
    let take = value["candidate_take"]
        .as_u64()
        .filter(|n| (1..=u32::MAX as u64).contains(n))
        .ok_or(Stop::Failed)?;
    Ok(Receipt {
        block_id: block.into(),
        plan_id: plan.into(),
        take,
        revision: rev,
    })
}

async fn sequence<R, RF, D, DF>(
    proof: Proof,
    cancel: Cancel,
    mut refresh: R,
    mut dispatch: D,
) -> Outcome
where
    R: FnMut(NextInput) -> RF,
    RF: Future<Output = Result<Refresh, Stop>>,
    D: FnMut(Dispatch, Cancel) -> DF,
    DF: Future<Output = Result<Value, Stop>>,
{
    let mut out = Outcome {
        stop: Stop::Finished,
        revision: proof.revision,
        published: Vec::new(),
        already_current: Vec::new(),
        next_block: None,
    };
    for row in proof.rows {
        out.next_block = Some(row.block.clone());
        if cancel.requested() {
            out.stop = Stop::Cancelled;
            return out;
        }
        let refreshed = refresh(NextInput {
            pid: proof.pid.clone(),
            chapter: proof.chapter.clone(),
            block: row.block.clone(),
            revision: out.revision,
        })
        .await;
        // The detached ticket and the supervisor share the cancellation flag.
        // Cancellation during inspection is not a stale project error.
        if cancel.requested() {
            out.stop = Stop::Cancelled;
            return out;
        }
        let ready = match refreshed {
            Ok(p) => p,
            Err(stop) => {
                out.stop = stop;
                return out;
            }
        };
        let b = ready.current;
        if b.scope_key() != proof.scope
            || b.revision != out.revision
            || b.chapter_id != proof.chapter
            || b.recipe(&row.block) != Some(row.recipe.as_str())
            || b.rows.len() != 1
            || b.rows[0].block_id != row.block
        {
            out.stop = Stop::Stale;
            return out;
        }
        match &b.rows[0].outcome {
            State::Current { .. } => out.already_current.push(row.block),
            State::Ready {
                plan_id,
                losses,
                cost: 1,
            } if losses == &row.losses => {
                let Some(child) = ready.child.filter(|child| child.plan_id == *plan_id) else {
                    out.stop = Stop::Rejected;
                    return out;
                };
                let result = dispatch(
                    Dispatch {
                        actor: proof.actor.clone(),
                        pid: proof.pid.clone(),
                        child,
                    },
                    cancel.clone(),
                )
                .await;
                let record =
                    match result.and_then(|v| receipt(v, &row.block, plan_id, out.revision)) {
                        Ok(r) => r,
                        Err(stop) => {
                            out.stop = stop;
                            return out;
                        }
                    };
                out.revision = record.revision;
                out.published.push(record);
            }
            _ => {
                out.stop = Stop::Stale;
                return out;
            }
        }
        out.next_block = None;
    }
    if cancel.requested() {
        out.stop = Stop::Cancelled
    }
    out
}

/// Actual queue seam. Consume the proof once after the route validates the
/// editor lease; do not invoke this from an already executing JobFn.
pub(super) async fn run<R, RF>(
    queue: &jobs::JobQueue,
    proof: Proof,
    cancel: Cancel,
    refresh: R,
) -> Outcome
where
    R: FnMut(NextInput) -> RF,
    RF: Future<Output = Result<Refresh, Stop>>,
{
    if jobs::current().is_some() {
        return Outcome {
            stop: Stop::Rejected,
            revision: proof.revision,
            published: vec![],
            already_current: vec![],
            next_block: proof.rows.first().map(|row| row.block.clone()),
        };
    }
    sequence(proof, cancel, refresh, |d, stop| enqueue(queue, d, stop)).await
}

async fn enqueue(queue: &jobs::JobQueue, d: Dispatch, cancel: Cancel) -> Result<Value, Stop> {
    if cancel.requested() {
        return Err(Stop::Cancelled);
    }
    let flag = cancel.clone();
    let work: jobs::JobFn = Box::new(move |progress| {
        if flag.requested() {
            return Err(jobs::CANCELLED.into());
        }
        (d.child.run)(progress)
    });
    // enqueue captures the original editor actor, never the supervisor's
    // ambient request or last job author.
    let (id, mut rx) = RequestContext::new(d.actor, None)
        .run(queue.enqueue_awaitable(jobs::JobMeta::new(jobs::JobKind::Synth, Some(&d.pid)), work))
        .await
        .map_err(|_| Stop::Rejected)?;
    let mut ticker = tokio::time::interval(Duration::from_millis(50));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut attempted = false;
    loop {
        tokio::select! {
            result=&mut rx=>return match result{
                Ok(Ok(v))=>Ok(v),
                Ok(Err(e)) if e==jobs::CANCELLED || cancel.requested()=>Err(Stop::Cancelled),
                Ok(Err(e)) if e == "acting_conflict" || e.strip_prefix("performance: ")
                    .and_then(|s| serde_json::from_str::<Failure>(s).ok()).is_some_and(|f|f.status==Status::Stale)=>Err(Stop::Stale),
                _=>Err(Stop::Failed)
            },
            _=ticker.tick(), if !attempted=>{
                if cancel.requested(){
                    // A child already publishing cannot be undone. Its result
                    // remains awaited, and the next child will not start.
                    let _=queue.cancel(&id).await;
                    attempted=true;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::chapter_batch::Entry;
    use serde_json::json;
    use std::sync::Mutex;

    #[test]
    fn detached_batch_deadline_is_absolute_and_latches_cancellation() {
        let now = Instant::now();
        let cancel = Cancel::at(now);
        let checked_ticket = cancel.flag().clone();
        assert!(!cancel.requested_at(now + Duration::from_secs(601)));
        assert!(!checked_ticket.load(Ordering::Acquire));
        assert!(cancel.requested_at(now + MAX_RUNTIME));
        assert!(checked_ticket.load(Ordering::Acquire));
        assert!(cancel.requested_at(now));
    }

    fn entry(block: &str) -> Entry {
        Entry {
            block_id: block.into(),
            stale_history: false,
            outcome: State::Ready {
                plan_id: format!("p-{block}"),
                losses: vec![],
                cost: 1,
            },
        }
    }
    fn review(rev: u64, rows: Vec<Entry>) -> Batch {
        Batch::synthetic(rev, rows)
    }
    fn proof() -> Proof {
        Proof::issue(
            "project",
            "window:editor",
            &review(1, vec![entry("b1"), entry("b2"), entry("b3")]),
            &[
                ("b3".into(), vec![]),
                ("b1".into(), vec![]),
                ("b2".into(), vec![]),
            ],
        )
        .unwrap()
    }
    fn refresh(n: NextInput) -> Result<Refresh, Stop> {
        assert_eq!((n.pid.as_str(), n.chapter.as_str()), ("project", "chapter"));
        Ok(Refresh {
            current: review(n.revision, vec![entry(&n.block)]),
            child: Some(Child {
                plan_id: format!("p-{}", n.block),
                run: Box::new(|_| unreachable!("injected dispatch")),
            }),
        })
    }

    #[tokio::test]
    async fn checked_bumps_and_partial_history_survive_failed_child() {
        let rev = Mutex::new(1);
        let out = sequence(
            proof(),
            Cancel::new(),
            |n| {
                assert_eq!(n.revision, *rev.lock().unwrap());
                std::future::ready(refresh(n))
            },
            |d, _| {
                let plan = d.child.plan_id;
                std::future::ready(if plan == "p-b2" {
                    Err(Stop::Failed)
                } else {
                    *rev.lock().unwrap() += 1;
                    Ok(json!({"plan_id":plan,"candidate_take":8,"revision":2}))
                })
            },
        )
        .await;
        assert_eq!(out.stop, Stop::Failed);
        assert_eq!(out.revision, 2);
        assert_eq!(out.published[0].block_id, "b1");
        assert_eq!(out.next_block.as_deref(), Some("b2"));
        assert_eq!(out.published.len(), 1);
    }

    #[tokio::test]
    async fn cancellation_during_inspection_remains_cancelled_without_dispatch() {
        let cancel = Cancel::new();
        let out = sequence(
            proof(),
            cancel.clone(),
            |_| {
                cancel.request();
                std::future::ready(Err(Stop::Stale))
            },
            |_, _| std::future::ready(Err(Stop::Rejected)),
        ).await;
        assert_eq!(out.stop, Stop::Cancelled);
        assert!(out.published.is_empty());
        assert_eq!(out.next_block.as_deref(), Some("b1"));
    }

    #[tokio::test]
    async fn cancellation_after_publication_preserves_take_and_never_dispatches_again() {
        let out = sequence(
            proof(),
            Cancel::new(),
            |n| std::future::ready(refresh(n)),
            |d, cancel| {
                assert_eq!(d.child.plan_id, "p-b1");
                cancel.request();
                std::future::ready(Ok(
                    json!({"plan_id":"p-b1","candidate_take":9,"revision":2}),
                ))
            },
        )
        .await;
        assert_eq!(out.stop, Stop::Cancelled);
        assert_eq!(out.revision, 2);
        assert_eq!(out.published[0].take, 9);
        assert_eq!(out.next_block.as_deref(), Some("b2"));
    }

    #[tokio::test]
    async fn foreign_revision_or_protected_first_row_cannot_dispatch() {
        let out = sequence(
            proof(),
            Cancel::new(),
            |n| {
                let mut fresh = refresh(n).unwrap();
                fresh.current.revision = 9;
                std::future::ready(Ok(fresh))
            },
            |_, _| {
                panic!("must not dispatch changed review");
                #[allow(unreachable_code)]
                std::future::ready(Err(Stop::Rejected))
            },
        )
        .await;
        assert_eq!(out.stop, Stop::Stale);
        assert!(out.published.is_empty());
        assert!(Proof::issue(
            "project",
            "window:editor",
            &review(1, vec![entry("b1")]),
            &[("b1".into(), vec!["hidden loss".into()])]
        )
        .is_err());
    }

    #[tokio::test]
    async fn verifies_fresh_inputs_after_own_commit_and_denies_a_new_protection() {
        let out = sequence(
            proof(),
            Cancel::new(),
            |n| {
                let protected = n.block == "b2";
                let mut fresh = refresh(n).unwrap();
                if protected {
                    fresh.current.rows[0].outcome = State::Blocked {
                        reason: crate::speech::chapter_batch::Blocked::Protected,
                    };
                }
                std::future::ready(Ok(fresh))
            },
            |d, _| {
                assert_eq!(d.child.plan_id, "p-b1");
                std::future::ready(Ok(
                    json!({"plan_id":"p-b1","candidate_take":23,"revision":2}),
                ))
            },
        )
        .await;
        assert_eq!(out.stop, Stop::Stale);
        assert_eq!(out.revision, 2);
        assert_eq!(out.published[0].take, 23);
        assert_eq!(out.next_block.as_deref(), Some("b2"));
    }

    #[tokio::test]
    async fn real_queue_seam_never_waits_inside_its_child_and_tracks_own_revision() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::AppState::new(tmp.path());
        let out = tokio::time::timeout(
            Duration::from_secs(4),
            run(&state.jobs, proof(), Cancel::new(), |n| {
                let rev = n.revision;
                let mut fresh = refresh(n).unwrap();
                let child = fresh.child.as_mut().unwrap();
                let plan = child.plan_id.clone();
                child.run = Box::new(move |_| {
                    assert!(jobs::current().is_some());
                    Ok(json!({"plan_id":plan,"candidate_take":1,"revision":rev+1}))
                });
                std::future::ready(Ok(fresh))
            }),
        )
        .await
        .unwrap();
        assert_eq!(out.stop, Stop::Finished);
        assert_eq!(out.revision, 4);
        assert_eq!(out.published.len(), 3);
    }
}
