//! Bounded silence insertion between checked words, never retiming speech.
use super::*;
use crate::performance::{alignment::line, prosody_qc::source_pause::SourcePause};

pub(super) fn staged_pause_evidence(
    path: &Path,
    take: &Take,
    frames: usize,
    hash: &str,
    stopped: &dyn Fn() -> bool,
) -> Result<SourcePause, String> {
    let pcm =
        crate::speech::acting::raw_take::staged_line_pcm(path, take, frames, SR, hash, stopped)
            .map_err(|err| {
                if err == crate::jobs::CANCELLED {
                    err
                } else {
                    fail(Status::Inapplicable, Reason::FailedQc)
                }
            })?;
    SourcePause::from_pcm(&pcm, SR, stopped).ok_or_else(|| {
        if stopped() {
            crate::jobs::CANCELLED.into()
        } else {
            fail(Status::Inapplicable, Reason::FailedQc)
        }
    })
}

#[derive(Clone, Debug, serde::Serialize)]
pub(super) struct PauseGoal {
    pub after: u32,
    pub ms: u32,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(super) struct PauseMeasurement {
    pub after: u32,
    pub target_ms: u32,
    pub dry_ms: u32,
    pub inserted_ms: u32,
    pub final_ms: Option<u32>,
    #[serde(skip)]
    dry_frames: usize,
    #[serde(skip)]
    dry_envelope_frames: usize,
    #[serde(skip)]
    inserted_frames: Option<[usize; 2]>,
}

const PAUSE_LIMIT_MS: u32 = 2000;
const TOTAL_LIMIT_MS: u32 = 4000;
const ASR_TOLERANCE_MS: f64 = 100.;

fn gap_matches_target(actual_ms: f64, target_ms: u32) -> bool {
    // Seconds-to-ms conversion must not reject an exact boundary on roundoff.
    (actual_ms - f64::from(target_ms)).abs() <= ASR_TOLERANCE_MS + 1e-9
}

fn gap_contains_insertion([a, b]: [f64; 2], [start, end]: [usize; 2]) -> bool {
    let tolerance_s = ASR_TOLERANCE_MS / 1000.;
    let sr = f64::from(SR);
    // 100 ms is inclusive; ignore floating-point error far below one PCM frame.
    let roundoff = 1e-12;
    a <= start as f64 / sr + tolerance_s + roundoff
        && b >= end as f64 / sr - tolerance_s - roundoff
}

fn final_gap_matches(goal: &PauseGoal, measured: &PauseMeasurement, [a, b]: [u32; 2]) -> bool {
    // The entire inserted (zero) span must belong to the acoustic core at the exact lexical seam.
    b > a
        && gap_matches_target(f64::from(b - a) * 1000. / f64::from(SR), goal.ms)
        && measured
            .inserted_frames
            .is_none_or(|[from, to]| a as usize <= from && to <= b as usize)
}

fn consistent_envelope(m: &PauseMeasurement, envelope: [u32; 2]) -> bool {
    let Some([a, b]) = m.inserted_frames else {
        return true;
    };
    let expected = m.dry_envelope_frames + (b - a);
    let delta = (envelope[1] - envelope[0]) as f64 - expected as f64;
    gap_matches_target(delta * 1000. / f64::from(SR), 0)
}

fn pause_frames_for_edit(dry_frames: usize, target_ms: u32) -> usize {
    // A measured natural gap that already satisfies final QC does not
    // need a splice point, and is still checked after any other edits.
    let dry_ms = dry_frames as f64 * 1000. / f64::from(SR);
    if dry_frames > 0 && gap_matches_target(dry_ms, target_ms) {
        0
    } else {
        (target_ms as usize * SR as usize / 1000).saturating_sub(dry_frames)
    }
}

/// A recognizer may give a comma its own duration. The comma remains in the
/// transcript, but it is not a spoken word and must not split a confirmed
/// lexical boundary into two QC gaps. Never infer times inside a token.
pub(super) fn lexical_pause_timings(words: &mut Vec<crate::voices::ref_pick::Word>) {
    let clause_mark = |word: &str| matches!(word.trim(), "," | ";" | "，" | "、" | "；");
    let mut omit = vec![false; words.len()];
    let mut i = 1;
    while i + 1 < words.len() {
        if !clause_mark(&words[i].word) {
            i += 1;
            continue;
        }
        let left = &words[i - 1];
        let start = i;
        let mut prev = left.end;
        let mut well_formed = left.start.is_finite() && left.end.is_finite() && left.end > left.start;
        while i < words.len() && clause_mark(&words[i].word) {
            let mark = &words[i];
            well_formed &= mark.start.is_finite()
                && mark.end.is_finite()
                && prev <= mark.start
                && mark.start < mark.end;
            prev = mark.end;
            i += 1;
        }
        if let Some(right) = words.get(i) {
            // Keep malformed timing, leading/trailing punctuation and all
            // non-clause tokens on the normal fail-closed path.
            if well_formed
                && right.start.is_finite()
                && right.end.is_finite()
                && prev <= right.start
                && right.start < right.end
                && left.word.chars().any(char::is_alphanumeric)
                && right.word.chars().any(char::is_alphanumeric)
            {
                omit[start..i].fill(true);
            }
        }
    }
    let mut i = 0;
    words.retain(|_| {
        let keep = !omit[i];
        i += 1;
        keep
    });
}

pub(super) fn stored_line_timings(raw: &mut Vec<(String, f64, f64)>) {
    use crate::voices::ref_pick::Word;
    let mut words = std::mem::take(raw)
        .into_iter()
        .map(|(word, start, end)| Word { word, start, end })
        .collect();
    lexical_pause_timings(&mut words);
    *raw = words
        .into_iter()
        .map(|w| (w.word, w.start, w.end))
        .collect();
}

/// Ephemeral proof for the exact, newly staged output of an already verified line.
/// It is never persisted on a Take and is not accepted from a request or archive.
pub(super) struct CheckedPause<'a> {
    line: &'a Line,
    measured: &'a [PauseMeasurement],
    output_hash: String,
    final_native: &'a SourcePause,
    reading_and_cut: String,
    dry_long_pause: bool,
}

impl<'a> CheckedPause<'a> {
    pub(super) fn verify_output(&self, take: &Take, path: &Path) -> Result<(), String> {
        if self.reading_and_cut != Self::key(take)? || self.output_hash != source::hash(path)? {
            return Err(stale());
        }
        Ok(())
    }

    fn key(take: &Take) -> Result<String, String> {
        if take.cut.is_some()
            || take.source != "acting_candidate"
            || !take.duration.is_finite()
            || take.duration <= 0.
        {
            return Err(stale());
        }
        key(&(&take.key, &take.text, &take.spoken, take.cut, take.duration))
    }

    pub(super) fn gap_allowances(
        &self,
        take: &Take,
        path: &Path,
        words: &[crate::voices::ref_pick::Word],
        raw: &[(String, f64, f64)],
        acoustic_flags: &mut Vec<String>,
    ) -> Result<Vec<f64>, String> {
        self.verify_output(take, path)?;
        let heard: Vec<_> = words
            .iter()
            .map(|w| (w.word.clone(), w.start, w.end))
            .collect();
        let span = Some([0., take.duration]);
        let Ok(comparison) = line::compare(&self.line.projection, &heard, span, span) else {
            return Ok(Vec::new());
        };
        let Ok(original) = line::compare(&self.line.projection, raw, span, span) else {
            return Ok(Vec::new());
        };
        let mut allowed = vec![0.0; words.len()];
        let mut unmatched = self
            .measured
            .iter()
            .filter(|m| m.inserted_frames.is_some())
            .count();
        for m in self.measured {
            let Some([start, end]) = m.inserted_frames else {
                continue;
            };
            let Ok(i) = comparison.adjacent_gap_index(m.after) else {
                continue;
            };
            let Ok([a, b]) = comparison.gap(m.after) else {
                continue;
            };
            let Some((left, right, envelope)) =
                original.pause_word_frames(&self.line.projection, raw, m.after, SR)
            else {
                continue;
            };
            // Joined lexical QC and raw recognition must describe the same two words.
            if line::reported_frames([a, b], SR) != Some(envelope) {
                continue;
            }
            let Some(core) = self.final_native.observed(left, right, envelope) else {
                continue;
            };
            let goal = PauseGoal {
                after: m.after,
                ms: m.target_ms,
            };
            // Compare the acoustic goal with acoustic duration. Compare the ASR clock
            // only with the original ASR clock plus precisely the inserted residual.
            // Never waive a relocated seam, a materially changed ASR envelope, or extra silence.
            if final_gap_matches(&goal, m, core)
                && consistent_envelope(m, envelope)
                && gap_contains_insertion([a, b], [start, end])
            {
                if allowed[i] != 0.0 {
                    return Ok(Vec::new());
                }
                allowed[i] = (end - start) as f64 / f64::from(SR);
                unmatched -= 1;
            }
        }
        // The dry and final audio differ only by these insertions. If every
        // interval is confirmed at its exact boundary and dry QC didn't raise
        // this suspect, only the edit caused the final longest-quiet-run flag.
        // Never clear a pre-existing suspect or any other acoustic flag.
        let other_long = words.windows(2).enumerate().any(|(i, w)| {
            allowed[i] == 0. && w[1].start - w[0].end >= crate::audio::flags::LONG_PAUSE_SECS
        });
        if unmatched == 0 && !self.dry_long_pause && !other_long {
            acoustic_flags.retain(|flag| flag != "long_pause");
        }
        Ok(allowed)
    }


}

#[cfg(test)]
fn apply(
    projection: &Projection,
    goals: &[PauseGoal],
    samples: &mut Vec<f32>,
    heard: &[(String, f64, f64)],
) -> Result<Vec<PauseMeasurement>, String> {
    let acoustic = SourcePause::from_pcm(samples, SR, || false);
    apply_observed(projection, goals, samples, heard, acoustic.as_ref())
}

fn apply_observed(
    projection: &Projection,
    goals: &[PauseGoal],
    samples: &mut Vec<f32>,
    heard: &[(String, f64, f64)],
    pcm: Option<&SourcePause>,
) -> Result<Vec<PauseMeasurement>, String> {
    let span = [0., samples.len() as f64 / f64::from(SR)];
    let comparison = line::compare(projection, heard, Some(span), Some(span))
        .map_err(|s| fail(s, Reason::AmbiguousRange))?;
    if !comparison.exact() {
        return Err(fail(Status::Inapplicable, Reason::FailedQc));
    }
    let mut inserts = Vec::new();
    let mut measured = Vec::new();
    let ms = |frames: usize| (frames as f64 * 1000. / f64::from(SR)).round() as u32;
    let mut last = 0;
    let mut total = 0;
    for goal in goals {
        if goal.ms == 0 || goal.ms > PAUSE_LIMIT_MS {
            return Err(unsupported());
        }
        let (left, right, gap) = comparison
            .pause_word_frames(projection, heard, goal.after, SR)
            .ok_or_else(|| fail(Status::Inapplicable, Reason::FailedQc))?;
        let [a, b] = pcm
            .and_then(|pcm| pcm.observed(left, right, gap))
            .ok_or_else(|| fail(Status::Inapplicable, Reason::FailedQc))?
            .map(|n| n as usize);
        let dry_envelope_frames = (gap[1] - gap[0]) as usize;
        if a < last || b > samples.len() {
            return Err(unsupported());
        }
        last = b;
        let dry_frames = b - a;
        let need = pause_frames_for_edit(dry_frames, goal.ms);
        let inserted_frames = if need > 0 {
            // Refuse to cut breath/noise tails or fabricate a boundary using ASR alone.
            let quiet = SR as usize / 50;
            let start = a + quiet;
            let end = b.saturating_sub(quiet);
            if start >= end {
                return Err(fail(Status::Inapplicable, Reason::AmbiguousRange));
            }
            let i = samples[start..end]
                .windows(quiet)
                .position(|v| v.iter().all(|x| x.abs() <= 0.0001))
                .map(|i| start + i + quiet / 2)
                .ok_or_else(|| fail(Status::Inapplicable, Reason::AmbiguousRange))?;
            let start = i + total;
            total += need;
            if total > SR as usize * TOTAL_LIMIT_MS as usize / 1000 {
                return Err(unsupported());
            }
            inserts.push((i, need));
            Some([start, start + need])
        } else {
            None
        };
        measured.push(PauseMeasurement {
            after: goal.after,
            target_ms: goal.ms,
            dry_ms: ms(dry_frames),
            inserted_ms: ms(need),
            final_ms: None,
            dry_frames,
            dry_envelope_frames,
            inserted_frames,
        });
    }
    for (i, n) in inserts.into_iter().rev() {
        samples.splice(i..i, std::iter::repeat_n(0., n));
    }
    Ok(measured)
}

/// Read-only recheck of the original decoded recording, never a synthesis reference.
/// The trusted adapter supplies a scoped verifier for the persisted/session asset.
pub(in crate::speech) type LineAudioCheck =
    dyn Fn(&SpeechPaths, &str, &PerformanceSample) -> Result<AudioSlice, String> + Send + Sync;

#[derive(Clone)]
pub(in crate::speech) struct LineProof {
    pub evidence: std::sync::Arc<LineReviewEvidence>,
    pub audio: std::sync::Arc<LineAudioCheck>,
}

/// Sealed live recording. The callback must recheck capture generation and
/// decoded bytes; this type is never deserialized or eligible for a take.
pub(in crate::speech) struct SessionLineProof {
    pub evidence: std::sync::Arc<LineReviewEvidence>,
    pub sample: PerformanceSample,
    pub audio: std::sync::Arc<LineAudioCheck>,
}

#[derive(Clone)]
pub(super) struct Line {
    pub(super) session: Option<std::sync::Arc<PerformanceSample>>,
    proof: LineProof,
    projection: std::sync::Arc<Projection>,
    goals: Vec<PauseGoal>,
}

impl LineProof {
    fn check<'a>(
        &'a self,
        p: &SpeechPaths,
        snap: &JobSnapshot,
        sample: &PerformanceSample,
        storage: Storage,
    ) -> Result<&'a LineReviewReceipt, String> {
        if sample.storage != storage {
            return Err(fail(Status::Inapplicable, Reason::UnavailableHandler));
        }
        if sample.purpose != Purpose::Line
            || sample.availability != Availability::Available
            || !sample.consent
        {
            return Err(fail(Status::Inapplicable, Reason::MissingConsent));
        }
        let t = sample
            .transcript
            .as_ref()
            .filter(|x| x.confirmed)
            .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingText))?;
        let audio = (self.audio)(p, &snap.project_id, sample)?;
        if audio != sample.audio || sample.reading.as_ref() != Some(&snap.reading.selected) {
            return Err(stale());
        }
        let context = LineReviewContext {
            project_id: snap.project_id.clone(),
            block_id: snap.block_id.clone(),
            sample_id: sample.id.clone(),
            sample_rev: sample.rev,
            audio,
            transcript_rev: t.rev,
            transcript_digest: digest(&t.text),
            original: snap.reading.original.clone(),
            selected: snap.reading.selected.clone(),
            prepared_digest: snap.reading.prepared_digest.clone(),
            language_plan_digest: line_language_plan_digest(&snap.language_plan)
                .map_err(|s| fail(s, Reason::AmbiguousLanguage))?,
            language_plan_rev: snap.revision,
        };
        self.evidence
            .revalidate(&context)
            .map_err(|s| fail(s, Reason::StaleSource))
    }

    pub(super) fn attach(
        self,
        p: &SpeechPaths,
        project: &SpeechProject,
        sample: &PerformanceSample,
        projection: Projection,
        d: &mut Prepared,
        session: Option<std::sync::Arc<PerformanceSample>>,
    ) -> Result<(), String> {
        let storage = if session.is_some() {
            Storage::Session
        } else {
            Storage::Project
        };
        let receipt = self.check(p, &d.plan.snapshot, sample, storage)?;
        if project.settings.timeline || d.plan.snapshot.transition.mode != LinkMode::Off {
            return Err(fail(Status::Inapplicable, Reason::ManualConflict));
        }
        let ambiguous = || fail(Status::Inapplicable, Reason::AmbiguousRange);
        // An independently reviewed span is necessary even for advisory
        // focus. We do not automate pitch or claim that listeners hear it.
        for focus in d.binding.focus.iter().flatten() {
            projection
                .checked_line_focus(focus)
                .map_err(|s| fail(s, Reason::AmbiguousRange))?;
            if !self.evidence.contains_focus(focus) {
                return Err(ambiguous());
            }
        }
        let mut goals = Vec::new();
        for (index, a) in receipt.anchors.iter().enumerate() {
            projection
                .pause(a.after)
                .map_err(|s| fail(s, Reason::AmbiguousRange))?;
            let i = receipt
                .units
                .iter()
                .rposition(|u| u.source[1] == a.after)
                .ok_or_else(ambiguous)?;
            let left = &receipt.units[i];
            let right = receipt.units.get(i + 1).ok_or_else(ambiguous)?;
            if !(left.frames[1]..=right.frames[0]).contains(&a.frame) {
                return Err(ambiguous());
            }
            let [from, to] = self.evidence.source_pause(index).ok_or_else(ambiguous)?;
            // This natural target is the observed common quiet, not the ASR
            // word gap. An explicit user duration below remains a separate goal.
            let ms = (u64::from(to - from) * 1000 / u64::from(sample.audio.sample_rate)) as u32;
            let ms = d
                .binding
                .pauses
                .iter()
                .flatten()
                .find(|x| x.after == a.after)
                .map_or(ms, |x| x.ms);
            if ms > PAUSE_LIMIT_MS {
                return Err(unsupported());
            }
            if ms > 0 {
                goals.push(PauseGoal { after: a.after, ms })
            }
        }
        if d.binding
            .pauses
            .iter()
            .flatten()
            .any(|x| !goals.iter().any(|a| a.after == x.after))
        {
            return Err(ambiguous());
        }
        if goals.is_empty() {
            return Err(fail(Status::Inapplicable, Reason::UnavailableHandler));
        }
        let reviewed = key(receipt)?;
        d.plan
            .provenance
            .insert("line_review".into(), reviewed.clone());
        d.plan
            .provenance
            .insert("axis:pause".into(), "timing".into());
        d.plan.losses.retain(|x| x != "pause:unmeasured_boundary");
        if d.plan.targets.keys().any(|x| x.starts_with("focus:")) {
            d.plan
                .provenance
                .insert("axis:focus".into(), "manual".into());
            d.plan.losses.push("focus:manual_review_required".into());
        }
        for a in &goals {
            let offset = d
                .text
                .chars()
                .count()
                .checked_sub(projection.engine.chars().count())
                .ok_or_else(ambiguous)?;
            let at = projection
                .pause(a.after)
                .map_err(|s| fail(s, Reason::AmbiguousRange))?
                + u32::try_from(offset).map_err(|_| ambiguous())?;
            d.plan
                .targets
                .insert(format!("pause:{at}"), f64::from(a.ms));
        }
        d.input_key = key(&(&d.input_key, &goals, "checked-line-pause-native-v2"))?;
        d.target_key = key(&(&d.target_key, reviewed, &goals, "line-v1"))?;
        d.plan
            .provenance
            .insert("input_key".into(), d.input_key.clone());
        d.plan
            .provenance
            .insert("target_key".into(), d.target_key.clone());
        d.line = Some(Line {
            session,
            proof: self,
            projection: std::sync::Arc::new(projection),
            goals,
        });
        Ok(())
    }
}

impl Line {
    pub(super) fn recheck(
        &self,
        p: &SpeechPaths,
        plan: &PerformancePlan,
        project: &SpeechProject,
    ) -> Result<(), String> {
        let id = &plan.sample.as_ref().ok_or_else(stale)?.id;
        let (sample, storage) = match &self.session {
            Some(sample) => (sample.as_ref(), Storage::Session),
            None => (
                project
                    .performance
                    .iter()
                    .filter_map(|x| x.samples.as_ref())
                    .flatten()
                    .find(|s| s.id == *id)
                    .ok_or_else(stale)?,
                Storage::Project,
            ),
        };
        let current = self.proof.check(p, &plan.snapshot, sample, storage)?;
        if plan.provenance.get("line_review") != Some(&key(current)?) {
            return Err(stale());
        }
        Ok(())
    }
    pub(super) fn has_pauses(&self) -> bool {
        !self.goals.is_empty()
    }

    pub(super) fn render(
        &self,
        audio: &mut Vec<f32>,
        check: &crate::audio::qc::Check,
        pcm: Option<&SourcePause>,
    ) -> Result<Vec<PauseMeasurement>, String> {
        if !check.ok() || !check.text_checked {
            return Err(fail(Status::Inapplicable, Reason::FailedQc));
        }
        apply_observed(&self.projection, &self.goals, audio, &check.timed, pcm)
    }

    pub(super) fn checked_pause<'a>(
        &'a self,
        take: &Take,
        path: &Path,
        measured: &'a [PauseMeasurement],
        dry: &crate::audio::qc::Check,
        final_native: &'a SourcePause,
        hash:&str,
    ) -> Result<CheckedPause<'a>, String> {
        let mut total = 0u32;
        let mut previous_end = 0;
        if self.goals.len() != measured.len() {
            return Err(stale());
        }
        for (goal, m) in self.goals.iter().zip(measured) {
            if goal.after != m.after
                || goal.ms != m.target_ms
                || goal.ms == 0
                || goal.ms > PAUSE_LIMIT_MS
                || m.inserted_ms > PAUSE_LIMIT_MS
                || m.final_ms.is_some()
            {
                return Err(stale());
            }
            let need = pause_frames_for_edit(m.dry_frames, goal.ms);
            match m.inserted_frames {
                Some([a, b])
                    if a >= previous_end
                        && b > a
                        && b - a == need
                        && b as f64 <= take.duration * f64::from(SR) + 0.5
                        && ((b - a) as f64 * 1000. / f64::from(SR)).round() as u32
                            == m.inserted_ms =>
                {
                    previous_end = b;
                }
                // Unchanged gaps receive no edit authority; final_check
                // still verifies every boundary against the exact reading.
                None if m.inserted_ms == 0 && need == 0 => {}
                _ => return Err(stale()),
            }
            total = total.checked_add(m.inserted_ms).ok_or_else(stale)?;
        }
        if total == 0 || total > TOTAL_LIMIT_MS || source::hash(path)?!=hash {
            return Err(stale());
        }
        Ok(CheckedPause {
            line: self,
            measured,
            output_hash: hash.into(),
            final_native,
            reading_and_cut: CheckedPause::key(take)?,
            dry_long_pause: dry
                .notes
                .iter()
                .chain(&dry.issues)
                .any(|flag| flag == "long_pause"),
        })
    }
    pub(super) fn final_check(
        &self,
        duration: f64,
        check: &crate::audio::qc::Check,
        measured: &mut [PauseMeasurement],
        pcm: Option<&SourcePause>,
    ) -> Result<(), String> {
        if !check.ok() || !check.text_checked {
            return Err(fail(Status::Inapplicable, Reason::FailedQc));
        }
        let cut = Some([0., duration]);
        let result = line::compare(&self.projection, &check.timed, cut, cut)
            .map_err(|s| fail(s, Reason::AmbiguousRange))?;
        if self.goals.len() != measured.len() {
            return Err(stale());
        }
        for (g, m) in self.goals.iter().zip(measured) {
            if g.after != m.after || g.ms != m.target_ms {
                return Err(stale());
            }
            let (l,r,envelope)=result.pause_word_frames(&self.projection,&check.timed,g.after,SR)
                .ok_or_else(||fail(Status::Inapplicable,Reason::FailedQc))?;
            let core=pcm.and_then(|pcm|pcm.observed(l,r,envelope)).ok_or_else(||fail(Status::Inapplicable,Reason::FailedQc))?;
            if !final_gap_matches(g,m,core) || !consistent_envelope(m,envelope) {return Err(fail(Status::Inapplicable,Reason::FailedQc));}
            m.final_ms =
                Some((f64::from(core[1] - core[0]) * 1000. / f64::from(SR)).round() as u32);
        }
        Ok(())
    }


}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::alignment::prepare;
    fn fixture() -> (Projection, Vec<f32>, Vec<(String, f64, f64)>) {
        let projection = prepare(
            "one two",
            &speech_text::prep::Opts {
                lang: "en",
                voice: None,
                engine: "qwen3-tts",
                entries: &[],
                normalize: true,
                normalize_off: &[],
            },
            speech_text::adapter::Adapter::Plain {
                acute: true,
                own: &[],
            },
            |s| Ok(s.into()),
        )
        .unwrap();
        let sr = SR as usize;
        let mut samples = vec![0.2; sr];
        samples[sr / 4..sr / 2].fill(0.);
        let words = vec![("one".into(), 0., 0.25), ("two".into(), 0.5, 0.8)];
        (projection, samples, words)
    }
    #[test]
    fn separate_clause_punctuation_does_not_split_a_lexical_boundary() {
        use crate::voices::ref_pick::Word;
        let w = |word: &str, start, end| Word { word: word.into(), start, end };
        let mut words = vec![
            w("上", 0.78, 0.98),
            w(",", 0.98, 1.2),
            w("等", 1.96, 2.14),
            w(".", 2.14, 2.21),
        ];
        lexical_pause_timings(&mut words);
        assert_eq!(
            words.iter().map(|x| (x.word.as_str(), x.start, x.end)).collect::<Vec<_>>(),
            [("上", 0.78, 0.98), ("等", 1.96, 2.14), (".", 2.14, 2.21)]
        );
    }

    #[test]
    fn pause_projection_does_not_skip_words_or_mask_malformed_timings() {
        use crate::voices::ref_pick::Word;
        let w = |word: &str, start, end| Word { word: word.into(), start, end };
        for (middle, start, end) in [("心", 0.2, 0.3), (",", 0.05, 0.3), (",", 0.2, 0.45)] {
            let mut words = vec![w("信", 0., 0.15), w(middle, start, end), w("等", 0.4, 0.6)];
            lexical_pause_timings(&mut words);
            assert_eq!(words.len(), 3);
        }
    }

    #[test]
    fn timing_tolerance_is_symmetric() {
        for actual_ms in [200., 300., 400.] {
            assert!(gap_matches_target(actual_ms, 300));
        }
        for actual_ms in [199., 401., f64::NAN] {
            assert!(!gap_matches_target(actual_ms, 300));
        }
    }

    #[test]
    fn containment_accepts_exact_tolerance_but_not_one_frame_more() {
        let span = [SR as usize * 235 / 1000, SR as usize * 550 / 1000];
        let frame = 1. / f64::from(SR);
        assert!(gap_contains_insertion([0.335, 0.45], span));
        assert!(!gap_contains_insertion([0.335 + frame, 0.45], span));
        assert!(!gap_contains_insertion([0.335, 0.45 - frame], span));
    }

    #[test]
    fn final_pause_requires_positive_gap_and_checks_adjacency_for_insertions() {
        let (p, _, mut heard) = fixture();
        let span = Some([0., 1.]);
        let mut goal = PauseGoal { after: 3, ms: 75 };
        let mut m = PauseMeasurement {
            after: 3,
            target_ms: 75,
            dry_ms: 75,
            inserted_ms: 0,
            final_ms: None,
            dry_frames: SR as usize * 75 / 1000,
            dry_envelope_frames: SR as usize * 75 / 1000,
            inserted_frames: None,
        };
        heard[1].1 = 0.25;
        let touching = line::compare(&p, &heard, span, span).unwrap();
        assert_eq!(touching.gap(3).unwrap(), [0.25, 0.25]);
        assert!(touching.pause_word_frames(&p, &heard, 3, SR).is_none());
        assert!(!final_gap_matches(&goal, &m, [6000, 6000]));

        heard[1].1 = 0.5;
        goal.ms = 250;
        m.inserted_frames = Some([7200, 9600]);
        let adjacent = line::compare(&p, &heard, span, span).unwrap();
        assert!(adjacent.pause_word_frames(&p, &heard, 3, SR).is_some());
        assert!(final_gap_matches(&goal, &m, [6000, 12000]));
        assert!(!final_gap_matches(&goal, &m, [7201, 12000]));
        heard.insert(1, (".".into(), 0.29, 0.31));
        let interrupted = line::compare(&p, &heard, span, span).unwrap();
        assert!(interrupted.pause_word_frames(&p, &heard, 3, SR).is_none());
    }

    #[test]
    fn output_pause_keeps_exact_ru_and_zh_clause_punctuation() {
        let (_, mut audio, _) = fixture();
        for (lang, text, left, right, punc) in [
            ("ru", "Мама, дальше.", "Мама", "дальше", ","),
            ("zh", "一样，如果。", "一样", "如果", "，"),
        ] {
            let p = prepare(
                text,
                &speech_text::prep::Opts {
                    lang,
                    voice: None,
                    engine: "qwen3-tts",
                    entries: &[],
                    normalize: true,
                    normalize_off: &[],
                },
                speech_text::adapter::Adapter::Plain {
                    acute: true,
                    own: &[],
                },
                |s| Ok(s.into()),
            )
            .unwrap();
            let rows = vec![
                (left.into(), 0., 0.25),
                (punc.into(), 0.29, 0.31),
                (right.into(), 0.5, 0.8),
            ];
            let goal = PauseGoal {
                after: left.chars().count() as u32,
                ms: 250,
            };
            assert_eq!(
                apply(&p, std::slice::from_ref(&goal), &mut audio, &rows).unwrap()[0].dry_ms,
                250
            );
            let mut false_punctuation = rows;
            false_punctuation[1].0 = ";".to_owned();
            assert!(apply(&p, &[goal], &mut audio, &false_punctuation).is_err());
        }
    }

    #[test]
    fn staged_flac_native_evidence_uses_original_file_hash_and_sample_count() {
        let (_, audio, _) = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("candidate-12.flac");
        let wav = tmp.path().join("samples.wav");
        crate::audio::wavio::write_mono_f32(&wav, &audio, SR).unwrap();
        crate::audio::media::encode_acting_flac_bounded(
            &wav,
            &path,
            std::time::Duration::from_secs(10),
            || Ok(()),
        )
        .unwrap();
        let take = Take {
            source: "acting_candidate".into(),
            duration: 1.,
            bytes: std::fs::metadata(&path).unwrap().len(),
            ..Default::default()
        };
        let hash = source::hash(&path).unwrap();
        let actual = staged_pause_evidence(&path, &take, audio.len(), &hash, &|| false).unwrap();
        assert_eq!(
            actual.observed([0, 6000], [12000, 19200], [6000, 12000]),
            Some([6000, 12000])
        );
        assert!(staged_pause_evidence(&path, &take, audio.len() - 1, &hash, &|| false).is_err());
        assert!(staged_pause_evidence(&path, &take, audio.len(), "different", &|| false).is_err());
        assert_eq!(
            staged_pause_evidence(&path, &take, audio.len(), &hash, &|| true)
                .err()
                .as_deref(),
            Some(crate::jobs::CANCELLED)
        );
    }

    #[test]
    fn adds_residual_once_and_keeps_original_samples() {
        let (p, mut audio, words) = fixture();
        let goal = PauseGoal { after: 3, ms: 500 };
        let m = apply(&p, &[goal.clone()], &mut audio, &words).unwrap();
        assert_eq!((m[0].dry_ms, m[0].inserted_ms), (250, 250));
        assert_eq!(audio.len(), SR as usize * 5 / 4);
        assert_eq!(
            audio.iter().filter(|&&s| s != 0.).count(),
            SR as usize * 3 / 4
        );
        let moved = vec![("one".into(), 0., 0.25), ("two".into(), 0.75, 1.05)];
        assert_eq!(
            apply(&p, &[goal], &mut audio, &moved).unwrap()[0].inserted_ms,
            0
        );
    }
    #[test]
    fn leaves_within_tolerance_dry_pause_unchanged_without_editing_sound() {
        let (p, mut audio, words) = fixture();
        audio[SR as usize/4..SR as usize/2].fill(0.001); // Quiet vs both flanks but not a digital-zero splice point.
        let original = audio.clone();
        let under = PauseGoal { after: 3, ms: 350 }; // Measured gap 250 ms.
        let exact = apply(&p, &[under], &mut audio, &words).unwrap();
        assert_eq!((exact[0].dry_ms, exact[0].inserted_ms), (250, 0));
        assert_eq!(audio, original);
        let outside = PauseGoal { after: 3, ms: 351 };
        assert!(apply(&p, &[outside], &mut audio, &words).is_err());
        assert_eq!(audio, original);
    }

    #[test]
    fn touching_word_times_are_not_a_natural_gap() {
        let (p, mut audio, mut words) = fixture();
        words[1].1 = words[0].2;
        let before = audio.clone();
        assert!(apply(&p, &[PauseGoal { after: 3, ms: 75 }], &mut audio, &words).is_err());
        assert_eq!(audio, before);
    }

    #[test]
    fn refuses_unquiet_missing_or_overlapping_words_without_editing() {
        let (p, mut audio, words) = fixture();
        audio.fill(0.01);
        let original = audio.clone();
        let mut wrong = words.clone();
        wrong[1].0 = "three".into();
        let mut overlap = words.clone();
        overlap[1].1 = 0.22;
        for check in [wrong, overlap, words] {
            assert!(apply(&p, &[PauseGoal { after: 3, ms: 500 }], &mut audio, &check).is_err());
            assert_eq!(audio, original);
        }
    }
}
