use super::*;
use crate::audio::qc::Check;

// Keep raw engine diagnostics out of the editor job stream. Cancellation and
// structured domain failures keep their own semantics at the HTTP boundary.
pub(super) fn stage(err: String, code: &'static str) -> String {
    if err == crate::jobs::CANCELLED || err.starts_with("performance: ") {
        err
    } else {
        code.into()
    }
}

pub(super) fn native(
    p: &SpeechPaths,
    d: &Prepared,
    req: &tts_host::Request,
) -> Result<tts_host::Synth, String> {
    let models = &d.models;
    let own = d.plan.engine.as_str();
    let engine = match own {
        "drama3" => tts_host::drama(&p.models_root)?,
        "supertonic" => tts_host::supertonic(&p.repo_root, &p.models_root)?,
        "qwen3-tts" | "qwen3-tts-ru" => tts_host::qwen_at(
            &p.models_root,
            req.preset.is_none(),
            own == crate::engines::qwen_tts::ENGINE_STRESS,
            models.qwen.as_deref(),
        )?,
        "audio8" => tts_host::audio8(&p.repo_root, &p.models_root)?,
        "voxcpm2" => tts_host::voxcpm_at(&p.repo_root, &p.models_root, models.vox.as_deref())?,
        "higgs" => tts_host::higgs_at(&p.repo_root, &p.models_root, models.higgs.as_deref())?,
        _ => return Err(unsupported()),
    };
    if let tts_host::Tts::Higgs(actual) = &engine {
        if Some(actual.model_key()) != models.higgs.as_deref() {
            return Err(stale());
        }
    }
    crate::jobs::check_cancelled()?;
    tts_host::synth_once(&engine, req)
}

fn relative_engine_speed(engine:&str,actual:f64,base:f64)->f64 {
    if engine=="supertonic" { actual/base.max(1e-6) } else { 1. }
}
#[cfg(test)]
mod speed_units {
    use super::*;
    #[test]
    fn target_quiet_native_speed_is_relative_to_nondefault_block_speed_even_on_slowdown() {
        for base in [1.05,1.2] {
            for factor in [0.8,1.,1.25] {
                let speed=relative_engine_speed("supertonic",base*factor,base);
                assert!((speed-factor).abs()<1.0e-12);
                let t=Take{native_speed:speed,native_speed_relative:true,..Default::default()};
                assert!((t.repair_pace()-factor).abs()<1.0e-12);
            }
        }
        assert_eq!(relative_engine_speed("qwen3-tts",1.2,1.05),1.);
        let legacy=Take{native_speed:0.8,..Default::default()};
        assert_eq!(legacy.repair_pace(),1.);
    }
}

pub(super) fn synth(
    d: &Prepared,
    project: &SpeechProject,
    b: &Block,
    run: impl FnOnce(&tts_host::Request) -> Result<tts_host::Synth, String>,
) -> Result<(Take, Vec<f32>, Fit), String> {
    refuse_drama_trial(project)?;
    let plan = &d.plan;
    let r = d.clip.as_ref();
    let params = &d.params;
    let speed = if plan.engine == "supertonic" {
        params.speed
    } else {
        1.
    };
    let req = tts_host::Request {
        pace: tts_host::pace_of(speed),
        text: &d.text,
        lang: plan
            .snapshot
            .language_plan
            .speech_lang
            .engine_code
            .as_deref()
            .ok_or_else(unsupported)?,
        ref_wav: r.map(|x| x.wav.as_path()),
        ref_text: r.and_then(|x| x.text.as_deref()),
        preset: (plan.voice_kind == VoiceKind::Preset).then_some(plan.voice_id.as_str()),
        instruct: d.instruction.as_deref(),
        params,
        recommended: params,
        fresh_seed: params.seed,
        live: None,
        operation: "acting-style",
        phrase_index: 1,
        phrase_count: 1,
    };
    let s = run(&req)?;
    crate::jobs::check_cancelled()?;
    if s.seed != params.seed
        || s.sr <= 0
        || s.samples.is_empty()
        || s.samples.iter().any(|x| !x.is_finite())
    {
        return Err(stale());
    }
    if d.rhythm.is_some() {
        crate::performance::features::admit_native_pcm(&s.samples,&||d.live().is_err())
            .map_err(|_| d.live().err().unwrap_or_else(|| fail(Status::Inapplicable, Reason::AmbiguousRange)))?;
    }
    let mut samples = resample_to(s.samples, s.sr);
    fade_edges(&mut samples, SR);
    let ms = |len: usize| ((len as f64 * 1000. / SR as f64).round() as u32).max(1);
    let before_ms = Some(ms(samples.len()));
    let matching = r.and_then(|x| x.matching.as_ref());
    let alignment = matching.map(|x| x.measure(&samples, &d.spoken, &d.text));
    let unavailable = matching
        .filter(|m| !m.measurable(&samples, &d.spoken, &d.text))
        .map(|_| Reason::MissingProfile);
    let rate = alignment.as_ref().map_or(1., |a| a.rate);
    if rate != 1. {
        samples = at_rate(&samples, rate).map_err(|e| stage(e, "acting_alignment_failed"))?
    }
    let fitted =
        fit_to_cue(project, b, samples).map_err(|e| stage(e, "acting_alignment_failed"))?;
    let samples = fitted.samples;
    if samples.is_empty() {
        return Err(unsupported());
    }
    let fit = Fit {
        before_ms,
        after_ms: ms(samples.len()),
        multiplier: unavailable.is_none().then_some(rate * fitted.stretch),
        unavailable,
    };
    let tidy = crate::audio::trim::tidy(&samples, SR).samples.len() as f64 / SR as f64;
    let take = Take {
        n: d.number,
        file: format!("acting-{}.flac", uuid::Uuid::new_v4().simple()),
        seed: s.seed,
        temperature: s.temperature,
        created: sp::now(),
        source: "acting_candidate".into(),
        synth_secs: s.seconds,
        duration: samples.len() as f64 / SR as f64,
        tidy: Some(tidy),
        tidy_pauses: project.settings.tidy_pauses.then_some(tidy),
        text: b.text.clone(),
        spoken: d.spoken.clone(),
        direction: b.direction.clone(),
        top_k: params.top_k,
        top_p: params.top_p,
        max_tokens: params.max_tokens,
        alignment,
        voice: plan.voice_id.clone(),
        engine: plan.provenance["model"].clone(),
        fit_stretch: rate * fitted.stretch,
        fit_lead: fitted.lead,
        fit_over: fitted.over,
        native_speed: relative_engine_speed(&plan.engine,speed,project.params_of(b).speed),
        native_speed_relative: plan.engine=="supertonic",
        flawed: s.flawed.into_iter().map(str::to_owned).collect(),
        key: format!("audition:{}", plan.id),
        ..Default::default()
    };
    Ok((take, samples, fit))
}

/// QC is on the staged audio. Never run the WER auto-adopter on a candidate.
pub(super) fn check(
    p: &SpeechPaths,
    d: &Prepared,
    project: &SpeechProject,
    _b: &Block,
    take: &Take,
    path: &Path,
    asr: bool,
    reviewed: Option<&line::CheckedPause<'_>>,
) -> Result<Check, String> {
    let lang = d
        .plan
        .snapshot
        .language_plan
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or_else(unsupported)?;
    let prefs = &project.settings.qc;
    let spoken = &take.spoken;
    let (features, mut flags) = sound_flags(
        take,
        spoken,
        lang,
        if d.plan.engine=="supertonic" {tts_host::pace_of(d.params.speed)} else {1.},
        path,
        &prefs.heuristics,
        voice_norm(project, Some(&take.voice)),
    )
    .map_err(|e| stage(e, "acting_qc_failed"))?;
    let mut qc = Check {
        passed: true,
        ..Default::default()
    };
    if asr || prefs.asr_check || prefs.takes > 1 || take.alignment.is_some() {
        tts_host::make_room(&p.models_root);
        let mut heard = recognize(p, path, lang).map_err(|e| stage(e, "acting_asr_failed"))?;
        // Keep the original row sequence and engine precision for the line witness.
        // Ordinary QC can ignore a standalone clause mark, but the exact line
        // gate must still compare that mark against saved and prepared text.
        let raw_line_times=if d.line.is_some() {
            if take.cut.is_some() {return Err(stale());}
            let raw:Vec<_>=heard.words.iter().map(|w|(w.word.clone(),w.start,w.end)).collect();
            line::lexical_pause_timings(&mut heard.words);
            Some(raw)
        } else {None};
        qc = qc_shared::heard_check_with_reviewed_gaps(
            take,
            spoken,
            &take.text,
            lang,
            lang,
            &prefs.strictness,
            heard,
            Some(&features),
            |words| {
                reviewed.map_or_else(
                    || Ok(Vec::new()),
                    |r| r.gap_allowances(take, path, words, raw_line_times.as_deref().ok_or_else(stale)?, &mut flags),
                )
            },
        )
        .map_err(|e| stage(e, "acting_qc_normalization_failed"))?;
        if let Some(times) = raw_line_times { qc.timed=times; }
        if non_speech(p, path).map_err(|e| stage(e, "acting_vad_failed"))? {
            qc.issues.push("noise".into())
        }
    }
    if prefs.similarity {
        let clip = d.clip.as_ref().ok_or_else(unsupported)?;
        let mut emb = dub_faces::VoiceEmbedder::load(&dub_faces::wespeaker_path(&p.models_root))
            .map_err(|e| stage(e.to_string(), "acting_voice_check_failed"))?;
        let a =
            voice_embedding(&mut emb, path).map_err(|e| stage(e, "acting_voice_check_failed"))?;
        let b = voice_embedding(&mut emb, &clip.wav)
            .map_err(|e| stage(e, "acting_voice_check_failed"))?;
        let cos = a
            .iter()
            .zip(b)
            .map(|(x, y)| f64::from(*x) * f64::from(y))
            .sum::<f64>();
        qc.similarity = Some(cos);
        qc.similar = Some(cos >= dub_faces::voice_cos_threshold() as f64);
    }
    let suspects = qc_shared::sound_check(&mut qc, spoken, &features, flags);
    if !suspects.is_empty() {
        let second = if qc.text_checked && qc.ok() {
            let answer = crate::app::recognition::second_opinion_installed(
                &p.repo_root,
                &p.models_root,
                path,
                lang,
            );
            crate::jobs::check_cancelled()?;
            match answer {
                Err(e) if e == crate::jobs::CANCELLED => return Err(e),
                Ok(answer) => answer.map(|h| h.text),
                // Missing/failed secondary evidence never clears a suspect.
                Err(_) => None,
            }
        } else {
            None
        };
        qc_shared::acting_suspects(&mut qc, spoken, lang, suspects, second.as_deref())
            .map_err(|e| stage(e, "acting_qc_normalization_failed"))?;
    }
    Ok(qc)
}
