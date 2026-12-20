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
