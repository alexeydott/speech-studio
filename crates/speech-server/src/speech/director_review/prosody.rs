//! A bounded, user-invoked observation of one saved take. No recognizer,
//! models, temporary playback file, publication, or take authority.
use super::*;
mod preview;
use uuid::Uuid;
pub(in crate::speech) const PREVIEW_UNAVAILABLE: &str = preview::UNAVAILABLE;
pub(in crate::speech) use preview::Side as PreviewSide;
use crate::{
    audio::qc,
    performance::{alignment::{line::same_frozen_reading, Projection}, compound_qc, features, prosody_qc},
    speech::acting::raw_take,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = compound_qc::MAX_TEXT_BYTES;
const ANALYSIS_RATE: u32 = 16_000;
#[cfg(test)]
pub(in crate::speech) static PROSODY_TEST_LOCK: tokio::sync::Mutex<()> =
    tokio::sync::Mutex::const_new(());

struct ProsodyRequest {
    take: u32,
    expected_revision: u64,
}

/// Use a different internal key from the adoption marker: hearing a pair or
/// observing its audio never authorizes selecting a take.
pub(super) fn receipt_filename(comparison: &str) -> String {
    format!("prosody-{comparison}.json")
}

/// Scoped to a successful same-text pair. Not an adoption receipt.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ComparisonReceipt {
    schema: u8,
    pid: String,
    block: String,
    revision: u64,
    mode: ComparisonMode,
    fingerprint: String,
    listen_only: bool,
    reference: u32,
    candidate: u32,
    reference_hash: String,
    candidate_hash: String,
}
impl ComparisonReceipt {
    pub(super) fn new(
        pid: &str,
        block: &str,
        revision: u64,
        mode: ComparisonMode,
        fingerprint: &str,
        listen_only: bool,
        reference: (u32, &str),
        candidate: (u32, &str),
    ) -> Self {
        Self {
            schema: 2,
            pid: pid.into(),
            block: block.into(),
            revision,
            mode,
            fingerprint: fingerprint.into(),
            listen_only,
            reference: reference.0,
            candidate: candidate.0,
            reference_hash: reference.1.into(),
            candidate_hash: candidate.1.into(),
        }
    }
}

struct VerifiedComparison<'a> {
    receipt: &'a ComparisonReceipt,
    id: &'a str,
}
impl VerifiedComparison<'_> {
    fn verify_assets(
        &self,
        p: &SpeechPaths,
        pid: &str,
        bid: &str,
        request: &ProsodyRequest,
        project: &SpeechProject,
        selected_hashed: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let r = self.receipt;
        if r.schema != 2
            || r.pid != pid
            || r.block != bid
            || r.revision != request.expected_revision
            || (request.take != r.reference && request.take != r.candidate)
        {
            return Err(changed());
        }
        let (block, reference, candidate) =
            compared(project, bid, r.candidate).map_err(|_| changed())?;
        if block.hidden
            || reference.n != r.reference
            || block.text != reference.text
            || block.text != candidate.text
        {
            return Err(changed());
        }
        // The comparison route writes distinct IDs for observation only and
        // for pairs also eligible for adoption. A baseline pair cannot mint
        // this receipt, so its chapter is always absent in either variant.
        let id = if r.listen_only {
            listen_only_comparison_id(&r.fingerprint, bid, r.mode, None, reference, candidate.n)?
        } else {
            comparison_id(&r.fingerprint, bid, r.mode, reference.n, candidate.n)?
        };
        if id != self.id {
            return Err(changed());
        }
        for (saved, expected) in [
            (reference, &r.reference_hash),
            (candidate, &r.candidate_hash),
        ] {
            // The selected side is checked separately at the very end.
            if selected_hashed && saved.n == request.take {
                continue;
            }
            if !raw_take::hash_kept_take_source_until(p, pid, saved, MAX_BYTES, cancelled)
                .is_ok_and(|actual| &actual == expected)
            {
                return Err(changed());
            }
        }
        Ok(())
    }

    fn selected_hash(&self, take: u32) -> &str {
        if take == self.receipt.reference {
            &self.receipt.reference_hash
        } else {
            &self.receipt.candidate_hash
        }
    }
}

/// Protected entry from the active Acting lease, not the legacy Director HTTP
/// or the global job/result list. Authorization binds a live editor and exact
/// compared assets. Only the UI hides the checks before reveal; the server
/// receipt is not proof of either revealing or listening.
pub(in crate::speech) enum EditorAction<'a> {
    Observe,
    Preview { after: u32, key: &'a str, side: PreviewSide },
}

#[derive(Debug)]
pub(in crate::speech) enum Output {
    Report(Value),
    Wav(Vec<u8>),
}

pub(in crate::speech) fn run_editor(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    revision: u64,
    take: u32,
    comparison: &str,
    owner: Uuid,
    action: EditorAction<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<Output, String> {
    let access = match action {
        EditorAction::Observe => preview::Access::Observe(owner),
        EditorAction::Preview { after, key, side } if after > 0 && key.len() == 64
            && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
                preview::Access::Listen { owner, after, key, side },
        EditorAction::Preview { .. } => return Err(changed()),
    };
    run_scoped(p, pid, bid, revision, take, comparison, access, cancelled)
}

#[cfg(test)]
fn run_checked(
    p: &SpeechPaths, pid: &str, bid: &str, revision: u64, take: u32, comparison: &str,
    cancelled: impl Fn() -> bool,
) -> Result<Value, String> {
    match run_scoped(p, pid, bid, revision, take, comparison, preview::Access::None, cancelled)? {
        Output::Report(value) => Ok(value),
        Output::Wav(_) => Err(changed()),
    }
}

fn run_scoped(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    revision: u64,
    take: u32,
    comparison: &str,
    access: preview::Access<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<Output, String> {
    use std::io::Read;
    use std::sync::Mutex;
    static BUSY: Mutex<()> = Mutex::new(());
    if take == 0
        || comparison.len() != 64
        || !comparison.bytes().all(|b| b.is_ascii_hexdigit())
        || cancelled()
    {
        return Err(changed());
    }
    // Bound even preliminary WAV/header verification, not just the F0 pass.
    let _cpu = BUSY.try_lock().map_err(|_| "prosody_busy".to_owned())?;
    let path = cache(p, pid).join(receipt_filename(comparison));
    let mut marker = Vec::new();
    fs::File::open(path)
        .map_err(|_| changed())?
        .take(2049)
        .read_to_end(&mut marker)
        .map_err(|_| changed())?;
    if marker.len() > 2048 {
        return Err(changed());
    }
    let receipt: ComparisonReceipt = serde_json::from_slice(&marker).map_err(|_| changed())?;
    run_core(
        p,
        pid,
        bid,
        ProsodyRequest {
            take,
            expected_revision: revision,
        },
        || {},
        Some(VerifiedComparison {
            receipt: &receipt,
            id: comparison,
        }),
        access,
        &cancelled,
    )
}

fn source<'a>(
    project: &'a SpeechProject,
    bid: &str,
    number: u32,
) -> Result<(&'a Block, &'a Take), String> {
    let block = project
        .blocks()
        .find(|block| block.id == bid && !block.hidden)
        .ok_or_else(changed)?;
    let take = block
        .takes
        .iter()
        .find(|take| take.n == number)
        .ok_or_else(changed)?;
    Ok((block, take))
}

fn current(p: &SpeechPaths, pid: &str, expected: u64) -> Result<SpeechProject, String> {
    let (project, revision) =
        storage::load_with_revision(&p.workspace, pid).map_err(|_| changed())?;
    if revision != expected {
        return Err(changed());
    }
    Ok(project)
}

// Reuse the same language selection as ordinary queued text checking, not the
// interface language or the detector's guess. Unknown never establishes proof.
fn checked_language(project: &SpeechProject, block: &Block) -> Option<String> {
    let lang = crate::text::prep::block_lang(&block.text, project.lang_of(block));
    (!matches!(lang.as_str(), "" | "auto" | "und")).then_some(lang)
}

fn observed_words(words: &[(String, f64, f64)], duration: f64) -> bool {
    let mut last_end = 0.;
    !words.is_empty()
        && compound_qc::admitted_words(words)
        && words.iter().all(|(word, start, end)| {
            let valid = !word.trim().is_empty()
                && start.is_finite()
                && end.is_finite()
                && *start >= last_end
                && *end > *start
                && *end <= duration + 0.005;
            last_end = *end;
            valid
        })
}

// Call only once the audio, reading revision and exact timing proof are bound.
fn check_bound_reading(
    words: &[(String, f64, f64)],
    heard: Option<&str>,
    spoken: &str,
    projected: &str,
    lang: &str,
    duration: f64,
) -> Result<(), &'static str> {
    if !observed_words(words, duration) {
        return Err("freshTimingRequired");
    }
    let expected = qc::normalize_observation_in(spoken, lang);
    let timed = words.iter().map(|word| word.0.as_str()).collect::<Vec<_>>().join(" ");
    let timed = qc::normalize_observation_in(&timed, lang);
    let heard = heard.map(|text| qc::normalize_observation_in(text, lang));
    if expected.is_empty() || timed.is_empty() || heard.as_ref().is_some_and(Vec::is_empty) {
        return Err("freshTimingRequired");
    }
    if !same_frozen_reading(projected, spoken, lang)
        || timed != expected
        || heard.is_some_and(|heard| heard != expected)
    {
        return Err("ineligibleTake");
    }
    Ok(())
}

fn projected_reading(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    take: &Take,
    lang: &str,
) -> Result<Projection, &'static str> {
    if take.text != block.text
        || take.spoken.trim().is_empty()
    {
        return Err("freshTimingRequired");
    }
    let (projection, expected_key) =
        speech_jobs::acting::author_projection_bounded(p, project, block, &block.text, lang, MAX_TEXT_BYTES)
            .map_err(|e| if e == "prosody_preparation_budget" { "ineligibleTake" } else { "freshTimingRequired" })?;
    if expected_key != take.key {
        return Err("freshTimingRequired");
    }
    Ok(projection)
}

#[cfg(test)]
fn run(p: &SpeechPaths, pid: &str, bid: &str, req: ProsodyRequest) -> Result<Value, String> {
    run_bound(p, pid, bid, req, || {}, None, &|| false)
}

#[cfg(test)]
fn run_bound(
    p: &SpeechPaths, pid: &str, bid: &str, req: ProsodyRequest, before_postcheck: impl FnOnce(),
    comparison: Option<VerifiedComparison<'_>>, cancelled: &impl Fn() -> bool,
) -> Result<Value, String> {
    match run_core(p, pid, bid, req, before_postcheck, comparison, preview::Access::None, cancelled)? {
        Output::Report(value) => Ok(value),
        Output::Wav(_) => Err(changed()),
    }
}

fn preview_unprotected(project: &SpeechProject, block: &Block) -> bool {
    block.pinned.is_none()
        && block.approved_take.is_none()
        && block.review != "approved"
        && !project::acting::binding(project, block).is_some_and(|b|
            b.pauses.as_ref().is_some_and(|p| !p.is_empty()) || b.locks.as_ref().is_some_and(|l| !l.is_empty()))
}

fn run_core(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    req: ProsodyRequest,
    before_postcheck: impl FnOnce(),
    comparison: Option<VerifiedComparison<'_>>,
    access: preview::Access<'_>,
    cancelled: &impl Fn() -> bool,
) -> Result<Output, String> {
    let live = || {
        if cancelled() {
            Err(changed())
        } else {
            jobs::check_cancelled()
        }
    };
    let cancelled_for_analysis = || cancelled() || jobs::cancelled();
    live()?;
    let project = current(p, pid, req.expected_revision)?;
    let (block, take) = source(&project, bid, req.take)?;
    if let Some(pair) = &comparison {
        pair.verify_assets(p, pid, bid, &req, &project, false, &cancelled_for_analysis)?;
    }
    let snapshot =
        json!({"projectId":pid,"blockId":bid,"revision":req.expected_revision,"take":req.take});
    let unavailable = |reason| -> Result<Output, String> {
        live()?;
        current(p, pid, req.expected_revision)?;
        if access.is_listen() { return Err(preview::UNAVAILABLE.into()); }
        Ok(Output::Report(json!({"schema":1,"snapshot":snapshot,"status":"unavailable","reason":reason})))
    };
    let director = take.source == "director_candidate" && raw_take::plain_timing_waveform(take);
    if (!director && !raw_take::timing_candidate(take))
        || block.text.len() > MAX_TEXT_BYTES
        || take.spoken.len() > MAX_TEXT_BYTES
    {
        return unavailable("ineligibleTake");
    }
    let check = take
        .qc
        .as_ref()
        .filter(|check| check.text_checked && check.timing_proof.is_some()
            && compound_qc::admitted_words(&check.timed));
    if !director && check.is_none() {
        return unavailable("freshTimingRequired");
    }
    let Some(lang) = checked_language(&project, block) else {
        return unavailable("freshTimingRequired");
    };
    let projection = match projected_reading(p, &project, block, take, &lang) {
        Ok(value) => value,
        Err(reason) => return unavailable(reason),
    };
    let Ok(raw_take::ObservedSource {
        pcm,
        rate,
        digest,
        native_channels_admissible,
        exact_native_mono,
        ..
    }) = raw_take::decode_kept_take_with_native_evidence(p, pid, take, MAX_BYTES, &cancelled_for_analysis)
    else {
        return unavailable("freshTimingRequired");
    };
    live()?;
    if comparison
        .as_ref()
        .is_some_and(|pair| pair.selected_hash(req.take) != digest)
    {
        return Err(changed());
    }
    let duration = pcm.len() as f64 / f64::from(rate);
    let candidate_words;
    let (timed, heard) = if director {
        candidate_words = speech_jobs::director_candidate_timing(
            p, pid, &project, req.expected_revision, block, take, &lang, &digest,
        );
        let Some(words) = candidate_words.as_deref() else {
            return unavailable("freshTimingRequired");
        };
        (words, None)
    } else {
        let Some(check) = check.filter(|check| qc::timing_proof(&digest, &lang, &check.timed).as_ref() == check.timing_proof.as_ref()) else {
            return unavailable("freshTimingRequired");
        };
        (check.timed.as_slice(), Some(check.heard.as_str()))
    };
    // The purpose is to explain existing sound defects, not require an
    // already-approved take. Neither sound flags nor similarity grant or
    // revoke trust in the exact lexical evidence for this timing proof.
    let visible = crate::speech::text::visible(&projection.engine);
    if let Err(reason) = check_bound_reading(timed, heard, &take.spoken, &visible, &lang, duration) {
        return unavailable(reason);
    }
    // Clock/word evidence may still be valid for a damaged recording. Do not claim
    // acoustic measurements if a downmix or low-pass resample could hide clipping.
    let acoustic_source = native_channels_admissible
        && pcm.len() <= prosody_qc::MAX_SECONDS * rate as usize
        && features::admit_native_pcm(&pcm, &cancelled_for_analysis).is_ok();
    live()?;
    let compound = if acoustic_source && lang == "ru" {
        compound_qc::inspect_until(&projection, timed, &pcm, rate, &cancelled_for_analysis).ok()
    } else {
        None
    };
    live()?;
    let mut compound_wire = serde_json::to_value(&compound).map_err(|_| changed())?;
    let mut preview_wav = None;
    // Untrimmed, supported native mono only; do not change an approved or
    // pinned reading or honor ambiguous pauses/locks as preview authority.
    if exact_native_mono && preview_unprotected(&project, block) {
        if let (Some(owner), Some(report), Some(pair)) = (access.owner(), &compound, &comparison) {
            if matches!(pair.receipt.mode, ComparisonMode::Line) {
                let ranges: Vec<_> = report.preview_ranges().filter_map(|(index, after, bounds)|
                    preview::cut(&pcm, rate, bounds, &cancelled_for_analysis).map(|cut| (index, after, cut))).collect();
                if !ranges.is_empty() {
                    let pcm_hash = preview::pcm_hash(&pcm, &cancelled_for_analysis).ok_or_else(changed)?;
                    let identity = serde_json::to_vec(&json!([pid,bid,req.expected_revision,req.take,pair.id,digest,rate]))
                        .map_err(|_| changed())?;
                    for (index, after, cut) in ranges {
                        let key = preview::key(owner, &identity, &pcm_hash, after, &cut);
                        match access {
                            preview::Access::Observe(_) => {
                                compound_wire["seams"][index]["preview"] = preview::descriptor(key, &cut, rate);
                            }
                            preview::Access::Listen { after: wanted, key: supplied, side, .. } if after == wanted => {
                                if key != supplied { return Err(changed()); }
                                // Same authenticated native PCM for both variants. The
                                // original is never fetched anew from a mutable take URL.
                                let cut = match side {
                                    PreviewSide::Original => None,
                                    PreviewSide::Shortened => Some(cut),
                                };
                                preview_wav = Some(preview::wav(&pcm, rate, cut, &cancelled_for_analysis)
                                    .ok_or_else(changed)?);
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    if access.is_listen() && preview_wav.is_none() {
        return unavailable("previewUnavailable");
    }
    let signal = if !acoustic_source || access.is_listen() {
        None
    } else if rate == ANALYSIS_RATE {
        Some(pcm)
    } else {
        audio_post::resample::mono(&pcm, rate, ANALYSIS_RATE).ok()
    };
    let acoustic = signal.as_ref().and_then(|samples| {
        prosody_qc::inspect(samples, ANALYSIS_RATE, &cancelled_for_analysis).ok()
    });

    // Reopen the current take through the bounded path after local analysis.
    // A replaced underlying file or changed project never inherits this result.
    live()?;
    before_postcheck();
    let fresh = current(p, pid, req.expected_revision)?;
    let (fresh_block, fresh_take) = source(&fresh, bid, req.take)?;
    if access.is_listen() && (!preview_unprotected(&fresh, fresh_block)
        || !raw_take::plain_timing_waveform(fresh_take)
        || take.source != fresh_take.source)
    {
        return Err(changed());
    }
    if let Some(pair) = &comparison {
        pair.verify_assets(p, pid, bid, &req, &fresh, true, &cancelled_for_analysis)?;
    }
    if !projected_reading(p, &fresh, fresh_block, fresh_take, &lang).is_ok_and(|fresh| {
        fresh.engine == projection.engine && same_frozen_reading(&visible, &fresh_take.spoken, &lang)
    }) {
        return Err(changed());
    }
    if !raw_take::hash_kept_take_source_until(p, pid, fresh_take, MAX_BYTES, &cancelled_for_analysis)
        .is_ok_and(|hash| hash == digest)
    {
        return Err(changed());
    }
    live()?;
    // Detect a cooperating publication during the final bounded file and
    // reading checks without loading the whole book a third time.
    if crate::app::revision(pid) != req.expected_revision {
        return Err(changed());
    }
    if let Some(wav) = preview_wav { return Ok(Output::Wav(wav)); }
    Ok(Output::Report(json!({"schema":1,"snapshot":snapshot,"status":"ready","language":lang,
        "checkedWords":timed.len(),"compound":compound_wire,"acoustic":acoustic})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acoustic_scope_ignores_written_stress_only_for_russian() {
        assert!(same_frozen_reading("о\u{0301}бщем-то", "общем-то", "ru"));
        assert!(!same_frozen_reading("ba\u{0301}n", "ban", "vi"));
        assert!(!same_frozen_reading("в общем-то", "в общем то", "ru"));
    }

    #[test]
    fn known_different_reading_remains_ineligible_but_stale_intervals_require_fresh_timing() {
        let words = vec![("Всё".into(), 0.10, 0.8)];
        assert_eq!(
            check_bound_reading(&words, Some("Всё"), "Всё.", "Всё\u{0301}.", "ru", 1.),
            Ok(())
        );
        assert_eq!(
            check_bound_reading(&words, Some("Все"), "Всё.", "Всё.", "ru", 1.),
            Err("ineligibleTake")
        );
        let without_yo = vec![("Все".into(), 0.10, 0.8)];
        assert_eq!(
            check_bound_reading(&without_yo, None, "Всё.", "Всё.", "ru", 1.),
            Err("ineligibleTake")
        );
        assert_eq!(
            check_bound_reading(&words, None, "Всё.", "Все.", "ru", 1.),
            Err("ineligibleTake")
        );
        assert_eq!(
            check_bound_reading(&without_yo, None, "Всё.", "Все.", "ru", 0.6),
            Err("freshTimingRequired")
        );
        assert!(!same_frozen_reading("ba\u{0301}n", "ban", "ru"));
        assert!(!same_frozen_reading("е\u{0308}", "е", "ru"));
    }

    #[test]
    fn prosody_keeps_canonical_audio_but_abstains_on_native_clipping() {
        let _isolated = PROSODY_TEST_LOCK.blocking_lock();
        let root = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            workspace: root.path().join("workspace"),
            voices_dir: root.path().join("voices"),
            models_root: root.path().join("models"),
            repo_root: root.path().into(),
        };
        let pid = &uuid::Uuid::new_v4().simple().to_string();
        let mut project = project::from_text("Test", "A short line.", "Narrator");
        project.settings.lang = "en".into();
        project.settings.auto_stress = false;
        let block = &project.chapters[0].blocks[0];
        let id = block.id.clone();
        let text = block.text.clone();
        let spoken = crate::speech::text::visible(
            &speech_jobs::acting::author_projection(&p, &project, block, &text, "en")
                .unwrap()
                .engine,
        );
        let key = speech_jobs::block_key(&p, &project, block).unwrap();
        let dir = p.workspace.join(pid).join("takes");
        fs::create_dir_all(&dir).unwrap();
        let timings = vec![
            ("A".into(), 0.05, 0.15),
            ("short".into(), 0.20, 0.75),
            ("line".into(), 0.80, 0.95),
        ];
        for (n, rate, channels) in [(1, 24000u32, 1u16), (2, 48000, 1), (3, 48000, 2), (4, 48000, 1)] {
            let file = format!("voice-{n}.wav");
            let mut wav = hound::WavWriter::create(
                dir.join(&file),
                hound::WavSpec {
                    channels,
                    sample_rate: rate,
                    bits_per_sample: 32,
                    sample_format: hound::SampleFormat::Float,
                },
            )
            .unwrap();
            for i in 0..rate {
                let clipped = matches!(n, 2 | 3) && (rate / 3..2 * rate / 3).contains(&i);
                let first = if n == 4 && i == rate / 2 {
                    f32::NAN
                } else if clipped {
                    if i % 2 == 0 { 1. } else { -1. }
                } else {
                    0.2 * (i as f32 * 220. * std::f32::consts::TAU / rate as f32).sin()
                };
                wav.write_sample(first).unwrap();
                if channels == 2 {
                    // A channel peak must not be hidden by cancellation in the mono mix.
                    wav.write_sample(if clipped { -first } else { first }).unwrap();
                }
            }
            wav.finalize().unwrap();
            let mut take = Take {
                n,
                file,
                text: text.clone(),
                spoken: spoken.clone(),
                key: key.clone(),
                source: "synth".into(),
                duration: 1.,
                fit_stretch: 1.,
                native_speed: 1.,
                ..Default::default()
            };
            let digest = raw_take::hash_kept_take_source(&p, pid, &take, MAX_BYTES).unwrap();
            take.qc = Some(qc::Check {
                text_checked: true,
                passed: true,
                heard: "A short line.".into(),
                timed: timings.clone(),
                timing_proof: qc::timing_proof(&digest, "en", &timings),
                ..Default::default()
            });
            project.chapters[0].blocks[0].takes.push(take);
        }
        storage::save(&p.workspace, pid, &project).unwrap();
        let revision = storage::load_with_revision(&p.workspace, pid).unwrap().1;
        let observe = |take| {
            run(&p, pid, &id, ProsodyRequest { take, expected_revision: revision }).unwrap()
        };
        let clean = observe(1);
        assert_eq!(clean["status"], "ready", "{clean}");
        assert_eq!(clean["acoustic"]["pitch"]["status"], "measured", "{clean}");
        assert_eq!(clean["acoustic"]["rhythm"]["status"], "measured", "{clean}");
        for n in [2, 3] {
            let damaged = observe(n);
            assert_eq!(damaged["status"], "ready", "{damaged}");
            assert_eq!(damaged["checkedWords"], 3);
            assert_eq!(damaged["acoustic"], Value::Null, "{damaged}");
            assert_eq!(damaged["compound"], Value::Null, "{damaged}");
        }
        let invalid = observe(4);
        assert_eq!(invalid["status"], "unavailable", "{invalid}");
        assert!(invalid.get("acoustic").is_none(), "{invalid}");
        assert_eq!(storage::load_with_revision(&p.workspace, pid).unwrap().1, revision);
    }

    #[test]
    fn prosody_is_bound_to_one_verified_saved_take_and_does_not_publish() {
        let _isolated = PROSODY_TEST_LOCK.blocking_lock();
        let root = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            workspace: root.path().join("workspace"),
            voices_dir: root.path().join("voices"),
            models_root: root.path().join("models"),
            repo_root: root.path().into(),
        };
        let pid = &uuid::Uuid::new_v4().simple().to_string();
        let mut project = project::from_text("Test", "A short line.", "Narrator");
        project.settings.lang = "en".into();
        project.settings.auto_stress = false;
        let block = &project.chapters[0].blocks[0];
        let id = block.id.clone();
        let mut take = Take {
            n: 1,
            file: "voice.wav".into(),
            source: "synth".into(),
            duration: 1.,
            text: block.text.clone(),
            fit_stretch: 1.,
            native_speed: 1.,
            spoken: crate::speech::text::visible(
                &speech_jobs::acting::author_projection(&p, &project, block, &block.text, "en")
                    .unwrap()
                    .engine,
            ),
            key: speech_jobs::block_key(&p, &project, block).unwrap(),
            ..Default::default()
        };
        let dir = p.workspace.join(pid).join("takes");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(&take.file);
        let write = |frequency: f32| {
            let pcm: Vec<_> = (0..16000)
                .map(|i| 0.2 * (i as f32 * frequency * std::f32::consts::TAU / 16000.).sin())
                .collect();
            crate::audio::wavio::write_mono_f32(&file, &pcm, 16000).unwrap();
        };
        write(220.);
        let original = raw_take::hash_kept_take_source(&p, pid, &take, MAX_BYTES).unwrap();
        let timings = vec![
            ("A".into(), 0.05, 0.15),
            ("short".into(), 0.3, 0.5),
            ("line".into(), 0.55, 0.9),
        ];
        let proof = qc::timing_proof(&original, "en", &timings).unwrap();
        take.qc = Some(qc::Check {
            text_checked: true,
            passed: false,
            issues: vec!["gap".into()],
            similar: Some(false),
            heard: "A short line.".into(),
            timed: timings,
            ..Default::default()
        });
        let mut other = take.clone();
        other.n = 2;
        other.file = "other.wav".into();
        fs::copy(&file, dir.join(&other.file)).unwrap();
        project.chapters[0].blocks[0].active = Some(1);
        project.chapters[0].blocks[0].takes.extend([take, other]);
        storage::save(&p.workspace, pid, &project).unwrap();
        let rev = || storage::load_with_revision(&p.workspace, pid).unwrap().1;
        let request = |expected_revision| ProsodyRequest {
            take: 1,
            expected_revision,
        };
        let prior = run(&p, pid, &id, request(rev())).unwrap();
        assert_eq!(prior["reason"], "freshTimingRequired");

        project.chapters[0].blocks[0].takes[0]
            .qc
            .as_mut()
            .unwrap()
            .timing_proof = Some(proof);
        storage::save(&p.workspace, pid, &project).unwrap();
        let revision = rev();
        let receipt = run(&p, pid, &id, request(revision)).unwrap();
        assert_eq!(receipt["status"], "ready", "{receipt}");
        assert_eq!(receipt["checkedWords"], 3);
        assert_eq!(receipt["compound"], Value::Null);
        assert_eq!(receipt["snapshot"]["take"], 1);
        assert!(!receipt.to_string().contains("A short line"));
        assert!(!receipt.to_string().contains("voice.wav"));
        assert_eq!(revision, rev());
        assert!(!p.workspace.join(pid).join("director-review").exists());
        assert!(run(&p, pid, &id, request(revision + 1)).is_err());

        let mut mismatch = project.clone();
        let mismatched_check = mismatch.chapters[0].blocks[0].takes[0].qc.as_mut().unwrap();
        mismatched_check.heard = "A different line.".into();
        mismatched_check.timed[1].0 = "different".into();
        mismatched_check.timing_proof = qc::timing_proof(&original, "en", &mismatched_check.timed);
        storage::save(&p.workspace, pid, &mismatch).unwrap();
        assert_eq!(run(&p, pid, &id, request(rev())).unwrap()["reason"], "ineligibleTake");
        storage::save(&p.workspace, pid, &project).unwrap();
        let revision = rev();

        // Shape of the only artifact the comparison writer creates. A
        // previous accept marker or frontend claim cannot authorize a report.
        let mode = ComparisonMode::Line;
        let fingerprint = "synthetic-fixture";
        let comparison = comparison_id(fingerprint, &id, mode, 1, 2).unwrap();
        let marker = receipt_filename(&comparison);
        let check = |rev, take, key| run_checked(&p, pid, &id, rev, take, key, || false);
        assert!(check(revision, 1, &comparison).is_err());
        put_cache(&cache(&p, pid), &format!("{comparison}.json"), b"{}").unwrap();
        assert!(check(revision, 1, &comparison).is_err());
        let marker_data = ComparisonReceipt::new(
            pid,
            &id,
            revision,
            mode,
            fingerprint,
            false,
            (1, &original),
            (2, &original),
        );
        put_cache(
            &cache(&p, pid),
            &marker,
            &serde_json::to_vec(&marker_data).unwrap(),
        )
        .unwrap();
        assert_eq!(check(revision, 1, &comparison).unwrap()["status"], "ready");
        assert!(check(revision, 3, &comparison).is_err());
        assert!(check(revision + 1, 1, &comparison).is_err());

        let raced = run_bound(
            &p,
            pid,
            &id,
            request(revision),
            || write(230.),
            None,
            &|| false,
        );
        assert_eq!(raced.unwrap_err(), changed());
        let changed_audio = run(&p, pid, &id, request(revision)).unwrap();
        assert_eq!(changed_audio["reason"], "freshTimingRequired");
        assert_eq!(revision, rev());
    }
}
