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

fn seed_binding(p: &mut SpeechProject, bid: &str, seed: &LineSeed, declared_sample: &str) -> Result<(), String> {
    let block = p.blocks().find(|b| b.id == bid).ok_or(STALE)?;
    let source = block.text.clone();
    if digest(&source) != seed.reading.original.digest
        || digest(&seed.selected_text) != seed.reading.selected.digest
    {
        return Err(STALE.into());
    }
    let old = p.performance.iter().flat_map(|x| x.bindings.iter().flatten())
        .find(|b| b.block_id == bid);
    let authored = old.is_some_and(super::language::line_authored_completion);
    let permitted_completion = old.is_some_and(|b| {
        if !authored && !super::language::line_bootstrap_allowed(p, block, b) {
            return false;
        }
        let profile = format!("{}@{}", seed.language_plan.profile.id, seed.language_plan.profile.version);
        let sample_lang = if authored {
            Some(declared_sample)
        } else {
            seed.language_plan.sample_lang.as_ref().map(|l| l.effective.as_str())
        };
        // The API and the writer share the same derivation. An arbitrary LineSeed
        // cannot change the prior reading or pick a conflicting language/profile.
        super::language::resolve_line(p, block, b, sample_lang, &profile)
            .ok().as_ref() == Some(&seed.language_plan)
    });
    if authored && !permitted_completion {
        return Err(STALE.into());
    }
    let perf = p.performance.get_or_insert(Performance {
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
        || (!permitted_completion && binding
            .language_plan
            .as_ref()
            .is_some_and(|l| l != &seed.language_plan))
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
        seed_binding(&mut draft, bid, seed, &sample.sample_lang)?;
        return review_context(&draft, pid, bid, revision, sample, None);
    }
    if !crate::platform::workspace::is_pid(pid) {
        return Err(STALE.into());
    }
    let (block, binding) = binding(project, bid)?;
    if super::language::line_authored_completion(binding) {
        // A newly authored plan cannot issue a receipt before the actual
        // sample language has been bound by a checked server seed.
        return Err(STALE.into());
    }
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
    (pid, bid): (&str, &str),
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
            seed_binding(&mut p, bid, seed, &sample.sample_lang)?;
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

#[cfg(test)]
pub(in crate::speech) use tests::saved_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::project::{from_text, Take};
    use sha2::{Digest, Sha256};

    fn fixture() -> (SpeechProject, String, LineSeed, PerformanceSample, Vec<u8>) {
        let source = "Я же сказал, что вернусь";
        let mut p = from_text("Line", source, "A");
        let b = &mut p.chapters[0].blocks[0];
        b.id = "b17".into();
        b.takes.push(Take {
            n: 1,
            file: "kept.flac".into(),
            duration: 1.,
            ..Default::default()
        });
        b.active = Some(1);
        let example: Performance = serde_json::from_str(include_str!(
            "../../../../../contracts/performance-v1/example.json"
        ))
        .unwrap();
        let plan = &example.plans.as_ref().unwrap()[0];
        let mut sample = example.samples.unwrap().remove(0);
        let seed = LineSeed {
            reading: plan.snapshot.reading.clone(),
            selected_text: source.into(),
            language_plan: plan.snapshot.language_plan.clone(),
        };
        assert_eq!(seed.reading.original.digest, digest(source));
        sample.audio.from = 0;
        sample.audio.to = 4;
        let mut out = std::io::Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(
            &mut out,
            hound::WavSpec {
                channels: 1,
                sample_rate: 24000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        let mut h = Sha256::new();
        h.update(b"pcm_s16le_mono\0");
        h.update(24000u32.to_le_bytes());
        for x in [1i16, -2, 3, 4] {
            w.write_sample(x).unwrap();
            h.update(x.to_le_bytes());
        }
        w.finalize().unwrap();
        sample.audio.hash = h
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        (p, "b17".into(), seed, sample, out.into_inner())
    }

    fn proof(c: LineReviewContext) -> LineReviewEvidence {
        LineReviewEvidence::from_server_review(LineReviewReceipt {
            schema: Version,
            context: c,
            units: vec![LineLexicalUnit {
                source: [0, 1],
                transcript: [0, 1],
                frames: [0, 2],
                speech_lang: "ru".into(),
            }],
            anchors: vec![LineAnchor { after: 1, frame: 2 }],
            pronunciation_confirmed: true,
        })
        .unwrap()
    }

    pub(in crate::speech) fn saved_fixture(ws: &Path, pid: &str) -> (String, u64) {
        let (p, bid, seed, sample, wav) = fixture();
        storage::save(ws, pid, &p).unwrap();
        let rev = storage::load_with_revision(ws, pid).unwrap().1;
        let review = proof(review_context(&p, pid, &bid, rev, &sample, Some(&seed)).unwrap());
        let rev = persist_reviewed(ws, (pid, &bid), rev, &sample, &wav, &review, Some(&seed))
            .unwrap();
        (bid, rev)
    }

    #[test]
    fn acting_line_storage_seeds_legacy_then_reopens_only_raw_source() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "a03linepersist";
        let (p, bid, seed, sample, wav) = fixture();
        storage::save(ws, pid, &p).unwrap();
        let rev = storage::load_with_revision(ws, pid).unwrap().1;
        let review = proof(review_context(&p, pid, &bid, rev, &sample, Some(&seed)).unwrap());
        let next =
            persist_reviewed(ws, (pid, &bid), rev, &sample, &wav, &review, Some(&seed)).unwrap();
        assert_eq!(next, rev + 1);
        let (reopened, current) = storage::load_with_revision(ws, pid).unwrap();
        assert_eq!(current, next);
        assert_eq!(reopened.chapters, p.chapters);
        assert_eq!(
            reopened.reading_text(&seed.reading.selected).unwrap(),
            seed.selected_text
        );
        let retained = load_retained(ws, pid, &bid, &sample.id, next).unwrap();
        assert_eq!(retained.sample, sample);
        assert_eq!(retained.wav, wav);
        assert!(load_retained(ws, pid, &bid, &sample.id, rev).is_err());
        assert!(load_retained(ws, pid, "unrelated", &sample.id, next).is_err());
        assert!(review
            .revalidate(&review_context(&reopened, pid, &bid, next, &sample, None).unwrap())
            .is_err());
        let json = std::fs::read_to_string(ws.join(pid).join("project.json")).unwrap();
        assert!(!json.contains("pronunciationConfirmed") && !json.contains("languagePlanDigest"));

        // Independent style edits must not detach a consented Line source.
        use crate::speech::acting::style;
        use serde_json::json;
        let original = binding(&reopened, &bid).unwrap().1.clone();
        let style: StyleRevision = serde_json::from_value(json!({
            "id":"retained-independence","rev":1,"name":"Fixture","sampleLang":"ru",
            "purpose":"style","features":{},"analyzerVersion":"test"
        })).unwrap();
        let mut latest = next;
        for mode in ["inherit", "off", "explicit", "inherit"] {
            let edit = serde_json::from_value(if mode == "explicit" {
                json!({"target":"block","mode":mode,"styleRev":"retained-independence@1","unlink":false})
            } else {
                json!({"target":"block","mode":mode,"intensity":0.75,"unlink":false})
            }).unwrap();
            let plan = style::preview(ws, pid, &bid, latest, edit, Some(&style)).unwrap();
            assert!(plan.can_apply && plan.losses.is_empty());
            assert!(plan.has_retained_line());
            assert_eq!(plan.binding.sample, original.sample);
            assert_eq!(plan.binding.reading, original.reading);
            assert_eq!(plan.binding.language_plan, original.language_plan);
            if mode == "explicit" {
                let mut replacement = sample.clone();
                replacement.id = "other-style".into();
                replacement.asset_id = Some("other-style".into());
                replacement.purpose = Purpose::Style;
                replacement.reading = None;
                assert!(style::apply(ws, pid, latest, &plan, &plan.affected, Some((&replacement, &wav))).is_err());
                assert_eq!(storage::load_with_revision(ws, pid).unwrap().1, latest);
            }
            style::apply(ws, pid, latest, &plan, &plan.affected, None).unwrap();
            latest += 1;
            assert!(load_retained(ws, pid, "unrelated", &sample.id, latest).is_err());
            assert!(load_retained(ws, pid, &bid, &sample.id, latest - 1).is_err());
            let result = load_retained(ws, pid, &bid, &sample.id, latest);
            if mode == "off" {
                assert!(result.is_err(), "disabled Line cannot be reopened");
            } else {
                let actual = result.unwrap();
                assert_eq!(actual.sample, sample);
                assert_eq!(actual.wav, wav);
            }
        }
    }

    #[test]
    fn acting_line_storage_rejects_changed_cut_transcript_profile_and_unretained_sources_before_write(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let pid = "a03lineguards";
        let (p, bid, mut seed, sample, wav) = fixture();
        storage::save(ws, pid, &p).unwrap();
        let rev = storage::load_with_revision(ws, pid).unwrap().1;
        let review = proof(review_context(&p, pid, &bid, rev, &sample, Some(&seed)).unwrap());
        for candidate in [Storage::Session, Storage::Parameters] {
            let mut other = sample.clone();
            other.storage = candidate;
            assert!(
                persist_reviewed(ws, (pid, &bid), rev, &other, &wav, &review, Some(&seed)).is_err()
            );
        }
        let mut other = sample.clone();
        other.transcript.as_mut().unwrap().text.push('!');
        assert!(persist_reviewed(ws, (pid, &bid), rev, &other, &wav, &review, Some(&seed)).is_err());
        let mut other = sample.clone();
        other.audio.to = 3;
        assert!(persist_reviewed(ws, (pid, &bid), rev, &other, &wav, &review, Some(&seed)).is_err());
        let mut broken = wav.clone();
        *broken.last_mut().unwrap() ^= 1;
        assert!(
            persist_reviewed(ws, (pid, &bid), rev, &sample, &broken, &review, Some(&seed)).is_err()
        );
        seed.language_plan.profile.version.push_str("-changed");
        assert!(persist_reviewed(ws, (pid, &bid), rev, &sample, &wav, &review, Some(&seed)).is_err());
        assert_eq!(storage::load_with_revision(ws, pid).unwrap(), (p, rev));
        assert!(!ws.join(pid).join("performance").exists());
    }
}
