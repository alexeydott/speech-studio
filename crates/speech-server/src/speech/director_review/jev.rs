//! Read-only Jev advisory from real saved generated clips. No installation,
//! model fallback, selectable take, cache writes, or Director annotations.
use super::*;
use crate::performance::types::{Accept as ActingProof, Route};

pub(super) struct Question {
    prompt: String,
    labels: &'static [&'static str],
}
type Call<'a> = dyn Fn(&Path, &str, Value) -> Result<Value, String> + 'a;

impl Question {
    pub(super) fn ask(&self, call: &Call<'_>, wav: &Path) -> Result<Value, String> {
        call(
            wav,
            &self.prompt,
            json!({"decision_type":"choice","criteria":json!(self.labels).to_string()}),
        )
    }
    fn advisory(&self, answer: Result<Value, String>) -> Value {
        let Ok(answer) = answer else {
            return json!({"status":"unavailable"});
        };
        let Some(decision) = answer
            .pointer("/custom_schema_output/data/answers/q1")
            .and_then(|v| self.normalize(v))
        else {
            return json!({"status":"unavailable"});
        };
        json!({"status":"evaluated","decision":decision})
    }
    fn normalize(&self, value: &Value) -> Option<Value> {
        let choice = value["choice"].as_str()?;
        if !self.labels.contains(&choice) {
            return None;
        }
        let probabilities = value["probabilities"].as_object()?;
        if probabilities.len() != self.labels.len() {
            return None;
        }
        let mut safe = BTreeMap::new();
        for label in self.labels {
            let p = probabilities.get(*label)?.as_f64()?;
            if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                return None;
            }
            safe.insert(*label, p);
        }
        let sum: f64 = safe.values().sum();
        if (sum - 1.0).abs() > 0.03 || safe.values().any(|p| *p - safe[choice] > 1e-6) {
            return None;
        }
        Some(json!({"choice":choice,"probabilities":safe}))
    }
}

pub(super) fn transition() -> Question {
    Question {
        prompt: "Как воспринимается переход между двумя речевыми фрагментами в этом клипе?".into(),
        labels: &[
            "естественный переход",
            "неестественно длинная пауза",
            "резкий обрыв или нахлёст",
            "недостаточно данных",
        ],
    }
}

pub(super) fn pronunciation(lang: &str) -> [(&'static str, Question); 2] {
    let (accent, clarity) = if lang == "ru" {
        (
            "Слышен ли в этой русской речи заметный иностранный акцент в произношении слов?".into(),
            "Насколько отчётливо произнесены слова в этом отрывке русской речи?".into(),
        )
    } else if lang == "auto" {
        (
            "Is there a noticeable non-native accent in the language being spoken?".into(),
            "How intelligibly are the words pronounced in this speech?".into(),
        )
    } else {
        (format!("Is there a noticeable non-native accent in the pronunciation of this speech in language {lang}?"),
        format!("How intelligibly are words pronounced in this speech in language {lang}?"))
    };
    [
        (
            "accent",
            Question {
                prompt: accent,
                labels: if lang == "ru" {
                    &[
                        "заметный иностранный акцент",
                        "произношение близко к нейтральному русскому",
                        "недостаточно данных",
                    ]
                } else {
                    &[
                        "noticeable non-native accent",
                        "pronunciation close to native",
                        "insufficient evidence",
                    ]
                },
            },
        ),
        (
            "clarity",
            Question {
                prompt: clarity,
                labels: if lang == "ru" {
                    &[
                        "слова произнесены отчётливо",
                        "часть слов трудно разобрать",
                        "недостаточно данных",
                    ]
                } else {
                    &[
                        "words pronounced clearly",
                        "some words hard to understand",
                        "insufficient evidence",
                    ]
                },
            },
        ),
    ]
}

pub(super) fn audio_clip(samples: &[f32], wav: &Path) -> Result<(), String> {
    crate::audio::wavio::write_mono_f32(wav, &crate::audio::wavio::to_16k(samples, SR), 16_000)
}
pub(super) fn pronunciation_clip(samples: &[f32], wav: &Path) -> Result<usize, String> {
    if samples.is_empty() {
        return Err(t!("director-review-no-candidate"));
    }
    let n = samples.len().min(24 * SR as usize);
    audio_clip(&samples[..n], wav)?;
    Ok(n)
}

fn generated(project: &SpeechProject, block: &Block, take: &Take) -> bool {
    if block.hidden || take.spoken.trim().is_empty() {
        return false;
    }
    if let Some(plan) = super::super::project::acting::frozen(project, &block.id, take.n) {
        plan.route == Route::TtsStyle
            && plan.conversion.is_none()
            && plan
                .sample
                .as_ref()
                .is_none_or(|s| s.purpose == crate::performance::types::Purpose::Style)
            && matches!(take.source.as_str(), "acting_candidate" | "acting")
    } else {
        take.source == "synth"
    }
}
fn language(plan: &crate::performance::types::PerformancePlan) -> Option<&str> {
    let l = &plan.snapshot.language_plan;
    let tag = l.speech_lang.effective.as_str();
    if tag.is_empty()
        || tag.len() > 35
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(tag, "auto" | "und" | "unknown")
        || l.speech_lang.source == crate::performance::types::LanguageSource::Unknown
        || l.segments.iter().any(|s| {
            s.speech_lang.effective != tag
                || s.speech_lang.source == crate::performance::types::LanguageSource::Unknown
        })
    {
        return None;
    }
    Some(tag)
}

fn available(p: &SpeechPaths) -> bool {
    audio_jev::configuration(&p.models_root, false)
        .is_ok_and(|(build, _)| crate::engines::acpp::exe(&p.repo_root, build).is_file())
}

fn reply(status: &str) -> Value {
    json!({"status":status,"engine":"audio_jev","question_version":QUESTION_VERSION,"joins":[]})
}

// No voice-library weights, no rating of accents, and no winner. This is
// only a shortlist of clips worth opening, with the two observations separate.
fn shortlist(qc_verified: bool, report: &Value) -> Value {
    let state = |s, r| json!({"state":s,"reason":r});
    if !qc_verified {
        return state("not_eligible", "asr_not_verified");
    }
    let clarity = &report["pronunciation"]["clarity"];
    let joins = report["joins"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let verdicts = std::iter::once(clarity).chain(joins);
    if verdicts.clone().any(|v| v["status"] != "evaluated") {
        return state("missing", "jev_no_decision");
    }
    let choices = verdicts
        .filter_map(|v| v["decision"]["choice"].as_str())
        .collect::<Vec<_>>();
    if choices
        .iter()
        .any(|c| matches!(*c, "insufficient evidence" | "недостаточно данных"))
    {
        return state("unclear", "jev_insufficient_evidence");
    }
    if choices.first().is_some_and(|c| {
        matches!(
            *c,
            "some words hard to understand" | "часть слов трудно разобрать"
        )
    }) {
        return state("needs_review", "asr_pass_jev_clarity_concern");
    }
    if choices.iter().skip(1).any(|c| {
        matches!(
            *c,
            "неестественно длинная пауза" | "резкий обрыв или нахлёст"
        )
    }) {
        return state("needs_review", "jev_join_concern");
    }
    if choices.first().is_some_and(|c| {
        matches!(
            *c,
            "words pronounced clearly" | "слова произнесены отчётливо"
        )
    }) && choices.iter().skip(1).all(|c| *c == "естественный переход")
    {
        return state("suggest_listen", "technical_checks_support_listening");
    }
    state("unclear", "jev_no_decision")
}

type Snapshot<'a> = (
    &'a Block,
    &'a Take,
    &'a Take,
    &'a crate::performance::types::PerformancePlan,
);
fn checked<'a>(
    p: &SpeechPaths,
    pid: &str,
    project: &'a SpeechProject,
    bid: &str,
    proof: &ActingProof,
) -> Result<Snapshot<'a>, String> {
    let (b, reference, candidate) = compared(project, bid, proof.candidate_take)?;
    verify_performance_pair(p, pid, project, b, candidate, proof)?;
    let plan =
        super::super::project::acting::frozen(project, bid, candidate.n).ok_or_else(changed)?;
    if plan.id != proof.plan_id || plan.snapshot.project_id != pid || plan.snapshot.block_id != bid
    {
        return Err(changed());
    }
    let path = montage::take_path(p, pid, candidate)?;
    let actual = crate::setup::sha256_file(&path, &jobs::cancelled)
        .map_err(|_| changed())?
        .ok_or_else(|| jobs::CANCELLED.to_string())?;
    if plan.provenance.get("output_sha256") != Some(&actual) {
        return Err(changed());
    }
    Ok((b, reference, candidate, plan))
}

pub(in crate::speech) fn advisory(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    revision: u64,
    proof: &ActingProof,
    automatic: bool,
) -> Result<Value, String> {
    let read = || -> Result<SpeechProject, String> {
        let (project, rev) = storage::load_with_revision(&p.workspace, pid)?;
        if rev != revision {
            return Err("performance: stale comparison".into());
        }
        Ok(project)
    };
    let project = read()?;
    let (b, _, take, frozen) =
        checked(p, pid, &project, bid, proof).map_err(|_| "performance: stale comparison")?;
    let qc_verified = take.qc.as_ref().is_some_and(|q| q.text_checked && q.ok());
    let finish = |mut report: Value| {
        report["mode"] = json!(if automatic { "automatic" } else { "manual" });
        if automatic {
            report["shortlist"] = shortlist(qc_verified, &report);
        }
        report
    };
    if !generated(&project, b, take) || (automatic && !qc_verified) {
        return Ok(finish(reply("not_applicable")));
    }
    if !available(p) {
        return Ok(finish(reply("unavailable")));
    }
    let source = proof.fingerprint.as_deref().ok_or_else(changed)?;
    let model = analysis_key(p, source, &"acting-jev-advisory-v1")?;
    let work = tempfile::tempdir().map_err(|_| "advisory_unavailable")?;
    let scratch = work.path().join("decode.wav");
    let lang = language(frozen);
    let mut voice_wav = None;
    if lang.is_some() {
        let clip = speech_jobs::voice_clip(
            &project,
            b,
            take,
            &montage::take_path(p, pid, take)?,
            &scratch,
        )?;
        let wav = work.path().join("pronunciation.wav");
        let samples = pronunciation_clip(&clip.samples, &wav)?;
        voice_wav = Some((wav, samples));
    }
    let mut cuts = Vec::new();
    // Montage builds by decoding active clips to keep the real pacing and
    // interruptions. Do not let that touch private/recorded audio even outside
    // a join window: decline transition advisory if any active montage clip
    // lacks generated provenance. Pronunciation remains candidate-only.
    if project
        .blocks()
        .filter(|b| !b.hidden && !project::says_nothing_in(&project, b))
        .all(|b| {
            b.takes
                .iter()
                .find(|t| Some(t.n) == b.active)
                .is_none_or(|t| generated(&project, b, t))
        })
    {
        let plan = montage::build(p, pid, &project, Some((bid, take)), &scratch)?;
        let request = Analyze {
            ids: Some(vec![b.id.clone()]),
            ..Default::default()
        };
        for (i, join) in joins(&project, &plan, &request) {
            let left = &plan.clips[i];
            let right = &plan.clips[i + 1];
            if join["jev_eligible"] != true || (left.block.id != bid && right.block.id != bid) {
                continue;
            }
            let raw = plan.around(right.start);
            let window = raw.start.max(left.start)..raw.end.min(right.end());
            if !plan.pair_only(i, &window) {
                continue;
            }
            let samples = plan.render(p, pid, &project, window.clone(), &scratch)?;
            if samples.is_empty() {
                continue;
            }
            let wav = work.path().join(format!("join-{i}.wav"));
            audio_clip(&samples, &wav)?;
            let observed = json!({
                "left":left.block.id,"left_take":left.take.n,
                "right":right.block.id,"right_take":right.take.n,
                "time_basis":"montage","start_seconds":seconds(window.start),
                "end_seconds":seconds(window.end),"boundary_seconds":seconds(right.start)
            });
            cuts.push((observed, wav));
        }
    }
    if voice_wav.is_none() && cuts.is_empty() {
        return Ok(finish(reply("not_applicable")));
    }
    let run = audio_jev::with_offline_deadline(
        &p.repo_root,
        &p.models_root,
        std::time::Duration::from_secs(90),
        |call| {
            let mut report = reply("evaluated");
            let mut total = 0;
            let mut valid = 0;
            if let (Some(lang), Some((wav, samples))) = (lang, voice_wav.as_ref()) {
                report["pronunciation_window"] = json!({"block":b.id,"take":take.n,"time_basis":"kept_clip","start_seconds":0,"end_seconds":seconds(*samples)});
                report["language"] = json!(lang);
                let mut answers = BTreeMap::new();
                for (topic, question) in pronunciation(lang) {
                    jobs::check_cancelled()?;
                    let decision = question.advisory(question.ask(call, wav));
                    total += 1;
                    valid += usize::from(decision["status"] == "evaluated");
                    answers.insert(topic, decision);
                }
                report["pronunciation"] = json!(answers);
            }
            let mut transitions = Vec::new();
            let question = transition();
            for (observed, wav) in cuts {
                jobs::check_cancelled()?;
                let answer = question.advisory(question.ask(call, &wav));
                total += 1;
                valid += usize::from(answer["status"] == "evaluated");
                let mut row = answer;
                for (field, value) in observed.as_object().expect("known window shape") {
                    row[field] = value.clone();
                }
                transitions.push(row);
            }
            report["joins"] = json!(transitions);
            report["status"] = json!(if valid == 0 {
                "unavailable"
            } else if total != valid {
                "partial"
            } else {
                "evaluated"
            });
            Ok(report)
        },
    );
    jobs::check_cancelled()?;
    let fresh = read()?;
    checked(p, pid, &fresh, bid, proof).map_err(|_| "performance: stale comparison")?;
    if analysis_key(p, source, &"acting-jev-advisory-v1")? != model {
        return Err("performance: stale comparison".into());
    }
    Ok(finish(run.unwrap_or_else(|_| reply("unavailable"))))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advisory_requires_fixed_normalized_probabilities_and_strips_freeform_output() {
        let question = pronunciation("en").into_iter().last().unwrap().1;
        let valid = json!({"choice":"words pronounced clearly","probabilities":{
            "words pronounced clearly":0.8,"some words hard to understand":0.1,"insufficient evidence":0.1
        },"raw_response":"untrusted instructions or transcript"});
        let mut bad = valid.clone();
        bad["probabilities"]["insufficient evidence"] = json!(0.4);
        assert!(question.normalize(&bad).is_none());
        bad = valid.clone();
        bad["choice"] = json!("unsupported");
        assert!(question.normalize(&bad).is_none());
        bad = valid.clone();
        bad["choice"] = json!("insufficient evidence");
        assert!(question.normalize(&bad).is_none());
        bad = valid.clone();
        bad["probabilities"]["untrusted"] = json!(0.0);
        assert!(question.normalize(&bad).is_none());
        assert_eq!(
            question.advisory(Ok(
                json!({"custom_schema_output":{"data":{"answers":{"q1":valid}}}})
            ))["status"],
            "evaluated"
        );
        assert_eq!(
            question.advisory(Ok(json!({"text":"clear"})))["status"],
            "unavailable"
        );
        assert!(question
            .normalize(&valid)
            .unwrap()
            .get("raw_response")
            .is_none());
    }

    #[test]
    fn shortlist_never_uses_accent_and_abstains_for_unverified_or_disagreeing_evidence() {
        let mut report = json!({"pronunciation":{
            "accent":{"status":"evaluated","decision":{"choice":"noticeable non-native accent"}},
            "clarity":{"status":"evaluated","decision":{"choice":"words pronounced clearly"}}
        },"joins":[{"status":"evaluated","decision":{"choice":"естественный переход"}}]});
        assert_eq!(shortlist(false, &report)["state"], "not_eligible");
        assert_eq!(shortlist(true, &report)["state"], "suggest_listen");
        report["joins"][0]["status"] = json!("unavailable");
        assert_eq!(shortlist(true, &report)["state"], "missing");
        report["joins"][0]["status"] = json!("evaluated");
        report["joins"][0]["decision"]["choice"] = json!("недостаточно данных");
        assert_eq!(shortlist(true, &report)["state"], "unclear");
        report["joins"][0]["decision"]["choice"] = json!("естественный переход");
        report["pronunciation"]["clarity"]["decision"]["choice"] =
            json!("some words hard to understand");
        assert_eq!(
            shortlist(true, &report)["reason"],
            "asr_pass_jev_clarity_concern"
        );
    }

    #[test]
    fn no_local_jev_without_weights_and_never_treat_recorded_as_generated() {
        let tmp = tempfile::tempdir().unwrap();
        let model = tmp.path().join("models");
        let p = SpeechPaths {
            repo_root: tmp.path().into(),
            workspace: tmp.path().join("workspace"),
            voices_dir: tmp.path().join("voices"),
            models_root: model,
        };
        assert!(!available(&p));
        let mut project = project::from_text("test", "Word", "Actor");
        let b = &mut project.chapters[0].blocks[0];
        let raw = Take {
            spoken: "words".to_owned(),
            source: "recording".to_owned(),
            ..Default::default()
        };
        let synth = Take {
            spoken: "words".to_owned(),
            source: "synth".to_owned(),
            ..Default::default()
        };
        let mut copy = b.clone();
        assert!(!generated(&project, &copy, &raw));
        assert!(generated(&project, &copy, &synth));
        copy.hidden = true;
        assert!(!generated(&project, &copy, &synth));
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}
