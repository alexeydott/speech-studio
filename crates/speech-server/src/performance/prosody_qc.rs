//! Conservative acoustic observations on a kept clip. No accent, intent, stress, or edit decision.
use super::features::{self, Analysis, GapKind, Missing, RATE};
use std::ops::Range;

pub(crate) mod source_pause;

pub const VERSION: &str = "prosody-qc-relative-v2";
pub const MAX_SECONDS: usize = 24;
const HOP: usize = RATE / 100;
const CENTER: usize = 2 * HOP;
const DECIMATION: usize = 4;
const CHECK_RATE: usize = RATE / DECIMATION;
const CHECK_WINDOW: usize = 4 * HOP / DECIMATION;
const CHECK_LAG: usize = CHECK_RATE.div_ceil(63) + 1;
const MIN_TRUSTED: usize = 8;
const MAX_JUMPS: usize = 12;
const MAX_QUIET: usize = 16;
const MIN_QUIET: usize = 6 * HOP;
const EDGE_TOLERANCE: usize = 2 * HOP;
const JUMP_HOPS: usize = 10;
const JUMP_ST: f64 = 4.;
const WIDE: [f64; 2] = [65., 500.];
const NARROW: [f64; 2] = [70., 450.];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Span {
    pub start_sample: usize,
    pub end_sample: usize,
}
impl Span {
    fn len(self) -> usize {
        self.end_sample - self.start_sample
    }
    fn overlaps(self, other: Self) -> bool {
        self.start_sample < other.end_sample && other.start_sample < self.end_sample
    }
}
impl From<Range<usize>> for Span {
    fn from(r: Range<usize>) -> Self {
        Self {
            start_sample: r.start,
            end_sample: r.end,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unknown {
    Silence,
    Clipped,
    InsufficientActivity,
    InsufficientReliableVoicing,
    PitchRangeSensitivity,
    OctaveAmbiguity,
    EstimatorDisagreement,
}
#[derive(Debug, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Evidence<T> {
    Measured { metrics: T },
    Unknown { reason: Unknown },
}

#[derive(Debug, serde::Serialize)]
pub struct Report {
    pub version: &'static str,
    pub sample_rate: usize,
    pub sample_count: usize,
    pub time_basis: &'static str,
    pub pitch: PitchReport,
    pub rhythm: Evidence<RhythmMetrics>,
    /// Physical measurements do not tell us where the intended focus or lexical stress fell.
    pub linguistic_evidence: &'static str,
}
#[derive(Debug, serde::Serialize)]
pub struct PitchReport {
    pub active_hops: usize,
    pub primary_voiced_hops: usize,
    pub trusted_voiced_hops: usize,
    pub range_sensitive_hops: usize,
    pub octave_ambiguous_hops: usize,
    pub estimator_disagreement_hops: usize,
    pub secondary_unreliable_hops: usize,
    pub voiced_coverage: Option<f64>,
    #[serde(flatten)]
    pub evidence: Evidence<PitchMetrics>,
}
#[derive(Debug, serde::Serialize)]
pub struct PitchMetrics {
    /// Percentiles around this clip's own voiced median, never absolute Hz.
    pub relative_p10_st: f64,
    pub relative_p90_st: f64,
    pub span_p10_p90_st: f64,
    /// None when there is no adequate unbroken voiced window, not a claim of no movement.
    pub local_movement: Option<LocalMovement>,
}
#[derive(Debug, serde::Serialize)]
pub struct LocalMovement {
    pub agreeing_window_count: usize,
    pub p90_abs_100ms_st: f64,
    pub jump_count: usize,
    pub jumps: Vec<PitchJump>,
}
#[derive(Debug, serde::Serialize)]
pub struct PitchJump {
    /// Centers of the first and last measured hops. This brackets motion, not a syllable boundary.
    pub span: Span,
    pub delta_st: f64,
}
#[derive(Debug, serde::Serialize)]
pub struct RhythmMetrics {
    /// The -35 dB estimate, absent unless each pair of masks agrees within 20 ms at both edges.
    pub active_span: Option<Span>,
    pub active_samples_range: [usize; 2],
    pub stable_quiet_count: usize,
    pub stable_quiet: Vec<QuietWindow>,
    /// Quiet counts (>=60 ms) in the -32, -35 and -38 dB masks, respectively.
    pub quiet_counts: [usize; 3],
    /// One or more spans failed to match within tolerance. Even a matched span is not a pause/edit approval.
    pub thresholds_disagree: bool,
}
#[derive(Debug, serde::Serialize)]
pub struct QuietWindow {
    /// Half-open quiet core present in all three masks, never the union or base-mask run alone.
    pub span: Span,
    /// Shortest and longest matched mask-run lengths, not edit boundaries.
    pub duration_samples_range: [usize; 2],
}

/// Inspect already-trimmed, band-limited mono PCM at 16 kHz, with no hidden resampling or crop.
/// All intervals are half-open and measured from the start of this PCM, not the source WAV.
/// Do not pass ASR times as pitch or rhythm anchors.
pub fn inspect(
    pcm_16k: &[f32],
    sample_rate: u32,
    cancelled: impl Fn() -> bool,
) -> Result<Report, Missing> {
    if sample_rate as usize != RATE {
        return Err(Missing::InvalidInput);
    }
    if pcm_16k.len() > MAX_SECONDS * RATE {
        return Err(Missing::TooLong);
    }
    let primary = features::analyze_until(pcm_16k, sample_rate, &cancelled)?;
    let pitch = pitch_report(pcm_16k, &primary, &cancelled)?;
    let rhythm = rhythm_report(pcm_16k, &primary)?;
    Ok(Report {
        version: VERSION,
        sample_rate: RATE,
        sample_count: pcm_16k.len(),
        time_basis: "kept_pcm",
        pitch,
        rhythm,
        linguistic_evidence: "not_assessed",
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rejected {
    Range,
    Octave,
    Disagreement,
    Unreliable,
}
fn st(a: f64, b: f64) -> f64 {
    12. * (a / b).log2()
}
fn sample_quantile(sorted: &[f64], q: f64) -> f64 {
    let p = q * (sorted.len() - 1) as f64;
    let lo = p.floor() as usize;
    sorted[lo] * (1. - p.fract()) + sorted[p.ceil() as usize] * p.fract()
}
fn span(q: &[f64]) -> f64 {
    st(sample_quantile(q, 0.9), sample_quantile(q, 0.1))
}
fn in_band(hz: f64, limits: [f64; 2]) -> bool {
    (limits[0]..=limits[1]).contains(&hz)
}

#[derive(Clone, Copy)]
struct Peak {
    hz: f64,
    correlation: f64,
}

// Independent check only. Average over 4 samples before decimating; primary YIN still sees the
// native 16 kHz observations, so a disagreement (including decimator/harmonic effects) abstains.
fn independently_voiced(window: &[f64], primary_hz: f64) -> Result<f64, Rejected> {
    if window.len() < CHECK_WINDOW + CHECK_LAG {
        return Err(Rejected::Unreliable);
    }
    let x = &window[..CHECK_WINDOW];
    let n = CHECK_WINDOW as f64;
    let sum_x = x.iter().sum::<f64>();
    let var_x = x.iter().map(|v| v * v).sum::<f64>() - sum_x * sum_x / n;
    if var_x <= 1e-12 {
        return Err(Rejected::Unreliable);
    }
    let mut corr = [0.; CHECK_LAG + 1];
    for lag in 3..=CHECK_LAG {
        let y = &window[lag..lag + CHECK_WINDOW];
        let (sum_y, square_y, dot) = x.iter().zip(y).fold((0., 0., 0.), |(s, q, d), (&a, &b)| {
            (s + b, q + b * b, d + a * b)
        });
        let var_y = square_y - sum_y * sum_y / n;
        if var_y > 1e-12 {
            corr[lag] = ((dot - sum_x * sum_y / n) / (var_x * var_y).sqrt()).clamp(-1., 1.);
        }
    }
    let peaks = (4..CHECK_LAG)
        .filter_map(|lag| {
            let [l, c, r] = [corr[lag - 1], corr[lag], corr[lag + 1]];
            if c < 0.80 || c <= l || c < r {
                return None;
            }
            let offset = (0.5 * (l - r) / (l + r - 2. * c)).clamp(-0.5, 0.5);
            Some(Peak {
                hz: CHECK_RATE as f64 / (lag as f64 + offset),
                correlation: c,
            })
        })
        .collect::<Vec<_>>();
    let choose = |limits| {
        let best = peaks
            .iter()
            .filter(|p| in_band(p.hz, limits))
            .map(|p| p.correlation)
            .fold(0., f64::max);
        peaks
            .iter()
            .copied()
            .find(|p| in_band(p.hz, limits) && p.correlation >= best - 0.10)
    };
    let broad = choose(WIDE).ok_or(Rejected::Unreliable)?;
    let narrow = choose(NARROW).ok_or(Rejected::Range)?;
    if !in_band(primary_hz, NARROW) || st(broad.hz, narrow.hz).abs() > 0.5 {
        return Err(Rejected::Range);
    }
    let difference = st(primary_hz, broad.hz).abs();
    // A longer lag of a truly periodic signal is normally just its second repeat. Only a
    // meaningfully better repeat at an octave makes alternation of successive cycles ambiguous.
    let ambiguous = peaks.iter().any(|p| {
        let octave = st(broad.hz, p.hz);
        let improvement = p.correlation - broad.correlation;
        (10.8..=13.2).contains(&octave) && (0.035..=0.16).contains(&improvement)
    });
    if ambiguous || (10.8..=13.2).contains(&difference) {
        return Err(Rejected::Octave);
    }
    if difference > 0.9 {
        return Err(Rejected::Disagreement);
    }
    Ok(broad.hz)
}

#[derive(Clone, Copy)]
struct Trusted {
    sample: usize,
    primary: f64,
    secondary: f64,
}

fn pitch_report(
    pcm: &[f32],
    analysis: &Analysis,
    cancelled: &impl Fn() -> bool,
) -> Result<PitchReport, Missing> {
    let active_hops = analysis
        .frames
        .iter()
        .filter(|f| f.relative_db.is_ok())
        .count();
    let clipped = analysis
        .frames
        .iter()
        .any(|f| f.relative_db == Err(Missing::Clipped));
    let mut report = PitchReport {
        active_hops,
        primary_voiced_hops: 0,
        trusted_voiced_hops: 0,
        range_sensitive_hops: 0,
        octave_ambiguous_hops: 0,
        estimator_disagreement_hops: 0,
        secondary_unreliable_hops: 0,
        voiced_coverage: (active_hops != 0).then_some(0.),
        evidence: Evidence::Unknown {
            reason: if clipped {
                Unknown::Clipped
            } else if active_hops == 0 {
                if analysis
                    .frames
                    .iter()
                    .all(|f| f.relative_db == Err(Missing::Silence))
                {
                    Unknown::Silence
                } else {
                    Unknown::InsufficientActivity
                }
            } else {
                Unknown::InsufficientReliableVoicing
            },
        },
    };
    if clipped || active_hops == 0 {
        return Ok(report);
    }
    let down = pcm
        .chunks_exact(DECIMATION)
        .map(|chunk| chunk.iter().map(|&v| f64::from(v)).sum::<f64>() / DECIMATION as f64)
        .collect::<Vec<_>>();
    let mut track = vec![None; analysis.frames.len()];
    for (i, f) in analysis.frames.iter().enumerate() {
        if cancelled() {
            return Err(Missing::Cancelled);
        }
        let Ok(p) = &f.pitch else { continue };
        if p.confidence < 0.85 {
            continue;
        }
        report.primary_voiced_hops += 1;
        let offset = f.samples.start / DECIMATION;
        // The second window reaches at most one extra hop; never bridge a newly sampled quiet
        // boundary which the primary window did not include.
        let end = (offset + CHECK_WINDOW + CHECK_LAG) * DECIMATION;
        let end_hop = end.div_ceil(HOP);
        let candidate = if end <= pcm.len()
            && analysis.frames[i..end_hop]
                .iter()
                .all(|frame| frame.relative_db.is_ok())
        {
            independently_voiced(&down[offset..offset + CHECK_WINDOW + CHECK_LAG], p.hz)
        } else {
            Err(Rejected::Unreliable)
        };
        match candidate {
            Ok(secondary) => {
                report.trusted_voiced_hops += 1;
                track[i] = Some(Trusted {
                    sample: f.samples.start + CENTER,
                    primary: p.hz,
                    secondary,
                });
            }
            Err(Rejected::Range) => report.range_sensitive_hops += 1,
            Err(Rejected::Octave) => report.octave_ambiguous_hops += 1,
            Err(Rejected::Disagreement) => report.estimator_disagreement_hops += 1,
            Err(Rejected::Unreliable) => report.secondary_unreliable_hops += 1,
        }
    }
    report.voiced_coverage = Some(report.trusted_voiced_hops as f64 / active_hops as f64);
    let too_many = |n| 5 * n > report.primary_voiced_hops; // >20% of eligible primary observations.
    let disagreement = if too_many(report.range_sensitive_hops) {
        Some(Unknown::PitchRangeSensitivity)
    } else if too_many(report.octave_ambiguous_hops) {
        Some(Unknown::OctaveAmbiguity)
    } else if too_many(report.estimator_disagreement_hops) {
        Some(Unknown::EstimatorDisagreement)
    } else {
        None
    };
    if let Some(reason) = disagreement {
        report.evidence = Evidence::Unknown { reason };
        return Ok(report);
    }
    if report.trusted_voiced_hops < MIN_TRUSTED || report.voiced_coverage.is_none_or(|v| v < 0.40) {
        return Ok(report);
    }
    let mut a = track
        .iter()
        .flatten()
        .map(|t| t.primary)
        .collect::<Vec<_>>();
    let mut b = track
        .iter()
        .flatten()
        .map(|t| t.secondary)
        .collect::<Vec<_>>();
    a.sort_by(f64::total_cmp);
    b.sort_by(f64::total_cmp);
    let median = sample_quantile(&a, 0.5);
    let p10 = st(sample_quantile(&a, 0.1), median);
    let p90 = st(sample_quantile(&a, 0.9), median);
    if (p90 - p10 - span(&b)).abs() > 1.0 {
        report.evidence = Evidence::Unknown {
            reason: Unknown::EstimatorDisagreement,
        };
        return Ok(report);
    }
    report.evidence = Evidence::Measured {
        metrics: PitchMetrics {
            relative_p10_st: p10,
            relative_p90_st: p90,
            span_p10_p90_st: p90 - p10,
            local_movement: movement(&track),
        },
    };
    Ok(report)
}

fn movement(track: &[Option<Trusted>]) -> Option<LocalMovement> {
    let mut changes = Vec::new();
    let mut candidates = Vec::new();
    for w in track.windows(JUMP_HOPS + 1) {
        let (Some(a), Some(b)) = (w[0], w[JUMP_HOPS]) else {
            continue;
        };
        if w.iter().any(Option::is_none) || b.sample - a.sample != JUMP_HOPS * HOP {
            continue; // No interpolation across unvoiced, clipped, or ambiguous hops.
        }
        let (delta, check) = (st(b.primary, a.primary), st(b.secondary, a.secondary));
        if (delta - check).abs() > 1.2 {
            continue;
        }
        changes.push(delta.abs().min(check.abs()));
        if delta.abs() >= JUMP_ST && check.abs() >= JUMP_ST && delta.signum() == check.signum() {
            candidates.push(PitchJump {
                span: Span::from(a.sample..b.sample),
                delta_st: delta,
            });
        }
    }
    if changes.len() < 3 {
        return None;
    }
    candidates.sort_by(|a, b| {
        b.delta_st
            .abs()
            .total_cmp(&a.delta_st.abs())
            .then(a.span.start_sample.cmp(&b.span.start_sample))
    });
    let mut all = Vec::<PitchJump>::new();
    for hit in candidates {
        if !all.iter().any(|picked| picked.span.overlaps(hit.span)) {
            all.push(hit);
        }
    }
    let jump_count = all.len();
    all.truncate(MAX_JUMPS);
    all.sort_by_key(|hit| hit.span.start_sample);
    changes.sort_by(f64::total_cmp);
    Some(LocalMovement {
        agreeing_window_count: changes.len(),
        p90_abs_100ms_st: sample_quantile(&changes, 0.9),
        jump_count,
        jumps: all,
    })
}

fn active_span(mask: &[bool]) -> Option<Span> {
    let first = mask.iter().position(|&v| v)?;
    let last = mask.iter().rposition(|&v| v)?;
    Some(Span::from(first * HOP..(last + 1) * HOP))
}

fn inner_quiet(mask: &[bool]) -> Vec<Span> {
    let Some(edges) = active_span(mask) else {
        return vec![];
    };
    let mut spans = Vec::new();
    let mut i = edges.start_sample / HOP;
    let end = edges.end_sample / HOP;
    while i < end {
        if mask[i] {
            i += 1;
            continue;
        }
        let a = i;
        while i < end && !mask[i] {
            i += 1;
        }
        let gap = Span::from(a * HOP..i * HOP);
        if gap.len() >= MIN_QUIET {
            spans.push(gap);
        }
    }
    spans
}

fn near(a: Span, b: Span) -> bool {
    a.start_sample.abs_diff(b.start_sample) <= EDGE_TOLERANCE
        && a.end_sample.abs_diff(b.end_sample) <= EDGE_TOLERANCE
}

fn agreeing_gap(base: Span, other: &[Span]) -> Option<Span> {
    let mut overlaps = other.iter().copied().filter(|&s| s.overlaps(base));
    let candidate = overlaps.next()?;
    (overlaps.next().is_none() && near(base, candidate)).then_some(candidate)
}

fn common_quiet(base: Span, first: &[Span], second: &[Span]) -> Option<QuietWindow> {
    let (a, b) = (agreeing_gap(base, first)?, agreeing_gap(base, second)?);
    if !near(a, b) {
        return None;
    }
    let start = base.start_sample.max(a.start_sample).max(b.start_sample);
    let end = base.end_sample.min(a.end_sample).min(b.end_sample);
    let lengths = [base.len(), a.len(), b.len()];
    let [min, max] = [*lengths.iter().min()?, *lengths.iter().max()?];
    if end.saturating_sub(start) < MIN_QUIET || max - min > EDGE_TOLERANCE {
        return None;
    }
    Some(QuietWindow {
        span: Span::from(start..end),
        duration_samples_range: [min, max],
    })
}

fn rhythm_report(pcm: &[f32], analysis: &Analysis) -> Result<Evidence<RhythmMetrics>, Missing> {
    if analysis
        .frames
        .iter()
        .any(|f| f.relative_db == Err(Missing::Clipped))
    {
        return Ok(Evidence::Unknown {
            reason: Unknown::Clipped,
        });
    }
    let base_mask = analysis
        .frames
        .iter()
        .map(|f| f.relative_db.is_ok())
        .collect::<Vec<_>>();
    let Some(edges) = active_span(&base_mask) else {
        let reason = if analysis
            .frames
            .iter()
            .all(|f| f.relative_db == Err(Missing::Silence))
        {
            Unknown::Silence
        } else {
            Unknown::InsufficientActivity
        };
        return Ok(Evidence::Unknown { reason });
    };
    if analysis.active_samples < MIN_QUIET {
        return Ok(Evidence::Unknown {
            reason: Unknown::InsufficientActivity,
        });
    }
    let rms = pcm
        .chunks(HOP)
        .map(|x| (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).sqrt())
        .collect::<Vec<_>>();
    let peak = rms.iter().copied().fold(0., f64::max);
    let mask = |below: f64| {
        let threshold = peak * 10f64.powf(-below / 20.);
        rms.iter()
            .zip(&analysis.frames)
            .map(|(&r, f)| f.samples.len() == HOP && r > 1e-6 && r >= threshold)
            .collect::<Vec<_>>()
    };
    // Report quiet only if the stock -35 dB mask agrees with stricter/looser guards.
    let [m32, m38] = [mask(32.), mask(38.)];
    let bounds_agree = active_span(&m32)
        .zip(active_span(&m38))
        .is_some_and(|(a, b)| near(edges, a) && near(edges, b) && near(a, b));
    let base = analysis
        .gaps(&[], &[])?
        .into_iter()
        .filter(|g| {
            g.kind == GapKind::Unconfirmed
                && g.samples.len() >= MIN_QUIET
                && g.samples.start > edges.start_sample
                && g.samples.end < edges.end_sample
        })
        .map(|g| Span::from(g.samples))
        .collect::<Vec<_>>();
    let [q32, q38] = [inner_quiet(&m32), inner_quiet(&m38)];
    let mut stable = base
        .iter()
        .filter_map(|&span| common_quiet(span, &q32, &q38))
        .collect::<Vec<_>>();
    let stable_quiet_count = stable.len();
    let quiet_counts = [q32.len(), base.len(), q38.len()];
    let thresholds_disagree = !bounds_agree
        || quiet_counts
            .iter()
            .any(|&count| count != stable_quiet_count);
    stable.sort_by_key(|q| (std::cmp::Reverse(q.span.len()), q.span.start_sample));
    stable.truncate(MAX_QUIET);
    stable.sort_by_key(|q| q.span.start_sample);
    Ok(Evidence::Measured {
        metrics: RhythmMetrics {
            active_span: bounds_agree.then_some(edges),
            active_samples_range: [
                m32.iter().filter(|&&v| v).count() * HOP,
                m38.iter().filter(|&&v| v).count() * HOP,
            ],
            stable_quiet_count,
            stable_quiet: stable,
            quiet_counts,
            thresholds_disagree,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn tone(hz: f64, amplitude: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (amplitude * (TAU * hz * i as f64 / RATE as f64).sin()) as f32)
            .collect()
    }
    fn check(pcm: &[f32]) -> Report {
        inspect(pcm, RATE as u32, || false).unwrap()
    }
    fn pitch(r: &Report) -> &PitchMetrics {
        match &r.pitch.evidence {
            Evidence::Measured { metrics } => metrics,
            _ => panic!("pitch is unavailable: {:?}", r.pitch),
        }
    }
    fn rhythm(r: &Report) -> &RhythmMetrics {
        match &r.rhythm {
            Evidence::Measured { metrics } => metrics,
            _ => panic!("rhythm is unavailable: {:?}", r.rhythm),
        }
    }

    #[test]
    fn fixed_tones_are_flat_in_their_own_relative_scale() {
        for hz in [120., 235.] {
            let p = check(&tone(hz, 0.3, RATE / 2));
            let m = pitch(&p);
            assert!(p.pitch.voiced_coverage.unwrap() > 0.85, "{:?}", p.pitch);
            assert!(m.span_p10_p90_st < 0.03);
            let motion = m.local_movement.as_ref().unwrap();
            assert!(motion.p90_abs_100ms_st < 0.03);
            assert_eq!(motion.jump_count, 0);
            assert_eq!(p.linguistic_evidence, "not_assessed");
        }
    }

    #[test]
    fn fast_but_contiguous_known_pitch_motion_can_be_reported() {
        // The plateau frequencies are known independently. Preserve phase through the ramp.
        let mut phase = 0.;
        let pcm = (0..RATE)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let pos = ((t - 0.40) / 0.10).clamp(0., 1.);
                phase += TAU * (155. * 2f64.powf(pos * 7. / 12.)) / RATE as f64;
                (0.35 * phase.sin()) as f32
            })
            .collect::<Vec<_>>();
        let p = check(&pcm);
        let m = pitch(&p);
        assert!((6.7..7.3).contains(&m.span_p10_p90_st), "{:?}", m);
        let changes = m.local_movement.as_ref().unwrap();
        assert_eq!(changes.jump_count, 1, "{:?}", changes);
        let j = &changes.jumps[0];
        assert!(j.delta_st >= JUMP_ST);
        assert!(
            j.span.start_sample > 5 * RATE / 16 && j.span.end_sample < 10 * RATE / 16,
            "{:?}",
            j
        );
    }

    #[test]
    fn no_join_across_quiet_gap_even_with_a_real_pitch_difference() {
        let mut x = tone(140., 0.32, RATE / 4);
        x.extend(vec![0.; 15 * HOP]);
        x.extend(tone(220., 0.32, RATE / 4));
        let r = check(&x);
        assert!(pitch(&r).span_p10_p90_st > 6.);
        let movement = pitch(&r).local_movement.as_ref().unwrap();
        assert_eq!(movement.jump_count, 0);
        assert!(movement.p90_abs_100ms_st < 0.1);
        let timing = rhythm(&r);
        assert_eq!(timing.stable_quiet_count, 1);
        assert_eq!(timing.stable_quiet[0].span, Span::from(25 * HOP..40 * HOP));
        assert_eq!(timing.stable_quiet[0].duration_samples_range, [15 * HOP; 2]);
    }

    #[test]
    fn white_noise_zero_and_sub_hop_do_not_turn_into_f0() {
        let mut state = 41u32;
        let white = (0..RATE / 2)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                ((f64::from(state) / f64::from(u32::MAX) - 0.5) * 0.6) as f32
            })
            .collect::<Vec<_>>();
        assert!(matches!(
            check(&white).pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::InsufficientReliableVoicing
            }
        ));
        let silent = check(&vec![0.; RATE / 4]);
        assert!(matches!(
            silent.pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::Silence
            }
        ));
        assert!(silent.pitch.voiced_coverage.is_none());
        assert!(matches!(
            silent.rhythm,
            Evidence::Unknown {
                reason: Unknown::Silence
            }
        ));
        assert!(matches!(
            check(&[0.2; HOP - 1]).pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::InsufficientActivity
            }
        ));
    }

    #[test]
    fn changes_in_pitch_search_limits_force_an_unknown() {
        let p = check(&tone(67., 0.26, RATE / 2));
        assert!(p.pitch.range_sensitive_hops >= MIN_TRUSTED, "{:?}", p.pitch);
        assert!(matches!(
            p.pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::PitchRangeSensitivity
            }
        ));
    }

    #[test]
    fn similarly_plausible_octave_with_nonidentical_cycles_abstains() {
        let high = tone(240., 0.30, RATE / 2);
        let low = tone(120., 0.055, RATE / 2);
        let x = high
            .into_iter()
            .zip(low)
            .map(|(a, b)| a + b)
            .collect::<Vec<_>>();
        let p = check(&x);
        assert!(
            p.pitch.octave_ambiguous_hops >= MIN_TRUSTED,
            "{:?}",
            p.pitch
        );
        assert!(matches!(
            p.pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::OctaveAmbiguity
            }
        ));
    }

    #[test]
    fn stable_quiet_contains_only_silence_shared_by_all_masks() {
        let build = |weak_first, core_hops| {
            let mut x = tone(185., 0.50, 25 * HOP);
            let weak = tone(185., 0.00706, HOP); // ~ -37 dB relative to the phrase peak.
            let core = vec![0.; core_hops * HOP];
            if weak_first {
                x.extend(weak);
                x.extend(core);
            } else {
                x.extend(core);
                x.extend(weak);
            }
            x.extend(tone(185., 0.50, 25 * HOP));
            x
        };
        for weak_first in [true, false] {
            let p = check(&build(weak_first, 6));
            let q = rhythm(&p);
            assert_eq!(q.quiet_counts, [1, 1, 1]);
            assert_eq!(q.stable_quiet_count, 1);
            let start = 25 * HOP + if weak_first { HOP } else { 0 };
            assert_eq!(q.stable_quiet[0].span, Span::from(start..start + 6 * HOP));
            assert_eq!(q.stable_quiet[0].duration_samples_range, [6 * HOP, 7 * HOP]);
        }
        let p = check(&build(true, 5));
        let q = rhythm(&p);
        assert_eq!(q.quiet_counts, [1, 1, 0]);
        assert!(q.stable_quiet.is_empty() && q.thresholds_disagree);
    }

    #[test]
    fn quiet_core_rejects_ambiguous_matches_and_pairwise_drift() {
        let span = |a, b| Span::from(a * HOP..b * HOP);
        // Each alternate is within tolerance of the base, but disagree with each other.
        assert!(common_quiet(span(25, 35), &[span(23, 33)], &[span(27, 37)]).is_none());
        // Pairwise edge tolerances pass but the shared core would be only 40 ms.
        assert!(common_quiet(span(25, 31), &[span(24, 30)], &[span(26, 32)]).is_none());
        // Never choose one of two split matches based solely on overlap size.
        assert!(
            common_quiet(span(25, 37), &[span(24, 32), span(33, 40)], &[span(25, 37)]).is_none()
        );
    }

    #[test]
    fn quiet_boundary_threshold_sensitivity_is_not_a_stable_pause() {
        let mut x = tone(185., 0.50, RATE / 4);
        x.extend(tone(185., 0.008, 15 * HOP));
        x.extend(tone(185., 0.50, RATE / 4));
        let p = check(&x);
        let q = rhythm(&p);
        assert_eq!(q.quiet_counts, [1, 1, 0]);
        assert!(q.thresholds_disagree && q.stable_quiet.is_empty());
    }

    #[test]
    fn serializes_unknown_separately_and_never_returns_a_pitch_track() {
        let silence = serde_json::to_value(check(&[0.; 8 * HOP])).unwrap();
        assert_eq!(silence["time_basis"], "kept_pcm");
        assert_eq!(silence["pitch"]["status"], "unknown");
        assert_eq!(silence["pitch"]["reason"], "silence");
        assert!(silence["pitch"].get("metrics").is_none());
        assert!(silence["pitch"]["voiced_coverage"].is_null());
        let voiced = serde_json::to_value(check(&tone(165., 0.3, RATE / 3))).unwrap();
        assert_eq!(voiced["pitch"]["status"], "measured");
        let pitch = &voiced["pitch"]["metrics"];
        assert!(pitch["span_p10_p90_st"].is_number());
        assert!(pitch.get("median_hz").is_none() && pitch.get("frames").is_none());
        assert_eq!(voiced["linguistic_evidence"], "not_assessed");
    }

    #[test]
    fn clipping_bad_clock_overlong_and_cancellation_are_not_measured() {
        let clip = check(&[1.; 8 * HOP]);
        assert!(matches!(
            clip.pitch.evidence,
            Evidence::Unknown {
                reason: Unknown::Clipped
            }
        ));
        assert!(matches!(
            clip.rhythm,
            Evidence::Unknown {
                reason: Unknown::Clipped
            }
        ));
        assert_eq!(
            inspect(&[0.; 16], 8000, || false).unwrap_err(),
            Missing::InvalidInput
        );
        assert_eq!(
            inspect(&vec![0.; MAX_SECONDS * RATE + 1], RATE as u32, || false).unwrap_err(),
            Missing::TooLong
        );
        let x = tone(180., 0.25, RATE / 2);
        assert_eq!(
            inspect(&x, RATE as u32, || true).unwrap_err(),
            Missing::Cancelled
        );
    }
}
