use super::*;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["Narrator", "Reading"] {
        crate::audio::wavio::write_mono_f32(
            &dir.path().join(format!("{name}.wav")),
            &vec![0.1; 48000],
            16000,
        )
        .unwrap();
        lib::write_transcript(dir.path(), name, "A short line.").unwrap();
    }
    lib::write_card(
        dir.path(),
        "Reading",
        &lib::VoiceCard {
            variant_of: "Narrator".into(),
            variant: "quiet".into(),
            lang: "en".into(),
            ..Default::default()
        },
    )
    .unwrap();
    dir
}

fn synthetic_preview(d: &Path, source: &str) -> String {
    let dir = preview_dir(d).unwrap();
    let wav = dir.path().join(AUDIO_FILE);
    fs::copy(d.join(format!("{source}.wav")), &wav).unwrap();
    let preview = Preview {
        card: lib::VoiceCard {
            lang: "fr".into(),
            source: "transfer".into(),
            ..Default::default()
        },
        text: "Bonjour.".into(),
        clip: Clip {
            origin: Origin::capture(d, source, &lib::AUDIO_COMMIT.lock().unwrap()).unwrap(),
            hash: source_hash(&wav).unwrap(),
        },
    };
    fs::write(
        dir.path().join(METADATA_FILE),
        serde_json::to_vec(&preview).unwrap(),
    )
    .unwrap();
    publish(d, dir, &preview.clip.origin).unwrap()
}

#[test]
fn only_finite_non_silent_audition_pcm_reaches_normalization_and_the_library() {
    let fixture = fixture();
    let d = fixture.path();
    let work = tempfile::tempdir_in(d).unwrap();
    let output = work.path().join("normalized.wav");
    let mut good: Vec<_> = (0..32000)
        .map(|i| {
            if i % 8000 < 6000 {
                (i as f32 * 0.1).sin() * 0.25
            } else {
                0.
            }
        })
        .collect();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut damaged = good.clone();
        damaged[12345] = bad; // one sample in an otherwise normal recording
        assert!(normalize_audition(work.path(), &output, &damaged, 16000).is_err());
        assert!(!output.exists() && !work.path().join("raw.wav").exists());
    }
    normalize_audition(work.path(), &output, &good, 16000).unwrap();
    let (normalized, rate) = crate::audio::wavio::read_mono_f32(&output).unwrap();
    assert!(normalized.iter().all(|v| v.is_finite()) && rate > 0);
    assert!(valid_audition_pcm(&[1e-12; 42], 16000).is_err());

    // Authentically hashed old receipts are not enough to publish damaged PCM.
    let id = synthetic_preview(d, "Reading");
    let wav = preview_audio(d, &id).unwrap();
    let path = wav.with_file_name(METADATA_FILE);
    let mut receipt: Preview = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    good[12345] = f32::NAN;
    crate::audio::wavio::write_mono_f32(&wav, &good, 16000).unwrap();
    receipt.clip.hash = source_hash(&wav).unwrap();
    fs::write(path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert!(keep(d, &id, "NotSaved", None).is_err());
    for ext in ["txt", "json", "wav"] {
        assert!(!d.join(format!("NotSaved.{ext}")).exists());
    }
}

#[test]
fn transfer_from_a_variant_keeps_one_level_and_never_overwrites() {
    let dir = fixture();
    let d = dir.path();
    let id = synthetic_preview(d, "Reading");
    let saved = keep(d, &id, "French", Some("Français")).unwrap();
    assert_eq!(saved.card.variant_of, "Narrator");
    assert_eq!(saved.card.variant, "Français");
    assert_eq!(saved.card.lang, "fr");
    assert_eq!(saved.transcript.as_deref(), Some("Bonjour."));
    assert!(keep(d, &id, "French", None).is_err());
    assert!(keep(d, &id, "Independent", None)
        .unwrap()
        .card
        .variant_of
        .is_empty());
    lib::write_transcript(d, "Narrator", "Changed parent").unwrap();
    assert!(keep(d, &id, "Stale", Some("Edited")).is_err());
    assert!(!d.join("Stale.wav").exists());
}

#[test]
fn refuses_replaced_audio_and_stale_sources() {
    let dir = fixture();
    let d = dir.path();
    let id = synthetic_preview(d, "Narrator");
    fs::write(preview_audio(d, &id).unwrap(), b"changed").unwrap();
    assert!(keep(d, &id, "Stale", None).is_err());
    let id = synthetic_preview(d, "Narrator");
    lib::write_transcript(d, "Narrator", "Changed.").unwrap();
    assert!(keep(d, &id, "Stale", None).is_err());
    for ext in ["wav", "txt", "json"] {
        assert!(!d.join(format!("Stale.{ext}")).exists());
    }
}

#[test]
fn restorable_origin_revision_binds_the_reviewed_pcm_source_and_parent_even_without_audio_edits() {
    let dir = fixture();
    let d = dir.path();
    let review = || prepare(d, d, "Reading", None, None, None).unwrap();
    let same = review();
    let original = review();
    assert_ne!(same["id"], original["id"]);
    assert_eq!(same["origin_revision"], original["origin_revision"]);
    assert_eq!(same["origin_revision"].as_str().unwrap().len(), 64);
    let cut = prepare(d, d, "Reading", None, Some((0.1, 0.9)), None).unwrap();
    assert_ne!(cut["origin_revision"], original["origin_revision"]);
    let shifted = prepare(d, d, "Reading", None, Some((1.1, 1.9)), None).unwrap();
    assert_ne!(cut["origin_revision"], shifted["origin_revision"]);

    let mut old = original;
    for edited in ["Narrator", "Reading"] {
        let mut card = lib::read_card(d, edited).unwrap();
        card.description.push_str("Changed metadata only.");
        lib::write_card(d, edited, &card).unwrap();
        let new = review();
        for property in ["audio_revision", "start", "end"] {
            assert_eq!(new[property], old[property]);
        }
        assert_ne!(new["origin_revision"], old["origin_revision"], "{edited}");
        let payload = |r: &Value| json!({"reference_id":r["id"], "reference_mode":"audio_only"});
        assert!(
            preview_audio(d, old["id"].as_str().unwrap()).is_some(),
            "playability is not currentness"
        );
        assert!(Transfer::plan(d, d, "Reading", &choices(d)[0], &payload(&old)).is_err());
        assert!(Transfer::plan(d, d, "Reading", &choices(d)[0], &payload(&new)).is_ok());
        old = new;
    }
}

#[test]
fn exact_reviewed_reference_selects_only_one_mode_and_seed() {
    let fixture = fixture();
    let d = fixture.path();
    let clip = prepare(d, d, "Reading", None, None, None).unwrap();
    let mut body = json!({"reference_id":clip["id"], "seed":0, "reference_mode":"with_transcript", "reference_text":"Correct text."});
    let p = Transfer::plan(d, d, "Reading", &choices(d)[0], &body).unwrap();
    assert_eq!(p.transcript.as_deref(), Some("Correct text."));
    assert_eq!(p.seed, Some(0));
    assert_eq!(lib::read_transcript(d, "Reading").as_deref(), Some("A short line."));
    assert!(Transfer::plan(d, d, "Narrator", &choices(d)[0], &body).is_err());
    for (key, value) in [("seed", json!(-1)), ("seed", json!(tts_host::SEED_RANGE)), ("reference_text",json!("  ")), ("reference_mode", json!("audio_only")), ("reference_id", json!("../bad"))] {
        let mut invalid = body.clone();
        invalid[key] = value;
        assert!(Transfer::plan(d, d, "Reading", &choices(d)[0], &invalid).is_err());
    }
    body["reference_mode"] = json!("audio_only");
    body.as_object_mut().unwrap().remove("reference_text");
    let a = Transfer::plan(d, d, "Reading", &choices(d)[0], &body).unwrap();
    assert_eq!(a.reference, p.reference);
    assert_eq!(a.seed,p.seed);
    lib::write_transcript(d, "Reading", "Changed.").unwrap();
    assert!(Transfer::plan(d, d, "Reading", &choices(d)[0], &body).is_err());
}

#[test]
fn seed_replay_preserves_fixed_sampling() {
    let drawn = audition_params(qwen_tts::ENGINE, None, tts_host::SEED_RANGE + 123);
    let replay = audition_params(qwen_tts::ENGINE, Some(drawn.seed), 42);
    assert_eq!(drawn.seed, 123);
    assert_eq!(drawn.seed_mode, "fixed");
    assert_eq!(drawn.seed, replay.seed);
    assert_eq!(drawn.temperature, replay.temperature);
    assert_eq!(drawn.top_p, replay.top_p);
}


#[test]
fn transfer_checks_engine_language_and_input_limits() {
    let dir = fixture();
    let all = choices(dir.path());
    assert_eq!(all.len(), 7);
    assert!(all
        .iter()
        .all(|e| e.id != "supertonic" && e.id != "openrouter"));
    for engine in all {
        let lang = if engine.id == qwen_tts::ENGINE_STRESS {
            "ru"
        } else {
            "en"
        };
        for bad in ["", "auto", "und", "XX", "zh_CN"] {
            assert!(validate_text(&engine, bad, "Text").is_err());
        }
        assert!(validate_text(&engine, lang, &"𠀀".repeat(engine.max_chars)).is_ok());
        assert!(validate_text(&engine, lang, &"a".repeat(engine.max_chars + 1)).is_err());
        assert!(validate_text(&engine, lang, "a\0b").is_err());
        assert_eq!(
            validate_text(&engine, "ja", "こんにちは。").is_ok(),
            engine.id != "higgs" && engine.id != qwen_tts::ENGINE_STRESS
        );
        assert_eq!(
            Transfer::plan(dir.path(), dir.path(), "Reading", &engine, &json!({})).is_ok(),
            engine.id == qwen_tts::ENGINE
        );
    }
}


#[test]
fn replay_of_a_drawn_seed_has_the_same_fixed_sampling_contract() {
    for id in ENGINES.iter().copied().chain([FISH]) {
        let drawn = audition_params(id, None, tts_host::SEED_RANGE + 19);
        let replay = audition_params(id, Some(19), 277);
        assert_eq!(
            (&drawn.seed_mode, drawn.seed),
            (&replay.seed_mode, replay.seed)
        );
        assert_eq!(drawn.seed_mode, "fixed");
        assert_eq!(
            (drawn.temperature, drawn.top_k, drawn.top_p),
            (replay.temperature, replay.top_k, replay.top_p)
        );
        assert_eq!(audition_params(id, Some(0), 55).seed, 0);
    }
}


#[test]
fn configuration_receipt_compares_the_loaded_session_without_disclosing_local_settings() {
    use acpp_server::{asset::Build, ModelEntry};
    let settings = ModelSelection {
        model: "local-secret-model.gguf".into(),
        backend_choice: Some("auto"),
    };
    let mut model = ModelEntry::higgs_tts("higgs", Path::new("private/exact.gguf"));
    let params = audition_params("higgs", Some(123), 456);
    let signature = |model: &ModelEntry, build, params: &tts_host::Params| {
        let runtime = acpp::audition_config(build, model);
        settings
            .comparison_revision("higgs", runtime.as_deref(), params, false)
            .unwrap()
    };
    let old = signature(&model, Build::Cpu, &params);
    assert_eq!(old.len(), 64);
    assert!(old.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        old,
        signature(
            &model,
            Build::Cpu,
            &audition_params("higgs", Some(124), 999)
        )
    );
    assert_ne!(old, signature(&model, Build::Cuda13, &params));
    let mut changed = params.clone();
    changed.temperature += 0.1;
    assert_ne!(old, signature(&model, Build::Cpu, &changed));
    model.session_options.insert("codec".into(), json!(16));
    assert_ne!(old, signature(&model, Build::Cpu, &params));
    model.session_options.clear();
    model.path = "private/different.gguf".into();
    assert_ne!(old, signature(&model, Build::Cpu, &params));
    assert_eq!(
        settings.comparison_revision(DRAMA_TTS, None, &params, false),
        None
    );
}


#[test]
fn changing_the_tts_device_after_queueing_never_renders_a_different_comparison() {
    let dir = fixture();
    let d = dir.path();
    models::set_selection(d, "tts_backend", "cpu").unwrap();
    let qwen = choices(d)
        .into_iter()
        .find(|e| e.id == qwen_tts::ENGINE)
        .unwrap();
    let reviewed = prepare(d, d, "Reading", None, None, Some(qwen.id)).unwrap();
    let queued = Transfer::plan(
        d,
        d,
        "Reading",
        &qwen,
        &json!({"reference_id":reviewed["id"], "reference_mode":"audio_only"}),
    )
    .unwrap();
    models::set_selection(d, "tts_backend", "gpu").unwrap();
    let paths = super::super::jobs::VoicePaths {
        repo_root: d.into(),
        models_root: d.into(),
        voices_dir: d.into(),
    };
    let err = generate(&paths, queued, "en", "Test.", &|_| {
        panic!("must not start generation")
    })
    .unwrap_err();
    assert_eq!(err, t!("voice-transfer-options"));
}


#[test]
fn stress_adapter_converts_both_manual_forms_and_keeps_a_clean_transcript() {
    let (payload, plain) = stress_text("З+амок и замо́к.", false, |_| panic!("manual")).unwrap();
    assert_eq!(payload, "За́мок и замо́к.");
    assert_eq!(plain, "Замок и замок.");
    let (automatic, _) = stress_text("Мука.", true, |s| {
        assert_eq!(s, "Мука.");
        Ok(speech_text::stress::Stressed {
            text: "Мук+а.".into(),
            words: vec![],
        })
    })
    .unwrap();
    assert_eq!(automatic, "Мука́.");
    assert!(stress_text("Мука.", true, |_| Err("offline".into())).is_err());
}


#[test]
fn reviewed_stress_clip_never_uses_a_partial_longer_reference() {
    let dir = fixture();
    let d = dir.path();
    crate::audio::wavio::write_mono_f32(&d.join("Reading.wav"), &vec![0.1; 164_000], 16_000)
        .unwrap();
    let engine = choices(d)
        .into_iter()
        .find(|e| e.id == qwen_tts::ENGINE_STRESS)
        .unwrap();
    let regular = prepare(d, d, "Reading", None, None, None).unwrap();
    let clipped = prepare(d, d, "Reading", None, None, Some(engine.id)).unwrap();
    assert_eq!(regular["limit"], REF_LIMIT);
    assert_eq!(clipped["limit"], engine.max_reference_secs);
    assert_eq!(clipped["end"], 10.);
    assert!(clipped["transcript"].is_null());
    assert!(Transfer::plan(
        d,
        d,
        "Reading",
        &engine,
        &json!({"reference_id":regular["id"]})
    )
    .is_err());
    assert!(Transfer::plan(
        d,
        d,
        "Reading",
        &engine,
        &json!({"reference_id":clipped["id"]})
    )
    .is_ok());
    assert!(validate_text(&engine, "en", "Test").is_err());
}


#[test]
fn director_only_returns_short_unmarked_speech() {
    let dir = fixture();
    let q = &choices(dir.path())[0];
    for bad in [
        "",
        "…",
        "[pause] Stop",
        "<say>yes",
        "a\nb",
        "{test}",
        &"a".repeat(241),
    ] {
        assert!(assistant::validate_draft(q, "en", bad, None).is_err());
    }
    assert!(assistant::validate_draft(q, "en", "Where are you going?", None).is_ok());
    assert!(assistant::validate_draft(q, "zh", "你去哪儿？", None).is_ok());
    assert!(assistant::validate_draft(q, "en", "One, two.", Some("One two")).is_ok());
    assert!(assistant::validate_draft(q, "en", "Two, one.", Some("One two")).is_err());
    assert!(assistant::validate_draft(q, "ru", "Ветер.", Some("Вечер.")).is_err());
    assert!(assistant::validate_draft(q, "zh", "别走，等我。", Some("别走等我")).is_ok());
    assert!(assistant::validate_draft(q, "en", "A + B", Some("A B")).is_err());
    assert!(assistant::validate_draft(q, "en", "3 14", Some("3.14")).is_err());
}


#[test]
fn assistant_consent_is_bound_to_one_provider_and_only_needed_for_external_requests() {
    let dir = fixture();
    let d = dir.path();
    let choose = |cfg: Value| {
        fs::write(d.join("active.json"), cfg.to_string()).unwrap();
        assistant::resolve(d)
    };
    let local = choose(json!({"llm_provider":"local"}));
    assert!(!local.external && assistant::check(d, &local.revision, false).is_ok());
    let server =
        choose(json!({"llm_provider":"server","srv_url":"http://localhost:8123","srv_llm":"demo"}));
    assert!(server.external && server.label.contains("demo"));
    assert!(assistant::check(d, &local.revision, true).is_err());
    assert!(assistant::check(d, &server.revision, false).is_err());
    assert!(assistant::check(d, &server.revision, true).is_ok());
    choose(json!({"llm_provider":"server","srv_url":"http://localhost:8144","srv_llm":"demo"}));
    assert!(assistant::check(d, &server.revision, true).is_err());
    let cloud = choose(json!({"llm_provider":"openrouter","or_llm":"demo"}));
    assert!(cloud.external && cloud.label.contains("OpenRouter"));
    assert!(assistant::check(d, &server.revision, true).is_err());
    let agent = choose(json!({"llm_provider":"agent"}));
    assert!(agent.external && assistant::check(d, &cloud.revision, true).is_err());
}

#[test]
fn local_measurements_keep_pitch_and_pause_evidence_separate_from_similarity() {
    let dir = fixture();
    let d = dir.path();
    let pcm: Vec<f32> = (0..32_000).map(|i| if (12_000..16_000).contains(&i) {0.0} else {0.2 * (std::f32::consts::TAU * 180.0 * i as f32 / 16_000.0).sin()}).collect();
    let sample = d.join("sample.wav");
    crate::audio::wavio::write_mono_f32(&sample, &pcm, 16_000).unwrap();
    let out = compare_sound(d, d, &sample, &sample).unwrap();
    assert_eq!(out["sample"]["seconds"], 2.0);
    assert_eq!(out["sample"]["quiet_ms"], 250);
    assert!((out["sample"]["pitch"]["median_hz"].as_f64().unwrap() - 180.0).abs() < 2.0);
    assert!(out["similarity"].is_null());
    assert_eq!(out["reference"],out["sample"]);
}
