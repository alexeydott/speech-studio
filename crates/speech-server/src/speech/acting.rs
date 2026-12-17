//! Project-level constraints for the optional V1 section. A plan is historical:
//! never resolve its language, style or predecessor from today's editor state.
use super::project::SpeechProject;
use crate::performance::types::*;
use std::collections::{HashMap, HashSet};

mod provenance;
pub(crate) mod language;
pub(crate) mod line_storage;
pub(crate) mod raw_take;
pub(super) mod evidence;
pub(crate) mod style;
pub(super) use provenance::{guard_put, managed, reconcile_timing_proofs, strip_timing_proofs};

fn require(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("performance: {what}"))
    }
}

fn revision(id: &str, rev: u32) -> String {
    format!("{id}@{rev}")
}

impl SpeechProject {
    pub(crate) fn reading_text(&self, rev: &TextRevision) -> Result<&str, String> {
        self.reading_revisions
            .get(&revision(&rev.id, rev.rev))
            .filter(|s| digest(s) == rev.digest)
            .map(String::as_str)
            .ok_or_else(|| "performance: missing or changed reading".into())
    }
}

pub(super) fn valid_asset(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) fn validate(project: &SpeechProject) -> Result<(), String> {
    let Some(p) = project.performance.as_ref().filter(|p| !p.is_empty()) else {
        return require(project.reading_revisions.is_empty(), "orphan reading store");
    };
    for key in project.reading_revisions.keys() {
        require(
            key.rsplit_once('@').is_some_and(|(id, n)| {
                !id.trim().is_empty() && n.parse::<u32>().is_ok_and(|i| i > 0 && i.to_string() == n)
            }),
            "invalid reading revision",
        )?;
    }
    let mut blocks = HashMap::new();
    for chapter in &project.chapters {
        for (i, b) in chapter.blocks.iter().enumerate() {
            require(
                blocks.insert(b.id.as_str(), (&chapter.id, i, b)).is_none(),
                "duplicate block",
            )?;
        }
    }
    let mut styles = HashSet::new();
    for s in p.styles.iter().flatten() {
        require(
            styles.insert(revision(&s.id, s.rev))
                && s.features
                    .values()
                    .all(|f| f.low <= f.high && f.low.is_finite() && f.high.is_finite()),
            "invalid or repeated style revision",
        )?;
    }
    let mut characters = HashMap::new();
    let mut speakers = HashSet::new();
    for c in p.characters.iter().flatten() {
        require(
            characters.insert(&c.id, c).is_none() && speakers.insert(&c.speaker),
            "duplicate character or speaker",
        )?;
        require(
            c.default_style_rev
                .iter()
                .chain(c.moods.values())
                .all(|r| styles.contains(r)),
            "unknown character style",
        )?;
    }
    let mut samples = HashMap::new();
    let mut assets = HashSet::new();
    for s in p.samples.iter().flatten() {
        require(
            s.check().is_ok()
                && samples.insert(&s.id, s).is_none()
                && s.storage != Storage::Session,
            "invalid, repeated or temporary sample",
        )?;
        if let Some(asset) = &s.asset_id {
            require(
                s.storage == Storage::Project
                    && s.consent
                    && valid_asset(asset)
                    && assets.insert(asset.to_ascii_lowercase()),
                "invalid or unauthorized asset",
            )?;
        }
        if let Some(r) = &s.reading {
            project.reading_text(r)?;
        }
    }
    let sample_for = |r: &SampleRef| {
        samples
            .get(&r.id)
            .copied()
            .filter(|s| s.purpose == r.purpose)
            .ok_or("performance: unknown sample")
    };
    let mut scenes = HashSet::new();
    for s in p.scenes.iter().flatten() {
        let index = |id: &str| {
            blocks
                .get(id)
                .filter(|(c, _, _)| **c == s.chapter)
                .map(|(_, i, _)| *i)
        };
        let first = index(&s.first_block).ok_or("performance: wrong chapter")?;
        let last = index(&s.last_block).ok_or("performance: wrong chapter")?;
        require(
            scenes.insert(&s.id)
                && first <= last
                && s.participants
                    .iter()
                    .chain(&s.addressees)
                    .all(|id| characters.contains_key(id)),
            "invalid scene",
        )?;
        s.check_transitions(index).map_err(|status| {
            format!(
                "performance: invalid scene transition metadata ({})",
                u16::from(status)
            )
        })?;
        let mut at = first;
        for change in &s.changes {
            let i = index(&change.block_id).ok_or("performance: wrong chapter")?;
            let c = characters
                .get(&change.character_id)
                .ok_or("performance: missing character")?;
            require(
                i >= at
                    && i <= last
                    && s.participants.contains(&c.id)
                    && change
                        .mood_id
                        .as_ref()
                        .is_none_or(|m| c.moods.contains_key(m)),
                "invalid scene change",
            )?;
            at = i;
        }
    }
    let mut bindings = HashSet::new();
    for b in p.bindings.iter().flatten() {
        let (_, _, block) = blocks
            .get(b.block_id.as_str())
            .ok_or("performance: missing block")?;
        require(
            bindings.insert(&b.block_id) && b.style_rev.as_ref().is_none_or(|s| styles.contains(s)),
            "repeated binding or unknown style",
        )?;
        let text = if let Some(r) = &b.reading {
            project.reading_text(&r.original)?;
            project.reading_text(&r.selected)?
        } else {
            block.text.as_str()
        };
        if let Some(r) = &b.sample {
            let s = sample_for(r)?;
            if s.purpose == Purpose::Line {
                require(
                    s.reading.as_ref() == b.reading.as_ref().map(|r| &r.selected),
                    "line belongs to another reading",
                )?;
            }
        }
        // With no frozen reading, an Off binding's dormant offsets
        // have no live text to validate against. Its sample/style references
        // above still must be valid; re-enabling prepares a fresh binding.
        if b.mode == Mode::Off && b.reading.is_none() {
            continue;
        }
        require(
            b.focus.iter().flatten().all(|f| f.check(text).is_ok())
                && b.pauses
                    .iter()
                    .flatten()
                    .all(|x| x.after as usize <= text.chars().count()),
            "stale reading anchors",
        )?;
        if let Some(l) = &b.language_plan {
            let mut end = 0;
            for seg in &l.segments {
                require(
                    seg.from >= end
                        && seg.to > seg.from
                        && scalar_slice(text, [seg.from, seg.to]) == Ok(seg.expected.as_str()),
                    "invalid reading segment",
                )?;
                end = seg.to;
            }
        }
    }
    let mut plans = HashMap::new();
    for plan in p.plans.iter().flatten() {
        require(plans.insert(&plan.id, plan).is_none(), "duplicate plan")?;
        let snap = &plan.snapshot;
        project.reading_text(&snap.reading.original)?;
        project.reading_text(&snap.reading.selected)?;
        if let Some(r) = &plan.sample {
            sample_for(r)?;
        }
    }
    let mut takes = HashSet::new();
    for t in p.takes.iter().flatten() {
        let plan = plans
            .get(&t.plan_id)
            .ok_or("performance: missing frozen plan")?;
        let (_, _, b) = blocks
            .get(t.block_id.as_str())
            .ok_or("performance: missing take block")?;
        require(
            plan.snapshot.block_id == t.block_id
                && takes.insert((&t.block_id, t.take))
                && b.takes.iter().filter(|n| n.n == t.take).count() == 1,
            "invalid take reference",
        )?;
        if let Some(r) = &plan.sample {
            require(
                !t.reproducible || sample_for(r)?.availability == Availability::Available,
                "unavailable recording marked reproducible",
            )?;
        }
    }
    Ok(())
}

pub(super) fn check_edit(old: &SpeechProject, new: &SpeechProject) -> Result<(), String> {
    let Some(before) = old.performance.as_ref().filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let after = new
        .performance
        .as_ref()
        .ok_or("performance: old client omitted project data")?;
    // A legacy client can retain an unknown section while editing the visible blocks.
    // Stable ids alone are not proof that an old selection still describes the text.
    let current: HashMap<_, _> = new.blocks().map(|b| (&b.id, b)).collect();
    let previous: HashMap<_, _> = old.blocks().map(|b| (&b.id, b)).collect();
    for binding in before.bindings.iter().flatten() {
        let (Some(was), Some(now)) = (
            previous.get(&binding.block_id),
            current.get(&binding.block_id),
        ) else {
            continue;
        };
        if now.text != was.text {
            if let Some(next) = after
                .bindings
                .iter()
                .flatten()
                .find(|b| b.block_id == now.id)
            {
                // Off is an explicit opt-out. Keep the submitted binding
                // byte-for-byte unchanged (including dormant metadata), so an
                // already queued ordinary editor save remains valid.
                if binding.mode == Mode::Off && next == binding {
                    continue;
                }
                require(
                    next != binding
                        && next
                            .reading
                            .as_ref()
                            .is_some_and(|r| r.original.digest == digest(&now.text)),
                    "conflict: update reading and anchors with the block or explicitly unbind",
                )?;
            }
        }
    }
    for c in before.characters.iter().flatten() {
        if new.blocks().any(|b| b.speaker == c.speaker) {
            continue;
        }
        for was in old.blocks().filter(|b| b.speaker == c.speaker) {
            if let Some(now) = current.get(&was.id) {
                require(
                    after
                        .characters
                        .iter()
                        .flatten()
                        .any(|next| next.id == c.id && next.speaker == now.speaker),
                    "conflict: rename the character with its blocks",
                )?;
            }
        }
    }
    let styles: HashMap<_, _> = after
        .styles
        .iter()
        .flatten()
        .map(|s| ((&s.id, s.rev), s))
        .collect();
    for s in before.styles.iter().flatten() {
        require(
            styles.get(&(&s.id, s.rev)) == Some(&s),
            "style revisions are immutable",
        )?;
    }
    for (k, v) in &old.reading_revisions {
        require(
            new.reading_revisions.get(k) == Some(v),
            "reading revisions are immutable",
        )?;
    }
    let plans: HashMap<_, _> = after.plans.iter().flatten().map(|s| (&s.id, s)).collect();
    for plan in before.plans.iter().flatten() {
        require(plans.get(&plan.id) == Some(&plan), "plans are immutable")?;
    }
    for take in before.takes.iter().flatten() {
        if new
            .blocks()
            .any(|b| b.id == take.block_id && b.takes.iter().any(|t| t.n == take.take))
        {
            require(
                after.takes.iter().flatten().any(|next| {
                    next.block_id == take.block_id
                        && next.take == take.take
                        && next.plan_id == take.plan_id
                        && next.recipe_hash == take.recipe_hash
                        && next.seed == take.seed
                        && next.render_key == take.render_key
                }),
                "missing or rewritten historical recipe",
            )?;
        }
    }
    for s in before.samples.iter().flatten() {
        let next = after
            .samples
            .iter()
            .flatten()
            .find(|n| n.id == s.id)
            .ok_or("performance: use explicit sample deletion")?;
        require(
            s == next
                || (next.availability == Availability::Deleted
                    && next.rev == s.rev
                    && next.audio == s.audio
                    && next.purpose == s.purpose),
            "sample changed in place",
        )?;
    }
    Ok(())
}

/// Revoke only the recording. Frozen evidence and accepted audio survive.
pub(super) fn detach(p: &mut Performance, keep: &[String], reason: Availability) {
    let mut gone = HashSet::new();
    for s in p.samples.iter_mut().flatten() {
        if !keep.contains(&s.id) {
            if s.availability == Availability::Available {
                s.asset_id = None;
                s.transcript = None;
                s.availability = reason;
                s.storage = Storage::Parameters;
                s.consent = false;
            }
            gone.insert(&s.id);
        }
    }
    let affected: HashSet<_> = p
        .plans
        .iter()
        .flatten()
        .filter(|plan| plan.sample.as_ref().is_some_and(|r| gone.contains(&r.id)))
        .map(|plan| &plan.id)
        .collect();
    for t in p
        .takes
        .iter_mut()
        .flatten()
        .filter(|t| affected.contains(&t.plan_id))
    {
        t.reproducible = false;
    }
}

#[cfg(test)]
#[path = "acting/transition_tests.rs"]
mod transition_tests;

/// Review receipts are never project fields. An explicit archive WAV selection
/// is not permission to share a transcript or transfer local review authority.
pub(super) fn redact_line_archive(p:&mut Performance) {
    let line_ids:std::collections::HashSet<_>=p.samples.iter_mut().flatten()
        .filter(|s|s.purpose==Purpose::Line).map(|s|{
            s.transcript=None;
            s.id.as_str()
        }).collect();
    let derived:std::collections::HashSet<_>=p.plans.iter().flatten().filter(|plan|
        plan.sample.as_ref().is_some_and(|r|r.purpose==Purpose::Line || line_ids.contains(r.id.as_str())) ||
        plan.conversion.as_ref().is_some_and(|c|line_ids.contains(c.sample_id.as_str())) ||
        plan.provenance.contains_key("style_quiet_result"))
        .map(|plan|plan.id.as_str()).collect();
    for take in p.takes.iter_mut().flatten().filter(|t|derived.contains(t.plan_id.as_str())){
        take.reproducible=false;
    }
}
