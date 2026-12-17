//! Atomic host adapter for the pure scene planner; mounted under speech.
use super::{project::SpeechProject, storage};
use crate::performance::{
    scenes::{self, ChapterInput, LineInput, Part, Preview, TempoInput},
    types::{digest, Mode, ScenePlan, Status},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub(crate) enum SceneError {
    Plan(Status),
    Storage(String),
}
impl From<Status> for SceneError {
    fn from(error: Status) -> Self {
        Self::Plan(error)
    }
}
const STALE: &str = "performance: stale project";

fn save(workspace: &Path, pid: &str, project: &SpeechProject, rev: u64) -> Result<(), SceneError> {
    storage::save_checked_revision(workspace, pid, project, rev).map_err(|e| {
        if e == STALE {
            Status::Stale.into()
        } else {
            SceneError::Storage(e)
        }
    })
}

pub(super) fn read<T>(
    project: &SpeechProject,
    pid: &str,
    chapter: &str,
    rev: u64,
    run: impl FnOnce(&ChapterInput<'_>) -> Result<T, Status>,
) -> Result<T, SceneError> {
    let ch = project
        .chapters
        .iter()
        .find(|c| c.id == chapter)
        .ok_or(Status::Stale)?;
    let p = project.performance.as_ref().ok_or(Status::Inapplicable)?;
    let characters = p.characters.as_deref().unwrap_or_default();
    let roles: BTreeMap<_, _> = characters.iter().map(|r| (r.speaker.as_str(), r)).collect();
    let bindings: BTreeMap<_, _> = p
        .bindings
        .iter()
        .flatten()
        .map(|b| (b.block_id.as_str(), b))
        .collect();
    let mut lines = Vec::with_capacity(ch.blocks.len());
    for b in &ch.blocks {
        let binding = bindings.get(b.id.as_str()).copied();
        let live = binding.filter(|x| x.mode != Mode::Off);
        let reading = live.and_then(|x| x.reading.as_ref());
        let languages = live.and_then(|x| x.language_plan.as_ref());
        // A frozen reading is used only after exact original bytes and approved
        // selected revision are checked by the pure planner.
        let selected = match reading {
            Some(r) => project
                .reading_text(&r.selected)
                .map_err(|_| Status::Stale)?,
            None => b.text.as_str(),
        };
        lines.push(LineInput {
            id: &b.id,
            role: roles.get(b.speaker.as_str()).map_or("", |r| r.id.as_str()),
            part: Part::Unknown,
            original: &b.text,
            selected,
            reading,
            languages,
            hidden: b.hidden,
            protected: b.review == "approved" || b.approved_take.is_some() || b.pinned.is_some(),
            manual: !b.direction.trim().is_empty()
                || binding.is_some_and(|x| {
                    x.mode != Mode::Inherit || x.locks.as_ref().is_some_and(|l| !l.is_empty())
                }),
            linked: b.match_previous,
            style_override: binding.and_then(|x| {
                (x.mode != Mode::Off)
                    .then_some(x.style_rev.as_deref())
                    .flatten()
            }),
        });
    }
    let marks: Vec<_> = project
        .director_annotations
        .marks
        .values()
        .filter(|m| m.chapter == chapter && m.invalid_reason.is_none())
        .map(|m| {
            serde_json::to_string(m)
                .map(|s| (m, digest(&s)))
                .map_err(|_| Status::Invalid)
        })
        .collect::<Result<_, _>>()?;
    let tempo: Vec<_> = marks
        .iter()
        .map(|(m, h)| TempoInput {
            id: &m.id,
            chapter: &m.chapter,
            first: &m.start_block,
            last: &m.end_block,
            fingerprint: h,
        })
        .collect();
    let current: Vec<_> = p
        .scenes
        .iter()
        .flatten()
        .filter(|s| s.chapter == chapter)
        .cloned()
        .collect();
    Ok(run(&ChapterInput {
        project: pid,
        revision: rev,
        id: chapter,
        lines: &lines,
        characters,
        marks: &tempo,
        current: &current,
    })?)
}

/// Store this together with authorization for the exact PID and chapter. Never
/// take a Preview or Undo object deserialized from a client.
#[derive(Debug)]
pub(crate) struct Undo {
    workspace: PathBuf,
    pid: String,
    chapter: String,
    changes: Vec<Delta>,
    after_guard: String,
}
#[derive(Debug)]
struct Delta {
    id: String,
    before: Option<ScenePlan>,
    after: ScenePlan,
}

fn checked_route(
    workspace: &Path,
    pid: &str,
    chapter: &str,
    revision: Option<u64>,
) -> Result<(SpeechProject, u64), SceneError> {
    let (p, rev) = storage::load_with_revision(workspace, pid).map_err(SceneError::Storage)?;
    if revision.is_some_and(|r| r != rev) || !p.chapters.iter().any(|c| c.id == chapter) {
        return Err(Status::Stale.into());
    }
    Ok((p, rev))
}

pub(crate) fn preview(
    workspace: &Path,
    pid: &str,
    chapter: &str,
    desired: &[ScenePlan],
) -> Result<(u64, Preview), SceneError> {
    let (p, rev) = checked_route(workspace, pid, chapter, None)?;
    let view = read(&p, pid, chapter, rev, |input| {
        scenes::preview(input, desired)
    })?;
    Ok((rev, view))
}

fn replace(
    project: &mut SpeechProject,
    chapter: &str,
    plans: Vec<ScenePlan>,
) -> Result<(), SceneError> {
    let p = project.performance.as_mut().ok_or(Status::Stale)?;
    let mut all = p.scenes.take().unwrap_or_default();
    all.retain(|s| s.chapter != chapter);
    let foreign: BTreeSet<_> = all.iter().map(|s| s.id.as_str()).collect();
    if plans
        .iter()
        .any(|s| s.chapter != chapter || foreign.contains(s.id.as_str()))
    {
        return Err(Status::Stale.into());
    }
    all.extend(plans);
    p.scenes = (!all.is_empty()).then_some(all);
    Ok(())
}

/// The reviewed chapter row contexts and trajectory, excluding project revision.
/// Conservative across in-chapter changes; notably allows edits in other chapters.
fn guard(input: &ChapterInput<'_>, plans: &[ScenePlan]) -> Result<String, Status> {
    Ok(digest(
        &serde_json::to_string(&(plans, input.lines, input.characters, input.marks))
            .map_err(|_| Status::Invalid)?,
    ))
}

pub(crate) fn apply(
    workspace: &Path,
    pid: &str,
    chapter: &str,
    expected: u64,
    view: &Preview,
    selected: &[String],
) -> Result<Undo, SceneError> {
    storage::with_writer(workspace, pid, || {
        let (mut p, rev) = checked_route(workspace, pid, chapter, Some(expected))?;
        let (plans, changes, after_guard) = read(&p, pid, chapter, rev, |input| {
            let plans = view.apply(input, selected)?;
            let old: BTreeMap<_, _> = input.current.iter().map(|s| (s.id.as_str(), s)).collect();
            let changes: Vec<_> = plans
                .iter()
                .filter_map(|s| {
                    let before = old.get(s.id.as_str()).copied();
                    (before != Some(s)).then(|| Delta {
                        id: s.id.clone(),
                        before: before.cloned(),
                        after: s.clone(),
                    })
                })
                .collect();
            if changes.is_empty() {
                return Err(Status::Inapplicable);
            }
            let after_guard = guard(input, &plans)?;
            Ok((plans, changes, after_guard))
        })?;
        replace(&mut p, chapter, plans)?;
        save(workspace, pid, &p, rev)?;
        Ok(Undo {
            workspace: workspace.to_owned(),
            pid: pid.to_owned(),
            chapter: chapter.to_owned(),
            changes,
            after_guard,
        })
    })
}

pub(crate) fn undo(
    workspace: &Path,
    pid: &str,
    expected: u64,
    receipt: &Undo,
) -> Result<(), SceneError> {
    if workspace != receipt.workspace || pid != receipt.pid {
        return Err(Status::Stale.into());
    }
    storage::with_writer(workspace, pid, || {
        let (mut p, rev) = checked_route(workspace, pid, &receipt.chapter, Some(expected))?;
        let inverse = read(&p, pid, &receipt.chapter, rev, |input| {
            if guard(input, input.current)? != receipt.after_guard {
                return Err(Status::Stale);
            }
            let delta: BTreeMap<_, _> =
                receipt.changes.iter().map(|d| (d.id.as_str(), d)).collect();
            if delta.values().any(|d| !input.current.contains(&d.after)) {
                return Err(Status::Stale);
            }
            let before: Vec<_> = input
                .current
                .iter()
                .filter_map(|s| match delta.get(s.id.as_str()) {
                    Some(d) => d.before.clone(),
                    None => Some(s.clone()),
                })
                .collect();
            // Changing a role retrospectively must not change a protected or
            // handmade assignment. Rediff exact resolved rows for dependent scenes.
            let a = scenes::preview(input, input.current)?;
            let b = scenes::preview(input, &before)?;
            let current_rows: BTreeMap<_, _> =
                a.rows().iter().map(|r| (r.block_id.as_str(), r)).collect();
            let reversed: BTreeMap<_, _> =
                b.rows().iter().map(|r| (r.block_id.as_str(), r)).collect();
            fn target(r: &scenes::Row) -> (&str, &scenes::State, &str, &[String]) {
                (&r.scene_id, &r.state, &r.intent, &r.tempo_marks)
            }
            for line in input.lines.iter().filter(|l| l.protected || l.manual) {
                if current_rows.get(line.id).copied().map(target)
                    != reversed.get(line.id).copied().map(target)
                {
                    return Err(Status::Inapplicable);
                }
            }
            Ok(before)
        })?;
        replace(&mut p, &receipt.chapter, inverse)?;
        save(workspace, pid, &p, rev)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::project;
    fn fixture(workspace: &Path, pid: &str) -> (String, ScenePlan) {
        let mut p = project::from_text("Book", "First.", "A");
        let chapter = p.chapters[0].id.clone();
        let mut other = p.chapters[0].clone();
        other.id = "elsewhere".into();
        other.blocks[0].id = "other".into();
        let block = p.chapters[0].blocks[0].id.clone();
        p.chapters.push(other);
        p.performance=Some(serde_json::from_value(serde_json::json!({"schema":1,"characters":[{
            "id":"role-a","speaker":"A","traits":[],"moods":{},"locks":[],"overrides":{},"calibrations":[]
        }]})).unwrap());
        storage::save(workspace, pid, &p).unwrap();
        let s = ScenePlan {
            id: "scene-a".into(),
            chapter: chapter.clone(),
            first_block: block.clone(),
            last_block: block.clone(),
            participants: vec!["role-a".into()],
            addressees: vec![],
            intent: "converse".into(),
            changes: vec![crate::performance::types::StateChange {
                block_id: block.clone(),
                character_id: "role-a".into(),
                mood_id: None,
                reset: true,
                origin: crate::performance::types::Origin::User,
            }],
            tempo_marks: vec![],
            transitions: vec!["change-a".into()],
            transition_details: Some(vec![crate::performance::types::SceneTransition {
                id: "change-a".into(),
                block_id: block,
                steps: 2,
                until_block: None,
                action: crate::performance::types::SceneAction::Ask,
                strength: 0.25,
                addressee: Some("role-a".into()),
            }]),
            reset: true,
            origin: crate::performance::types::Origin::User,
        };
        (chapter, s)
    }

    #[test]
    fn atomic_scene_and_inverse_leave_other_chapter_edits() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path();
        let pid = "sceneatomic";
        let (chapter, scene) = fixture(ws, pid);
        let (rev, v) = preview(ws, pid, &chapter, std::slice::from_ref(&scene)).unwrap();
        assert!(matches!(
            apply(ws, pid, &chapter, rev, &v, &["unapproved".into()]),
            Err(SceneError::Plan(Status::Invalid))
        ));
        let receipt = apply(ws, pid, &chapter, rev, &v, std::slice::from_ref(&scene.id)).unwrap();
        let (mut p, now) = storage::load_with_revision(ws, pid).unwrap();
        assert_ne!(rev, now);
        assert_eq!(
            p.performance.as_ref().unwrap().scenes.as_ref().unwrap(),
            &[scene]
        );
        p.chapters[1].blocks[0].text = "Unrelated edit.".into();
        storage::save(ws, pid, &p).unwrap();
        let (_, after) = storage::load_with_revision(ws, pid).unwrap();
        assert!(matches!(
            undo(ws, pid, now, &receipt),
            Err(SceneError::Plan(Status::Stale))
        ));
        undo(ws, pid, after, &receipt).unwrap();
        let (p, last) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(p.chapters[0].blocks[0].text, "First.");
        assert_eq!(p.chapters[1].blocks[0].text, "Unrelated edit.");
        assert!(p.performance.unwrap().scenes.is_none());
        assert!(matches!(
            undo(ws, pid, last, &receipt),
            Err(SceneError::Plan(Status::Stale))
        ));
    }

    #[test]
    fn scene_protection_and_concurrent_changes_are_not_published() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path();
        let pid = "sceneconflict";
        let (chapter, scene) = fixture(ws, pid);
        let (rev, v) = preview(ws, pid, &chapter, std::slice::from_ref(&scene)).unwrap();
        storage::edit(ws, pid, |p| {
            p.chapters[0].blocks[0].review = "approved".into()
        })
        .unwrap();
        assert!(matches!(
            apply(ws, pid, &chapter, rev, &v, std::slice::from_ref(&scene.id)),
            Err(SceneError::Plan(Status::Stale))
        ));
        assert!(matches!(
            preview(ws, pid, "elsewhere", std::slice::from_ref(&scene)),
            Err(SceneError::Plan(Status::Invalid))
        ));
        let (fresh, view) = preview(ws, pid, &chapter, std::slice::from_ref(&scene)).unwrap();
        assert!(matches!(
            apply(
                ws,
                pid,
                &chapter,
                fresh,
                &view,
                std::slice::from_ref(&scene.id)
            ),
            Err(SceneError::Plan(Status::Inapplicable))
        ));
        let (p, last) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(last, fresh);
        assert!(p.performance.unwrap().scenes.is_none());
        assert_eq!(p.chapters[0].blocks[0].review, "approved");
    }
}
