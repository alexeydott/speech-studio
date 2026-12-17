//! Post-choice diagnostics only. The K7 caller validates and rechecks the pair's
//! live fingerprint around this adapter. This module never writes a take or token.
use crate::audio::{media, wavio};
use crate::jobs::{cancelled, check_cancelled};
use crate::performance::{
    features, score,
    types::{digest, PerformancePlan},
};
use crate::speech::{
    jobs::{SpeechPaths, SR},
    project::{Block, SpeechProject, Take},
    review_montage::take_path,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::Path,
    sync::Mutex,
};

const LIMIT: u64 = 16 * 1024 * 1024;
const SECONDS: f64 = 8.;
static IN_FLIGHT: Mutex<()> = Mutex::new(());
const DISPLAY: &str = "performance: evidence unavailable";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum AudioStatus {
    Measured,
    Unavailable,
    OverBudget,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    UnmatchedControls,
    ManualReview,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Side {
    take: u32,
    audio_status: AudioStatus,
    contrast_db: Option<f64>,
    span_st: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::speech) struct Evidence {
    status: Status,
    sides: [Side; 2],
    authorizes_adoption: bool,
    comparison: Option<serde_json::Value>,
}

struct Observed {
    side: Side,
    source: String,
    retained: String,
    style: Option<features::StyleReport>,
}

fn interval(take: &Take) -> Option<(f64, f64)> {
    let [start, end] = take
        .cut
        .unwrap_or([0., ((take.duration * 1000.).ceil() + 1.) / 1000.]);
    // FFmpeg's existing range adapter has ms precision. Never claim a rounded cut was analyzed.
    let ms = |v: f64| (v * 1000.).round();
    (start.is_finite()
        && end.is_finite()
        && start >= 0.
        && end > start
        && end <= SECONDS
        && (end - start) >= 0.001
        && [start, end]
            .into_iter()
            .all(|v| ((v * 1000.) - ms(v)).abs() < 1e-8))
    .then_some((start, end))
}

fn copy_source(input: &Path, mut output: File) -> Result<Option<String>, String> {
    let mut r = File::open(input).map_err(|_| DISPLAY)?;
    if r.metadata().map_err(|_| DISPLAY)?.len() > LIMIT {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut len = 0u64;
    loop {
        check_cancelled()?;
        let n = r.read(&mut buf).map_err(|_| DISPLAY)?;
        if n == 0 {
            break;
        }
        len += n as u64;
        if len > LIMIT {
            return Ok(None);
        }
        output.write_all(&buf[..n]).map_err(|_| DISPLAY)?;
        hash.update(&buf[..n]);
    }
    output.flush().map_err(|_| DISPLAY)?;
    Ok(Some(format!("{:x}", hash.finalize())))
}

fn observe(
    p: &SpeechPaths,
    pid: &str,
    t: &Take,
    plan: Option<&PerformancePlan>,
) -> Result<Observed, String> {
    let mut o = Observed {
        side: Side {
            take: t.n,
            audio_status: AudioStatus::Unavailable,
            contrast_db: None,
            span_st: None,
        },
        source: String::new(),
        retained: String::new(),
        style: None,
    };
    let Some((a, z)) = interval(t) else {
        if t.cut.map_or(t.duration, |c| c[1]) > SECONDS {
            o.side.audio_status = AudioStatus::OverBudget;
        }
        return Ok(o);
    };
    let path = take_path(p, pid, t)?;
    let parent = path
        .parent()
        .ok_or(DISPLAY)?
        .canonicalize()
        .map_err(|_| DISPLAY)?;
    let path = path.canonicalize().map_err(|_| DISPLAY)?;
    if path.parent() != Some(parent.as_path()) || !path.is_file() {
        return Err(DISPLAY.into());
    }
    // Freeze exact bytes locally before decoding. Avoid handing an external playlist to ffmpeg.
    let tmp = tempfile::tempdir().map_err(|_| DISPLAY)?;
    let src = tmp.path().join("source");
    let Some(hash) = copy_source(&path, File::create(&src).map_err(|_| DISPLAY)?)? else {
        o.side.audio_status = AudioStatus::OverBudget;
        return Ok(o);
    };
    let mut magic = [0u8; 12];
    if File::open(&src)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_err()
        || !(magic.starts_with(b"fLaC") || (magic.starts_with(b"RIFF") && &magic[8..] == b"WAVE"))
    {
        return Ok(o);
    }
    check_cancelled()?;
    let wav = tmp.path().join("retained.wav");
    if media::slice_window(&src, &wav, a, z, SR).is_err() {
        return Ok(o);
    }
    check_cancelled()?;
    let limit = (SECONDS * SR as f64) as usize;
    let Ok((pcm, rate)) = wavio::read_mono_f32_head(&wav, limit + 1) else {
        return Ok(o);
    };
    let expected = ((z - a) * rate as f64).round() as usize;
    if pcm.is_empty()
        || pcm.len() > limit
        || rate != SR
        || pcm.len().abs_diff(expected)
            > if t.cut.is_some() {
                1
            } else {
                SR as usize / 500 + 1
            }
    {
        return Ok(o);
    }
    let mut retained = Sha256::new();
    retained.update(hash.as_bytes());
    for x in [
        rate.to_le_bytes().as_slice(),
        a.to_le_bytes().as_slice(),
        z.to_le_bytes().as_slice(),
    ] {
        retained.update(x);
    }
    for &v in &pcm {
        retained.update(v.to_le_bytes());
    }
    o.retained = format!("{:x}", retained.finalize());
    o.source = hash;
    let non_tonal = plan
        .filter(|p| authentic(t, p, &o.source))
        .is_some_and(|p| {
            let l = &p.snapshot.language_plan;
            l.speech_lang.effective == "ru" && l.segments.is_empty()
        });
    let tone = if non_tonal {
        features::Tone::NonTonal
    } else {
        features::Tone::Review
    };
    if let Ok(report) = features::analyze_until(&pcm, rate, cancelled)
        .and_then(|a| a.style(&o.retained, tone, non_tonal))
    {
        o.side.contrast_db = report.features.get("contrast_db").map(|x| x.low);
        o.side.span_st = report.features.get("span_st").map(|x| x.low);
        if o.side.contrast_db.is_some() || o.side.span_st.is_some() {
            o.side.audio_status = AudioStatus::Measured;
        }
        o.style = Some(report);
    }
    check_cancelled()?;
    Ok(o)
}

fn plan<'a>(p: &'a SpeechProject, b: &Block, t: &Take) -> Option<&'a PerformancePlan> {
    let perf = p.performance.as_ref()?;
    let meta = perf
        .takes
        .as_ref()?
        .iter()
        .find(|x| x.block_id == b.id && x.take == t.n)?;
    perf.plans.as_ref()?.iter().find(|x| x.id == meta.plan_id)
}

fn authentic(t: &Take, p: &PerformancePlan, source: &str) -> bool {
    let mut candidate = t.clone();
    if candidate.source == "acting" {
        candidate.source = "acting_candidate".into();
        candidate.key = format!("audition:{}", p.id);
    }
    !source.is_empty()
        && p.provenance
            .get("output_sha256")
            .is_some_and(|s| s == source)
        && serde_json::to_string(&candidate).ok().is_some_and(|s| {
            p.provenance
                .get("take")
                .is_some_and(|key| *key == digest(&s))
        })
}

fn pair<'a>(a: &'a PerformancePlan, b: &'a PerformancePlan) -> Option<(&'a str, u32)> {
    let control = a.provenance.get("style_pair_control")?;
    let budget = a.provenance.get("style_pair_budget")?;
    let arm = |p: &PerformancePlan| {
        p.provenance
            .get("style_pair_arm")
            .map(String::as_str)
            .unwrap_or("")
            == "neutral"
    };
    let known = |p: &PerformancePlan| {
        p.provenance
            .get("style_pair_arm")
            .is_some_and(|x| matches!(x.as_str(), "neutral" | "style"))
    };
    (control.len() == 64
        && control.bytes().all(|v| v.is_ascii_hexdigit())
        && b.provenance.get("style_pair_control") == Some(control)
        && b.provenance.get("style_pair_budget") == Some(budget)
        && known(a)
        && known(b)
        && arm(a) != arm(b)
        && a.engine == b.engine
        && a.voice_id == b.voice_id
        && a.snapshot.voice_fingerprint == b.snapshot.voice_fingerprint
        && a.snapshot.references == b.snapshot.references
        && a.snapshot.reference_mode == b.snapshot.reference_mode
        && a.snapshot.neighbors_hash == b.snapshot.neighbors_hash
        && a.snapshot.language_plan == b.snapshot.language_plan)
        .then_some(())?;
    Some((control, budget.parse::<u32>().ok().filter(|n| *n >= 2)?))
}

fn measured<'a>(
    t: &'a Take,
    o: &'a Observed,
    c: score::Control<'a>,
    spans: &'a [score::Span<'a>],
) -> score::Take<'a> {
    use score::Review::Missing;
    // Authentic full-file QC can contribute its check flag. No claims of listener approval,
    // continuity, independent speaker enrollment, or per-axis calibrated targets.
    let text_checked = t.cut.is_none() && t.qc.as_ref().is_some_and(|q| q.text_checked);
    score::Take {
        control: c,
        saved: &o.retained,
        measured: &o.retained,
        spans,
        events: &[],
        embedding: None,
        quality: score::Quality {
            fresh: true,
            acoustic: Missing,
            text_checked,
            linked_transition: t.alignment.is_some(),
        },
        listening: score::Listening {
            language: Missing,
            accent: Missing,
            pronunciation: Missing,
            diction: Missing,
            neighbors: Missing,
        },
        observations: o.style.as_ref().map_or_else(
            score::Observations::default,
            score::Observations::from_style,
        ),
    }
}

fn span<'a>(t: &'a Take, p: &'a PerformancePlan) -> score::Span<'a> {
    let profile = &p.snapshot.language_plan;
    let profile = if profile.segments.is_empty() {
        &profile.profile.id
    } else {
        ""
    };
    let heard =
        t.qc.as_ref()
            .filter(|q| t.cut.is_none() && q.text_checked && !q.heard.trim().is_empty());
    score::Span {
        profile,
        prepared: &t.spoken,
        heard: heard.map(|q| q.heard.as_str()),
        aligned: heard.is_some(),
    }
}

pub(in crate::speech) fn after_choice(
    p: &SpeechPaths,
    pid: &str,
    project: &SpeechProject,
    block: &Block,
    reference: &Take,
    candidate: &Take,
) -> Result<Evidence, String> {
    let _guard = IN_FLIGHT.try_lock().map_err(|_| DISPLAY)?;
    let pa = plan(project, block, reference);
    let pb = plan(project, block, candidate);
    let a = observe(p, pid, reference, pa)?;
    let b = observe(p, pid, candidate, pb)?;
    let mut status = Status::UnmatchedControls;
    let mut comparison = None;
    if let Some((pa, pb)) = pa
        .zip(pb)
        .filter(|(x, y)| authentic(reference, x, &a.source) && authentic(candidate, y, &b.source))
    {
        if let Some((base, render_budget)) = pair(pa, pb)
            .filter(|_| reference.seed == candidate.seed && reference.spoken == candidate.spoken)
        {
            status = Status::ManualReview;
            let c = score::Control {
                base,
                render_budget,
                voice: &pa.snapshot.voice_fingerprint,
                reference: base,
                cohort: "uncalibrated",
            };
            let left = [span(reference, pa)];
            let right = [span(candidate, pb)];
            let absent = score::Identity {
                target: score::Reference {
                    wav_hash: "",
                    vector: &[],
                    independent: false,
                },
                actor: None,
                same_speaker: false,
                calibration: None,
            };
            let data = score::compare(
                &measured(reference, &a, c, &left),
                &measured(candidate, &b, c, &right),
                &absent,
                &BTreeMap::new(),
                cancelled,
            );
            check_cancelled()?;
            comparison = data
                .ok()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|_| DISPLAY)?;
        }
    }
    Ok(Evidence {
        status,
        sides: [a.side, b.side],
        authorizes_adoption: false,
        comparison,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_rounding_and_oversized_windows() {
        let mut t = Take {
            duration: 2.0,
            ..Take::default()
        };
        assert_eq!(interval(&t), Some((0., 2.001)));
        t.cut = Some([0.001, 1.567]);
        assert_eq!(interval(&t), Some((0.001, 1.567)));
        for cut in [
            [0.0011, 2.],
            [-0.1, 2.],
            [0., 8.1],
            [1., f64::NAN],
            [1., 1.],
        ] {
            t.cut = Some(cut);
            assert!(interval(&t).is_none());
        }
    }
    #[test]
    fn source_snapshot_hashes_the_bytes_copied() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        std::fs::write(&a, b"test").unwrap();
        let hash = copy_source(&a, File::create(&b).unwrap()).unwrap().unwrap();
        assert_eq!(hash, digest("test"));
        std::fs::write(a, b"changed").unwrap();
        assert_eq!(std::fs::read(b).unwrap(), b"test");
    }
}
