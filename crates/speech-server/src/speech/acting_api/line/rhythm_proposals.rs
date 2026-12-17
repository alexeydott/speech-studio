//! Cross-text pause suggestions derived from the target's own baseline.
//! Suggestions are read-only; they are not a Line edit or render receipt.
use super::*;
use crate::performance::types::{Origin, StyleRevision};
use crate::speech::{acting::raw_take, jobs, project::Take};

const MAX_SUGGESTIONS: usize = 16;

#[derive(Clone, Copy)]
enum Class {
    Clause,
    Sentence,
}

impl Class {
    fn name(self) -> &'static str {
        match self {
            Self::Clause => "clause",
            Self::Sentence => "sentence",
        }
    }
    fn axis(self) -> &'static str {
        match self {
            Self::Clause => "rhythm_clause_pause_ratio",
            Self::Sentence => "rhythm_sentence_pause_ratio",
        }
    }
}

fn class(chars: &[char]) -> Option<Class> {
    // No guessed semantic matches: pure punctuation/whitespace is the only
    // supported class marker here. Markup, readings and quote syntax stay manual.
    let mut class = None;
    for &mark in chars {
        match mark {
            '.' | '!' | '?' | '。' | '！' | '？' => class = Some(Class::Sentence),
            ',' | ';' | ':' | '，' | '、' | '；' | '：' => {
                if class.is_none() {
                    class = Some(Class::Clause);
                }
            }
            c if c.is_whitespace() => {}
            _ => return None,
        }
    }
    class
}

fn ratio(style: &StyleRevision, class: Class) -> Option<f64> {
    let f = style.features.get(class.axis())?;
    if !(f.origin == Origin::Measured
        && f.confidence.is_finite()
        && f.confidence > 0.
        && f.low == f.high
        && (0.5..=2.).contains(&f.low)
        && f.observations.len() == 2
        && f.observations[0] != f.observations[1])
    {return None;}
    let factor=match style.analyzer_version.as_str() {
        crate::performance::features::RELATIVE_RHYTHM_V2 => f.low,
        crate::performance::features::RELATIVE_RHYTHM_V1 => {
            // Old profiles stored a relative *share*. Convert only when the
            // exact same recording pair supplied a valid measured active pace.
            let p=style.features.get("pace_ratio")?;
            if p.origin!=Origin::Measured || p.observations!=f.observations || p.low!=p.high
                || !p.low.is_finite() || p.low<=0. || !p.confidence.is_finite() || p.confidence<=0. {return None;}
            f.low/p.low
        }
        _=>return None,
    };
    (0.5..=2.).contains(&factor).then_some(factor)
}

fn quiet_frames(gap: [f64; 2], pcm: &[f32], rate: u32) -> Option<usize> {
    if !(8000..=96000).contains(&rate) {
        return None;
    }
    let frame = |sec: f64| (sec * f64::from(rate)).round() as usize;
    let part = pcm.get(frame(gap[0])..frame(gap[1]))?;
    // At least one unambiguous quiet run, within the two lexical timings.
    // The threshold is the existing local quiet threshold used by Line.
    let minimum = rate as usize * 60 / 1000;
    let mut runs = part
        .split(|x| x.abs() > 0.0001 || !x.is_finite())
        .filter(|run| run.len() >= minimum);
    let length = runs.next()?.len();
    if runs.next().is_some() {
        return None;
    }
    Some(length)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Proposal {
    after: u32,
    ms: u32,
    kind: &'static str,
    baseline_ms: u32,
    #[serde(skip)]
    pure: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    trial: Option<String>,
}

fn propose(
    p: &Projection,
    timed: &[(String, f64, f64)],
    pcm: &[f32],
    rate: u32,
    style: &StyleRevision,
    locked: &[u32],
) -> Vec<Proposal> {
    let cut = Some([0., pcm.len() as f64 / f64::from(rate)]);
    let Ok(alignment) = align::compare(p, timed, cut, cut) else {
        return vec![];
    };
    if !alignment.exact() {
        return vec![];
    }
    let chars: Vec<_> = p.source.chars().collect();
    let mut previous_after = None;
    alignment
        .changes
        .windows(2)
        .filter_map(|pair| {
            let after = pair[0].source?[1];
            let right = pair[1].source?[0];
            if previous_after.is_some_and(|previous| after <= previous)
                || locked.contains(&after)
                || p.pause(after).is_err()
            {
                return None;
            }
            let kind = class(chars.get(after as usize..right as usize)?)?;
            let factor = ratio(style, kind)?;
            // A punctuation/noise token can sit between two matching lexical
            // words. Its own timed audio does not belong to a verified pause.
            let neighbors @ [left, right] = alignment.observe_punctuation_words(after)?;
            let baseline_frames = quiet_frames([left[1], right[0]], pcm, rate)?;
            let exact_ms=baseline_frames as f64*1000./f64::from(rate);
            let baseline_ms = exact_ms.round() as u32;
            let projected_ms=exact_ms*factor;
            let ms = projected_ms.round() as u32;
            // Do not clip an extreme style into a different requested rhythm.
            if !(100..=2000).contains(&ms)
                || !(100..=2000).contains(&baseline_ms)
                || ms.abs_diff(baseline_ms) < 30
            {
                return None;
            }
            previous_after = Some(after);
            Some(Proposal {
                after,
                ms,
                kind: kind.name(),
                baseline_ms,
                pure: engine::target_rhythm::isolated_words(&alignment,after).is_some()
                    && (30.0..=600.).contains(&(projected_ms-exact_ms))
                    && engine::target_rhythm::pure_gap(pcm,rate,neighbors).is_some_and(|gap|
                        gap.len()==baseline_frames && engine::target_rhythm::eligible_frames(gap.len(),rate,ms)),
                trial: None,
            })
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}

fn unavailable(reason: &'static str) -> Value {
    json!({"status":"unavailable","suggestions":[],"reason":reason})
}

fn preset_trial_blocker(settings:&project::QcSettings)->Option<&'static str>{
    settings.similarity.then_some("acting_similarity_reference_required")
}

fn usable_take(take: &Take, text: &str, spoken: &str, voice: &str) -> bool {
    raw_take::timing_candidate(take)
        && take.text == text
        && take.spoken == spoken
        && take.voice == voice
        && take
            .qc
            .as_ref()
            .is_some_and(|q| q.ok() && q.text_checked && !q.timed.is_empty())
}

pub(super) fn dispatch(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    if !e.line_enabled {
        return Err(Error::Missing);
    }
    let bid = field(v, "block")?;
    let style_rev = field(v, "style_rev")?;
    let project = current(st, s)?;
    let block = project
        .blocks()
        .find(|b| b.id == bid && !b.hidden)
        .ok_or(Error::Missing)?;
    let ids_match = |style: &StyleRevision| format!("{}@{}", style.id, style.rev) == style_rev;
    let style = project
        .performance
        .as_ref()
        .and_then(|p| p.styles.as_ref())
        .and_then(|styles| styles.iter().find(|s| ids_match(s)))
        .cloned()
        .or_else(|| {
            let draft = e.draft.lock().ok()?;
            draft
                .as_ref()
                .filter(|d| d.revision == s.expected_revision)?
                .style
                .as_ref()
                .filter(|s| ids_match(s))
                .cloned()
        });
    let Some(style) = style.filter(|s| {
        s.purpose == Purpose::Style && crate::performance::features::relative_rhythm_version(&s.analyzer_version)
    }) else {
        return Ok(unavailable("style_required"));
    };
    let profile = match style.sample_lang.split('-').next() {
        Some("ru") => "ru@1",
        Some("zh") => "zh@1",
        _ => return Ok(unavailable("wrong_language")),
    };
    let binding = crate::speech::project::acting::binding(&project, block);
    let frozen = binding.and_then(|b| b.language_plan.as_ref());
    let role = project.performance.iter().flat_map(|p| p.characters.iter().flatten())
        .find(|c| c.speaker == block.speaker);
    let spoken = frozen.map(|l| l.speech_lang.effective.as_str())
        .or_else(|| (!block.lang.is_empty()).then_some(block.lang.as_str()))
        .or_else(|| role.and_then(|c| c.speech_lang.as_deref()))
        .unwrap_or_else(|| project.lang_of(block));
    if !matches!(spoken, "" | "auto" | "und") && spoken != style.sample_lang {
        return Ok(unavailable("wrong_language"));
    }
    let pause_locked = |key: &String| key == "pause" || key.starts_with("pause:");
    if binding.is_some_and(|b| b.locks.iter().flatten().any(pause_locked))
        || role.is_some_and(|role| role.locks.iter().any(pause_locked))
        || !block.direction.trim().is_empty()
        || block.pause_ms.is_some()
        || binding.is_some_and(|b| b.intent.is_some())
        || speech_text::markup::has_explicit_pause(&block.text)
        || binding.is_some_and(|b| b.axes.iter().flatten().any(|(key, _)| key.starts_with("pause:")))
    {
        return Ok(unavailable("author_constraint"));
    }
    if block.own_ref.is_some() || crate::speech::text::visible(&block.text) != block.text {
        return Ok(unavailable("baseline_required"));
    }
    let Some(voice) = project.voice_of(block) else {
        return Ok(unavailable("baseline_required"));
    };
    let Some(take) = block
        .active
        .and_then(|n| block.takes.iter().find(|t| t.n == n))
    else {
        return Ok(unavailable("baseline_required"));
    };
    if !raw_take::timing_candidate(take) || take.text != block.text || take.voice != voice {
        return Ok(unavailable("baseline_required"));
    }
    let Some(qc) = take.qc.as_ref().filter(|q| q.ok() && q.text_checked && !q.timed.is_empty()) else {
        return Ok(unavailable("baseline_required"));
    };
    let Some(proof) = qc.timing_proof.as_ref() else {
        return Ok(unavailable("timing_unverified"));
    };
    let src = match source(st, s, bid, profile, None) {
        Err(Error::Conflict) => return Err(Error::Conflict),
        Err(Error::Sample(code)) if code == "wrong_language" => return Ok(unavailable("wrong_language")),
        Err(_) => return Ok(unavailable("baseline_required")),
        Ok(src) => src,
    };
    if src.seed.language_plan.speech_lang.effective != style.sample_lang {
        return Ok(unavailable("wrong_language"));
    }
    if src.projection.source != block.text || !src.seed.language_plan.segments.is_empty() {
        return Ok(unavailable("baseline_required"));
    }
    let paths = api::paths(st);
    if !usable_take(take, &block.text, &crate::speech::text::visible(&src.projection.engine), &voice)
        || !jobs::block_key(&paths, &project, block).is_ok_and(|key| key == take.key)
    {
        return Ok(unavailable("baseline_required"));
    }
    let Ok(source) = raw_take::decode_kept_take_with_native_evidence(&paths, &s.pid, take, 8 * 1024 * 1024, &|| e.check().is_err()) else {
        return Ok(unavailable("timing_unverified"));
    };
    if source.native_channels != 1 || !source.native_channels_admissible
        || crate::audio::qc::timing_proof(&source.digest, &style.sample_lang, &qc.timed).as_ref() != Some(proof)
    {
        return Ok(unavailable("timing_unverified"));
    }
    let locked: Vec<_> = src
        .opts
        .binding
        .pauses
        .iter()
        .flatten()
        .map(|p| p.after)
        .collect();
    let mut suggestions = propose(
        &src.projection,
        &qc.timed,
        &source.pcm,
        source.rate,
        &style,
        &locked,
    );
    current(st, s)?;
    e.check()?;
    if suggestions.is_empty() {
        return Ok(unavailable("no_verified_boundary"));
    }
    let mut trials = Vec::new();
    let mut trial_reason=None;
    let profile_digest=style_measure::fingerprint(&style)?;
    let target_words=style_measure::wording(&src.projection.pronounced);
    let fresh_profile=e.line.lock().map_err(|_|Error::Busy)?.measured_styles.iter()
        .any(|(measured,source_words)| *measured==profile_digest && *source_words!=target_words);
    if fresh_profile && style.analyzer_version==crate::performance::features::RELATIVE_RHYTHM_V2
        && project.engine_of(block)=="supertonic" && style.sample_lang.split('-').next()==Some("ru")
        && src.seed.language_plan.speech_lang.engine_code.as_deref()==Some("ru")
    {
        let projection = Arc::new(src.projection);
        for p in &mut suggestions {
            if p.pure && engine::target_rhythm::eligible_extension(p.baseline_ms,p.ms) {
                if let Some(reason)=preset_trial_blocker(&project.settings.qc) {
                    trial_reason=Some(reason);
                    continue;
                }
                let token = Uuid::new_v4().simple().to_string();
                trials.push((token.clone(),engine::target_rhythm::Goal {
                    project:s.pid.clone(), block:bid.into(), revision:s.expected_revision,
                    style:style_rev.into(), voice:voice.clone(), lang:style.sample_lang.clone(),
                    take:take.n, audio:source.digest.clone(), timing_proof:proof.clone(), projection:projection.clone(),
                    after:p.after, base_ms:p.baseline_ms, target_ms:p.ms,
                }));
                p.trial=Some(token);
            }
        }
    }
    e.line.lock().map_err(|_| Error::Busy)?.rhythm_trials=trials;
    let mut result=json!({"status":"ready","suggestions":suggestions});
    if let Some(reason)=trial_reason {result["trialReason"]=json!(reason);}
    Ok(result)
}

pub(in crate::speech::acting_api) fn prepare_trial(st:&AppState,e:&Editor,s:&Scope,v:&Value, ticket:&mut render::Ticket) -> Result<(),Error> {
    let req = v.get("rhythm_trial").ok_or(Error::Invalid)?;
    let token = req.get("token").and_then(Value::as_str).ok_or(Error::Invalid)?;
    if req.as_object().map(|x|x.len())!=Some(2) || req["format"]!=engine::target_rhythm::FORMAT
        || v.get("variant").is_some() || v.get("reference_mode").is_some() || v.get("instruction_language").is_some()
        || v["edit"]["target"]!="block" || v["edit"]["axesOff"].as_array().is_some_and(|a|!a.is_empty()) {
        return Err(Error::Invalid);
    }
    let goal={
        let mut state=e.line.lock().map_err(|_|Error::Busy)?;
        let i=state.rhythm_trials.iter().position(|(key,g)| key==token && g.project==s.pid && g.revision==s.expected_revision
            && v["block"]==g.block && v["edit"]["styleRev"]==g.style).ok_or(Error::Conflict)?;
        state.rhythm_trials.swap_remove(i).1
    };
    current(st,s)?; e.check()?;
    engine::target_rhythm::attach(Arc::get_mut(ticket).ok_or(Error::Busy)?,goal).map_err(plans::failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::types::Feature;
    const SR: u32 = 16_000;

    #[test]
    fn baseline_excludes_directed_takes_and_proof_binds_audio_language_and_timings() {
        let timed = ru_timed();
        let mut take = Take {
            source: "synth".into(), text: "Text".into(), spoken: "Text".into(),
            voice: "voice".into(), duration: 1., native_speed: 1., fit_stretch: 1.,
            qc: Some(crate::audio::qc::Check {
                text_checked: true, passed: true, timed: timed.clone(), ..Default::default()
            }), ..Default::default()
        };
        assert!(usable_take(&take, "Text", "Text", "voice"));
        assert!(take.qc.as_ref().unwrap().timing_proof.is_none());
        take.direction = "Whisper".into();
        assert!(!usable_take(&take, "Text", "Text", "voice"));
        let proof = crate::audio::qc::timing_proof;
        let original = proof("file-a", "ru", &timed);
        assert!(original.is_some());
        assert_ne!(original, proof("file-b", "ru", &timed));
        assert_ne!(original, proof("file-a", "zh", &timed));
        let mut changed = timed;
        changed[0].1 += 0.01;
        assert_ne!(original, proof("file-a", "ru", &changed));
    }

    fn projection(text: &str, lang: &str) -> Projection {
        let opts = speech_text::prep::Opts {
            lang,
            voice: None,
            engine: "qwen3-tts",
            entries: &[],
            normalize: true,
            normalize_off: &[],
        };
        Projection::from_prepared(text, &opts, text, text).unwrap()
    }

    fn style(value: f64) -> StyleRevision {
        StyleRevision {
            id: "draft".into(),
            rev: 1,
            name: "style".into(),
            sample_lang: "ru".into(),
            purpose: Purpose::Style,
            analyzer_version: crate::performance::features::RELATIVE_RHYTHM_V2.into(),
            features: [(
                Class::Clause.axis().into(),
                Feature {
                    low: value,
                    high: value,
                    confidence: 1.,
                    origin: Origin::Measured,
                    observations: vec!["one".into(), "two".into()],
                },
            )]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn target_quiet_legacy_share_requires_the_same_measured_pace_pair() {
        let mut legacy=style(1.25);
        legacy.analyzer_version=crate::performance::features::RELATIVE_RHYTHM_V1.into();
        assert!(ratio(&legacy,Class::Clause).is_none());
        let pace=legacy.features[Class::Clause.axis()].clone();
        legacy.features.insert("pace_ratio".into(),pace);
        assert_eq!(ratio(&legacy,Class::Clause),Some(1.));
        legacy.features.get_mut("pace_ratio").unwrap().observations[1]="third".into();
        assert!(ratio(&legacy,Class::Clause).is_none());
    }

    #[test]
    fn target_quiet_presets_never_offer_a_trial_when_similarity_needs_a_recording() {
        let mut q=project::QcSettings::default();q.similarity=true;
        assert_eq!(preset_trial_blocker(&q),Some("acting_similarity_reference_required"));
        assert!(q.similarity);
        q.similarity=false;assert_eq!(preset_trial_blocker(&q),None);
    }

    fn ru_timed() -> Vec<(String, f64, f64)> {
        [
            ("Да", 0.1, 0.2),
            ("сейчас", 0.5, 0.72),
            ("потом", 0.8, 0.98),
        ]
        .map(|(w, a, b)| (w.into(), a, b))
        .to_vec()
    }

    fn pcm() -> Vec<f32> {
        let mut result = vec![0.2; SR as usize];
        result[SR as usize / 4..SR as usize / 2].fill(0.);
        result
    }

    #[test]
    fn same_profile_uses_own_gap_and_offsets_on_different_text() {
        let a = projection("Да, сейчас потом.", "ru");
        let mut timed = ru_timed();
        let mut samples = pcm();
        let suggestions = propose(&a, &timed, &samples, SR, &style(1.6), &[]);
        assert_eq!(
            json!(suggestions),
            json!([{
                "after":2, "ms":400, "kind":"clause", "baselineMs":250
            }])
        );
        let b = projection("Стой, подожди потом.", "ru");
        timed[0].0 = "Стой".into();
        timed[1].0 = "подожди".into();
        timed[1].1 = 0.4;
        samples[(SR as f64 * 0.4).round() as usize..SR as usize / 2].fill(0.2);
        assert_eq!(
            json!(propose(&b, &timed, &samples, SR, &style(1.6), &[])),
            json!([{
                "after":4, "ms":240, "kind":"clause", "baselineMs":150
            }])
        );
    }

    #[test]
    fn rejects_word_substitution_clipped_ratio_no_quiet_and_existing_manual_anchor() {
        let p = projection("Да, сейчас потом.", "ru");
        let timed = ru_timed();
        let samples = pcm();
        assert!(propose(&p, &timed, &samples, SR, &style(1.6), &[2]).is_empty());
        assert!(propose(&p, &timed, &samples, SR, &style(7.), &[]).is_empty());
        assert!(propose(&p, &timed, &vec![0.2; SR as usize], SR, &style(1.6), &[]).is_empty());
        let mut wrong = timed;
        wrong[0].0 = "Нет".into();
        assert!(propose(&p, &wrong, &samples, SR, &style(1.6), &[]).is_empty());
    }

    #[test]
    fn mandarin_checks_scalars_and_never_guesses_a_boundary_inside_a_word() {
        let p = projection("等，走。", "zh-Hans");
        let separately = vec![("等".into(), 0.1, 0.2), ("走".into(), 0.5, 0.9)];
        assert_eq!(
            json!(propose(&p, &separately, &pcm(), SR, &style(1.6), &[])),
            json!([{
                "after":1, "ms":400, "kind":"clause", "baselineMs":250
            }])
        );
        let grouped = vec![("等走".into(), 0.1, 0.9)];
        assert!(propose(&p, &grouped, &pcm(), SR, &style(1.6), &[]).is_empty());
    }
}

#[cfg(test)]
#[tokio::test]
async fn scoped_request_refuses_missing_style_without_any_write() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::new(dir.path());
    // Isolate the test even when the launcher inherits an external voice or model library.
    st.voices_dir = dir.path().join("fixture-voices");
    st.models_root = dir.path().join("no-models");
    let pid = sid();
    let mut project = project::from_text("test", "Да, сейчас потом.", "A");
    project.settings.auto_stress = false;
    project.settings.engine = "qwen3-tts".into();
    project.settings.lang = "ru".into();
    project.settings.voice = Some("fixture".into());
    std::fs::create_dir_all(&st.voices_dir).unwrap();
    let voice = vec![0.2; 24000];
    crate::audio::wavio::write_mono_f32(&st.voices_dir.join("fixture.wav"), &voice, 24000).unwrap();
    crate::voices::write_transcript(&st.voices_dir, "fixture", "Original words").unwrap();
    let bid = project.chapters[0].blocks[0].id.clone();
    storage::save(&st.workspace, &pid, &project).unwrap();
    let capture = Capture::new();
    let rt = Arc::new(Runtime {
        sessions: Sessions::new(capture.clone(), true),
        capture,
    });
    let app = configured_runtime(rt).with_state(st.clone());
    let endpoint = format!("/projects/{pid}/performance");
    let window = sid();
    let editor = sid();
    let request = |method, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &window)
            .header("x-acting-editor", &editor)
    };
    let opened = app
        .clone()
        .oneshot(request("GET", &endpoint).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(opened.status(), StatusCode::OK);
    let opened: Value =
        serde_json::from_slice(&to_bytes(opened.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    let revision = opened["revision"].as_u64().unwrap();
    let call = |nonce: &str| {
        request("POST", &format!("{endpoint}/line/rhythm-proposals"))
            .header("x-acting-nonce", nonce)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"request_id":sid(), "expected_revision":revision,
            "block":bid, "style_rev":"unknown@1"})
                .to_string(),
            ))
            .unwrap()
    };
    let response = app
        .clone()
        .oneshot(call(opened["nonce"].as_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(body, unavailable("style_required"));
    let foreign = app.oneshot(call("foreign")).await.unwrap();
    assert!(!foreign.status().is_success());
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap().1,
        revision
    );
}
