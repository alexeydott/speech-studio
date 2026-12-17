//! Optional, one-boundary audition on the target character's own reading.
//! Does not reuse the same-line receipt, edit speech samples or relax ordinary QC.
use super::*;
use crate::performance::alignment::{Projection, line as align};
use crate::speech::acting::raw_take;
use std::{ops::Range, sync::Arc};

pub(in crate::speech) const FORMAT: &str = "target-quiet-v1";
const MAX_INSERT_MS: u32 = 600;
const MIN_DELTA_MS: u32 = 30;
const MAX_AUDIO_SECONDS: usize = 30;

fn uncertain() -> String {
    fail(Status::Inapplicable, Reason::AmbiguousRange)
}
fn ms(frames: usize, rate: u32) -> u32 {
    (frames as f64 * 1000. / f64::from(rate)).round() as u32
}
pub(in crate::speech) fn eligible_extension(base: u32, target: u32) -> bool {
    (100..=2000).contains(&base)
        && (100..=2000).contains(&target)
        && (MIN_DELTA_MS..=MAX_INSERT_MS).contains(&target.saturating_sub(base))
}

pub(in crate::speech) fn pure_gap(
    samples: &[f32],
    rate: u32,
    neighbors: [[f64; 2]; 2],
) -> Option<Range<usize>> {
    if !(8000..=96000).contains(&rate) || samples.len() > rate as usize * MAX_AUDIO_SECONDS {
        return None;
    }
    let [[a, b], [c, z]] = neighbors;
    if ![a, b, c, z].into_iter().all(f64::is_finite)
        || !(0. <= a && a < b && b < c && c < z)
        || z > samples.len() as f64 / f64::from(rate)
    {
        return None;
    }
    let at = |t: f64| (t * f64::from(rate)).round() as usize;
    let gap = at(b)..at(c);
    let len = gap.len();
    if len < (rate as usize * 60).div_ceil(1000) || len > rate as usize * 2 {
        return None;
    }
    let audible = |word: &[f32]| word.iter().any(|x| x.is_finite() && x.abs() > 0.005);
    if !audible(samples.get(at(a)..gap.start)?)
        || !audible(samples.get(gap.end..at(z))?)
        || !samples
            .get(gap.clone())?
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 0.0001)
    {
        return None;
    }
    Some(gap)
}

#[derive(Clone)]
pub(in crate::speech) struct Goal {
    pub project: String,
    pub block: String,
    pub revision: u64,
    pub style: String,
    pub voice: String,
    pub lang: String,
    pub take: u32,
    pub audio: String,
    pub projection: Arc<Projection>,
    pub after: u32,
    pub base_ms: u32,
    pub target_ms: u32,
}

pub(in crate::speech) fn attach(d: &mut Prepared, goal: Goal) -> Result<(), String> {
    let s = &d.plan.snapshot;
    if d.variant != "style"
        || d.line.is_some()
        || d.neutral.is_some()
        || d.plan.route != Route::TtsStyle
        || d.plan.engine != "supertonic"
        || d.plan.voice_kind != VoiceKind::Preset
        || d.plan.voice_id != goal.voice
        || s.project_id != goal.project
        || s.block_id != goal.block
        || s.revision != goal.revision
        || s.transition.mode != LinkMode::Off
        || s.transition.source != Source::Library
        || s.language_plan.speech_lang.effective != goal.lang
        || goal.lang.split('-').next() != Some("ru")
        || s.language_plan.speech_lang.engine_code.as_deref() != Some("ru")
        || !s.language_plan.segments.is_empty()
        || d.plan.provenance.get("axis:pace_ratio").map(String::as_str) != Some("native")
        || d.binding.mode != Mode::Explicit
        || d.binding.style_rev.as_ref() != Some(&goal.style)
        || d.binding.intensity.unwrap_or(1.) != 1.
        || d.binding
            .intent
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
        || d.binding.focus.as_ref().is_some_and(|s| !s.is_empty())
        || d.binding.axes.as_ref().is_some_and(|a| !a.is_empty())
        || !d.binding.pauses.as_deref().is_some_and(|ps| {
            ps.len() == 1 && ps[0].after == goal.after && ps[0].ms == goal.target_ms
        })
        || d.text != goal.projection.engine
        || !eligible_extension(goal.base_ms, goal.target_ms)
    {
        return Err(unsupported());
    }
    d.input_key = key(&(&d.input_key, FORMAT, goal.after, goal.target_ms))?;
    d.target_key = key(&(
        &d.target_key,
        FORMAT,
        &goal.style,
        goal.base_ms,
        &goal.audio,
    ))?;
    d.plan
        .provenance
        .insert("input_key".into(), d.input_key.clone());
    d.plan
        .provenance
        .insert("target_key".into(), d.target_key.clone());
    d.plan.provenance.insert(
        "style_quiet_baseline".into(),
        key(&(FORMAT, goal.take, &goal.audio))?,
    );
    // This is permission to try, not a statement that any sound was changed.
    d.plan
        .provenance
        .insert("style_quiet_request".into(), FORMAT.into());
    d.rhythm = Some(goal);
    Ok(())
}

pub(super) fn recheck(
    p: &SpeechPaths,
    d: &Prepared,
    project: &SpeechProject,
) -> Result<(), String> {
    let Some(want) = d.plan.provenance.get("style_quiet_baseline") else {
        return Ok(());
    };
    if d.plan
        .provenance
        .get("style_quiet_request")
        .map(String::as_str)
        != Some(FORMAT)
    {
        return Err(stale());
    }
    let b = block(project, &d.plan.snapshot.block_id)?;
    let take = b
        .active
        .and_then(|n| b.takes.iter().find(|t| t.n == n))
        .filter(|t| raw_take::timing_candidate(t))
        .ok_or_else(stale)?;
    let hash = raw_take::hash_kept_take_source_until(
        p,
        &d.plan.snapshot.project_id,
        take,
        8 * 1024 * 1024,
        &|| d.live().is_err(),
    )?;
    if want != &key(&(FORMAT, take.n, hash))? {
        return Err(stale());
    }
    Ok(())
}

pub(super) struct Change {
    gap: Range<usize>,
    inserted: Range<usize>,
    dry_ms: u32,
}

impl Change {
    /// Check the actual lossless readbacks, including everything after the
    /// insertion (not just the ASR words or a checksum of the final file).
    pub(super) fn verify_untouched_speech(
        &self,
        dry: &[f32],
        final_pcm: &[f32],
    ) -> Result<(), String> {
        if self.inserted.start > dry.len()
            || self.inserted.is_empty()
            || dry.len().checked_add(self.inserted.len()) != Some(final_pcm.len())
            || dry.get(..self.inserted.start) != final_pcm.get(..self.inserted.start)
            || dry.get(self.inserted.start..) != final_pcm.get(self.inserted.end..)
            || !final_pcm
                .get(self.inserted.clone())
                .is_some_and(|s| s.iter().all(|&x| x == 0.))
        {
            return Err(uncertain());
        }
        Ok(())
    }
}

impl Goal {
    fn gap(
        &self,
        samples: &[f32],
        check: &crate::audio::qc::Check,
    ) -> Result<Range<usize>, String> {
        if samples.is_empty()
            || samples.len() > SR as usize * MAX_AUDIO_SECONDS
            || !check.ok()
            || !check.text_checked
            || check.timed.is_empty()
            || samples
                .iter()
                .any(|&x| !x.is_finite() || crate::performance::features::native_sample_clipped(x))
        {
            return Err(uncertain());
        }
        let span = Some([0., samples.len() as f64 / f64::from(SR)]);
        let matches =
            align::compare(&self.projection, &check.timed, span, span).map_err(|_| uncertain())?;
        if !matches.exact() || self.projection.pause(self.after).is_err() {
            return Err(uncertain());
        }
        pure_gap(
            samples,
            SR,
            matches
                .observe_punctuation_words(self.after)
                .ok_or_else(uncertain)?,
        )
        .ok_or_else(uncertain)
    }

    pub(super) fn extend(
        &self,
        samples: &mut Vec<f32>,
        check: &crate::audio::qc::Check,
    ) -> Result<Change, String> {
        let gap = self.gap(samples, check)?;
        let dry_ms = ms(gap.len(), SR);
        let target = (self.target_ms as usize * SR as usize + 500) / 1000;
        let count = target.checked_sub(gap.len()).ok_or_else(uncertain)?;
        if !eligible_extension(dry_ms, self.target_ms)
            || gap.len() * 1000 < 100 * SR as usize
            || count * 1000 < MIN_DELTA_MS as usize * SR as usize
            || count * 1000 > MAX_INSERT_MS as usize * SR as usize
            || samples.len() + count > SR as usize * MAX_AUDIO_SECONDS
        {
            return Err(uncertain());
        }
        let at = gap.start + gap.len() / 2;
        samples.splice(at..at, std::iter::repeat_n(0., count));
        Ok(Change {
            gap,
            inserted: at..at + count,
            dry_ms,
        })
    }

    pub(super) fn verify_final(
        &self,
        pcm: &[f32],
        check: &crate::audio::qc::Check,
        edit: &Change,
    ) -> Result<String, String> {
        let final_gap = self.gap(pcm, check)?;
        let count = edit.inserted.len();
        let final_ms = ms(final_gap.len(), SR);
        // Only a small disagreement on the same target words is admissible.
        // Even at the tolerance boundary there must be a measured increase.
        let tolerance = SR as usize / 50;
        if final_gap.start.abs_diff(edit.gap.start) > tolerance
            || final_gap.end.abs_diff(edit.gap.end + count) > tolerance
            || final_gap.start > edit.inserted.start
            || final_gap.end < edit.inserted.end
            || final_ms.abs_diff(self.target_ms) > 20
            || final_ms <= edit.dry_ms
            || !pcm
                .get(edit.inserted.clone())
                .is_some_and(|s| s.iter().all(|&x| x == 0.))
        {
            return Err(uncertain());
        }
        Ok(serde_json::json!({"format":FORMAT,"status":"applied","after":self.after,
            "baselineQuietMs":self.base_ms,"requestedQuietMs":self.target_ms,"dryQuietMs":edit.dry_ms,
            "insertedFrames":count,"finalQuietMs":final_ms,"sampleRate":SR}).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::qc::Check;
    fn reading() -> Goal {
        let text = "До, потом.";
        let opts = speech_text::prep::Opts {
            lang: "ru",
            voice: None,
            engine: "supertonic",
            entries: &[],
            normalize: true,
            normalize_off: &[],
        };
        Goal {
            project: "p".into(),
            block: "b".into(),
            revision: 1,
            style: "s@1".into(),
            voice: "F1".into(),
            lang: "ru".into(),
            take: 1,
            audio: "a".into(),
            projection: Arc::new(Projection::from_prepared(text, &opts, text, text).unwrap()),
            after: 2,
            base_ms: 150,
            target_ms: 350,
        }
    }
    fn dry() -> Vec<f32> {
        let mut pcm = vec![0.12; SR as usize];
        pcm[(SR / 4) as usize..(SR * 2 / 5) as usize].fill(0.);
        pcm
    }
    fn heard(offset: f64) -> Check {
        Check {
            text_checked: true,
            passed: true,
            timed: vec![
                ("До".into(), 0.05, 0.25),
                ("потом".into(), 0.40 + offset, 0.75 + offset),
            ],
            ..Default::default()
        }
    }
    #[test]
    fn target_quiet_inserts_only_zeros_and_proves_the_same_two_words_on_readback() {
        let g = reading();
        let original = dry();
        let mut copy = original.clone();
        let change = g.extend(&mut copy, &heard(0.)).unwrap();
        change.verify_untouched_speech(&original, &copy).unwrap();
        let mut altered = copy.clone();
        *altered.last_mut().unwrap() += 0.001;
        assert!(change.verify_untouched_speech(&original, &altered).is_err());
        assert_eq!(change.inserted.len(), (SR / 5) as usize);
        assert_eq!(
            &copy[..change.inserted.start],
            &original[..change.inserted.start]
        );
        assert_eq!(
            &copy[change.inserted.end..],
            &original[change.inserted.start..]
        );
        let verdict = g.verify_final(&copy, &heard(0.20), &change).unwrap();
        let receipt: serde_json::Value = serde_json::from_str(&verdict).unwrap();
        assert_eq!(receipt["format"], FORMAT);
        assert_eq!(receipt["dryQuietMs"], 150);
        assert_eq!(receipt["finalQuietMs"], 350);
        assert!(g.verify_final(&copy, &heard(0.), &change).is_err());
        copy[change.inserted.start + 10] = 0.01;
        assert!(g.verify_final(&copy, &heard(0.20), &change).is_err());
    }
    #[test]
    fn target_quiet_never_edits_breath_clipping_touching_words_or_a_missing_delta() {
        let g = reading();
        let mut pcm = dry();
        let mid = (SR / 3) as usize;
        pcm[mid] = 0.003;
        let original = pcm.clone();
        assert!(g.extend(&mut pcm, &heard(0.)).is_err());
        assert_eq!(pcm, original);
        let mut pcm = dry();
        pcm[0] = 1.;
        assert!(g.extend(&mut pcm, &heard(0.)).is_err());
        for times in [
            vec![("До".into(), 0.05, 0.25), ("потом".into(), 0.25, 0.75)],
            vec![("Нет".into(), 0.05, 0.25), ("потом".into(), 0.4, 0.75)],
            vec![
                ("До".into(), 0.05, 0.25),
                (",".into(), 0.28, 0.33),
                ("потом".into(), 0.4, 0.75),
            ],
        ] {
            let mut check = heard(0.);
            check.timed = times;
            assert!(g.extend(&mut dry(), &check).is_err());
        }
        let mut g = g;
        g.target_ms = 140;
        assert!(g.extend(&mut dry(), &heard(0.)).is_err());
        g.target_ms = 160;
        assert!(g.extend(&mut dry(), &heard(0.)).is_err());
    }
}
