use super::*;
use crate::performance::scenes::Preview as SceneView;
use crate::speech::{acting::style, scene_persistence as scenes};

#[derive(Default)]
pub(super) struct Plans {
    pending: Option<(String, Pending)>,
    undo: Option<(String, Receipt)>,
}
enum Pending {
    Scene(String, SceneView),
    Style(Box<style::Preview>, Option<String>, Vec<String>),
}
enum Receipt {
    Scene(scenes::Undo),
    Style(Box<style::Undo>),
}

fn scene_error(e: scenes::SceneError) -> Error {
    match e {
        scenes::SceneError::Plan(Status::Stale) => Error::Conflict,
        scenes::SceneError::Plan(Status::Invalid) => Error::Invalid,
        scenes::SceneError::Plan(Status::Inapplicable) => {
            Error::Sample("scene_inapplicable".into())
        }
        scenes::SceneError::Storage(msg) => failure(msg),
    }
}
pub(super) fn failure(msg: String) -> Error {
    if let Some(f) = msg
        .strip_prefix("performance: ")
        .and_then(|raw| serde_json::from_str::<Failure>(raw).ok())
    {
        return match f.status {
            Status::Invalid => Error::Invalid,
            Status::Stale => Error::Conflict,
            Status::Inapplicable => Error::Sample(
                json!(f.reason)
                    .as_str()
                    .unwrap_or("acting_unavailable")
                    .into(),
            ),
        };
    }
    if msg.starts_with("performance: stale") || msg.starts_with("performance: conflict") {
        Error::Conflict
    } else if msg.starts_with("performance: missing") {
        Error::Missing
    } else {
        sample(msg)
    }
}
pub(super) fn plan(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let pid = &s.pid;
    let ws = &st.workspace;
    let rev = s.expected_revision;
    let mut id = Uuid::new_v4().simple().to_string();
    let mut prepared = None;
    let (pending, reply) = if let Some(scene) = v.get("scenes") {
        if v.get("edit").is_some() || v.get("block").is_some() {
            return Err(Error::Invalid);
        }
        let chapter = field(v, "chapter")?;
        let desired: Vec<ScenePlan> =
            serde_json::from_value(scene.clone()).map_err(|_| Error::Invalid)?;
        let (seen, view) = scenes::preview(ws, pid, chapter, &desired).map_err(scene_error)?;
        if seen != rev {
            return Err(Error::Conflict);
        }
        let reply = json!({"plan_id":id,"revision":seen,"rows":view.rows()});
        (Pending::Scene(chapter.into(), view), reply)
    } else {
        let (variant, _) = render::variant(v)?;
        use super::super::jobs::acting::ReferenceReview;
        let mode = v.get("reference_mode").cloned().map(serde_json::from_value::<Requested>)
            .transpose().map_err(|_| Error::Invalid)?;
        let review = v.get("reference_review").cloned().map(serde_json::from_value::<ReferenceReview>)
            .transpose().map_err(|_| Error::Invalid)?;
        let explicit = mode.filter(|m| *m != Requested::Auto);
        let reference = match (explicit, review.as_ref()) {
            (Some(m), Some(r)) if r.valid(m) => Some((m, r)),
            (None, None) => None,
            (Some(_), None) => return Err(Error::Sample("reference_review_required".into())),
            _ => return Err(Error::Invalid),
        };
        let instruction_language = v
            .get("instruction_language")
            .map(|value| value.as_str().ok_or(Error::Invalid))
            .transpose()?;
        let bid = field(v, "block")?;
        let edit = serde_json::from_value(v["edit"].clone()).map_err(|_| Error::Invalid)?;
        let draft = e.draft.lock().map_err(|_| Error::Busy)?;
        let source = draft.as_ref().filter(|d| {
            d.revision == rev
                && d.style
                    .as_ref()
                    .is_some_and(|r| v["edit"]["styleRev"] == format!("{}@{}", r.id, r.rev))
        });
        let style = source.and_then(|d| d.style.as_ref());
        let mut preview = style::preview(ws, pid, bid, rev, edit, style).map_err(failure)?;
        let sample = source
            .filter(|d| d.sample.storage == Storage::Project)
            .map(|d| d.sample.id.clone());
        drop(draft);
        let mut blocked = preview.blocked.clone();
        let character = v["edit"]["target"] == "character";
        if sample.is_some() {
            if character {
                blocked.push("project_sample_requires_block".into())
            } else if preview.has_retained_line() {
                blocked.push("manual_conflict".into())
            }
        }
        let mut losses = preview.losses.clone();
        let axes = preview
            .style
            .as_ref()
            .map(|r| r.features.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let mut reason = "manual_assignment".to_string();
        let protected = blocked.len() == 1 && blocked[0] == bid;
        let can_try = !character
            && (blocked.is_empty() || protected)
            && preview.binding.mode != Mode::Off
            && sample.is_none()
            && losses.is_empty();
        let rhythm_trial=v.get("rhythm_trial").is_some();
        if rhythm_trial && (!can_try || !e.line_enabled || variant!="style" || reference.is_some()) { return Err(Error::Invalid); }
        if reference.is_some() && (!can_try || variant != "style" || instruction_language.is_some()) {
            return Err(Error::Sample("unsupported_mode".into()));
        }
        if can_try {
            match render::prepare(st, e, s, &preview, variant, instruction_language, (mode, reference)) {
                Ok(mut ticket) => {
                    if rhythm_trial { line::prepare_trial(st,e,s,v,&mut ticket)?; }
                    if protected {
                        blocked.clear()
                    }
                    id = ticket.plan.id.clone();
                    losses = ticket.plan.losses.clone();
                    if variant == "style"
                        && ticket.plan.route == Route::TtsStyle
                        // Local Trial readiness is not a quality claim. Apply
                        // acknowledges this loss; a later batch does so again.
                        && losses.iter().all(|loss| loss == "synthesis:unverified_trial")
                    {
                        preview.offer_batch_reading(ticket.binding());
                    }
                    prepared = Some(ticket);
                }
                Err(error) if reference.is_some() || rhythm_trial => return Err(error),
                Err(Error::Conflict) => return Err(Error::Conflict),
                Err(Error::Sample(code)) => reason = code,
                Err(Error::Unavailable(render::MISSING_WESPEAKER)) => {
                    reason = render::MISSING_WESPEAKER.into()
                }
                Err(_) => reason = "acting_unavailable".into(),
            }
        }
        let plan = if let Some(ticket) = &prepared {
            let mut safe = ticket.plan.clone();
            safe.provenance.remove("params");
            safe.provenance.remove("reference_review");
            json!(safe)
        } else {
            json!({"manual":true,"id":id,"losses":losses,"blockId":bid,"projectId":pid,"revision":rev,"reason":reason})
        };
        if rhythm_trial { preview.can_apply=false; }
        let mut reply = json!({"plan":plan,"affected":preview.affected,"axes":axes,"blocked":blocked,"canApply":preview.can_apply&&blocked.is_empty(),"canAudition":prepared.is_some()});
        if !preview.affected_scene_ids.is_empty() {
            reply["affectedSceneIds"] = json!(preview.affected_scene_ids);
        }
        (Pending::Style(Box::new(preview), sample, losses), reply)
    };
    let mut plans = e.plans.lock().map_err(|_| Error::Busy)?;
    e.check()?;
    *e.ticket.lock().map_err(|_| Error::Busy)? = prepared;
    e.clear_audition();
    plans.pending = Some((id, pending));
    Ok(reply)
}
pub(super) fn apply(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let pid = &s.pid;
    let rev = s.expected_revision;
    let ws = &st.workspace;
    let mut plans = e.plans.lock().map_err(|_| Error::Busy)?;
    e.check()?;
    if v.get("undo_id").is_some() {
        if v.get("plan_id").is_some() {
            return Err(Error::Invalid);
        }
        let id = field(v, "undo_id")?;
        let (_, receipt) = plans
            .undo
            .as_ref()
            .filter(|(k, _)| k == id)
            .ok_or(Error::Conflict)?;
        match receipt {
            Receipt::Scene(u) => scenes::undo(ws, pid, rev, u).map_err(scene_error)?,
            Receipt::Style(u) => style::undo(ws, pid, rev, u).map_err(failure)?,
        }
        plans.undo = None;
        return Ok(json!({"revision":rev+1}));
    }
    let request: Apply = serde_json::from_value(v.clone()).map_err(|_| Error::Invalid)?;
    let (_, pending) = plans
        .pending
        .as_ref()
        .filter(|(id, _)| id == &request.plan_id)
        .ok_or(Error::Conflict)?;
    let mut draft = e.draft.lock().map_err(|_| Error::Busy)?;
    let receipt = match pending {
        Pending::Scene(chapter, view) => {
            if !request.accepted_losses.is_empty() {
                return Err(Error::Invalid);
            }
            Receipt::Scene(
                scenes::apply(ws, pid, chapter, rev, view, &request.selected_ids)
                    .map_err(scene_error)?,
            )
        }
        Pending::Style(preview, sample, losses) => {
            if request.accepted_losses != *losses {
                return Err(Error::Conflict);
            }
            let material = if let Some(id) = sample {
                let d = draft
                    .as_ref()
                    .filter(|d| &d.sample.id == id && d.revision == rev)
                    .ok_or(Error::Conflict)?;
                Some((&d.sample, d.wav.as_slice()))
            } else {
                None
            };
            Receipt::Style(
                style::apply(ws, pid, rev, preview, &request.selected_ids, material)
                    .map(Box::new)
                    .map_err(failure)?,
            )
        }
    };
    let id = Uuid::new_v4().simple().to_string();
    plans.pending = None;
    plans.undo = Some((id.clone(), receipt));
    let old = draft.take();
    drop(draft);
    e.release_capture_draft(s, old);
    Ok(json!({"revision":rev+1,"undo_id":id}))
}
