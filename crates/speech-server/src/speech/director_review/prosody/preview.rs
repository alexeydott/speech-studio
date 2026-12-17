//! Audition-only, sample-preserving preview of a single verified interior quiet span.
use serde_json::{json, Value};
use std::{io::Cursor, ops::Range, sync::OnceLock};
use uuid::Uuid;

pub(super) const UNAVAILABLE: &str = "prosody_preview_unavailable";
const MAX_WAV: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum Access<'a> {
    None,
    Observe(Uuid),
    Listen {
        owner: Uuid,
        after: u32,
        key: &'a str,
    },
}

impl Access<'_> {
    pub(super) fn owner(self) -> Option<Uuid> {
        match self {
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
pub(super) fn cut(pcm: &[f32], rate: u32, [from_ms, to_ms]: [u32; 2]) -> Option<Range<usize>> {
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
    (start < end).then_some(start..end)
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
    cut: Range<usize>,
    cancelled: &impl Fn() -> bool,
) -> Option<Vec<u8>> {
    if !supported(pcm, rate) || cut.start >= cut.end || cut.end >= pcm.len() || cancelled() {
        return None;
    }
    let mut out = Cursor::new(Vec::with_capacity(128 + (pcm.len() - cut.len()) * 4));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::new(&mut out, spec).ok()?;
    for slice in [&pcm[..cut.start], &pcm[cut.end..]] {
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
    fn preview_subtracts_inner_quiet_only_and_preserves_every_other_sample_including_comma() {
        let pcm: Vec<f32> = (0..24000)
            .map(|n| {
                if (4600..12200).contains(&n) {
                    0.001 * (n % 9) as f32
                } else {
                    0.3 + (n % 17) as f32 / 100.
                }
            })
            .collect();
        // A later following-comma pause is outside the eligible interval.
        let mut pcm = pcm;
        pcm[16000..18000].fill(0.);
        let cut = cut(&pcm, 24000, [200, 500]).unwrap();
        assert!(cut.start > 4800 && cut.end < 12000);
        let bytes = wav(&pcm, 24000, cut.clone(), &|| false).unwrap();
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
        assert!(wav(&pcm, 24000, cut, &|| true).is_none());
    }
}
