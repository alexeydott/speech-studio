//! Persistence for a consented line source, not for its ephemeral review authority.
use crate::{
    performance::{capture::MAX_BYTES, types::*},
    speech::{
        project::{Block, SpeechProject},
        storage,
    },
};
use std::{fs::File, io::Read, path::Path};

const STALE: &str = "performance: stale line source";
const UNAVAILABLE: &str = "performance: unavailable line source";
const CONSENT: &str = "performance: line retention requires project consent";

fn binding<'a>(
    project: &'a SpeechProject,
    bid: &str,
) -> Result<(&'a Block, &'a BlockBinding), String> {
    let block = project.blocks().find(|b| b.id == bid).ok_or(STALE)?;
    let binding = project
        .performance
        .iter()
        .flat_map(|p| p.bindings.iter().flatten())
        .find(|binding| binding.block_id == bid && binding.mode != Mode::Off)
        .ok_or(UNAVAILABLE)?;
    Ok((block, binding))
}

fn retained_metadata(sample: &PerformanceSample) -> Result<(), String> {
    if sample.storage != Storage::Project || !sample.consent {
        return Err(CONSENT.into());
    }
    if sample.purpose != Purpose::Line
        || sample.availability != Availability::Available
        || sample.check().is_err()
        || sample.audio.to <= sample.audio.from
        || sample.audio.sample_rate == 0
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}

/// Server-validated reading and resolved language plan for an initial line binding.
pub(crate) struct LineSeed {
    pub reading: Reading,
    pub selected_text: String,
    pub language_plan: LanguagePlan,
}

fn seed_binding(p: &mut SpeechProject, bid: &str, seed: &LineSeed) -> Result<(), String> {
    let block = p.blocks().find(|b| b.id == bid).ok_or(STALE)?;
    let source = block.text.clone();
    if digest(&source) != seed.reading.original.digest
        || digest(&seed.selected_text) != seed.reading.selected.digest
    {
        return Err(STALE.into());
    }
    let perf = p.performance.get_or_insert_with(|| Performance {
        schema: Version,
        characters: None,
        styles: None,
        samples: None,
        scenes: None,
        bindings: None,
        plans: None,
        takes: None,
    });
    let bindings = perf.bindings.get_or_insert_with(Vec::new);
    let binding = if let Some(i) = bindings.iter().position(|b| b.block_id == bid) {
        &mut bindings[i]
    } else {
        bindings.push(BlockBinding {
            schema: Version,
            block_id: bid.into(),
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
        });
        bindings.last_mut().ok_or(UNAVAILABLE)?
    };
    if binding.mode == Mode::Off
        || binding.reading.as_ref().is_some_and(|r| r != &seed.reading)
        || binding
            .language_plan
            .as_ref()
            .is_some_and(|l| l != &seed.language_plan)
    {
        return Err(STALE.into());
    }
    for (rev, text) in [
        (&seed.reading.original, &source),
        (&seed.reading.selected, &seed.selected_text),
    ] {
        if rev.id.trim().is_empty() || rev.rev == 0 {
            return Err(STALE.into());
        }
        let key = format!("{}@{}", rev.id, rev.rev);
        if let Some(v) = p.reading_revisions.get(&key) {
            if v != text {
                return Err(STALE.into());
            }
        } else {
            p.reading_revisions.insert(key, text.clone());
        }
    }
    binding.reading = Some(seed.reading.clone());
    binding.language_plan = Some(seed.language_plan.clone());
    Ok(())
}

/// Call this with a server-decoded sample and the exact project read with the revision.
/// A06 validates timesteps/anchors and lexical coverage before A01 can seal the evidence.
pub(crate) fn review_context(
    project: &SpeechProject,
    pid: &str,
    bid: &str,
    revision: u64,
    sample: &PerformanceSample,
    seed: Option<&LineSeed>,
) -> Result<LineReviewContext, String> {
    if let Some(seed) = seed {
        let mut draft = project.clone();
        seed_binding(&mut draft, bid, seed)?;
        return review_context(&draft, pid, bid, revision, sample, None);
    }
    if !crate::platform::workspace::is_pid(pid) {
        return Err(STALE.into());
    }
    let (block, binding) = binding(project, bid)?;
    let reading = binding.reading.as_ref().ok_or(UNAVAILABLE)?;
    let language = binding.language_plan.as_ref().ok_or(UNAVAILABLE)?;
    let original = project.reading_text(&reading.original)?;
    let selected = project.reading_text(&reading.selected)?;
    if original != block.text
        || sample.reading.as_ref() != Some(&reading.selected)
        || (reading.original != reading.selected && !reading.approved)
        || (reading.requires_translation && reading.original == reading.selected)
    {
        return Err(STALE.into());
    }
    if selected.trim().is_empty() {
        return Err(UNAVAILABLE.into());
    }
    if sample.purpose != Purpose::Line
        || sample.availability != Availability::Available
        || !sample.consent
        || sample.check().is_err()
    {
        return Err(UNAVAILABLE.into());
    }
    let transcript = sample
        .transcript
        .as_ref()
        .filter(|t| t.confirmed && t.rev > 0 && !t.text.trim().is_empty())
        .ok_or(UNAVAILABLE)?;
    let plan = line_language_plan_digest(language).map_err(|_| UNAVAILABLE)?;
    Ok(LineReviewContext {
        project_id: pid.into(),
        block_id: bid.into(),
        sample_id: sample.id.clone(),
        sample_rev: sample.rev,
        audio: sample.audio.clone(),
        transcript_rev: transcript.rev,
        transcript_digest: digest(&transcript.text),
        original: reading.original.clone(),
        selected: reading.selected.clone(),
        prepared_digest: reading.prepared_digest.clone(),
        language_plan_digest: plan,
        language_plan_rev: revision,
    })
}

fn check_audio(sample: &PerformanceSample, wav: &[u8]) -> Result<(), String> {
    if wav.len() > MAX_BYTES {
        return Err(UNAVAILABLE.into());
    }
    storage::check_wav(sample, wav).map_err(|_| UNAVAILABLE.into())
}

/// Rechecks the approved source under the writer. The existing publication lock
/// then rechecks the exact revision and commits the new WAV and binding together.
/// The sealed review is never serialized; the returned revision requires a fresh review.
pub(crate) fn persist_reviewed(
    workspace: &Path,
    pid: &str,
    bid: &str,
    expected: u64,
    sample: &PerformanceSample,
    wav: &[u8],
    evidence: &LineReviewEvidence,
    seed: Option<&LineSeed>,
) -> Result<u64, String> {
    if !crate::platform::workspace::is_pid(pid) {
        return Err(STALE.into());
    }
    retained_metadata(sample)?;
    storage::with_writer(workspace, pid, || {
        let (mut p, rev) = storage::load_with_revision(workspace, pid)?;
        if rev != expected {
            return Err(STALE.into());
        }
        if let Some(seed) = seed {
            seed_binding(&mut p, bid, seed)?;
        }
        let (block, binding) = binding(&p, bid)?;
        if block.hidden
            || block.review == "approved"
            || block.pinned.is_some()
            || block.approved_take.is_some()
            || binding.sample.is_some()
        {
            return Err("performance: protected line binding".into());
        }
        let context = review_context(&p, pid, bid, rev, sample, None)?;
        evidence.revalidate(&context).map_err(|_| STALE)?;
        check_audio(sample, wav)?;
        let perf = p.performance.as_mut().ok_or(UNAVAILABLE)?;
        let binding = perf
            .bindings
            .iter_mut()
            .flatten()
            .find(|b| b.block_id == bid)
            .ok_or(UNAVAILABLE)?;
        binding.sample = Some(SampleRef {
            id: sample.id.clone(),
            purpose: Purpose::Line,
        });
        perf.samples
            .get_or_insert_with(Vec::new)
            .push(sample.clone());
        storage::save_samples_checked_revision(workspace, pid, &p, &[(sample, wav)], expected)?;
        rev.checked_add(1).ok_or_else(|| STALE.into())
    })
}

pub(crate) struct RetainedLine {
    pub sample: PerformanceSample,
    pub wav: Vec<u8>,
}

/// Authorized routes call this only for the block's current sample. This
/// returns no review or replay authority and makes no changes to editor state.
pub(crate) fn load_retained(
    workspace: &Path,
    pid: &str,
    bid: &str,
    sample_id: &str,
    expected: u64,
) -> Result<RetainedLine, String> {
    if !crate::platform::workspace::is_pid(pid) {
        return Err(STALE.into());
    }
    storage::with_writer(workspace, pid, || {
        let (p, rev) = storage::load_with_revision(workspace, pid)?;
        if rev != expected {
            return Err(STALE.into());
        }
        let (_, binding) = binding(&p, bid)?;
        let line = binding
            .sample
            .as_ref()
            .filter(|r| r.id == sample_id && r.purpose == Purpose::Line)
            .ok_or(UNAVAILABLE)?;
        let sample = p
            .performance
            .iter()
            .flat_map(|p| p.samples.iter().flatten())
            .find(|s| s.id == line.id)
            .ok_or(UNAVAILABLE)?;
        retained_metadata(sample)?;
        let path = storage::asset_path(&workspace.join(pid), sample).map_err(|_| UNAVAILABLE)?;
        let mut wav = Vec::new();
        let file = File::open(path).map_err(|_| UNAVAILABLE)?;
        if !file.metadata().map_err(|_| UNAVAILABLE)?.is_file() {
            return Err(UNAVAILABLE.into());
        }
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut wav)
            .map_err(|_| UNAVAILABLE)?;
        check_audio(sample, &wav)?;
        // Re-read the revision once after bounded IO; the caller must recheck
        // again at render/accept, not treat this detached buffer as a live lease.
        if storage::load_with_revision(workspace, pid)?.1 != expected {
            return Err(STALE.into());
        }
        Ok(RetainedLine {
            sample: sample.clone(),
            wav,
        })
    })
}
