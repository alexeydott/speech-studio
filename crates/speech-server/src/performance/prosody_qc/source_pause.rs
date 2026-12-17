//! Check a manually selected between-word point against the authenticated source.
//! The ASR word clock and the acoustic observation are independent. Never move either.
use super::{HOP, MAX_SECONDS, MIN_QUIET, Span, common_quiet, inner_quiet};
use crate::performance::features::native_sample_clipped;

pub(crate) struct SourcePause {
    rate: u32,
    origin: u32,
    // All three masks index complete 10 ms native windows. Span uses the
    // common 16 kHz analysis clock only as an integer window index.
    quiet: [Vec<Span>; 3],
    active: Vec<bool>,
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
        let mut input = r.samples::<i16>();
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
                let v = f32::from(input.next()?.ok()?) / 32768.;
                if native_sample_clipped(v) {
                    return None;
                }
                sum += f64::from(v).powi(2);
            }
            if to == edge(i) {
                rms.push((sum / f64::from(to - from)).sqrt());
            }
            from = to;
        }
        let peak = rms.iter().copied().fold(0., f64::max);
        let [strict, base, loose] = [32., 35., 38.].map(|below| {
            let threshold = peak * 10f64.powf(-below / 20.);
            rms.iter()
                .map(|&v| v > 1e-6 && v >= threshold)
                .collect::<Vec<_>>()
        });
        Some(Self {
            rate,
            origin,
            quiet: [
                inner_quiet(&strict),
                inner_quiet(&base),
                inner_quiet(&loose),
            ],
            active: strict,
        })
    }

    fn native(&self, logical: usize) -> u32 {
        // Only complete windows are emitted by inner_quiet/common_quiet.
        self.origin + ((logical / HOP) as u64 * u64::from(self.rate) / 100) as u32
    }

    fn active_flank(&self, from: u32, to: u32) -> bool {
        // A complete 40 ms run within the adjacent word, using the existing
        // compound observation's flank policy. Don't count a partial window.
        let mut start = None;
        for (i, &active) in self.active.iter().enumerate() {
            let (a, b) = (self.native(i * HOP), self.native((i + 1) * HOP));
            if b <= from {
                continue;
            }
            if a >= to {
                break;
            }
            if active && from <= a && b <= to {
                let first = *start.get_or_insert(a);
                if u64::from(b - first) * 1000
                    >= u64::from(self.rate) * super::super::compound_qc::MIN_FLANK_SPEECH_MS as u64
                {
                    return true;
                }
            } else {
                start = None;
            }
        }
        false
    }

    pub(crate) fn core(
        &self,
        left: [u32; 2],
        right: [u32; 2],
        gap: [u32; 2],
        clicked: u32,
    ) -> Option<[u32; 2]> {
        let [a, b] = gap;
        if left[1] > a || b > right[0] {
            return None;
        }
        if !(a..b).contains(&clicked) {
            return None;
        }
        let flank = self.rate * super::super::compound_qc::FLANK_WINDOW_MS as u32 / 1000;
        if !self.active_flank(left[0].max(left[1].saturating_sub(flank)), left[1])
            || !self.active_flank(right[0], right[1].min(right[0].saturating_add(flank)))
        {
            return None;
        }
        let mut one = [Span::from(0..0); 3];
        for (slot, mask) in one.iter_mut().zip(&self.quiet) {
            let mut hits = mask
                .iter()
                .copied()
                .filter(|s| self.native(s.start_sample) < b && a < self.native(s.end_sample));
            let Some(only) = hits.next() else {
                return None;
            };
            if hits.next().is_some() {
                return None;
            }
            *slot = only;
        }
        let [strict, base, loose] = one;
        let Some(core) = common_quiet(base, &[strict], &[loose]) else {
            return None;
        };
        let from = self.native(core.span.start_sample);
        let to = self.native(core.span.end_sample);
        (a <= from
            && to <= b
            && (from..to).contains(&clicked)
            && u64::from(to - from) * 1000 >= u64::from(self.rate) * (MIN_QUIET / HOP * 10) as u64)
            .then_some([from, to])
    }
}
