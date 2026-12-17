//! Local observations only. Absolute Hz, audio, lexical content and identity never enter style features.
//! All sample intervals are half-open and relative to the supplied cut at 16 kHz, not native WAV offsets.
use super::types::{Feature, Origin};
use crate::audio::flags;
use std::collections::BTreeMap;
use std::ops::Range;

pub const VERSION: &str = "acting-yin-16k-v1";
pub const RATE: usize = 16_000;
const STEP: usize = RATE / 100;
const WINDOW: usize = 4 * STEP;
const MAX_LAG: usize = RATE.div_ceil(65);
const MIN_LAG: usize = RATE / 500;
const NEEDED: usize = WINDOW + MAX_LAG + 1;
const YIN_THRESHOLD: f64 = 0.15;
// Pilot eligibility, not calibrated likelihoods. Bump VERSION for changes to thresholds or units.
const MIN_FRAMES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    InvalidInput,
    Cancelled,
    TooLong,
    Silence,
    Clipped,
    Boundary,
    Aperiodic,
    Insufficient,
    Unverified,
    Incompatible,
    LexicalTone,
    Excluded,
}

/// Match the acoustic mask's clipping boundary, before resampling or channel averaging.
pub(crate) fn native_sample_clipped(sample: f32) -> bool {
    sample.abs() >= 0.999
}

/// A resampler can turn clipped high-frequency input into apparent silence.
/// Reject untrustworthy native evidence without changing the analyzed waveform.
pub(crate) fn admit_native_pcm(pcm: &[f32], cancelled: &impl Fn() -> bool) -> Result<(), Missing> {
    if cancelled() {
        return Err(Missing::Cancelled);
    }
    if pcm.is_empty() {
        return Err(Missing::InvalidInput);
    }
    for chunk in pcm.chunks(4096) {
        if cancelled() {
            return Err(Missing::Cancelled);
        }
        if chunk.iter().any(|s| !s.is_finite()) {
            return Err(Missing::InvalidInput);
        }
        if chunk.iter().copied().any(native_sample_clipped) {
            return Err(Missing::Clipped);
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Period {
    pub hz: f64,
    pub confidence: f64,
    pub semitones: Option<f64>,
}

#[derive(Debug)]
pub struct Frame {
    pub samples: Range<usize>,
    pub relative_db: Result<f64, Missing>,
    pub pitch: Result<Period, Missing>,
}

#[derive(Debug)]
pub struct Melody {
    pub median_hz: f64,
    pub span_st: f64,
    pub final_st_per_s: Option<f64>,
    /// Share of clean, active hops with a reliable estimate, including boundary misses.
    pub coverage: f64,
    pub confidence: f64,
}

#[derive(Debug)]
pub struct Analysis {
    pub frames: Vec<Frame>,
    pub melody: Result<Melody, Missing>,
    pub contrast_db: Result<f64, Missing>,
    pub active_samples: usize,
    pub samples: usize,
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let index = q * (sorted.len() - 1) as f64;
    let lo = index.floor() as usize;
    sorted[lo] * (1. - index.fract()) + sorted[index.ceil() as usize] * index.fract()
}

fn yin(x: &[f32]) -> Result<Period, Missing> {
    let mut cmnd = [1.0; MAX_LAG + 2];
    let mut sum = 0.;
    for lag in 1..=MAX_LAG + 1 {
        let d = x[..WINDOW]
            .iter()
            .zip(&x[lag..])
            .map(|(&a, &b)| (a as f64 - b as f64).powi(2))
            .sum::<f64>();
        sum += d;
        if sum == 0. {
            return Err(Missing::Aperiodic);
        }
        cmnd[lag] = lag as f64 * d / sum;
        let t = lag - 1;
        if t < 2 {
            continue;
        }
        let (a, b, c) = (cmnd[t - 1], cmnd[t], cmnd[t + 1]);
        if b < YIN_THRESHOLD && b < a && b <= c {
            // A higher fundamental is not evidence for its subharmonic in the supported band.
            if t < MIN_LAG {
                return Err(Missing::Aperiodic);
            }
            let period = t as f64 + 0.5 * (a - c) / (a + c - 2. * b);
            let hz = RATE as f64 / period;
            if !(64.99..=500.5).contains(&hz) {
                return Err(Missing::Aperiodic);
            }
            return Ok(Period {
                hz,
                confidence: 1. - b,
                semitones: None,
            });
        }
    }
    Err(Missing::Aperiodic)
}

fn melody(frames: &mut [Frame], active: usize) -> Result<Melody, Missing> {
    let mut hz = frames.iter().filter_map(|f| Some(f.pitch.as_ref().ok()?.hz)).collect::<Vec<_>>();
    if hz.len() < MIN_FRAMES {
        return Err(
            if hz.is_empty() && frames.iter().any(|f| matches!(f.pitch, Err(Missing::Aperiodic))) {
                Missing::Aperiodic
            } else {
                Missing::Insufficient
            },
        );
    }
    hz.sort_by(f64::total_cmp);
    let median_hz = quantile(&hz, 0.5);
    let span_st = 12. * (quantile(&hz, 0.9) / quantile(&hz, 0.1)).log2();
    let mut quality = 0.;
    for p in frames.iter_mut().filter_map(|f| f.pitch.as_mut().ok()) {
        p.semitones = Some(12. * (p.hz / median_hz).log2());
        quality += p.confidence;
    }
    // Fit only the last contiguous voiced segment (up to 200 ms); never bridge a pause.
    let tail = frames
        .iter()
        .rev()
        .skip_while(|f| f.pitch.is_err())
        .map_while(|f| f.pitch.as_ref().ok()?.semitones)
        .take(20)
        .collect::<Vec<_>>();
    let final_st_per_s = (tail.len() >= MIN_FRAMES).then(|| {
        let mid = (tail.len() - 1) as f64 / 2.;
        let (xy, xx) = tail.iter().enumerate().fold((0., 0.), |(xy, xx), (i, y)| {
            let x = (mid - i as f64) * STEP as f64 / RATE as f64;
            (xy + x * y, xx + x * x)
        });
        xy / xx
    });
    Ok(Melody {
        median_hz,
        span_st,
        final_st_per_s,
        coverage: hz.len() as f64 / active as f64,
        confidence: quality / active as f64,
    })
}

/// A04 already trims and band-limits to 16 kHz. Pass RATE for its analysis buffer and never
/// apply native AudioSlice.from twice. To map an absolute native interval use native_interval.
pub fn analyze(pcm: &[f32], sample_rate: u32) -> Result<Analysis, Missing> {
    analyze_until(pcm, sample_rate, || false)
}

/// Match A04's 120 s admission at every sample rate. Never silently truncate.
/// O(100 hops per second), <= 248 x 640 differences/hop; check cancellation between hops.
pub fn analyze_until(pcm: &[f32], sample_rate: u32, cancelled: impl Fn() -> bool) -> Result<Analysis, Missing> {
    analyze_observation(pcm, sample_rate, cancelled, true)
}

/// Reuse precisely the same acoustic mask without extracting F0.
pub fn analyze_rhythm(pcm: &[f32], sample_rate: u32) -> Result<Analysis, Missing> {
    analyze_rhythm_until(pcm, sample_rate, || false)
}

pub(super) fn analyze_rhythm_until(
    pcm: &[f32], sample_rate: u32, cancelled: impl Fn() -> bool,
) -> Result<Analysis, Missing> {
    analyze_observation(pcm, sample_rate, cancelled, false)
}

fn analyze_observation(pcm: &[f32], sample_rate: u32, cancelled: impl Fn() -> bool, pitch: bool) -> Result<Analysis, Missing> {
    if cancelled() {
        return Err(Missing::Cancelled);
    }
    if pcm.is_empty() || !(8000..=96000).contains(&sample_rate) {
        return Err(Missing::InvalidInput);
    }
    if pcm.len() > 120 * sample_rate as usize {
        return Err(Missing::TooLong);
    }
    if !pcm.iter().all(|s| s.is_finite()) {
        return Err(Missing::InvalidInput);
    }
    let converted;
    let x = if sample_rate as usize == RATE {
        pcm
    } else {
        converted = audio_post::resample::mono(pcm, sample_rate, RATE as u32).map_err(|_| Missing::InvalidInput)?;
        &converted
    };
    if x.is_empty() || x.iter().any(|v| !v.is_finite()) {
        return Err(Missing::InvalidInput);
    }
    // Same 10 ms peak -35 dB mask and clipping threshold as audio::flags::measure.
    let rms = x
        .chunks(STEP)
        .map(|c| (c.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / c.len() as f64).sqrt())
        .collect::<Vec<_>>();
    let threshold = rms.iter().copied().fold(0., f64::max) * 10f64.powf(-35. / 20.);
    let mut levels = Vec::new();
    let mut frames = Vec::with_capacity(rms.len());
    let mut active_samples = 0;
    for (i, (&amplitude, chunk)) in rms.iter().zip(x.chunks(STEP)).enumerate() {
        let start = i * STEP;
        let relative_db = if chunk.iter().copied().any(native_sample_clipped) {
            Err(Missing::Clipped)
        } else if amplitude <= 1e-6 || amplitude < threshold {
            Err(Missing::Silence)
        } else if chunk.len() != STEP {
            Err(Missing::Boundary)
        } else {
            active_samples += chunk.len();
            let db = 20. * amplitude.log10();
            levels.push(db);
            Ok(db)
        };
        frames.push(Frame {
            samples: start..start + chunk.len(),
            relative_db,
            pitch: Err(Missing::Boundary),
        });
    }
    let active = levels.len();
    let unavailable = if frames.iter().any(|f| f.relative_db == Err(Missing::Clipped)) {
        Missing::Clipped
    } else if frames.iter().all(|f| f.relative_db == Err(Missing::Silence)) {
        Missing::Silence
    } else {
        Missing::Insufficient
    };
    levels.sort_by(f64::total_cmp);
    let contrast_db = if active >= MIN_FRAMES {
        Ok(quantile(&levels, 0.9) - quantile(&levels, 0.1))
    } else {
        Err(unavailable)
    };
    let center = (active >= MIN_FRAMES).then(|| quantile(&levels, 0.5));
    for i in 0..frames.len() {
        if cancelled() {
            return Err(Missing::Cancelled);
        }
        let start = frames[i].samples.start;
        frames[i].pitch = if let Err(reason) = frames[i].relative_db {
            Err(reason)
        } else if !pitch {
            Err(Missing::Excluded)
        } else if let Some(window) = x.get(start..start + NEEDED) {
            // Last partial hop can still supply a full YIN window. Never pad or interpolate through silence.
            let blocked = frames[i..i + NEEDED.div_ceil(STEP)]
                .iter()
                .any(|f| matches!(f.relative_db, Err(Missing::Silence | Missing::Clipped)));
            if blocked { Err(Missing::Boundary) } else { yin(window) }
        } else {
            Err(Missing::Boundary)
        };
        if let (Ok(db), Some(c)) = (&mut frames[i].relative_db, center) {
            *db -= c;
        }
    }
    let melody = if !pitch {
        Err(Missing::Excluded)
    } else if active < MIN_FRAMES {
        Err(unavailable)
    } else {
        melody(&mut frames, active)
    };
    if center.is_none() {
        for f in &mut frames {
            if f.relative_db.is_ok() {
                f.relative_db = Err(Missing::Insufficient);
            }
        }
    }
    Ok(Analysis {
        frames,
        melody,
        contrast_db,
        active_samples,
        samples: x.len(),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum GapKind {
    Edge,
    Unconfirmed,
    Inserted,
    /// Index of the preceding confirmed unit, not a text offset.
    Between(usize),
}
#[derive(Debug)]
pub struct Gap {
    pub samples: Range<usize>,
    pub kind: GapKind,
}

fn ordered(ranges: &[Range<usize>], end: usize) -> bool {
    ranges.iter().all(|r| r.start < r.end && r.end <= end) && ranges.windows(2).all(|p| p[0].end <= p[1].start)
}

impl Analysis {
    /// Convert once from a native, absolute half-open interval. Use the same floor for
    /// shared boundaries, and the actual (possibly rounded up) buffer end for the right edge.
    pub fn native_interval(&self, cut: Range<u32>, rate: u32, interval: Range<u32>) -> Result<Range<usize>, Missing> {
        if !(8000..=96000).contains(&rate) || interval.start < cut.start || interval.end > cut.end || interval.is_empty() {
            return Err(Missing::InvalidInput);
        }
        let convert = |pos: u32| (pos - cut.start) as u64 * RATE as u64 / rate as u64;
        if convert(cut.end).abs_diff(self.samples as u64) > 1 {
            return Err(Missing::Incompatible);
        }
        let start = convert(interval.start) as usize;
        let end = if interval.end == cut.end {
            self.samples
        } else {
            convert(interval.end) as usize
        };
        if start >= end || end > self.samples {
            return Err(Missing::Boundary);
        }
        Ok(start..end)
    }

    /// Quiet intervals are evidence, not ASR or breath labels. No timing transfer without verified boundaries.
    pub fn gaps(&self, confirmed: &[Range<usize>], inserted: &[Range<usize>]) -> Result<Vec<Gap>, Missing> {
        if !ordered(confirmed, self.samples) || !ordered(inserted, self.samples) {
            return Err(Missing::InvalidInput);
        }
        let mut gaps = Vec::new();
        let mut i = 0;
        while i < self.frames.len() {
            let start = self.frames[i].samples.start;
            if self.frames[i].relative_db != Err(Missing::Silence) {
                i += 1;
                continue;
            }
            while i < self.frames.len() && self.frames[i].relative_db == Err(Missing::Silence) {
                i += 1;
            }
            let end = self.frames[i - 1].samples.end;
            let kind = if inserted.iter().any(|r| r.start < end && r.end > start) {
                GapKind::Inserted
            } else if start == 0 || end == self.samples {
                GapKind::Edge
            } else if let Some(k) = confirmed.windows(2).position(|pair| pair[0].end <= start && pair[1].start >= end) {
                GapKind::Between(k)
            } else {
                GapKind::Unconfirmed
            };
            gaps.push(Gap { samples: start..end, kind });
        }
        Ok(gaps)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    ReadingPerSecondV1,
    VerifiedSyllablesPerSecondV1,
    K8WordsPerMinuteV1,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    Full,
    Active,
    K8Excluding250ms,
}

#[derive(Debug, Clone, Copy)]
pub struct Pace<'a> {
    pub unit: Unit,
    pub basis: Basis,
    pub language: &'a str,
    /// Immutable counting rule ID, including tokenizer/annotation revision.
    pub rules: &'a str,
    pub value: f64,
}

/// Input is verified unit alignment, not an estimate from characters. Non-silent time is a proxy;
/// never count acoustic activity alone as proof of reading.
pub fn measured_pace<'a>(
    analysis: &Analysis,
    units: &[Range<usize>],
    unit: Unit,
    language: &'a str,
    rules: &'a str,
) -> Result<[Pace<'a>; 2], Missing> {
    if unit == Unit::K8WordsPerMinuteV1
        || language.trim().is_empty()
        || rules.trim().is_empty()
        || units.len() < 2
        || !ordered(units, analysis.samples)
        || analysis.contrast_db.is_err()
        || analysis.frames.iter().any(|f| f.relative_db == Err(Missing::Clipped))
        || units.iter().any(|r| {
            !analysis.frames[r.start / STEP..r.end.div_ceil(STEP)]
                .iter()
                .any(|f| f.relative_db.is_ok())
        })
    {
        return Err(Missing::Unverified);
    }
    let pace = |basis, samples: usize| Pace {
        unit,
        basis,
        language,
        rules,
        value: units.len() as f64 * RATE as f64 / samples as f64,
    };
    Ok([pace(Basis::Full, analysis.samples), pace(Basis::Active, analysis.active_samples)])
}

/// Classes supplied by a confirmed reading, never inferred from quiet audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseClass {
    BetweenWords,
    Clause,
    Sentence,
}

/// Normalized aggregate only. Never expose source positions or one duration per anchor.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseDistribution {
    pub observed_boundaries: usize,
    pub with_acoustic_quiet: usize,
    pub median_quiet_fraction: f64,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossTextRhythm {
    pub full_pace_ratio: f64,
    pub active_pace_ratio: f64,
    pub pause_classes: BTreeMap<PauseClass, PauseDistribution>,
    /// Both recordings independently had nonzero evidence in this class.
    /// Out-of-range projections are omitted, never silently clamped.
    pub pause_ratios: BTreeMap<PauseClass, f64>,
}

pub const RELATIVE_RHYTHM_V1: &str = "acting-relative-rhythm-v1";
pub const RELATIVE_RHYTHM_V2: &str = "acting-relative-rhythm-v2";
pub fn relative_rhythm_version(version: &str) -> bool {
    matches!(version, RELATIVE_RHYTHM_V1 | RELATIVE_RHYTHM_V2)
}

/// A single reviewed rhythm observation. No audio, F0, timing coordinates or text.
pub struct ReviewedRhythm {
    rates: [f64; 2],
    pub pause_classes: BTreeMap<PauseClass, PauseDistribution>,
}

pub fn reviewed_rhythm(a: &Analysis, units: &[Range<usize>], classes: &[PauseClass], language: &str) -> Result<ReviewedRhythm, Missing> {
    if units.len().checked_sub(1) != Some(classes.len()) {
        return Err(Missing::Incompatible);
    }
    let pace = measured_pace(a, units, Unit::ReadingPerSecondV1, language, "same-reading-group-v1")?;
    let mut quiet = vec![0usize; classes.len()];
    for gap in a.gaps(units, &[])? {
        if let GapKind::Between(i) = gap.kind {
            quiet[i] += gap.samples.len();
        }
    }
    let mut counts: BTreeMap<PauseClass, Vec<f64>> = BTreeMap::new();
    for (class, samples) in classes.iter().zip(quiet) {
        counts.entry(*class).or_default().push(samples as f64 / a.active_samples as f64);
    }
    let pause_classes = counts.into_iter().map(|(class, mut ratios)| {
        ratios.sort_by(f64::total_cmp);
        (class, PauseDistribution {
            observed_boundaries: ratios.len(),
            with_acoustic_quiet: ratios.iter().filter(|&&fraction| fraction > 0.).count(),
            median_quiet_fraction: quantile(&ratios, 0.5),
        })
    }).collect();
    Ok(ReviewedRhythm { rates: [pace[0].value, pace[1].value], pause_classes })
}

impl ReviewedRhythm {
    /// Caller must prove both observations used the same authorized speaker,
    /// lexical grouping, language and counting rules.
    pub fn relative_to(self, neutral: &Self) -> Result<CrossTextRhythm, Missing> {
        let [full, active] = std::array::from_fn(|i| self.rates[i] / neutral.rates[i]);
        if [full, active].iter().any(|r| !r.is_finite() || *r <= 0.) {
            return Err(Missing::Incompatible);
        }
        let pause_ratios = self.pause_classes.iter().filter_map(|(class, demo)| {
            let base = neutral.pause_classes.get(class)?;
            // A class with missing or mixed observations is still useful to a
            // listener; its median is not a supported control for another text.
            if demo.observed_boundaries == 0 || demo.observed_boundaries!=base.observed_boundaries
                || demo.with_acoustic_quiet!=demo.observed_boundaries
                || base.with_acoustic_quiet!=base.observed_boundaries
                || demo.median_quiet_fraction <= 0. || base.median_quiet_fraction <= 0.
            {
                return None;
            }
            // A quiet fraction is per active speaking second. The two reviewed
            // readings have the same units, so demo/base active pace is the
            // inverse ratio of their active times. Cancel it before scaling the
            // target's own quiet in milliseconds; tempo is handled separately.
            let factor = demo.median_quiet_fraction / base.median_quiet_fraction / active;
            (0.5..=2.).contains(&factor).then_some((*class, factor))
        }).collect();
        Ok(CrossTextRhythm {
            full_pace_ratio: full,
            active_pace_ratio: active,
            pause_classes: self.pause_classes,
            pause_ratios,
        })
    }
}
/// Exact outputs from jobs::voice_norm. Its QC syllables may be heuristic and its pace may fall
/// back to the entire project. Keep this out of calibrated Pace, even when voice LUFS is available.
#[derive(Debug)]
pub struct QcPrior {
    pub voice_or_project_seconds_per_syllable: Option<f64>,
    pub voice_lufs: Option<f64>,
}

impl From<flags::Norm> for QcPrior {
    fn from(norm: flags::Norm) -> Self {
        Self {
            voice_or_project_seconds_per_syllable: norm.secs_per_syllable.filter(|s| s.is_finite() && *s > 0.),
            voice_lufs: norm.lufs.filter(|l| l.is_finite()),
        }
    }
}

/// Only pass director_review::tempo output for confirmed words. Never pass alignment.rate/matched_rate.
pub fn k8<'a>(rates: (Option<f64>, Option<f64>), language: &'a str, rules: &'a str, verified: bool) -> [Option<Pace<'a>>; 2] {
    let pace = |basis, rate: Option<f64>| {
        rate.filter(|r| verified && !language.trim().is_empty() && !rules.trim().is_empty() && r.is_finite() && *r > 0.)
            .map(|value| Pace {
                unit: Unit::K8WordsPerMinuteV1,
                basis,
                language,
                rules,
                value,
            })
    };
    [pace(Basis::Full, rates.0), pace(Basis::K8Excluding250ms, rates.1)]
}

/// Measurement target, not a playback speed or an adapter instruction.
pub fn pace_target(demo: Pace<'_>, neutral: Pace<'_>, target: Pace<'_>, strength: f64) -> Result<f64, Missing> {
    if !(0.0..=1.0).contains(&strength)
        || [demo, neutral, target].iter().any(|p| {
            p.language.trim().is_empty()
                || p.rules.trim().is_empty()
                || p.value <= 0.
                || !p.value.is_finite()
                || p.unit != demo.unit
                || p.basis != demo.basis
                || p.language != demo.language
                || p.rules != demo.rules
        })
    {
        return Err(Missing::Incompatible);
    }
    let value = target.value * (demo.value / neutral.value).powf(strength);
    if value.is_finite() && value > 0. {
        Ok(value)
    } else {
        Err(Missing::Incompatible)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    NonTonal,
    /// Unknown, mixed, or lexical tone without verified separation.
    Review,
    /// Caller verified the same reading, neutral demonstrator, unit and voiced alignment.
    MatchedNeutral,
}

/// Local relative contour for line only. A pitch observation alone is never semantic focus.
pub fn line_pitch(frame: &Frame, tone: Tone, neutral: Option<&Frame>) -> Result<f64, Missing> {
    let st = |f: &Frame| f.pitch.as_ref().map_err(|e| *e)?.semitones.ok_or(Missing::Insufficient);
    match tone {
        Tone::Review => Err(Missing::LexicalTone),
        Tone::NonTonal => st(frame),
        Tone::MatchedNeutral => Ok(st(frame)? - st(neutral.ok_or(Missing::LexicalTone)?)?),
    }
}

/// Non-lexical measurement goal only, never an audio effect or a cloning reference.
/// Caller must supply the target character's calibrated range for the same language/profile.
/// A tonal line must use line_pitch instead; a neutral alone doesn't separate lexical tone.
pub fn pitch_target(demo_hz: f64, neutral_hz: f64, target_hz: f64, bounds_hz: [f64; 2], strength: f64, tone: Tone) -> Result<f64, Missing> {
    if tone != Tone::NonTonal {
        return Err(Missing::LexicalTone);
    }
    let [low, high] = bounds_hz;
    if !(0.0..=1.0).contains(&strength)
        || !(low..=high).contains(&target_hz)
        || ![demo_hz, neutral_hz, target_hz, low, high].iter().all(|v| v.is_finite() && *v > 0.)
    {
        return Err(Missing::Incompatible);
    }
    let goal = target_hz * (demo_hz / neutral_hz).powf(strength);
    if !goal.is_finite() || goal <= 0. {
        return Err(Missing::Incompatible);
    }
    Ok(goal.clamp(low, high))
}

#[derive(Debug)]
pub struct StyleReport {
    pub version: &'static str,
    pub tone: Tone,
    /// Recorded even if a user exclusion or a tone policy masks the pitch axis.
    pub pitch_missing: Option<Missing>,
    pub features: BTreeMap<String, Feature>,
    pub unavailable: BTreeMap<String, Missing>,
}

/// A cross-text preview, not a render target. Acoustic quiet measures cannot
/// certify which pauses are spoken, edited, or syntax-related.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RhythmPreview {
    pub inner_quiet_fraction: f64,
    pub quiet_runs: usize,
}

impl Analysis {
    pub fn rhythm_preview(&self) -> Result<RhythmPreview, Missing> {
        if self.frames.iter().any(|f| f.relative_db == Err(Missing::Clipped)) {
            return Err(Missing::Clipped);
        }
        let first = self.frames.iter().find(|f| f.relative_db.is_ok()).ok_or(Missing::Silence)?;
        let last = self.frames.iter().rfind(|f| f.relative_db.is_ok()).ok_or(Missing::Silence)?;
        let voiced_span = last.samples.end - first.samples.start;
        let mut quiet_samples = 0;
        let mut quiet_runs = 0;
        for gap in self.gaps(&[], &[])? {
            if gap.kind == GapKind::Unconfirmed
                && first.samples.end <= gap.samples.start
                && gap.samples.end <= last.samples.start
            {
                quiet_samples += gap.samples.len();
                quiet_runs += 1;
            }
        }
        Ok(RhythmPreview { inner_quiet_fraction: quiet_samples as f64 / voiced_span as f64, quiet_runs })
    }

    /// Safe for another text. No absolute F0, local contours, demonstrator words or source audio.
    /// observation_id is the immutable sample handle. Missing/excluded axes remain in the report.
    pub fn style(&self, observation_id: &str, tone: Tone, include_pitch: bool) -> Result<StyleReport, Missing> {
        if observation_id.trim().is_empty() {
            return Err(Missing::InvalidInput);
        }
        let mut report = StyleReport {
            version: VERSION,
            tone,
            pitch_missing: self.melody.as_ref().err().copied(),
            features: BTreeMap::new(),
            unavailable: BTreeMap::new(),
        };
        let mut add = |axis: &str, result: Result<(f64, f64), Missing>| match result {
            Ok((value, confidence)) => {
                report.features.insert(
                    axis.into(),
                    Feature {
                        low: value,
                        high: value,
                        confidence,
                        origin: Origin::Measured,
                        observations: vec![observation_id.into()],
                    },
                );
            }
            Err(e) => {
                report.unavailable.insert(axis.into(), e);
            }
        };
        let coverage = self.active_samples as f64 / self.samples as f64;
        add("contrast_db", self.contrast_db.map(|db| (db, coverage)));
        let pitch = if !include_pitch {
            Err(Missing::Excluded)
        }
        // Even a matched neutral line doesn't authorize cross-text lexical contour transfer.
        else if !matches!(tone, Tone::NonTonal) {
            Err(Missing::LexicalTone)
        } else {
            self.melody
                .as_ref()
                .map_err(|e| *e)
                .and_then(|p| if p.coverage >= 0.5 { Ok(p) } else { Err(Missing::Insufficient) })
        };
        add("span_st", pitch.map(|p| (p.span_st, p.confidence)));
        add(
            "final_st_per_s",
            pitch.and_then(|p| p.final_st_per_s.map(|s| (s, p.confidence)).ok_or(Missing::Insufficient)),
        );
        Ok(report)
    }
}

/// Pool only *already normalized* observations for the same phrase type and language.
/// The caller selects included IDs; medians and IQRs stay distinct, never average trajectories.
#[derive(Debug)]
pub struct Distribution {
    pub median: f64,
    pub interval: Feature,
}

pub fn aggregate(observations: &[(&str, &str, &str, f64, f64)]) -> Result<Distribution, Missing> {
    let Some(&(_, language, phrase, _, _)) = observations.first() else {
        return Err(Missing::Insufficient);
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut ids = Vec::new();
    let mut values = Vec::new();
    let mut confidence: f64 = 1.;
    for &(id, lang, kind, value, quality) in observations {
        if lang != language
            || kind != phrase
            || language.trim().is_empty()
            || phrase.trim().is_empty()
            || id.trim().is_empty()
            || !seen.insert(id)
            || !value.is_finite()
            || !(0.0..=1.0).contains(&quality)
            || quality == 0.
        {
            return Err(Missing::Incompatible);
        }
        confidence = confidence.min(quality);
        ids.push(id.to_owned());
        values.push(value);
    }
    values.sort_by(f64::total_cmp);
    let interval = Feature {
        low: quantile(&values, 0.25),
        high: quantile(&values, 0.75),
        confidence,
        origin: Origin::Measured,
        observations: ids,
    };
    Ok(Distribution {
        median: quantile(&values, 0.5),
        interval,
    })
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
