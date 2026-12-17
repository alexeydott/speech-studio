//! Frozen preview and exact-revision persistence for M1 style edits.
use super::{revision, SpeechProject};
use crate::performance::types::*;
use crate::speech::project::{new_id, Block};
use crate::speech::storage;
use serde::Deserialize;
use std::{collections::BTreeSet, path::Path};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    Block,
    Character,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StyleEdit {
    target: Target,
    mode: Mode,
    style_rev: Option<String>,
    intensity: Option<f64>,
    intent: Option<String>,
    addressee: Option<String>,
    mood: Option<String>,
    focus: Option<Vec<Focus>>,
    pauses: Option<Vec<Pause>>,
    #[serde(default)]
    axes_off: Vec<String>,
    unlink: bool,
}

#[derive(Clone)]
pub(crate) struct Preview {
    pub binding: BlockBinding,
    pub affected: Vec<String>,
    pub blocked: Vec<String>,
    pub affected_scene_ids: Vec<String>,
    pub can_apply: bool,
    pub losses: Vec<String>,
    pub character: Option<CharacterProfile>,
    pub style: Option<StyleRevision>,
    pub original: TextRevision,
    batch_reading: Option<(Reading, LanguagePlan)>,
    pid: String,
    base: u64,
    edit: StyleEdit,
    previous_binding: Option<BlockBinding>,
    previous_character: Option<CharacterProfile>,
    previous_link: bool,
    text: String,
}

#[derive(Debug)]
pub(crate) struct Undo {
    pid: String,
    revision: u64,
    block: String,
    profile_id: Option<String>,
    previous_binding: Option<BlockBinding>,
    previous_character: Option<CharacterProfile>,
    previous_link: bool,
}

fn get_binding<'a>(p: &'a SpeechProject, id: &str) -> Option<&'a BlockBinding> {
    p.performance
        .iter()
        .flat_map(|p| p.bindings.iter().flatten())
        .find(|b| b.block_id == id)
}
fn get_character<'a>(p: &'a SpeechProject, speaker: &str) -> Option<&'a CharacterProfile> {
    p.performance
        .iter()
        .flat_map(|p| p.characters.iter().flatten())
        .find(|c| c.speaker == speaker)
}
fn block<'a>(p: &'a SpeechProject, id: &str) -> Result<&'a Block, String> {
    p.blocks()
        .find(|b| b.id == id)
        .ok_or_else(|| "performance: missing block".into())
}
fn protected(b: &Block) -> bool {
    b.hidden || b.review == "approved" || b.approved_take.is_some() || b.pinned.is_some()
}
fn empty_binding(id: &str) -> BlockBinding {
    BlockBinding {
        schema: Version,
        block_id: id.into(),
        mode: Mode::Inherit,
        style_rev: None,
        intensity: None,
        intent: None,
        axes: None,
        locks: None,
        focus: None,
        pauses: None,
        sample: None,
        language_plan: None,
        reading: None,
        reference_mode: None,
    }
}
fn blank_character(speaker: &str) -> CharacterProfile {
    CharacterProfile {
        id: new_id(),
        speaker: speaker.into(),
        traits: vec![],
        default_style_rev: None,
        moods: Default::default(),
        locks: vec![],
        speech_lang: None,
        overrides: Default::default(),
        calibrations: vec![],
    }
}
fn perf(p: &mut SpeechProject) -> &mut Performance {
    p.performance.get_or_insert_with(|| Performance {
        schema: Version,
        characters: None,
        styles: None,
        samples: None,
        scenes: None,
        bindings: None,
        plans: None,
        takes: None,
    })
}
fn replace<T>(items: &mut Option<Vec<T>>, same: impl Fn(&T) -> bool, value: Option<T>) {
    let found = items.as_ref().and_then(|v| v.iter().position(&same));
    match (found, value) {
        (Some(i), Some(value)) => items.as_mut().unwrap()[i] = value,
        (Some(i), None) => {
            let list = items.as_mut().unwrap();
            list.remove(i);
            if list.is_empty() {
                *items = None;
            }
        }
        (None, Some(value)) => items.get_or_insert_with(Vec::new).push(value),
        _ => (),
    }
}
fn controls_ok(
    p: &SpeechProject,
    b: &Block,
    prior: Option<&BlockBinding>,
    e: &StyleEdit,
) -> Result<bool, String> {
    let text = if let Some(r) = prior.and_then(|b| b.reading.as_ref()) {
        p.reading_text(&r.selected)?
    } else {
        &b.text
    };
    let mut boundaries = BTreeSet::from([0u32]);
    let mut offset = 0u32;
    for g in text.graphemes(true) {
        offset = offset
            .checked_add(g.chars().count() as u32)
            .ok_or("performance: reading too long")?;
        boundaries.insert(offset);
    }
    let mut end = 0;
    for f in e.focus.iter().flatten() {
        if f.from < end
            || !boundaries.contains(&f.from)
            || !boundaries.contains(&f.to)
            || f.check(text).is_err()
        {
            return Ok(false);
        }
        end = f.to;
    }
    let mut paused = BTreeSet::new();
    Ok(e.pauses
        .iter()
        .flatten()
        .all(|x| boundaries.contains(&x.after) && paused.insert(x.after))
        && e.intensity.is_none_or(|x| (0. ..=1.).contains(&x))
        && e.intent
            .iter()
            .chain(&e.addressee)
            .chain(&e.mood)
            .all(|x| !x.trim().is_empty() && x.chars().count() <= 400))
}

pub(crate) fn preview(
    workspace: &Path,
    pid: &str,
    bid: &str,
    expected_revision: u64,
    edit: StyleEdit,
    style: Option<&StyleRevision>,
) -> Result<Preview, String> {
    let (project, base) = storage::load_with_revision(workspace, pid)?;
    if base != expected_revision {
        return Err("performance: stale project".into());
    }
    let b = block(&project, bid)?;
    let previous_binding = get_binding(&project, bid).cloned();
    let previous_character = get_character(&project, &b.speaker).cloned();
    // An Off binding is preserved for undo and history, but its reading,
    // Style samples and offsets must not be reused on a new active assignment.
    // A separately retained Line source is dormant while Off, not detached.
    let live_binding = previous_binding.as_ref().filter(|b| b.mode != Mode::Off);
    let mut binding = live_binding.cloned().unwrap_or_else(|| empty_binding(bid));
    let mut character = previous_character
        .clone()
        .unwrap_or_else(|| blank_character(&b.speaker));
    let mut blocked: Vec<String> = Vec::new();
    let mut losses = Vec::new();
    let mut affected = vec![bid.to_string()];
    let mut affected_scene_ids = Vec::new();
    if !controls_ok(&project, b, live_binding, &edit)? {
        blocked.push("invalid_style_controls".into())
    }
    if edit.addressee.is_some() {
        blocked.push("unsupported_addressee".into())
    }
    let styles = project
        .performance
        .as_ref()
        .and_then(|p| p.styles.as_ref())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut selected = None;
    match (edit.mode, edit.style_rev.as_deref()) {
        (Mode::Explicit, Some(id)) => {
            selected = styles
                .iter()
                .find(|s| revision(&s.id, s.rev) == id)
                .cloned();
            if selected.is_none() {
                selected = style.filter(|s| revision(&s.id, s.rev) == id).cloned();
            }
            if selected
                .as_ref()
                .is_none_or(|s| s.purpose != Purpose::Style)
            {
                blocked.push("missing_style".into())
            }
        }
        (Mode::Explicit, None) => blocked.push("missing_style".into()),
        (_, Some(_)) => blocked.push("unexpected_style".into()),
        _ => (),
    }
    if !edit.axes_off.is_empty() {
        let mut seen = BTreeSet::new();
        if let Some(s) = selected.as_mut() {
            if edit
                .axes_off
                .iter()
                .any(|a| !seen.insert(a) || !s.features.contains_key(a))
                || seen.len() >= s.features.len()
            {
                blocked.push("invalid_style_axes".into())
            } else {
                for axis in &edit.axes_off {
                    s.features.remove(axis);
                }
                s.id = new_id();
                s.rev = 1;
            }
        } else {
            blocked.push("invalid_style_axes".into());
        }
    }
    let style_ref = selected.as_ref().map(|s| revision(&s.id, s.rev));
    match edit.target {
        Target::Block => {
            if edit.mood.is_some() {
                blocked.push("unsupported_block_mood".into());
            }
            if protected(b) {
                blocked.push(bid.into());
            }
            if edit.unlink {
                if b.match_previous {
                    losses.push("unlink_match_previous".into());
                } else {
                    blocked.push("missing_live_link".into());
                }
            }
            if let Some(prior) = previous_binding.as_ref().filter(|prior| {
                prior.sample.as_ref().is_some_and(|sample| sample.purpose == Purpose::Line)
            }) {
                // The style and retained Line lifecycles are independent.
                // Only the current block's existing reference is carried over.
                binding.sample = prior.sample.clone();
                binding.reading = prior.reading.clone();
                binding.language_plan = prior.language_plan.clone();
            } else if binding.style_rev != style_ref || edit.mode != Mode::Explicit {
                binding.sample = None;
            }
            binding.mode = edit.mode;
            binding.style_rev = style_ref;
            binding.intensity = edit.intensity;
            binding.intent = edit.intent.clone();
            binding.focus = edit.focus.clone();
            binding.pauses = edit.pauses.clone();
        }
        Target::Character => {
            if edit.intensity.is_some()
                || edit.intent.is_some()
                || edit.focus.is_some()
                || edit.pauses.is_some()
                || edit.unlink
            {
                blocked.push("unsupported_character_controls".into());
            }
            if b.speaker.trim().is_empty() {
                blocked.push("missing_character".into());
            }
            // Index block overrides once; a role can span thousands of lines.
            // Report both affected and protected IDs in source order.
            let manual: BTreeSet<&str> = project.performance.iter()
                .flat_map(|p| p.bindings.iter().flatten())
                .filter(|binding| binding.mode != Mode::Inherit)
                .map(|binding| binding.block_id.as_str())
                .collect();
            affected.clear();
            for line in project.blocks() {
                if line.speaker != b.speaker || manual.contains(line.id.as_str()) {
                    continue;
                }
                affected.push(line.id.clone());
                if protected(line) {
                    blocked.push(line.id.clone());
                }
            }
            if protected(b) && !blocked.iter().any(|id| id == bid) {
                blocked.push(bid.into());
            }
            if let Some(mood) = &edit.mood {
                if let Some(style) = style_ref.clone() {
                    character.moods.insert(mood.clone(), style);
                } else {
                    affected_scene_ids = project.performance.iter()
                        .flat_map(|p| p.scenes.iter().flatten())
                        .filter(|s| s.changes.iter().any(|change| {
                            change.character_id == character.id && change.mood_id.as_ref() == Some(mood)
                        }))
                        .map(|s| s.id.clone())
                        .collect();
                    if affected_scene_ids.is_empty() {
                        character.moods.remove(mood);
                    } else {
                        blocked.push("role_mood_used_by_scene".into());
                    }
                }
            } else {
                character.default_style_rev = style_ref.clone();
            }
            // The audition draft uses the affected character style; applying it does not write a block override.
            binding.mode = edit.mode;
            binding.style_rev = style_ref;
            binding.sample = None;
        }
    }
    // Reuse an existing exact revision when possible, including a selected alternate reading.
    let original = if let Some(r) = live_binding
        .and_then(|b| b.reading.as_ref())
        .filter(|r| r.original.digest == digest(&b.text))
    {
        r.original.clone()
    } else {
        TextRevision {
            id: format!("reading-{}", new_id()),
            rev: 1,
            digest: digest(&b.text),
        }
    };
    Ok(Preview {
        binding,
        affected,
        can_apply: blocked.is_empty(),
        blocked,
        affected_scene_ids,
        losses,
        character: Some(character),
        style: selected,
        original,
        batch_reading: None,
        pid: pid.into(),
        base,
        previous_binding,
        previous_character,
        previous_link: b.match_previous,
        edit,
        text: b.text.clone(),
    })
}

impl Preview {
    pub(crate) fn has_retained_line(&self) -> bool {
        self.edit.target == Target::Block
            && self.previous_binding.as_ref()
                .and_then(|binding| binding.sample.as_ref())
                .is_some_and(|sample| sample.purpose == Purpose::Line)
    }

    /// An ordinary, editor-accepted Inherit assignment can retain the exact
    /// reading already prepared by its checked local plan. Never infer a
    /// source, transfer instruction-language consent, or repair a stale pin.
    pub(crate) fn offer_batch_reading(&mut self, candidate: &BlockBinding) {
        if self.edit.target != Target::Block
            || !self.can_apply
            || self.binding.mode != Mode::Inherit
            || self.binding.reading.is_some()
            || self.binding.language_plan.is_some()
            || self.binding.sample.is_some()
            || self.binding.intent.is_some()
            || self.previous_link
        {
            return;
        }
        let mut plain = candidate.clone();
        let (Some(reading), Some(lang)) = (plain.reading.take(), plain.language_plan.take()) else {
            return;
        };
        if plain == self.binding
            && reading.original == self.original
            && reading.selected == self.original
            && reading.approved
            && !reading.requires_translation
            && lang.direction_lang.is_none()
            && lang.sample_lang.is_none()
            && lang.segments.is_empty()
            && lang.speech_lang.engine_code.is_some()
            && lang.speech_lang.source != LanguageSource::Unknown
        {
            self.batch_reading = Some((reading, lang));
        }
    }
}

pub(crate) fn apply(
    workspace: &Path,
    pid: &str,
    expected_revision: u64,
    preview: &Preview,
    selected_ids: &[String],
    sample: Option<(&PerformanceSample, &[u8])>,
) -> Result<Undo, String> {
    storage::with_writer(workspace, pid, || {
        let (mut project, base) = storage::load_with_revision(workspace, pid)?;
        if base != expected_revision || base != preview.base || pid != preview.pid {
            return Err("performance: stale project".into());
        }
        let bid = &preview.binding.block_id;
        let current = block(&project, bid)?;
        if !preview.can_apply
            || protected(current)
            || current.text != preview.text
            || current.match_previous != preview.previous_link
            || get_binding(&project, bid) != preview.previous_binding.as_ref()
            || get_character(&project, &current.speaker) != preview.previous_character.as_ref()
        {
            return Err("performance: conflict: protected or changed style scope".into());
        }
        let planned: BTreeSet<_> = preview.affected.iter().collect();
        let chosen: BTreeSet<_> = selected_ids.iter().collect();
        if (chosen != planned || chosen.len() != selected_ids.len())
            || project
                .blocks()
                .any(|line| planned.contains(&line.id) && protected(line))
        {
            return Err("performance: conflict: full style scope must be accepted".into());
        }
        if let Some((s, _)) = sample {
            if preview.edit.target != Target::Block
                || preview.edit.mode != Mode::Explicit
                || preview.has_retained_line()
                || s.purpose != Purpose::Style
                || s.storage != Storage::Project
                || s.availability != Availability::Available
                || !s.consent
            {
                return Err("performance: unconfirmed or incompatible recording retention".into());
            }
        }
        if let Some(style) = &preview.style {
            let p = perf(&mut project);
            if let Some(s) = p
                .styles
                .iter()
                .flatten()
                .find(|s| s.id == style.id && s.rev == style.rev)
            {
                if s != style {
                    return Err("performance: conflict: style revision already exists".into());
                }
            } else {
                p.styles.get_or_insert_with(Vec::new).push(style.clone());
            }
        }
        let profile_id = match preview.edit.target {
            Target::Block => {
                let mut binding = preview.binding.clone();
                if let Some((reading, lang)) = preview.batch_reading.as_ref().filter(|(_, lang)| {
                    // The batch preview deliberately does not run RUAccent.
                    !(project.settings.auto_stress
                        && lang.speech_lang.engine_code.as_deref() == Some("ru"))
                }) {
                    let id = format!("{}@{}", reading.original.id, reading.original.rev);
                    match project.reading_revisions.entry(id) {
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(preview.text.clone());
                        }
                        std::collections::btree_map::Entry::Occupied(e)
                            if e.get() != &preview.text =>
                        {
                            return Err("performance: conflict: reading already exists".into());
                        }
                        _ => (),
                    }
                    binding.reading = Some(reading.clone());
                    binding.language_plan = Some(lang.clone());
                }
                let p = perf(&mut project);
                if let Some((s, _)) = sample {
                    p.samples.get_or_insert_with(Vec::new).push(s.clone());
                    binding.sample = Some(SampleRef {
                        id: s.id.clone(),
                        purpose: Purpose::Style,
                    });
                }
                replace(&mut p.bindings, |b| b.block_id == *bid, Some(binding));
                if preview.edit.unlink {
                    project
                        .block_mut(bid)
                        .ok_or("performance: missing block")?
                        .match_previous = false;
                }
                None
            }
            Target::Character => {
                let role = preview
                    .character
                    .clone()
                    .ok_or("performance: missing character")?;
                let id = role.id.clone();
                replace(
                    &mut perf(&mut project).characters,
                    |c| c.id == id,
                    Some(role),
                );
                Some(id)
            }
        };
        let revision = base
            .checked_add(1)
            .ok_or("performance: revision overflow")?;
        if let Some(file) = sample {
            storage::save_samples_checked_revision(workspace, pid, &project, &[file], base)?;
        } else {
            storage::save_checked_revision(workspace, pid, &project, base)?;
        }
        Ok(Undo {
            pid: pid.into(),
            revision,
            block: bid.clone(),
            profile_id,
            previous_binding: preview.previous_binding.clone(),
            previous_character: preview.previous_character.clone(),
            previous_link: preview.previous_link,
        })
    })
}

pub(crate) fn undo(
    workspace: &Path,
    pid: &str,
    expected_revision: u64,
    undo: &Undo,
) -> Result<(), String> {
    storage::with_writer(workspace, pid, || {
        let (mut project, revision) = storage::load_with_revision(workspace, pid)?;
        if pid != undo.pid || revision != undo.revision || revision != expected_revision {
            return Err("performance: stale project".into());
        }
        if protected(block(&project, &undo.block)?) {
            return Err("performance: conflict: protected style scope".into());
        }
        if let Some(id) = &undo.profile_id {
            replace(
                &mut perf(&mut project).characters,
                |c| c.id == *id,
                undo.previous_character.clone(),
            );
        } else {
            replace(
                &mut perf(&mut project).bindings,
                |b| b.block_id == undo.block,
                undo.previous_binding.clone(),
            );
            project
                .block_mut(&undo.block)
                .ok_or("performance: missing block")?
                .match_previous = undo.previous_link;
        }
        storage::save_checked_revision(workspace, pid, &project, revision)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::project::{from_text, Take};
    fn style() -> StyleRevision {
        serde_json::from_value(serde_json::json!({"id":"calm","rev":1,"name":"Calm","sampleLang":"ru","purpose":"style","features":{},"analyzerVersion":"v1"})).unwrap()
    }
    fn edit(target: &str, unlink: bool) -> StyleEdit {
        serde_json::from_value(serde_json::json!({"target":target,"mode":"explicit","styleRev":"calm@1","unlink":unlink})).unwrap()
    }
    fn setup(ws: &Path, pid: &str) -> (SpeechProject, String, u64) {
        let mut p = from_text("M1", "A reply.", "A");
        let b = &mut p.chapters[0].blocks[0];
        b.match_previous = true;
        b.takes.push(Take {
            n: 1,
            file: "active.flac".into(),
            duration: 1.,
            ..Default::default()
        });
        b.active = Some(1);
        let bid = b.id.clone();
        storage::save(ws, pid, &p).unwrap();
        let (_, rev) = storage::load_with_revision(ws, pid).unwrap();
        (p, bid, rev)
    }
    #[test]
    fn role_mood_reset_reports_referencing_scene_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let pid = "moodscene";
        let mut p = crate::speech::project::from_lines("Test", "First.\nSecond.", "A");
        let cid = p.chapters[0].id.clone();
        let a = p.chapters[0].blocks[0].id.clone();
        let b = p.chapters[0].blocks[1].id.clone();
        p.chapters[0].blocks[1].speaker = "B".into();
        p.performance = Some(serde_json::from_value(serde_json::json!({
            "schema":1,"styles":[style()],"characters":[
                {"id":"a","speaker":"A","traits":[],"defaultStyleRev":"calm@1",
                 "moods":{"calm":"calm@1"},"locks":[],"overrides":{},"calibrations":[]},
                {"id":"b","speaker":"B","traits":[],"moods":{"calm":"calm@1"},
                 "locks":[],"overrides":{},"calibrations":[]}
            ],"scenes":[{
                "id":"scene-a","chapter":cid,"firstBlock":a,"lastBlock":b,"participants":["a","b"],
                "addressees":[],"intent":"speak","tempoMarks":[],"transitions":[],"reset":true,"origin":"user",
                "changes":[{"blockId":a,"characterId":"a","moodId":"calm","reset":false,"origin":"user"}]
            }]
        })).unwrap());
        storage::save(dir.path(), pid, &p).unwrap();
        let before = storage::load_with_revision(dir.path(), pid).unwrap();
        let reset = |mood: Option<&str>| serde_json::from_value(serde_json::json!({
            "target":"character","mode":"inherit","unlink":false,"mood":mood
        })).unwrap();
        let blocked = preview(dir.path(), pid, &a, before.1, reset(Some("calm")), None).unwrap();
        assert_eq!(blocked.blocked, ["role_mood_used_by_scene"]);
        assert_eq!(blocked.affected_scene_ids, ["scene-a"]);
        assert!(!blocked.can_apply);
        assert!(apply(dir.path(), pid, before.1, &blocked, &blocked.affected, None).is_err());
        assert_eq!(storage::load_with_revision(dir.path(), pid).unwrap(), before);
        let ordinary = preview(dir.path(), pid, &a, before.1, reset(None), None).unwrap();
        assert!(ordinary.can_apply && ordinary.affected_scene_ids.is_empty());
        let other_role = preview(dir.path(), pid, &b, before.1, reset(Some("calm")), None).unwrap();
        assert!(other_role.can_apply && other_role.affected_scene_ids.is_empty());
        apply(dir.path(), pid, before.1, &other_role, &other_role.affected, None).unwrap();
        let after = storage::load(dir.path(), pid).unwrap();
        assert_eq!(get_character(&after, "A"),get_character(&before.0, "A"));
        assert!(get_character(&after, "B").unwrap().moods.is_empty());
        assert_eq!(after.performance.unwrap().scenes,before.0.performance.unwrap().scenes);
    }

    #[test]
    fn role_manner_copy_keeps_the_source_immutable_through_preview_apply_change_and_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "rolecopy";
        let (mut p, bid, _) = setup(ws, pid);
        let mut source_block = p.chapters[0].blocks[0].clone();
        source_block.id = new_id();
        source_block.speaker = "Source".into();
        source_block.takes.clear();
        source_block.active = None;
        source_block.match_previous = false;
        p.chapters[0].blocks.push(source_block);

        let quiet = style();
        let mut original = quiet.clone();
        original.id = "original".into();
        original.name = "Original role style".into();
        let mut source = blank_character("Source");
        source.default_style_rev = Some("original@1".into());
        source.moods.insert("quiet".into(), "calm@1".into());
        source.speech_lang = Some("en".into());
        let mut destination = blank_character("A");
        destination.default_style_rev = Some("original@1".into());
        destination.moods.insert("stage".into(), "original@1".into());
        p.cast.insert("Source".into(), "Source voice".into());
        p.cast.insert("A".into(), "Destination voice".into());
        perf(&mut p).characters = Some(vec![source.clone(), destination.clone()]);
        perf(&mut p).styles = Some(vec![quiet, original]);
        storage::save(ws, pid, &p).unwrap();
        let (before, rev) = storage::load_with_revision(ws, pid).unwrap();
        let copy: StyleEdit = serde_json::from_value(serde_json::json!({
            "target": "character", "mode": "explicit", "styleRev": "calm@1",
            "mood": "stage", "unlink": false
        })).unwrap();
        let plan = preview(ws, pid, &bid, rev, copy.clone(), None).unwrap();
        assert_eq!(plan.affected, [bid.clone()]);
        assert_eq!(storage::load_with_revision(ws, pid).unwrap(), (before.clone(), rev));
        assert!(apply(ws, pid, rev, &plan, &[], None).is_err(), "the destination scope must be explicitly reviewed");
        let receipt = apply(ws, pid, rev, &plan, &plan.affected, None).unwrap();
        let (copied, revision) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(get_character(&copied, "A").unwrap().moods["stage"], "calm@1");
        assert_eq!(get_character(&copied, "A").unwrap().default_style_rev, destination.default_style_rev);
        assert_eq!(get_character(&copied, "Source"), Some(&source));
        assert_eq!(copied.chapters, before.chapters);
        assert_eq!(copied.cast, before.cast);
        assert_eq!(copied.performance.as_ref().unwrap().styles, before.performance.as_ref().unwrap().styles);
        assert!(get_binding(&copied, &bid).is_none());
        undo(ws, pid, revision, &receipt).unwrap();
        let (restored, revision) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(get_character(&restored, "Source"), Some(&source));
        assert_eq!(get_character(&restored, "A"), Some(&destination));

        let plan = preview(ws, pid, &bid, revision, copy.clone(), None).unwrap();
        let receipt = apply(ws, pid, revision, &plan, &plan.affected, None).unwrap();
        let (_, revision) = storage::load_with_revision(ws, pid).unwrap();
        let mut alternate = copy;
        alternate.style_rev = Some("original@1".into());
        let next = preview(ws, pid, &bid, revision, alternate, None).unwrap();
        apply(ws, pid, revision, &next, &next.affected, None).unwrap();
        let (changed, revision) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(get_character(&changed, "Source"), Some(&source));
        assert_eq!(get_character(&changed, "A"), Some(&destination));
        assert!(undo(ws, pid, revision, &receipt).is_err(), "a later independent edit makes the old receipt stale");
    }

    #[test]
    fn large_role_preview_preserves_source_order_and_skips_block_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "longrole";
        let lines = (0..2000).map(|n| format!("Строка {n}.")).collect::<Vec<_>>().join("\n");
        let mut p = crate::speech::project::from_lines("Test", &lines, "A");
        let ids = p.blocks().map(|b| b.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids.len(), 2000);
        let bindings = ids.iter().step_by(2).map(|id| {
            let mut off = empty_binding(id);
            off.mode = Mode::Off;
            off
        }).collect();
        perf(&mut p).bindings = Some(bindings);
        storage::save(ws, pid, &p).unwrap();
        let (_, rev) = storage::load_with_revision(ws, pid).unwrap();
        let plan = preview(ws, pid, &ids[1], rev, edit("character", false), Some(&style())).unwrap();
        assert!(plan.can_apply);
        assert!(plan.blocked.is_empty());
        assert_eq!(plan.affected, ids.iter().skip(1).step_by(2).cloned().collect::<Vec<_>>());
    }

    #[test]
    fn acting_style_checked_apply_and_undo_preserve_takes_and_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "a03styleround";
        let (before, bid, rev) = setup(ws, pid);
        assert!(serde_json::to_value(&before)
            .unwrap()
            .get("performance")
            .is_none());
        let plan = preview(ws, pid, &bid, rev, edit("block", true), Some(&style())).unwrap();
        assert_eq!(plan.losses, ["unlink_match_previous"]);
        assert_eq!(plan.original.digest, digest("A reply."));
        assert!(apply(ws, pid, rev, &plan, &[], None).is_err());
        let undo_token = apply(ws, pid, rev, &plan, &[bid.clone()], None).unwrap();
        let (applied, revision) = storage::load_with_revision(ws, pid).unwrap();
        let mut expected = before.clone();
        expected.block_mut(&bid).unwrap().match_previous = false;
        assert_eq!(applied.chapters, expected.chapters);
        assert_eq!(
            get_binding(&applied, &bid).unwrap().style_rev.as_deref(),
            Some("calm@1")
        );
        assert!(apply(ws, pid, rev, &plan, &[bid.clone()], None).is_err());
        undo(ws, pid, revision, &undo_token).unwrap();
        let restored = storage::load(ws, pid).unwrap();
        assert!(get_binding(&restored, &bid).is_none());
        assert_eq!(restored.chapters, before.chapters);
        assert_eq!(restored.performance.unwrap().styles.unwrap(), vec![style()]);
    }
    #[test]
    fn acting_style_role_protected_hidden_or_approved_and_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "a03styleprotected";
        let (mut p, bid, rev) = setup(ws, pid);
        let plan = preview(ws, pid, &bid, rev, edit("character", false), Some(&style())).unwrap();
        let protected_id = new_id();
        let mut protected_line = p.blocks().next().unwrap().clone();
        protected_line.id = protected_id.clone();
        protected_line.hidden = true;
        protected_line.pinned = Some(1);
        p.chapters[0].blocks.push(protected_line);
        storage::save(ws, pid, &p).unwrap();
        let (_, latest) = storage::load_with_revision(ws, pid).unwrap();
        assert!(apply(ws, pid, latest, &plan, &plan.affected, None)
            .unwrap_err()
            .contains("stale"));
        let plan = preview(
            ws,
            pid,
            &bid,
            latest,
            edit("character", false),
            Some(&style()),
        )
        .unwrap();
        assert_eq!(plan.blocked, [protected_id]);
        assert!(!plan.can_apply);
        assert!(apply(ws, pid, latest, &plan, &plan.affected, None).is_err());
        assert_eq!(storage::load_with_revision(ws, pid).unwrap(), (p, latest));
    }
    #[test]
    fn acting_style_capture_failure_does_not_publish_binding_or_unlink() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "a03stylebadcapture";
        let (p, bid, rev) = setup(ws, pid);
        let plan = preview(ws, pid, &bid, rev, edit("block", true), Some(&style())).unwrap();
        let sample = PerformanceSample {
            id: "demo".into(),
            rev: 1,
            purpose: Purpose::Style,
            asset_id: Some("take".into()),
            audio: AudioSlice {
                hash: "0".repeat(64),
                format: "pcm_s16le_mono".into(),
                from: 0,
                to: 1,
                sample_rate: 24000,
            },
            sample_lang: "en".into(),
            segments: vec![],
            transcript: None,
            quality: vec![],
            storage: Storage::Project,
            consent: true,
            availability: Availability::Available,
            reading: None,
        };
        assert!(apply(
            ws,
            pid,
            rev,
            &plan,
            &plan.affected,
            Some((&sample, b"invalid"))
        )
        .is_err());
        let (unchanged, unchanged_revision) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(unchanged, p);
        assert_eq!(unchanged_revision, rev);
        assert!(!ws.join(pid).join("performance/sample-take.wav").exists());
        // A successful apply publishes audio and binding together; undo does not
        // revoke the user's independent decision to keep the recording.
        use sha2::{Digest, Sha256};
        let pcm = [12i16, -23, 34];
        let mut hash = Sha256::new();
        hash.update(b"pcm_s16le_mono\0");
        hash.update(24000u32.to_le_bytes());
        let mut wav = std::io::Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(
            &mut wav,
            hound::WavSpec {
                channels: 1,
                sample_rate: 24000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for x in pcm {
            writer.write_sample(x).unwrap();
            hash.update(x.to_le_bytes());
        }
        writer.finalize().unwrap();
        let mut sample = sample;
        sample.audio.hash = hash
            .finalize()
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>();
        sample.audio.to = 3;
        let undo_token = apply(
            ws,
            pid,
            rev,
            &plan,
            &plan.affected,
            Some((&sample, wav.get_ref())),
        )
        .unwrap();
        let (saved, revision) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(
            get_binding(&saved, &bid)
                .unwrap()
                .sample
                .as_ref()
                .unwrap()
                .id,
            sample.id
        );
        assert_eq!(
            std::fs::read(ws.join(pid).join("performance/sample-take.wav")).unwrap(),
            *wav.get_ref()
        );
        undo(ws, pid, revision, &undo_token).unwrap();
        let back = storage::load(ws, pid).unwrap();
        assert!(get_binding(&back, &bid).is_none());
        assert_eq!(back.chapters, p.chapters);
        assert!(ws.join(pid).join("performance/sample-take.wav").exists());
    }
}
