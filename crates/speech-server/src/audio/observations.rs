//! Local acoustic observations for reviewed voice transfer.
//! All sample intervals are half-open and relative to the supplied cut at 16 kHz, not native WAV offsets.
use std::ops::Range;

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

pub(crate) fn native_sample_clipped(sample: f32) -> bool {
    sample.abs() >= 0.999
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
/// Match A04's 120 s admission at every sample rate. Never silently truncate.
/// O(100 hops per second), <= 248 x 640 differences/hop; check cancellation between hops.
pub fn analyze_until(pcm: &[f32], sample_rate: u32, cancelled: impl Fn() -> bool) -> Result<Analysis, Missing> {
    analyze_observation(pcm, sample_rate, cancelled, true)
}

/// Reuse precisely the same acoustic mask without extracting F0.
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
