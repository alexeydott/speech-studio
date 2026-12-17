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
const FLANK_WINDOW_MS: usize = 120;
const MIN_FLANK_SPEECH_MS: usize = 40;
const HZ_PER_MS: usize = features::RATE / 1000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    schema: u8,
    seams: Vec<Seam>,
    punctuation: Vec<Punctuation>,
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
) -> Option<Evidence> {
    let sample = |t: f64| (t * f64::from(rate)).round() as u32;
    let convert = |[from, to]: [f64; 2]| {
        analysis
            .native_interval(0..native_len, rate, sample(from)..sample(to))
            .ok()
    };
    let l = convert(left)?;
    let r = convert(right)?;
    let gap = l.end..r.start;
    if gap.start > gap.end {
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

    // Only a quiet run entirely within the attested ASR gap is evidence.
    // A long run straddling either boundary invalidates the inference instead
    // of being cropped into a conveniently short or long pause.
    let mut longest = None::<&Range<usize>>;
    for q in &quiet[quiet.partition_point(|q| q.samples.end <= gap.start)..] {
        if q.samples.start >= gap.end && (gap.start != gap.end || q.samples.start > gap.end) {
            break;
        }
        if q.samples.start < gap.start || q.samples.end > gap.end {
            if q.samples.len() >= EXTENDED_QUIET_MS * HZ_PER_MS {
                return None;
            }
            continue;
        }
        if longest.is_none_or(|prior| q.samples.len() > prior.len()) {
            longest = Some(&q.samples);
        }
    }
    Some(Evidence {
        asr_from_ms: (left[1] * 1000.).round() as u32,
        asr_to_ms: (right[0] * 1000.).round() as u32,
        quiet_from_ms: longest.map(|q| (q.start / HZ_PER_MS) as u32),
        quiet_to_ms: longest.map(|q| (q.end / HZ_PER_MS) as u32),
    })
}

/// All timings are relative to the supplied decoded take. Callers must
/// verify its identity/revision and exact reading before using this report.
pub(crate) fn inspect(
    projection: &Projection,
    words: &[(String, f64, f64)],
    pcm: &[f32],
    sample_rate: u32,
) -> Report {
    let mut out = Report {
        schema: 1,
        seams: vec![],
        punctuation: vec![],
    };
    if projection.protected_compounds.is_empty() {
        return out;
    }
    let native_len = u32::try_from(pcm.len()).ok();
    let checked = native_len.and_then(|n| {
        let bounds = [0., f64::from(n) / f64::from(sample_rate)];
        let words = line::compare(projection, words, Some(bounds), Some(bounds)).ok()?;
        if !words.exact() {
            return None;
        }
        let analysis = features::analyze_rhythm(pcm, sample_rate).ok()?;
        let quiet = analysis.gaps(&[], &[]).ok()?;
        Some((n, words, analysis, quiet))
    });
    let chars: Vec<_> = projection.source.chars().collect();
    for compound in &projection.protected_compounds {
        for &after in &compound.seams {
            let evidence = checked.as_ref().and_then(|(n, words, a, quiet)| {
                measure(
                    a,
                    quiet,
                    *n,
                    sample_rate,
                    words.observe_compound_words(after, compound.source)?,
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
                )
            });
            out.punctuation.push(Punctuation { after, evidence });
        }
    }
    out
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
        let crossing = inspect(&p, &words(0.85), &signal(450..850), 16000);
        assert_eq!(crossing.seams[0].status, Status::Unverified);
        let silent = inspect(&p, &words(0.85), &[0.; 1600 * HZ_PER_MS], 16000);
        assert_eq!(silent.seams[0].status, Status::Unverified);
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
