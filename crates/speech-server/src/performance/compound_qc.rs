//! Read-only Russian compound-gap advisory on a decoded take and exact ASR.
//! It never grants pause edit authority or changes the durable QC verdict.
use super::{
    alignment::{Projection, line},
    features::{self, Analysis, Gap, Missing},
};
use serde::Serialize;
use std::ops::Range;

// This is a new advisory policy, independent of existing QC and M2 gates.
// Report only extended acoustic quiet, not ordinary stop closures; absence
// of this advisory is not a certificate of natural pronunciation.
const EXTENDED_QUIET_MS: usize = 200;
pub(super) const FLANK_WINDOW_MS: usize = 120;
pub(super) const MIN_FLANK_SPEECH_MS: usize = 40;
const HZ_PER_MS: usize = features::RATE / 1000;
pub(crate) const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_WORDS: usize = 512;
const MAX_WORD_BYTES: usize = 256;
const MAX_ROWS: usize = 128;
const MAX_SECONDS: usize = 24;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    schema: u8,
    seams: Vec<Seam>,
    punctuation: Vec<Punctuation>,
}

impl Report {
    /// Only one wholly supported quiet interval per exact compound seam.
    pub(crate) fn preview_ranges(&self) -> impl Iterator<Item = (usize, u32, [u32; 2])> + '_ {
        self.seams.iter().enumerate().filter_map(|(index, seam)| {
            let evidence = seam.evidence.as_ref()?;
            if seam.status != Status::QuietBreak || !evidence.preview_eligible { return None; }
            Some((index, seam.after, [evidence.quiet_from_ms?, evidence.quiet_to_ms?]))
        })
    }
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
enum Status {
    QuietBreak,
    NoExtendedQuiet,
    Unverified,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Seam {
    after: u32,
    compound: [u32; 2],
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<Evidence>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Punctuation {
    after: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<Evidence>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    #[serde(skip)]
    preview_eligible: bool,
    asr_from_ms: u32,
    asr_to_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet_from_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quiet_to_ms: Option<u32>,
}

impl Evidence {
    fn extended(&self) -> bool {
        self.quiet_from_ms
            .zip(self.quiet_to_ms)
            .is_some_and(|(start, end)| end - start >= EXTENDED_QUIET_MS as u32)
    }
}

fn frames(analysis: &Analysis, range: Range<usize>) -> &[features::Frame] {
    let from = analysis
        .frames
        .partition_point(|f| f.samples.end <= range.start);
    let to = analysis
        .frames
        .partition_point(|f| f.samples.start < range.end);
    &analysis.frames[from..to.max(from)]
}

fn supported_flank(analysis: &Analysis, range: Range<usize>) -> bool {
    let mut run = 0;
    let mut longest = 0;
    for frame in frames(analysis, range.clone()) {
        if frame.relative_db == Err(Missing::Clipped) {
            return false;
        }
        if frame.relative_db.is_ok()
            && range.start <= frame.samples.start
            && frame.samples.end <= range.end
        {
            run += frame.samples.len();
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest >= MIN_FLANK_SPEECH_MS * HZ_PER_MS
}

fn measure(
    analysis: &Analysis,
    quiet: &[Gap],
    native_len: u32,
    rate: u32,
    [left, right]: [[f64; 2]; 2],
    word_error_seconds: f64,
) -> Option<Evidence> {
    // Each native and analysis interval is rounded inwards. Never
    // promote a sub-threshold real gap by rounding either edge outwards.
    let convert = |[from, to]: [f64; 2]| {
        let native_from = (from * f64::from(rate)).ceil() as u32;
        let native_to = (to * f64::from(rate)).floor() as u32;
        let observed = analysis
            .native_interval(0..native_len, rate, native_from..native_to)
            .ok()?;
        let start =
            (u64::from(native_from) * features::RATE as u64).div_ceil(u64::from(rate)) as usize;
        let end = (u64::from(native_to) * features::RATE as u64 / u64::from(rate)) as usize;
        let result = observed.start.max(start)..observed.end.min(end);
        (!result.is_empty()).then_some(result)
    };
    let flank = |[start, end]: [f64; 2]| {
        convert([start + word_error_seconds, end - word_error_seconds])
    };
    let l = flank(left)?;
    let r = flank(right)?;
    let gap_from = ((left[1] + word_error_seconds) * f64::from(rate)).ceil() as u64;
    let gap_to = ((right[0] - word_error_seconds) * f64::from(rate)).floor() as u64;
    let gap_start = (gap_from * features::RATE as u64).div_ceil(u64::from(rate)) as usize;
    let gap_end = (gap_to * features::RATE as u64 / u64::from(rate)) as usize;
    let gap = gap_start..gap_end;
    if gap.is_empty() {
        return None;
    }
    let window = FLANK_WINDOW_MS * HZ_PER_MS;
    if !supported_flank(analysis, l.start.max(l.end.saturating_sub(window))..l.end)
        || !supported_flank(analysis, r.start..r.end.min(r.start + window))
        || frames(analysis, gap.clone())
            .iter()
            .any(|f| f.relative_db == Err(Missing::Clipped))
    {
        return None;
    }

    // A continuous intersection of acoustic quiet and the independent ASR
    // gap is a lower bound on the internal break. Unobserved quiet outside
    // the gap never counts. Touching ASR words provide no measure; a boundary
    // straddle too small to meet the advisory is not a negative verdict.
    let mut longest = None::<Range<usize>>;
    let mut straddles = false;
    let mut intersections = 0;
    for q in &quiet[quiet.partition_point(|q| q.samples.end <= gap.start)..] {
        if q.samples.start >= gap.end {
            break;
        }
        let inside = q.samples.start.max(gap.start)..q.samples.end.min(gap.end);
        straddles |= inside != q.samples;
        if !inside.is_empty() { intersections += 1; }
        if longest
            .as_ref()
            .is_none_or(|prior| inside.len() > prior.len())
        {
            longest = Some(inside);
        }
    }
    // Round inwards so we never claim quiet outside the measured interval.
    let quiet_ms = longest
        .map(|q| {
            (
                q.start.div_ceil(HZ_PER_MS) as u32,
                (q.end / HZ_PER_MS) as u32,
            )
        })
        .filter(|(start, end)| start < end);
    if straddles && quiet_ms.is_none_or(|(start, end)| end - start < EXTENDED_QUIET_MS as u32) {
        return None;
    }
    Some(Evidence {
        preview_eligible: intersections == 1 && !straddles,
        asr_from_ms: (left[1] * 1000.).round() as u32,
        asr_to_ms: (right[0] * 1000.).round() as u32,
        quiet_from_ms: quiet_ms.map(|(start, _)| start),
        quiet_to_ms: quiet_ms.map(|(_, end)| end),
    })
}

pub(crate) fn admitted_words(words: &[(String, f64, f64)]) -> bool {
    words.len() <= MAX_WORDS
        && words
            .iter()
            .all(|(word, _, _)| word.len() <= MAX_WORD_BYTES)
        && words.iter().map(|(word, _, _)| word.len()).sum::<usize>() <= MAX_TEXT_BYTES
}

/// All timings are relative to the supplied decoded take. Callers must
/// verify its identity/revision and exact reading before using this report.
#[cfg(test)]
fn inspect(
    projection: &Projection,
    words: &[(String, f64, f64)],
    pcm: &[f32],
    sample_rate: u32,
) -> Report {
    inspect_clock(projection, words, pcm, sample_rate, 0., &|| false).unwrap()
}

/// Persisted `checked_timings` round both edges to the nearest millisecond.
/// Treat them as uncertain by half a millisecond before claiming an inward bound.
pub(crate) fn inspect_until(
    projection: &Projection,
    words: &[(String, f64, f64)],
    pcm: &[f32],
    sample_rate: u32,
    cancelled: &impl Fn() -> bool,
) -> Result<Report, Missing> {
    inspect_clock(projection, words, pcm, sample_rate, 0.0005, cancelled)
}

fn inspect_clock(
    projection: &Projection,
    words: &[(String, f64, f64)],
    pcm: &[f32],
    sample_rate: u32,
    word_error_seconds: f64,
    cancelled: &impl Fn() -> bool,
) -> Result<Report, Missing> {
    let live = || {
        if cancelled() {
            Err(Missing::Cancelled)
        } else {
            Ok(())
        }
    };
    live()?;
    if !(8000..=96000).contains(&sample_rate) || pcm.is_empty() {
        return Err(Missing::InvalidInput);
    }
    if [
        projection.source.len(),
        projection.normalized.len(),
        projection.pronounced.len(),
        projection.engine.len(),
    ]
    .iter()
    .any(|&len| len > MAX_TEXT_BYTES)
        || !admitted_words(words)
        || pcm.len() > MAX_SECONDS * sample_rate as usize
        || projection
            .protected_compounds
            .iter()
            .map(|c| c.seams.len() + 1)
            .sum::<usize>()
            > MAX_ROWS
    {
        return Err(Missing::TooLong);
    }
    let mut out = Report {
        schema: 1,
        seams: vec![],
        punctuation: vec![],
    };
    if projection.protected_compounds.is_empty() {
        return Ok(out);
    }
    features::admit_native_pcm(pcm, cancelled)?;
    let n = pcm.len() as u32;
    let bounds = [0., f64::from(n) / f64::from(sample_rate)];
    let comparison = line::compare_observation_until(projection, words, Some(bounds), Some(bounds), "ru", cancelled);
    live()?;
    let checked = match comparison {
        Ok(words) if words.exact() => {
            let analysis = features::analyze_rhythm_until(pcm, sample_rate, cancelled)?;
            let quiet = analysis.gaps(&[], &[])?;
            Some((n, words, analysis, quiet))
        }
        _ => None,
    };
    let chars: Vec<_> = projection.source.chars().collect();
    for compound in &projection.protected_compounds {
        live()?;
        for &after in &compound.seams {
            let evidence = checked.as_ref().and_then(|(n, words, a, quiet)| {
                measure(
                    a,
                    quiet,
                    *n,
                    sample_rate,
                    words.observe_compound_words(after, compound.source)?,
                    word_error_seconds,
                )
            });
            let status = match &evidence {
                Some(e) if e.extended() => Status::QuietBreak,
                Some(_) => Status::NoExtendedQuiet,
                None => Status::Unverified,
            };
            out.seams.push(Seam {
                after,
                compound: compound.source,
                status,
                evidence,
            });
        }
        let after = compound.source[1];
        if matches!(chars.get(after as usize), Some(',' | ';' | ':')) {
            let evidence = checked.as_ref().and_then(|(n, words, a, quiet)| {
                measure(
                    a,
                    quiet,
                    *n,
                    sample_rate,
                    words.observe_punctuation_words(after)?,
                    word_error_seconds,
                )
            });
            out.punctuation.push(Punctuation { after, evidence });
        }
    }
    live()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use speech_text::prep::Opts;

    const TEXT: &str = "Да, в общем‑то, что?";

    fn projection(source: &str, pronounced: &str, engine: &str) -> Projection {
        Projection::from_prepared(
            source,
            &Opts {
                lang: "ru",
                voice: None,
                engine: "qwen3-tts-ru",
                entries: &[],
                normalize: false,
                normalize_off: &[],
            },
            pronounced,
            engine,
        )
        .unwrap()
    }

    fn words(to_start: f64) -> Vec<(String, f64, f64)> {
        [
            ("Да", 0.05, 0.20),
            ("в", 0.21, 0.25),
            ("общем", 0.25, 0.50),
            ("то", to_start, 1.05),
            ("что", 1.35, 1.50),
        ]
        .into_iter()
        .map(|(word, start, end)| (word.into(), start, end))
        .collect()
    }

    fn signal(internal: Range<usize>) -> Vec<f32> {
        // Controlled native-style cadence stand-in, not a claim about a
        // recorded native speaker or the pronunciation of synthetic tones.
        (0..1600 * HZ_PER_MS)
            .map(|i| {
                let ms = i / HZ_PER_MS;
                if internal.contains(&ms) || (1050..1350).contains(&ms) {
                    0.
                } else {
                    (i as f32 * 0.08).sin() * 0.25
                }
            })
            .collect()
    }

    fn evidence_row(report: &Report) -> serde_json::Value {
        serde_json::to_value(report).unwrap()
    }

    #[test]
    fn closure_is_not_an_extended_pause_and_comma_has_its_own_evidence() {
        let p = projection(TEXT, TEXT, TEXT);
        let r = inspect(&p, &words(0.55), &signal(500..550), 16000);
        let wire = evidence_row(&r);
        assert_eq!(wire["schema"], 1);
        assert_eq!(wire["seams"][0]["status"], "noExtendedQuiet");
        assert_eq!(
            wire["seams"][0]["evidence"],
            serde_json::json!({
                "asrFromMs":500, "asrToMs":550, "quietFromMs":500, "quietToMs":550
            })
        );
        assert_eq!(
            wire["punctuation"][0]["evidence"],
            serde_json::json!({
                "asrFromMs":1050, "asrToMs":1350, "quietFromMs":1050, "quietToMs":1350
            })
        );
    }

    #[test]
    fn preview_is_stricter_than_an_advisory_and_requires_supported_interior_quiet() {
        let p = projection(TEXT, TEXT, TEXT);
        let timed = words(0.85);
        let straddles = inspect_until(&p, &timed, &signal(500..850), 16000, &|| false).unwrap();
        assert_eq!(straddles.seams[0].status, Status::QuietBreak);
        assert!(straddles.preview_ranges().next().is_none());
        let interior = inspect_until(&p, &timed, &signal(520..830), 16000, &|| false).unwrap();
        assert_eq!(interior.seams[0].status, Status::QuietBreak);
        let (_, _, bounds) = interior.preview_ranges().next().expect("one exact supported interval");
        assert!(bounds[0] >= 500 && bounds[1] <= 850);
    }

    #[test]
    fn long_measured_quiet_inside_a_marked_compound_is_advisory_only() {
        let p = projection(TEXT, "Да, в +общем‑то, что?", "Да, в о́бщем‑то, что?");
        let r = inspect(&p, &words(0.85), &signal(500..850), 16000);
        let wire = evidence_row(&r);
        assert_eq!(wire["seams"][0]["status"], "quietBreak");
        assert_eq!(wire["seams"][0]["evidence"]["quietToMs"], 850);
        let after = wire["seams"][0]["after"].as_u64().unwrap() as u32;
        assert!(
            p.pause(after).is_err(),
            "diagnostics never grant edit authority"
        );
    }

    #[test]
    fn missing_word_bounds_or_acoustics_remain_unverified() {
        let p = projection(TEXT, TEXT, TEXT);
        let mut merged = words(0.85);
        merged.splice(2..4, [("общем-то".into(), 0.25, 1.05)]);
        let r = inspect(&p, &merged, &signal(500..850), 16000);
        assert_eq!(r.seams[0].status, Status::Unverified);
        assert!(r.seams[0].evidence.is_none());
        assert!(r.punctuation[0].evidence.is_some());
        let mut wrong = words(0.85);
        wrong[2].0 = "почему".into();
        let w = inspect(&p, &wrong, &signal(500..850), 16000);
        assert_eq!(w.seams[0].status, Status::Unverified);
        assert!(w.punctuation[0].evidence.is_none());
        let crossing = inspect(&p, &words(0.85), &signal(450..690), 16000);
        assert_eq!(crossing.seams[0].status, Status::Unverified);
        let silent = inspect(&p, &words(0.85), &[0.; 1600 * HZ_PER_MS], 16000);
        assert_eq!(silent.seams[0].status, Status::Unverified);
    }

    #[test]
    fn positive_intersection_is_a_lower_bound_but_touching_words_are_unknown() {
        let p = projection(TEXT, TEXT, TEXT);
        let r = inspect(&p, &words(0.85), &signal(500..890), 16000);
        assert_eq!(r.seams[0].status, Status::QuietBreak);
        let e = r.seams[0].evidence.as_ref().unwrap();
        assert_eq!((e.quiet_from_ms, e.quiet_to_ms), (Some(500), Some(850)));

        let mut touching = words(0.55);
        touching[3].1 = touching[2].2;
        let r = inspect(&p, &touching, &signal(500..550), 16000);
        assert_eq!(r.seams[0].status, Status::Unverified);
        assert!(r.seams[0].evidence.is_none());
    }

    #[test]
    fn fractional_native_cut_cannot_promote_199_98ms_to_an_extended_pause() {
        let pcm = signal(500..700);
        let analysis = features::analyze_rhythm(&pcm, 16_000).unwrap();
        let quiet = analysis.gaps(&[], &[]).unwrap();
        for rate in [16_000, 24_000] {
            let native_len = 1600 * rate / 1000;
            let exact = measure(
                &analysis,
                &quiet,
                native_len,
                rate,
                [[0.25, 0.50], [0.70, 1.05]],
                0.,
            );
            assert!(exact.unwrap().extended(), "{rate}");
            let sub_threshold = measure(
                &analysis,
                &quiet,
                native_len,
                rate,
                [[0.25, 0.50001], [0.69999, 1.05]],
                0.,
            );
            assert!(
                sub_threshold.is_none(),
                "fractional straddle is unverified at {rate}"
            );
        }
    }

    #[test]
    fn rounded_asr_cannot_promote_an_uncertain_200ms_gap() {
        let p = projection(TEXT, TEXT, TEXT);
        let mut timings = words(0.7);
        let rounded = |s: f64| (s * 1000.).round() / 1000.;
        timings[2].2 = rounded(0.50049);
        timings[3].1 = rounded(0.69951);
        let pcm = signal(500..700);
        assert_eq!(inspect(&p, &timings, &pcm, 16000).seams[0].status, Status::QuietBreak);
        let conservative = inspect_until(&p, &timings, &pcm, 16000, &|| false).unwrap();
        assert_eq!(conservative.seams[0].status, Status::Unverified);
    }

    #[test]
    fn explicit_russian_combining_acute_does_not_hide_a_defective_compound() {
        let text = TEXT.replace("общем", "о\u{0301}бщем");
        let p = projection(&text, &text, &text);
        let r = inspect(&p, &words(0.85), &signal(500..850), 16000);
        assert_eq!(r.seams[0].status, Status::QuietBreak);
    }

    #[test]
    fn native_high_frequency_clipping_is_rejected_before_resampling() {
        let p = projection(TEXT, TEXT, TEXT);
        let pcm = (0..76_800)
            .map(|i| {
                if (24_000..40_800).contains(&i) {
                    if i % 2 == 0 { 1. } else { -1. }
                } else {
                    (i as f32 * 0.03).sin() * 0.2
                }
            })
            .collect::<Vec<_>>();
        assert!(matches!(
            inspect_until(&p, &words(0.85), &pcm, 48_000, &|| false),
            Err(Missing::Clipped)
        ));
    }

    #[test]
    fn compound_admission_bounds_inputs_and_cancellation_without_a_clean_report() {
        let p = projection(TEXT, TEXT, TEXT);
        let pcm = signal(500..850);
        let w = words(0.85);
        let inspect = |p: &Projection, w: &[(String, f64, f64)], pcm| {
            inspect_until(p, w, pcm, 16_000, &|| false)
        };
        assert!(matches!(
            inspect(&p, &vec![w[0].clone(); MAX_WORDS + 1], &pcm),
            Err(Missing::TooLong)
        ));
        let long_words =
            vec![("a".repeat(MAX_WORD_BYTES), 0., 1.); MAX_TEXT_BYTES / MAX_WORD_BYTES + 1];
        assert!(matches!(
            inspect(&p, &long_words, &pcm),
            Err(Missing::TooLong)
        ));
        let pcm_too_long = vec![0.; MAX_SECONDS * 16_000 + 1];
        assert!(matches!(
            inspect(&p, &w, &pcm_too_long),
            Err(Missing::TooLong)
        ));
        let mut expanded = projection(TEXT, TEXT, TEXT);
        expanded.engine.push_str(&"a".repeat(MAX_TEXT_BYTES + 1));
        assert!(matches!(
            inspect(&expanded, &w, &pcm),
            Err(Missing::TooLong)
        ));
        let compounds = "в общем-то. ".repeat(MAX_ROWS);
        let crowded = projection(&compounds, &compounds, &compounds);
        assert!(matches!(inspect(&crowded, &w, &pcm), Err(Missing::TooLong)));
        let calls = std::cell::Cell::new(0usize);
        let stop = || {
            let n = calls.get() + 1;
            calls.set(n);
            n >= 15
        };
        assert!(matches!(
            inspect_until(&p, &w, &pcm, 16_000, &stop),
            Err(Missing::Cancelled)
        ));
        assert_eq!(
            calls.get(),
            16,
            "the bounded check stops during lexical alignment"
        );
    }

    #[test]
    fn native_24k_sample_coordinates_are_not_confused_with_analysis_frames() {
        let p = projection(TEXT, TEXT, TEXT);
        let sig: Vec<_> = (0..38_400)
            .map(|i| {
                let ms = i / 24;
                if (500..850).contains(&ms) || (1050..1350).contains(&ms) {
                    0.
                } else {
                    (i as f32 * 0.08).sin() * 0.25
                }
            })
            .collect();
        let r = inspect(&p, &words(0.85), &sig, 24_000);
        assert_eq!(r.seams[0].status, Status::QuietBreak);
        assert_eq!(r.seams[0].evidence.as_ref().unwrap().asr_to_ms, 850);
    }

    #[test]
    #[ignore = "requires a local consented WAV and independently timed transcript manifest"]
    fn real_compound_takes_check_measured_and_unverified_seams() {
        use sha2::{Digest, Sha256};
        #[derive(serde::Deserialize)]
        struct Case {
            wav: std::path::PathBuf,
            sha256: String,
            text: String,
            words: Vec<(String, f64, f64)>,
            after: u32,
            expected: String,
        }
        let manifest = std::env::var_os("SPEECH_STUDIO_COMPOUND_QC_FIXTURES")
            .expect("set SPEECH_STUDIO_COMPOUND_QC_FIXTURES to the private JSON manifest");
        let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
        assert!(cases.iter().any(|c| c.expected == "quietBreak"));
        assert!(cases.iter().any(|c| c.expected == "unverified"));
        for c in cases {
            let bytes = std::fs::read(&c.wav).unwrap();
            let actual: String = Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(actual, c.sha256.to_ascii_lowercase());
            let (pcm, rate) = crate::audio::wavio::read_mono_f32(&c.wav).unwrap();
            let p = projection(&c.text, &c.text, &c.text);
            let report = inspect_until(&p, &c.words, &pcm, rate, &|| false).unwrap();
            let wire = evidence_row(&report);
            let row = wire["seams"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["after"] == c.after)
                .expect("fixture must contain the protected seam");
            assert_eq!(row["status"], c.expected);
        }
    }

    #[test]
    fn a_spaced_dash_is_not_eligible() {
        let text = "Да, в общем — то, что?";
        let r = inspect(
            &projection(text, text, text),
            &words(0.85),
            &signal(500..850),
            16000,
        );
        assert!(r.seams.is_empty() && r.punctuation.is_empty());
    }
}
