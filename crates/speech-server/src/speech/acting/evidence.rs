//! Post-choice diagnostics only. The K7 caller validates and rechecks the pair's
//! live fingerprint around this adapter. This module never writes a take or token.
use super::raw_take::decode_kept_take_hashed;
use crate::jobs::{cancelled, check_cancelled};
use crate::performance::{
    features, score,
    types::{digest, PerformancePlan},
};
use crate::speech::{
    jobs::SpeechPaths,
    project::{Block, SpeechProject, Take},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Mutex};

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
    #[serde(skip_serializing_if="Option::is_none")]
    measured_quiet:Option<crate::speech::jobs::acting::target_rhythm::MeasuredQuiet>,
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

fn within_budget(take: &Take) -> bool {
    let length = take.cut.map_or(take.duration, |[a, z]| z - a);
    length.is_finite() && length > 0. && length <= SECONDS && take.bytes <= LIMIT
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
            measured_quiet: None,
        },
        source: String::new(),
        retained: String::new(),
        style: None,
    };
    if !within_budget(t) {
        o.side.audio_status = AudioStatus::OverBudget;
        return Ok(o);
    }
    let (pcm, rate, hash) = match decode_kept_take_hashed(p, pid, t, LIMIT) {
        Ok(x) => x,
        Err(reason) => {
            check_cancelled()?;
            if reason == "sample_limit" {
                o.side.audio_status = AudioStatus::OverBudget;
            }
            return Ok(o);
        }
    };
    if pcm.len() as f64 > SECONDS * f64::from(rate) {
        o.side.audio_status = AudioStatus::OverBudget;
        return Ok(o);
    }
    let mut retained = Sha256::new();
    retained.update(hash.as_bytes());
    retained.update(rate.to_le_bytes());
    if let Some([a, z]) = t.cut {
        retained.update([1]);
        retained.update(a.to_le_bytes());
        retained.update(z.to_le_bytes());
    } else {
        retained.update([0]);
    }
    for &v in &pcm {
        retained.update(v.to_le_bytes());
    }
    o.retained = retained.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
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
    let mut a = observe(p, pid, reference, pa)?;
    let mut b = observe(p, pid, candidate, pb)?;
    for (side,take,plan) in [(&mut a.side,reference,pa),(&mut b.side,candidate,pb)] {
        if !plan.is_some_and(|p|p.provenance.contains_key("style_quiet_result")) {continue;}
        let src=crate::speech::review_montage::take_path(p,pid,take)?;
        side.measured_quiet=crate::speech::jobs::acting::target_rhythm::verified_output(project,block,take,&src,true)?
            .map(|verified|verified.result);
    }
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
    fn refuses_oversized_windows_without_truncation() {
        let mut t = Take {
            duration: 9.0,
            ..Take::default()
        };
        assert!(!within_budget(&t));
        t.cut = Some([0.012345, 8.012345]);
        assert!(within_budget(&t));
        t.cut = Some([0.012345, 8.012346]);
        assert!(!within_budget(&t));
        t.cut = Some([0., f64::NAN]);
        assert!(!within_budget(&t));
    }
}
