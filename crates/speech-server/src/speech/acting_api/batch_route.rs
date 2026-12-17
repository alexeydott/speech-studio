//! Authorized M1 editor endpoints. No read-only agent or general synthesis path
//! can construct a batch grant; all execution uses the single-candidate K7 worker.
use super::*;
use crate::speech::{
    chapter_batch as chapter, jobs::acting as engine, scene_persistence::SceneError,
};
use serde::Deserialize;
use std::collections::BTreeMap;

const CAP: usize = 32;
#[derive(Default)]
pub(super) struct Slot {
    pending: Option<Pending>,
    active: Option<Active>,
}
struct Pending {
    id: String,
    pid: String,
    actor: String,
    scope: chapter::Batch,
}
struct Active {
    id: String,
    revision: u64,
    cancel: batch::Cancel,
    outcome: Arc<Mutex<Option<batch::Outcome>>>,
}
impl Slot {
    pub(super) fn cancel(&self) {
        if let Some(a) = &self.active {
            a.cancel.request()
        }
    }
    fn running(&self) -> Result<bool, Error> {
        self.active
            .as_ref()
            .map(|a| {
                a.outcome
                    .lock()
                    .map(|o| o.is_none())
                    .map_err(|_| Error::Busy)
            })
            .unwrap_or(Ok(false))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ack {
    block: String,
    losses: Vec<String>,
}
fn scene_error(e: SceneError) -> Error {
    match e {
        SceneError::Plan(Status::Stale) => Error::Conflict,
        SceneError::Plan(Status::Invalid) => Error::Invalid,
        SceneError::Plan(Status::Inapplicable) => Error::Sample("scene_inapplicable".into()),
        SceneError::Storage(_) => Error::Missing,
    }
}
fn stop(e: Error) -> batch::Stop {
    match e {
        Error::Conflict | Error::Missing => batch::Stop::Stale,
        _ => batch::Stop::Rejected,
    }
}

/// Keep the latest retained seed stable across recompilation. Missing or
/// invalid retained provenance is never a proof that an old take is current.
fn seed(p: &project::SpeechProject, bid: &str) -> u64 {
    let max = crate::engines::tts_host::SEED_RANGE;
    if let Some(s) = p
        .performance
        .iter()
        .flat_map(|x| x.takes.iter().flatten())
        .filter(|t| t.block_id == bid && t.reproducible)
        .filter_map(|t| Some((t.take, t.seed.as_ref()?.parse::<u64>().ok()?)))
        .filter(|(_, s)| *s < max)
        .max_by_key(|(take, _)| *take)
        .map(|(_, seed)| seed)
    {
        return s;
    }
    let h = blake3::hash(bid.as_bytes());
    u64::from_le_bytes(h.as_bytes()[..8].try_into().expect("hash prefix")) % max
}

fn inspect(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    cid: &str,
    ids: &[String],
    resume: Option<&str>,
) -> Result<(chapter::Batch, BTreeMap<String, render::Ticket>), Error> {
    if ids.is_empty() || ids.len() > CAP {
        return Err(Error::Invalid);
    }
    e.check()?;
    let p = current(st, s)?;
    let paths = api::paths(st);
    let no_goals = BTreeMap::new();
    let scope = chapter::review(
        &st.workspace,
        &s.pid,
        cid,
        s.expected_revision,
        ids,
        resume,
        &no_goals,
        |_| None,
    )
    .map_err(scene_error)?;
    let bindings: BTreeMap<_, _> = p
        .performance
        .iter()
        .flat_map(|x| x.bindings.iter().flatten())
        .map(|b| (b.block_id.as_str(), b))
        .collect();
    let mut tickets = BTreeMap::new();
    let mut qc_blocked = BTreeMap::new();
    for row in &scope.rows {
        if !matches!(
            row.outcome,
            chapter::State::Blocked {
                reason: chapter::Blocked::NeedsFreshRecipe
            }
        ) {
            continue;
        }
        e.check()?;
        let bid = &row.block_id;
        let binding = bindings[bid.as_str()];
        let b = p.blocks().find(|b| &b.id == bid).ok_or(Error::Conflict)?;
        if binding.reading.is_none() || binding.language_plan.is_none() {
            continue;
        }
        // Do not start a stress model just to open a batch preview. Classic
        // single-block audition remains available for this configuration.
        if p.settings.auto_stress
            && binding
                .language_plan
                .as_ref()
                .and_then(|l| l.speech_lang.engine_code.as_deref())
                == Some("ru")
        {
            continue;
        }
        let previous = if b.match_previous {
            let (source, previous) = engine::source_hint(&paths, &p, b);
            if source != Source::MatchPrevious || previous.is_none() {
                continue;
            }
            previous
        } else {
            None
        };
        // Reject cloud providers before preparation even if the editor has
        // consent for another feature. Recipe preview never dispatches.
        if crate::engines::is_cloud(p.engine_of(b)) {
            continue;
        }
        let opts = engine::Options {
            draft: None,
            binding: binding.clone(),
            previous,
            evidence: crate::performance::compile::Evidence::Trial,
            instruction_language_checked: false,
            version: format!("{}:acting-v1", env!("CARGO_PKG_VERSION")),
            seed: Some(seed(&p, bid)),
            variant: "style".into(),
        };
        let Ok(mut ticket) = engine::preview(&paths, &s.pid, bid, s.expected_revision, opts) else {
            continue;
        };
        if ticket.plan.route != Route::TtsStyle {
            continue;
        }
        if let Err(error) = render::check_similarity(&paths.models_root, &p, &ticket) {
            let reason = match error {
                Error::Unavailable(render::MISSING_WESPEAKER) => chapter::Blocked::WeSpeakerUnavailable,
                Error::Sample(code) if code == render::MISSING_SIMILARITY_REFERENCE => {
                    chapter::Blocked::SimilarityReferenceRequired
                }
                other => return Err(other),
            };
            qc_blocked.insert(bid, reason);
            continue;
        }
        if render::check_installed(&paths, &ticket.plan).is_err() {
            continue;
        }
        ticket.lease = Some(e.closed.clone());
        tickets.insert(bid.clone(), Arc::new(ticket));
    }
    let goals = tickets
        .iter()
        .map(|(id, t)| {
            (
                id.as_str(),
                chapter::Goal {
                    plan: &t.plan,
                    binding: t.binding(),
                    cost: 1,
                },
            )
        })
        .collect();
    let mut review = chapter::review(
        &st.workspace,
        &s.pid,
        cid,
        s.expected_revision,
        ids,
        resume,
        &goals,
        |take| {
            let path = super::super::review_montage::take_path(&paths, &s.pid, take).ok()?;
            if !path.symlink_metadata().ok()?.file_type().is_file() {
                return None;
            }
            crate::setup::sha256_file(&path, &|| false).ok().flatten()
        },
    )
    .map_err(scene_error)?;
    for row in &mut review.rows {
        if let Some(reason) = qc_blocked.get(&row.block_id) {
            row.outcome = (*reason).into();
        }
    }
    e.check()?;
    Ok((review, tickets))
}

pub(super) fn preview(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let cid = field(v, "chapter")?;
    let ids: Vec<String> =
        serde_json::from_value(v["selected_ids"].clone()).map_err(|_| Error::Invalid)?;
    let resume = v
        .get("resume")
        .map(|v| v.as_str().filter(|s| !s.is_empty()).ok_or(Error::Invalid))
        .transpose()?;
    let (view, _) = inspect(st, e, s, cid, &ids, resume)?;
    let mut slot = e.batch.lock().map_err(|_| Error::Busy)?;
    if slot.running()? {
        return Err(Error::Conflict);
    }
    let id = Uuid::new_v4().to_string();
    let response = json!({"batch_plan_id":id,"revision":view.revision,"rows":view.rows});
    slot.pending = Some(Pending {
        id,
        pid: s.pid.clone(),
        actor: crate::app::current_actor(),
        scope: view,
    });
    Ok(response)
}

pub(super) async fn start(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
) -> Result<Value, Error> {
    let id = field(&v, "batch_plan_id")?;
    let acks: Vec<Ack> =
        serde_json::from_value(v["accepted"].clone()).map_err(|_| Error::Invalid)?;
    let choices: Vec<_> = acks.into_iter().map(|a| (a.block, a.losses)).collect();
    let actor = crate::app::current_actor();
    let st1 = st.clone();
    let s1 = s.clone();
    let similarity = blocking(move || current(&st1, &s1).map(|p| p.settings.qc.similarity)).await?;
    let (proof, cancel, outcome, bid) = {
        let _live = e.live()?;
        let mut slot = e.batch.lock().map_err(|_| Error::Busy)?;
        if slot.running()? {
            return Err(Error::Conflict);
        }
        let p = slot
            .pending
            .as_ref()
            .filter(|p| {
                p.id == id
                    && p.pid == s.pid
                    && p.actor == actor
                    && p.scope.revision == s.expected_revision
            })
            .ok_or(Error::Conflict)?;
        let proof =
            batch::Proof::issue(&s.pid, &actor, &p.scope, &choices).map_err(|t| match t {
                Status::Stale => Error::Conflict,
                Status::Invalid => Error::Invalid,
                Status::Inapplicable => Error::Sample("scene_inapplicable".into()),
            })?;
        // Only ready preview rows have a compatible pinned reference. If the
        // model disappeared since preview, keep the pending authorization.
        render::check_wespeaker(&st.models_root, similarity)?;
        let cancel = batch::Cancel::new();
        let outcome = Arc::new(Mutex::new(None));
        let bid = Uuid::new_v4().to_string();
        slot.active = Some(Active {
            id: bid.clone(),
            revision: s.expected_revision,
            cancel: cancel.clone(),
            outcome: outcome.clone(),
        });
        slot.pending = None;
        (proof, cancel, outcome, bid)
    };
    let owner = s.owner;
    tokio::spawn(async move {
        let result = batch::run(&st.jobs, proof, cancel.clone(), |n| {
            let editor = e.clone();
            let st = st.clone();
            let flag = cancel.clone();
            async move {
                let (pid, bid, cid, expected) = (n.pid, n.block, n.chapter, n.revision);
                let scope = Scope {
                    pid,
                    owner,
                    expected_revision: expected,
                };
                let ss = scope.clone();
                let st1 = st.clone();
                let e1 = editor.clone();
                let b1 = bid.clone();
                let (view, mut tickets) =
                    blocking(move || inspect(&st1, &e1, &ss, &cid, &[b1], None))
                        .await
                        .map_err(stop)?;
                let child = if let Some(t) = tickets.remove(&bid).filter(|_| {
                    view.rows
                        .iter()
                        .any(|r| matches!(r.outcome, chapter::State::Ready { .. }))
                }) {
                    let plan_id = t.plan.id.clone();
                    let losses = t.plan.losses.clone();
                    let req = Candidate {
                        request_id: Uuid::new_v4().to_string(),
                        expected_revision: expected,
                        performance: CandidatePerformance {
                            plan_id: plan_id.clone(),
                            route: Route::TtsStyle,
                            variant: "style".into(),
                            seed: None,
                            budget: 1,
                        },
                        check: Some(true),
                        match_previous: None,
                        voice: None,
                        rate: None,
                    };
                    req.check(&t.plan).map_err(|_| batch::Stop::Rejected)?;
                    let run = render::worker(st, editor, scope, t, req, losses, Some(flag))
                        .await
                        .map_err(stop)?;
                    Some(batch::Child { plan_id, run })
                } else {
                    None
                };
                Ok(batch::Refresh {
                    current: view,
                    child,
                })
            }
        })
        .await;
        *outcome.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
    });
    Ok(json!({"batch_id":bid}))
}

pub(super) fn status(e: &Editor, s: &Scope, v: &Value, stop: bool) -> Result<Value, Error> {
    let id = field(v, "batch_id")?;
    let slot = e.batch.lock().map_err(|_| Error::Busy)?;
    e.check()?;
    let a = slot
        .active
        .as_ref()
        .filter(|a| a.id == id)
        .ok_or(Error::Missing)?;
    // Check the revision that authorized the batch, not the current project
    // revision: each completed listening take may advance the latter.
    if s.expected_revision != a.revision {
        return Err(Error::Conflict);
    }
    let outcome = a.outcome.lock().map_err(|_| Error::Busy)?;
    if stop && outcome.is_none() {
        a.cancel.request();
    }
    Ok(
        json!({"running":outcome.is_none(),"outcome":*outcome,"cancel_requested":a.cancel.requested()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batch_similarity_blocks_only_needed_rows_and_does_not_consume_pending_start() {
        for (preset, expected) in [
            (false, render::MISSING_WESPEAKER),
            (true, render::MISSING_SIMILARITY_REFERENCE),
        ] {
            let (_dir, st, pid, prepared, _) = engine::tests::similarity_fixture(preset, false, true);
            let mut p = storage::load(&st.workspace, &pid).unwrap();
            let chapter = p.chapters[0].id.clone();
            let bid = prepared.plan.snapshot.block_id.clone();
            let mut binding = prepared.binding().clone();
            binding.mode = Mode::Inherit;
            binding.style_rev = None;
            binding.locks = None;
            p.performance.as_mut().unwrap().bindings = Some(vec![binding]);
            p.performance.as_mut().unwrap().scenes = Some(vec![serde_json::from_value(json!({
                "id":"scene","chapter":chapter,"firstBlock":bid,"lastBlock":bid,
                "participants":["a"],"addressees":[],
                "intent":"speak","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"
            })).unwrap()]);
            storage::save(&st.workspace, &pid, &p).unwrap();
            let e = Arc::new(Editor::new(Capture::new(), true));
            let s = Scope {
                pid: pid.clone(),
                owner: e.nonce,
                expected_revision: storage::load_with_revision(&st.workspace, &pid).unwrap().1,
            };
            let (view, tickets) = inspect(&st, &e, &s, &chapter, &[bid.clone()], None).unwrap();
            assert!(tickets.is_empty());
            assert_eq!(json!(view.rows[0].outcome), json!({"status":"blocked","reason":expected}));
            if !preset {
                // Simulate a still-revision-bound preview that was issued
                // before the user removed the local model in Settings.
                e.batch.lock().unwrap().pending = Some(Pending {
                    id: "previous-preview".into(),
                    pid,
                    actor: crate::app::current_actor(),
                    scope: chapter::Batch::synthetic(s.expected_revision, vec![chapter::Entry {
                        block_id: bid.clone(),
                        stale_history: false,
                        outcome: chapter::State::Ready { plan_id:"previous-plan".into(), losses: vec![], cost: 1 },
                    }]),
                });
                assert!(matches!(
                    start(st.clone(), e.clone(), s,
                        json!({"batch_plan_id":"previous-preview","accepted":[{"block":bid,"losses":[]}]})).await,
                    Err(Error::Unavailable(render::MISSING_WESPEAKER)),
                ));
                let slot = e.batch.lock().unwrap();
                assert!(slot.active.is_none());
                assert_eq!(slot.pending.as_ref().unwrap().id, "previous-preview");
            }
            assert!(st.jobs.list(None).await.is_empty());
        }
    }
}

#[cfg(test)]
pub(super) fn seed_test_run(e: &Editor, id: &str, revision: u64) -> Arc<Mutex<Option<batch::Outcome>>> {
    let outcome = Arc::new(Mutex::new(None));
    e.batch.lock().unwrap().active = Some(Active {
        id: id.into(),
        revision,
        cancel: batch::Cancel::new(),
        outcome: outcome.clone(),
    });
    outcome
}
