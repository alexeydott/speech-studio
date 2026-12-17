//! Check a manually selected between-word point against the authenticated source.
//! The ASR word clock and the acoustic observation are independent. Never move either.
use super::{HOP, MAX_SECONDS, MIN_QUIET, Span, common_quiet, inner_quiet};
use crate::performance::features::native_sample_clipped;

pub(crate) struct SourcePause {
    rate: u32,
    origin: u32,
    // 10 ms native windows retained only for this verified recording.
    // Thresholds are set from the two words at the chosen boundary, never from a faraway transient.
    rms: Vec<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::wavio::encode_wav;

    fn wav(rate: u32, n: u32, quiet: &[[u32; 2]]) -> Vec<u8> {
        let xs = (0..n)
            .map(|i| {
                if quiet.iter().any(|&[a, b]| (a..b).contains(&i)) {
                    0.
                } else {
                    0.2 * (i as f32 * 0.129).sin()
                }
            })
            .collect::<Vec<_>>();
        encode_wav(&xs, rate as i32, 1)
    }

    #[test]
    fn loud_word_gap_cannot_borrow_quiet_from_inside_a_neighbor() {
        // Non-identifying synthetic control: inferred word gap [98784,102312)
        // falls entirely after a quiet interval [86436,98343) at 44.1 kHz.
        let sound = wav(44100, 115000, &[[86436, 98343]]);
        let observed = SourcePause::read(&sound, 44100, 0, 115000, || false).unwrap();
        assert_eq!(
            observed.core([68796, 98784], [102312, 104076], [98784, 102312], 100000),
            None
        );
    }

    #[test]
    fn unrelated_loud_peak_cannot_make_audible_interruptions_count_as_quiet() {
        let pcm: Vec<_> = (0..16000)
            .map(|i| {
                let amp = match i {
                    160..960 => 0.9,
                    4800..8000 => 0.008,
                    _ => 0.05,
                };
                amp * (i as f32 * 0.129).sin()
            })
            .collect();
        let q = SourcePause::from_pcm(&pcm, 16000, || false).unwrap();
        assert!(
            q.observed([1600, 4800], [8000, 11200], [4800, 8000])
                .is_none()
        );
        let mut quiet = pcm;
        quiet[4800..8000].fill(0.);
        assert_eq!(
            SourcePause::from_pcm(&quiet, 16000, || false)
                .unwrap()
                .observed([1600, 4800], [8000, 11200], [4800, 8000]),
            Some([4800, 8000])
        );
        quiet[160] = 1.;
        assert!(SourcePause::from_pcm(&quiet, 16000, || false).is_none());
    }

    #[test]
    fn nearby_quiet_with_both_loud_flanks_does_not_move_to_the_mark() {
        let q = SourcePause::read(&wav(16000, 16000, &[[1600, 3200]]), 16000, 0, 16000, || {
            false
        })
        .unwrap();
        assert!(q.observed([0, 4800], [8000, 11200], [4800, 8000]).is_none());
    }

    #[test]
    fn mark_and_duration_use_the_same_inner_quiet_on_the_native_trim_clock() {
        for (rate, origin) in [(16000, 817), (22050, 1199), (44100, 2207)] {
            let frame = |ms: u32| origin + (u64::from(ms) * u64::from(rate) / 1000) as u32;
            let left = [frame(40), frame(200)];
            let right = [frame(400), frame(540)];
            let gap = [frame(200), frame(400)];
            let [a, b] = [frame(220), frame(380)];
            let sound = wav(rate, frame(600), &[[a, b]]);
            let observed = SourcePause::read(&sound, rate, origin, frame(600), || false).unwrap();
            assert_eq!(observed.core(left, right, gap, a), Some([a, b]));
            assert_eq!(observed.core(left, right, gap, b - 1), Some([a, b]));
            for mark in [a - 1, b, gap[1]] {
                assert_eq!(observed.core(left, right, gap, mark), None);
            }
            assert_eq!(observed.core(left, right, [a + 1, b], a + 2), None);
            assert_eq!(observed.core(left, right, [b, b], b), None);
            assert!(SourcePause::read(&sound, rate, origin, frame(600), || true).is_none());
        }
    }

    #[test]
    fn two_quiet_pockets_or_mask_disagreement_do_not_verify_one_pause() {
        let rate = 16000;
        let left = [1600, 3200];
        let right = [8000, 9600];
        let gap = [3200, 8000];
        let double = wav(rate, 11200, &[[3360, 4800], [5600, 7360]]);
        let q = SourcePause::read(&double, rate, 0, 11200, || false).unwrap();
        assert!(q.core(left, right, gap, 4000).is_none());
        // Borderline shoulders longer than the existing 20 ms agreement bound.
        let samples = (0..11200)
            .map(|i| {
                let amplitude = match i {
                    4000..4480 => 0.00282,
                    4480..6880 => 0.,
                    _ => 0.2,
                };
                amplitude * (i as f32 * 0.129).sin()
            })
            .collect::<Vec<_>>();
        let ambiguous = encode_wav(&samples, rate as i32, 1);
        let q = SourcePause::read(&ambiguous, rate, 0, 11200, || false).unwrap();
        assert!(q.core(left, right, gap, 5000).is_none());
    }
}

impl SourcePause {
    /// The caller already authenticated this exact mono PCM16 WAV and its trim.
    /// No resampling, F0, silence insertion, ASR retry or changes to the source.
    pub(crate) fn read(
        wav: &[u8],
        rate: u32,
        origin: u32,
        end: u32,
        stopped: impl Fn() -> bool,
    ) -> Option<Self> {
        let length = end.checked_sub(origin)?;
        if !(8000..=96000).contains(&rate) || length > MAX_SECONDS as u32 * rate || stopped() {
            return None;
        }
        let mut r = hound::WavReader::new(std::io::Cursor::new(wav)).ok()?;
        let spec = r.spec();
        if spec.channels != 1
            || spec.sample_rate != rate
            || spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
            || end > r.duration()
        {
            return None;
        }
        r.seek(origin).ok()?;
        let input = r
            .samples::<i16>()
            .map(|s| s.ok().map(|v| f32::from(v) / 32768.));
        Self::scan(input, rate, origin, length, stopped)
    }

    pub(crate) fn from_pcm(pcm: &[f32], rate: u32, stopped: impl Fn() -> bool) -> Option<Self> {
        Self::scan(
            pcm.iter().copied().map(Some),
            rate,
            0,
            pcm.len().try_into().ok()?,
            stopped,
        )
    }

    fn scan(
        mut input: impl Iterator<Item = Option<f32>>,
        rate: u32,
        origin: u32,
        length: u32,
        stopped: impl Fn() -> bool,
    ) -> Option<Self> {
        if !(8000..=96000).contains(&rate)
            || length == 0
            || length > MAX_SECONDS as u32 * rate
            || stopped()
        {
            return None;
        }
        let mut rms = Vec::with_capacity(MAX_SECONDS * 100);
        let edge = |i: u32| (u64::from(i) * u64::from(rate) / 100) as u32;
        let mut from = 0;
        for i in 1.. {
            if from >= length {
                break;
            }
            if stopped() {
                return None;
            }
            let to = edge(i).min(length);
            let mut sum = 0.;
            for _ in from..to {
                let v = input.next()??;
                if !v.is_finite() || native_sample_clipped(v) {
                    return None;
                }
                sum += f64::from(v).powi(2);
            }
            if to == edge(i) {
                rms.push((sum / f64::from(to - from)).sqrt());
            }
            from = to;
        }
        Some(Self { rate, origin, rms })
    }

    fn edge(&self, window: usize) -> u32 {
        self.origin + (window as u64 * u64::from(self.rate) / 100) as u32
    }

    fn complete(&self, from: u32, to: u32) -> Option<std::ops::Range<usize>> {
        // Ceil/floor on the same integer grid, including non-divisible native 22.05 kHz.
        let n = self.rms.len();
        let partition = |pred: &dyn Fn(u32) -> bool| {
            let (mut lo, mut hi) = (0, n + 1);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if pred(self.edge(mid)) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        let a = partition(&|x| x < from);
        let b = partition(&|x| x <= to).checked_sub(1)?;
        (a < b && b <= self.rms.len()).then_some(a..b)
    }

    fn flank_level(&self, windows: std::ops::Range<usize>) -> Option<f64> {
        let n = (super::super::compound_qc::MIN_FLANK_SPEECH_MS as usize).div_ceil(10);
        let best = self
            .rms
            .get(windows)?
            .windows(n)
            .map(|r| r.iter().copied().fold(f64::INFINITY, f64::min))
            .fold(0., f64::max);
        (best > 1e-6).then_some(best)
    }

    pub(crate) fn observed(
        &self,
        left: [u32; 2],
        right: [u32; 2],
        [a, b]: [u32; 2],
    ) -> Option<[u32; 2]> {
        if left[1] > a || b > right[0] || a >= b {
            return None;
        }
        let flank = self.rate * super::super::compound_qc::FLANK_WINDOW_MS as u32 / 1000;
        let l = self.complete(left[0].max(left[1].saturating_sub(flank)), left[1])?;
        let r = self.complete(right[0], right[1].min(right[0].saturating_add(flank)))?;
        let local = self
            .flank_level(l.clone())?
            .min(self.flank_level(r.clone())?);
        let levels = self.rms.get(l.start..r.end)?;
        let native = |t: usize| self.edge(l.start + t / HOP);
        let spans = [32., 35., 38.].map(|d| {
            let cut = local * 10f64.powf(-d / 20.);
            let mask = levels
                .iter()
                .map(|&v| v > 1e-6 && v >= cut)
                .collect::<Vec<_>>();
            inner_quiet(&mask)
        });
        let mut one = [Span::from(0..0); 3];
        for (slot, mask) in one.iter_mut().zip(&spans) {
            let mut hits = mask
                .iter()
                .copied()
                .filter(|s| native(s.start_sample) < b && a < native(s.end_sample));
            *slot = hits.next()?;
            if hits.next().is_some() {
                return None;
            }
        }
        let [strict, base, loose] = one;
        let core = common_quiet(base, &[strict], &[loose])?.span;
        let (from, to) = (native(core.start_sample), native(core.end_sample));
        (a <= from
            && to <= b
            && u64::from(to - from) * 1000 >= u64::from(self.rate) * (MIN_QUIET / HOP * 10) as u64)
            .then_some([from, to])
    }

    pub(crate) fn core(
        &self,
        left: [u32; 2],
        right: [u32; 2],
        gap: [u32; 2],
        clicked: u32,
    ) -> Option<[u32; 2]> {
        let [a, b] = self.observed(left, right, gap)?;
        (a..b).contains(&clicked).then_some([a, b])
    }
}
