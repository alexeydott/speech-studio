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
        assert_eq!(tts_host::attempt_seed(&drawn, 77, 0), 19);
        assert_eq!(tts_host::attempt_seed(&replay, 88, 0), 19);
        assert_eq!(
            (drawn.temperature, drawn.top_k, drawn.top_p),
            (replay.temperature, replay.top_k, replay.top_p)
        );
        assert_eq!(audition_params(id, Some(0), 55).seed, 0);
    }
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
fn reviewed_clip_binds_mode_seed_source_and_transcript() {
    let dir = fixture();
    let d = dir.path();
    let clip = prepare(d, d, "Reading", None, None, None).unwrap();
    let cut = prepare(
        d,
        d,
        "Reading",
        clip["audio_revision"].as_str(),
        Some((0.4, 2.2)),
        None,
    )
    .unwrap();
    assert!(cut["transcript"].is_null());
    for window in [(1., 0.), (-0.1, 1.), (0., 3.2), (1., 1.02), (f64::NAN, 2.)] {
        assert!(prepare(d, d, "Reading", None, Some(window), None).is_err());
    }
    assert!(prepare(d, d, "Reading", Some("outdated"), None, None).is_err());
    assert_eq!(clip["base"], "Narrator");
    assert_eq!(clip["transcript"], "A short line.");
    let all = choices(d);
    let q = &all[0];
    let plan = |source: &str, body: Value| Transfer::plan(d, d, source, q, &body);
    let mut body = json!({"reference_id":clip["id"], "seed":0, "reference_mode":"with_transcript", "reference_text":"准确的原文"});
    let p = plan("Reading", body.clone()).unwrap();
    assert_eq!(p.transcript.as_deref(), Some("准确的原文"));
    assert_eq!(p.seed, Some(0));
    assert_eq!(
        lib::read_transcript(d, "Reading").as_deref(),
        Some("A short line.")
    );
    assert!(plan("Narrator", body.clone()).is_err());
    for (k, v) in [
        ("seed", json!(-1)),
        ("seed", json!(tts_host::SEED_RANGE)),
        ("reference_text", json!("  ")),
        ("reference_text", json!("text\0")),
        ("reference_mode", json!("audio_only")),
        ("reference_id", json!("../bad")),
    ] {
        let mut invalid = body.clone();
        invalid[k] = v;
        assert!(plan("Reading", invalid).is_err());
    }
    assert!(keep(d, clip["id"].as_str().unwrap(), "Bad", None).is_err());
    body["reference_mode"] = json!("audio_only");
    body.as_object_mut().unwrap().remove("reference_text");
    for e in &all {
        assert_eq!(
            Transfer::plan(d, d, "Reading", e, &body).is_ok(),
            !e.requires_text
        );
    }
    lib::write_transcript(d, "Reading", "Edited.").unwrap();
    assert!(plan("Reading", body).is_err());
    assert!(p.origin.verify(d, &Writer::lock(d).unwrap()).is_err());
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
            origin: Origin::capture(d, source).unwrap(),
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
fn editing_source_or_parent_audio_after_review_rejects_jobs_and_saves() {
    for changed in ["Reading", "Narrator"] {
        let dir = fixture();
        let d = dir.path();
        let reviewed = prepare(d, d, "Reading", None, None, None).unwrap();
        let prepared = synthetic_preview(d, "Reading");
        let qwen = choices(d)
            .into_iter()
            .find(|e| e.id == qwen_tts::ENGINE)
            .unwrap();
        let request =
            json!({"reference_id": reviewed["id"], "reference_mode":"audio_only", "seed":0});
        let queued = Transfer::plan(d, d, "Reading", &qwen, &request).unwrap();
        // Same name, rate, format and duration, different actual waveform.
        let edited = d.join("replacement.wav");
        crate::audio::wavio::write_mono_f32(&edited, &vec![-0.13; 48000], 16000).unwrap();
        crate::platform::fs::write_atomic(
            &d.join(format!("{changed}.wav")),
            &fs::read(edited).unwrap(),
        )
        .unwrap();
        assert!(Transfer::plan(d, d, "Reading", &qwen, &request).is_err());
        let paths = super::super::jobs::VoicePaths {
            repo_root: d.into(),
            models_root: d.into(),
            voices_dir: d.into(),
        };
        let err = generate(&paths, queued, "en", "Test.", &|_| {}).unwrap_err();
        assert_eq!(err, t!("voice-ref-source-changed"));
        assert!(keep(d, &prepared, "Changed", Some("variant")).is_err());
        for ext in ["wav", "txt", "json"] {
            assert!(!d.join(format!("Changed.{ext}")).exists());
        }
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
    let q = choices(d)
        .into_iter()
        .find(|e| e.id == qwen_tts::ENGINE)
        .unwrap();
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
        assert!(Transfer::plan(d, d, "Reading", &q, &payload(&old)).is_err());
        assert!(Transfer::plan(d, d, "Reading", &q, &payload(&new)).is_ok());
        old = new;
    }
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
#[ignore = "requires isolated local voices, models and TRANSFER_CASES JSON"]
fn local_transfer_auditions() {
    let root = PathBuf::from(std::env::var_os("SPEECH_STUDIO_ROOT").unwrap());
    let paths = super::super::jobs::VoicePaths {
        models_root: root.join("models"),
        voices_dir: root.join("voices"),
        repo_root: root.clone(),
    };
    let cases: Vec<Value> =
        serde_json::from_slice(&fs::read(std::env::var_os("TRANSFER_CASES").unwrap()).unwrap())
            .unwrap();
    crate::app::set_ort_dylib_env(&root);
    let mut errors = 0;
    for case in cases {
        let result = (|| -> Result<Value, String> {
            let source = case["source"].as_str().unwrap();
            let lang = case["lang"].as_str().unwrap();
            let text = case["text"].as_str().unwrap_or_default();
            let mut body = case.clone();
            let clip = prepare(
                &paths.models_root,
                &paths.voices_dir,
                source,
                None,
                case["start"].as_f64().zip(case["end"].as_f64()),
                case["engine"].as_str(),
            )?;
            eprintln!(
                "CLIP {}",
                json!({"source":source, "id":clip["id"],"transcript":clip["transcript"]})
            );
            if case["action"] == "inspect" {
                return Ok(clip["id"].clone());
            }
            if case["action"] == "compare" {
                let sample =
                    preview_audio(&paths.voices_dir, case["id"].as_str().unwrap()).unwrap();
                let reference =
                    preview_audio(&paths.voices_dir, clip["id"].as_str().unwrap()).unwrap();
                let work = tempfile::tempdir().unwrap();
                return compare_sound(&paths.models_root, work.path(), &reference, &sample);
            }
            body["reference_id"] = clip["id"].clone();
            body["assistant_revision"] = clip["assistant"]["revision"].clone();
            if body["reference_mode"] == "with_transcript" && body.get("reference_text").is_none() {
                body["reference_text"] = clip["transcript"].clone();
            }
            let list = choices(&paths.models_root);
            let selected = list.iter().find(|e| case["engine"] == e.id).unwrap();
            let plan = Transfer::plan(
                &paths.models_root,
                &paths.voices_dir,
                source,
                selected,
                &body,
            )?;
            if case["action"] == "draft" || case["action"] == "phrase" {
                let llama = dub_llm::resolve_llama_bin(&crate::setup::llama_dir(
                    &root,
                    crate::setup::llama_build(),
                ));
                return draft(&paths, &llama, plan, lang, &|event| eprintln!("{event}"));
            }
            if let Some(e) = &selected.unavailable {
                return Err(e.clone());
            }
            validate_text(selected, lang, text)?;
            let mut output = generate(&paths, plan, lang, text, &|_| {})?;
            output["reference_id"] = clip["id"].clone();
            assert!(
                preview_audio(&paths.voices_dir, output["id"].as_str().unwrap())
                    .unwrap()
                    .is_file()
            );
            Ok(output)
        })();
        if result.is_err() {
            errors += 1;
        }
        eprintln!("AUDITION {}", json!({"case":case,"result":result}));
    }
    tts_host::unload();
    acpp::wait_pending_unloads(acpp::UnloadClass::Gpu).unwrap();
    acpp_server::SERVERS.stop_all();
    assert_eq!(errors, 0);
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
fn transfer_auto_cut_honours_the_same_hard_limit_as_an_explicit_window() {
    let dir = fixture();
    let root = dir.path();
    let sr = 16000;
    let source = root.join("Reading.wav");
    for (frames, limit, full) in [
        (192_000, REF_LIMIT, true),  // exactly 12 s
        (192_001, REF_LIMIT, false), // one PCM frame above the cap
        (196_000, REF_LIMIT, false), // ordinary library reference used to keep all 12.25 s
        (160_000, 10.0, true),
        (160_001, 10.0, false),
    ] {
        crate::audio::wavio::write_mono_f32(&source, &vec![0.1; frames], sr).unwrap();
        let engine = (limit == 10.0).then_some(qwen_tts::ENGINE_STRESS);
        let shown = prepare(root, root, "Reading", None, None, engine).unwrap();
        assert_eq!(shown["limit"], limit);
        assert_eq!(shown["end"], limit);
        assert_eq!(
            shown["transcript"].is_string(),
            full,
            "partial reference must not inherit the full transcript"
        );
        let audio = preview_audio(root, shown["id"].as_str().unwrap()).unwrap();
        let file = hound::WavReader::open(audio).unwrap();
        assert_eq!(
            f64::from(file.duration()) / f64::from(file.spec().sample_rate),
            limit
        );
        assert!(prepare(root, root, "Reading", None, Some((0., limit)), engine).is_ok());
    }
    crate::audio::wavio::write_mono_f32(&source, &vec![0.1; 196_000], sr).unwrap();
    let (legacy, transcript) =
        super::super::reference::prepare_reference(root, "Reading", REF_LIMIT, 0).unwrap();
    assert_eq!(transcript.as_deref(), Some("A short line."));
    assert_eq!(crate::audio::media::duration(&legacy).unwrap(), 12.25);
}

#[test]
fn valid_decimal_windows_fit_after_ffmpeg_seek_rounding_and_legacy_oversized_clips_are_refused() {
    let dir = fixture();
    let d = dir.path();
    let src = d.join("Reading.wav");
    crate::audio::wavio::write_mono_f32(&src, &vec![0.1; 17 * 16_000], 16_000).unwrap();
    let mut last = None;
    for (start, end) in [(4.004, 16.004), (0.0045, 12.0045)] {
        let reviewed = prepare(d, d, "Reading", None, Some((start, end)), None).unwrap();
        let wav = preview_audio(d, reviewed["id"].as_str().unwrap()).unwrap();
        assert_eq!(
            hound::WavReader::open(&wav).unwrap().duration(),
            12 * 16_000
        );
        last = Some((reviewed, wav));
    }
    assert!(prepare(d, d, "Reading", None, Some((4.004, 16.005)), None).is_err());
    // Recreate a valid, older over-limit receipt, not merely a hash mismatch.
    let (reviewed, wav) = last.unwrap();
    crate::audio::wavio::write_mono_f32(&wav, &vec![0.1; 12 * 16_000 + 1], 16_000).unwrap();
    let meta = wav.with_file_name(REFERENCE_FILE);
    let mut receipt: Clip = serde_json::from_slice(&fs::read(&meta).unwrap()).unwrap();
    receipt.hash = source_hash(&wav).unwrap();
    fs::write(meta, serde_json::to_vec(&receipt).unwrap()).unwrap();
    let qwen = choices(d)
        .into_iter()
        .find(|e| e.id == qwen_tts::ENGINE)
        .unwrap();
    assert!(Transfer::plan(
        d,
        d,
        "Reading",
        &qwen,
        &json!({"reference_id":reviewed["id"], "reference_mode":"audio_only"})
    )
    .is_err());
}

#[test]
fn auto_hard_crop_requires_whole_words_in_the_real_waveform_not_only_the_selected_interval() {
    use super::super::ref_pick::Word;
    let dir = fixture();
    let d = dir.path();
    crate::audio::wavio::write_mono_f32(&d.join("Reading.wav"), &vec![0.1; 15 * 48_000], 48_000)
        .unwrap();
    lib::write_transcript(d, "Reading", "Before! Second.").unwrap();
    let timed = |edge: f64| {
        vec![
            Word {
                word: "Before!".into(),
                start: 0.1,
                end: edge,
            },
            Word {
                word: "Second.".into(),
                start: edge,
                end: edge + REF_LIMIT,
            },
        ]
    };
    lib::write_words(d, "Reading", &timed(1.2346)).unwrap();
    for window in [None, Some((1.2346, 13.2346))] {
        let clip = prepare(d, d, "Reading", None, window, None).unwrap();
        let wav = preview_audio(d, clip["id"].as_str().unwrap()).unwrap();
        assert_eq!(hound::WavReader::open(wav).unwrap().duration(), 12 * 48_000);
        assert_eq!(clip["start"], 1.235);
        assert!((clip["end"].as_f64().unwrap() - 13.235).abs() < 1e-8);
        assert!(
            clip["transcript"].is_null(),
            "the rounded seek removes the timed word's beginning"
        );
    }
    // Identical auto-selection with a representable seam still keeps the right transcript.
    let mut aligned = timed(1.25);
    lib::write_words(d, "Reading", &aligned).unwrap();
    assert_eq!(
        prepare(d, d, "Reading", None, None, None).unwrap()["transcript"],
        "Second."
    );
    // A non-CJK picker can ignore malformed entries. Two missing proofs are not a match.
    aligned.push(Word {
        word: "invalid".into(),
        start: 6.0,
        end: 5.0,
    });
    lib::write_words(d, "Reading", &aligned).unwrap();
    assert!(prepare(d, d, "Reading", None, None, None).unwrap()["transcript"].is_null());
}

#[test]
fn previously_cached_russian_qwen_partial_words_are_not_reused_after_the_boundary_fix() {
    use super::super::ref_pick::Word;
    let dir = fixture();
    let d = dir.path();
    let wav = d.join("Reading.wav");
    crate::audio::wavio::write_mono_f32(&wav, &vec![0.1; 15 * 16_000], 16_000).unwrap();
    let words = vec![
        Word {
            word: "Before!".into(),
            start: 0.1,
            end: 1.2346,
        },
        Word {
            word: "Second.".into(),
            start: 1.2346,
            end: 11.2346,
        },
    ];
    lib::write_transcript(d, "Reading", "Before! Second.").unwrap();
    lib::write_words(d, "Reading", &words).unwrap();
    let revision = lib::get(d, "Reading").unwrap().audio_revision;
    let key = format!(
        "Reading|{revision}|10.0|0|Before! Second.|{}",
        serde_json::to_string(&words).unwrap()
    );
    let tag = blake3::hash(key.as_bytes()).to_hex()[..16].to_owned();
    let cache = d.join(".work").join("refs");
    fs::create_dir_all(&cache).unwrap();
    let old = cache.join(format!("{tag}.wav"));
    fs::copy(&wav, &old).unwrap();
    fs::write(old.with_extension("txt"), "Second.").unwrap();
    let (fresh, transcript) =
        super::super::reference::prepare_reference(d, "Reading", 10., 0).unwrap();
    assert_ne!(fresh, old);
    assert_eq!(reference_seconds(&fresh).unwrap(), 10.);
    assert!(
        transcript.is_none() && old.exists(),
        "do not overwrite old files or reuse their invalid transcript"
    );
}

#[test]
fn minimum_manual_window_cannot_publish_a_shorter_unrestorable_receipt() {
    let fixture = fixture();
    let d = fixture.path();
    let select = |window| prepare(d, d, "Reading", None, Some(window), None);
    let first = select((0.0005, 0.5005)).unwrap();
    let start = first["start"].as_f64().unwrap();
    let end = first["end"].as_f64().unwrap();
    assert_eq!(start, 0.001);
    assert!((end - 0.501).abs() < 1e-8);
    let restored = select((start, end)).unwrap();
    assert_eq!(first["origin_revision"], restored["origin_revision"]);
    let wav = preview_audio(d, restored["id"].as_str().unwrap()).unwrap();
    assert_eq!(reference_seconds(&wav).unwrap(), 0.5);
    // At the end of this very short source, there is no room to extend the
    // rounded end. Refuse instead of publishing an impossible session.
    let source = d.join("Reading.wav");
    crate::audio::wavio::write_mono_f32(&source, &vec![0.1; 24_024], 48_000).unwrap();
    let receipts = || fs::read_dir(preview_root(d)).unwrap().count();
    let count = receipts();
    assert!(select((0.0005, 0.5005)).is_err());
    assert_eq!(receipts(), count);
}
