//! Audition-only, sample-preserving preview of a single verified interior quiet span.
use serde_json::{json, Value};
use std::{io::Cursor, ops::Range, sync::OnceLock};
use uuid::Uuid;

pub(super) const UNAVAILABLE: &str = "prosody_preview_unavailable";
const MAX_WAV: usize = 8 * 1024 * 1024;
// Audition deletion safety, in linear normalized *native* full scale.
// Not speech/prosody classification, gain normalization, or a pause target.
const MAX_NATIVE_PEAK: f32 = 0.008;
const MAX_NATIVE_LOCAL_RMS: f64 = 0.003;
const MAX_SPLICE_JUMP: f32 = 0.0015;

#[derive(Clone, Copy)]
pub(in crate::speech) enum Side {
    Original,
    Shortened,
}

#[derive(Clone, Copy)]
pub(super) enum Access<'a> {
    #[cfg(test)]
    None,
    Observe(Uuid),
    Listen {
        owner: Uuid,
        after: u32,
        key: &'a str,
        side: Side,
    },
}

impl Access<'_> {
    pub(super) fn owner(self) -> Option<Uuid> {
        match self {
            #[cfg(test)]
            Self::None => None,
            Self::Observe(owner) | Self::Listen { owner, .. } => Some(owner),
        }
    }
    pub(super) fn is_listen(self) -> bool {
        matches!(self, Self::Listen { .. })
    }
}

pub(super) fn supported(pcm: &[f32], rate: u32) -> bool {
    rate > 0
        && pcm
            .len()
            .checked_mul(4)
            .and_then(|n| n.checked_add(128))
            .is_some_and(|n| n <= MAX_WAV)
}

/// Convert only inward-rounded measured bounds back to the original sample clock.
/// Keep at least both outside thirds; seek a low-discontinuity splice within
/// a tiny inner search window rather than rewriting a crossfade into flanks.
pub(super) fn cut(
    pcm: &[f32],
    rate: u32,
    [from_ms, to_ms]: [u32; 2],
    cancelled: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    if !supported(pcm, rate) || from_ms >= to_ms {
        return None;
    }
    let from = usize::try_from((u64::from(from_ms) * u64::from(rate)).div_ceil(1000)).ok()?;
    let to = usize::try_from(u64::from(to_ms) * u64::from(rate) / 1000).ok()?;
    if from == 0 || to >= pcm.len() || from >= to {
        return None;
    }
    let third = (to - from) / 3;
    if third < 4 {
        return None;
    }
    let low = from + third;
    let high = to - third;
    let search = (rate as usize / 200).max(1).min((high - low) / 4);
    let start =
        (low..=low + search).min_by(|&a, &b| pcm[a - 1].abs().total_cmp(&pcm[b - 1].abs()))?;
    let end = (high - search..=high).min_by(|&a, &b| {
        (pcm[a] - pcm[start - 1])
            .abs()
            .total_cmp(&(pcm[b] - pcm[start - 1]).abs())
    })?;
    if start >= end || (pcm[end] - pcm[start - 1]).abs() > MAX_SPLICE_JUMP {
        return None;
    }
    // Cover every deleted sample and both retained join neighborhoods; do not
    // extrapolate outside the inward-rounded independently measured span.
    let guard = (rate as usize).div_ceil(200).max(1); // 5 ms
    let native_from = start.checked_sub(guard)?;
    let native_to = end.checked_add(guard)?;
    if native_from < from
        || native_to > to
        || !native_quiet(&pcm[native_from..native_to], guard, cancelled)
    {
        return None;
    }
    Some(start..end)
}

// Full-band peak covers individual transients, short-window energy catches
// sustained weaker content, and two overlapped grids cover straddling energy.
fn native_quiet(pcm: &[f32], window: usize, cancelled: &impl Fn() -> bool) -> bool {
    if pcm.is_empty() || window == 0 {
        return false;
    }
    for phase in [0, window / 2] {
        for chunk in pcm[phase.min(pcm.len())..].chunks(window) {
            if cancelled() {
                return false;
            }
            let mut sum = 0.;
            for &sample in chunk {
                if !sample.is_finite() || sample.abs() > MAX_NATIVE_PEAK {
                    return false;
                }
                let sample = f64::from(sample);
                sum += sample * sample;
            }
            if sum > MAX_NATIVE_LOCAL_RMS * MAX_NATIVE_LOCAL_RMS * chunk.len() as f64 {
                return false;
            }
        }
    }
    !cancelled()
}

pub(super) fn pcm_hash(pcm: &[f32], cancelled: &impl Fn() -> bool) -> Option<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    for chunk in pcm.chunks(4096) {
        if cancelled() {
            return None;
        }
        for &sample in chunk {
            hash.update(&sample.to_bits().to_le_bytes());
        }
    }
    (!cancelled()).then(|| hash.finalize())
}

// Stable only while this service is alive. The editor lease still gates use;
// the key is an exact observation witness, not a second authentication token.
pub(super) fn key(
    owner: Uuid,
    identity: &[u8],
    pcm: &blake3::Hash,
    after: u32,
    cut: &Range<usize>,
) -> String {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let secret = KEY.get_or_init(|| {
        let mut bytes = [0; 32];
        bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        bytes
    });
    let mut hash = blake3::Hasher::new_keyed(secret);
    hash.update(b"compound-preview-v1\0");
    hash.update(owner.as_bytes());
    hash.update(pcm.as_bytes());
    hash.update(&after.to_le_bytes());
    hash.update(&(cut.start as u64).to_le_bytes());
    hash.update(&(cut.end as u64).to_le_bytes());
    hash.update(identity);
    hash.finalize().to_hex().to_string()
}

pub(super) fn descriptor(key: String, cut: &Range<usize>, rate: u32) -> Value {
    // Positions in the *untrimmed* source clock, not in the A/B montage.
    let ms = |sample: usize| sample as f64 * 1000. / f64::from(rate);
    json!({"key":key,"fromMs":ms(cut.start),"toMs":ms(cut.end)})
}

pub(super) fn wav(
    pcm: &[f32],
    rate: u32,
    cut: Option<Range<usize>>,
    cancelled: &impl Fn() -> bool,
) -> Option<Vec<u8>> {
    if !supported(pcm, rate)
        || cut.as_ref().is_some_and(|cut| cut.start >= cut.end || cut.end >= pcm.len())
        || cancelled()
    {
        return None;
    }
    let (kept, omitted) = match cut {
        Some(cut) => ([&pcm[..cut.start], &pcm[cut.end..]], cut.len()),
        None => ([pcm, &[][..]], 0),
    };
    let mut out = Cursor::new(Vec::with_capacity(128 + (pcm.len() - omitted) * 4));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::new(&mut out, spec).ok()?;
    for slice in kept {
        for sub in slice.chunks(4096) {
            if cancelled() {
                return None;
            }
            for &sample in sub {
                writer.write_sample(sample).ok()?;
            }
        }
    }
    writer.finalize().ok()?;
    let bytes = out.into_inner();
    (!cancelled() && bytes.len() <= MAX_WAV).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_changes_with_editor_source_pcm_seam_and_cut() {
        let owner = Uuid::new_v4();
        let other = Uuid::new_v4();
        let proof = b"project/revision/take/native-sha";
        let pcm = blake3::hash(b"native samples");
        let cut = 50..80;
        let base = key(owner, proof, &pcm, 7, &cut);
        assert_eq!(key(owner, proof, &pcm, 7, &cut), base);
        assert_ne!(key(other, proof, &pcm, 7, &cut), base);
        assert_ne!(key(owner, b"another raw SHA", &pcm, 7, &cut), base);
        assert_ne!(
            key(owner, proof, &blake3::hash(b"changed PCM"), 7, &cut),
            base
        );
        assert_ne!(key(owner, proof, &pcm, 8, &cut), base);
        assert_ne!(key(owner, proof, &pcm, 7, &(51..80)), base);
    }

    #[test]
    fn native_cut_abstains_on_ultrawide_band_burst_energy_transient_or_jump() {
        let rate = 48000;
        let mut pcm = vec![0.; rate as usize];
        let bounds = [200, 500];
        let eligible = cut(&pcm, rate, bounds, &|| false).unwrap();
        let middle = (eligible.start + eligible.end) / 2;
        // 12 kHz can disappear at a 16 kHz analysis rate. Hand the gate the
        // same exact low-rate quiet bounds to test the independent veto.
        for (index, sample) in pcm[middle..middle + 96].iter_mut().enumerate() {
            *sample = [0., 0.060, 0., -0.060][index % 4];
        }
        assert!(cut(&pcm, rate, bounds, &|| false).is_none());
        pcm.fill(0.);
        pcm[middle..middle + 480].fill(0.004);
        assert!(cut(&pcm, rate, bounds, &|| false).is_none());
        pcm.fill(0.);
        // Native sample retained at the left join, not itself deleted.
        pcm[eligible.start - 1] = 0.020;
        assert!(cut(&pcm, rate, bounds, &|| false).is_none());
        pcm.fill(0.);
        pcm[middle] = 1.0;
        assert!(cut(&pcm, rate, bounds, &|| false).is_none());
        for n in 0..pcm.len() {
            pcm[n] = if n < middle { -0.0012 } else { 0.0012 };
        }
        assert!(native_quiet(&pcm[eligible], 240, &|| false));
        assert!(cut(&pcm, rate, bounds, &|| false).is_none());
        assert!(cut(&vec![0.; rate as usize], rate, bounds, &|| true).is_none());
    }

    #[test]
    fn preview_subtracts_inner_quiet_only_and_preserves_every_other_sample_including_comma() {
        let pcm: Vec<f32> = (0..24000)
            .map(|n| {
                if (4600..12200).contains(&n) {
                    0.0001 * (n % 9) as f32
                } else {
                    0.3 + (n % 17) as f32 / 100.
                }
            })
            .collect();
        // A later following-comma pause is outside the eligible interval.
        let mut pcm = pcm;
        pcm[16000..18000].fill(0.);
        let cut = cut(&pcm, 24000, [200, 500], &|| false).unwrap();
        assert!(cut.start > 4800 && cut.end < 12000);
        let bytes = wav(&pcm, 24000, Some(cut.clone()), &|| false).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(reader.spec().sample_rate, 24000);
        assert_eq!(reader.spec().channels, 1);
        let actual: Vec<_> = reader.samples::<f32>().map(Result::unwrap).collect();
        let expected: Vec<_> = pcm[..cut.start]
            .iter()
            .chain(&pcm[cut.end..])
            .copied()
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(
            &actual[16000 - cut.len()..18000 - cut.len()],
            &pcm[16000..18000]
        );
        assert!(wav(&pcm, 24000, Some(cut), &|| true).is_none());
        assert!(wav(&pcm, 24000, None, &|| true).is_none());
        let original = wav(&pcm, 24000, None, &|| false).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(original)).unwrap();
        assert_eq!(reader.samples::<f32>().map(Result::unwrap).collect::<Vec<_>>(), pcm);
    }
}
