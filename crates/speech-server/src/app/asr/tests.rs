use super::*;

fn selection(root: &Path, value: serde_json::Value) -> std::path::PathBuf {
    let models = root.join("models");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("active.json"), value.to_string()).unwrap();
    models
}

#[test]
fn mixed_book_does_not_require_german_support_for_an_optional_gigaam_check() {
    let root = tempfile::tempdir().unwrap();
    let models = selection(root.path(), json!({"asr_engine":"gigaam","asr":"v4","asr_backend":"cpu"}));
    assert!(supports_optional_check(root.path(), &models, "ru"));
    assert!(supports_optional_check(root.path(), &models, "auto"));
    assert!(!supports_optional_check(root.path(), &models, "de"));
    assert!(choice(root.path(), &models, "de", "block").is_err());
    selection(root.path(), json!({"asr_engine":"parakeet","asr":"v3","asr_backend":"cpu"}));
    assert!(supports_optional_check(root.path(), &models, "de"));
}

#[test]
fn voice_reference_uses_installed_chinese_asr_without_overwriting_gigaam_for_russian() {
    use crate::engines::models::AsrChoice;
    let root = tempfile::tempdir().unwrap();
    let settings = json!({"asr_engine":"gigaam","asr":"v4","asr_backend":"cpu"});
    let models = selection(root.path(), settings.clone());
    let before = std::fs::read(models.join("active.json")).unwrap();
    let is_nemotron_or_giga = |choice: &AsrChoice| {
        matches!(choice, AsrChoice::Server { model, .. } if matches!(model.id, "gigaam-v4" | "nemotron"))
    };
    let select = |lang| reference_choice(root.path(), &models, &settings, lang, "fixture", None, is_nemotron_or_giga);
    assert!(matches!(select("zh").unwrap(), AsrChoice::Server { model, .. } if model.id == "nemotron"));
    assert!(matches!(select("ru").unwrap(), AsrChoice::Server { model, .. } if model.id == "gigaam-v4"));
    assert!(select("auto").is_err());
    // Manual wins even though the global selected GigaAM understands Russian.
    assert!(matches!(
        reference_choice(root.path(), &models, &settings, "ru", "fixture", Some("nemotron"), is_nemotron_or_giga).unwrap(),
        AsrChoice::Server { model, .. } if model.id == "nemotron",
    ));
    assert!(reference_choice(root.path(), &models, &settings, "zh", "fixture", Some("gigaam-v4"), is_nemotron_or_giga).is_err());
    let only_nemotron = |choice: &AsrChoice| matches!(choice, AsrChoice::Server { model, .. } if model.id == "nemotron");
    assert!(matches!(
        reference_choice(root.path(), &models, &settings, "ru", "fixture", None, only_nemotron).unwrap(),
        AsrChoice::Server { model, .. } if model.id == "nemotron",
    ));
    assert!(reference_choice(root.path(), &models, &settings, "ru", "fixture", Some("gigaam-v4"), only_nemotron).is_err());
    assert_eq!(parse_reference_asr(Some(&json!("auto"))).unwrap(), None);
    assert_eq!(parse_reference_asr(Some(&json!("nemotron"))).unwrap(), Some("nemotron"));
    assert!(parse_reference_asr(Some(&json!("cloud"))).is_err());
    assert!(parse_reference_asr(Some(&json!(null))).is_err());
    assert_eq!(std::fs::read(models.join("active.json")).unwrap(), before);
    assert!(choice(root.path(), &models, "zh", "ordinary transcription remains strict").is_err());
}

#[test]
fn voice_reference_without_compatible_local_model_does_not_install_or_guess() {
    use crate::engines::models::AsrChoice;
    let root = tempfile::tempdir().unwrap();
    let settings = json!({"asr_engine":"gigaam","asr":"v4","asr_backend":"cpu"});
    let models = selection(root.path(), settings.clone());
    assert!(reference_choice(root.path(), &models, &settings, "zh", "fixture", None, |candidate| {
        matches!(candidate, AsrChoice::Server { model, .. } if model.id == "gigaam-v4")
    }).is_err());
    assert!(transcribe_reference(root.path(), &models, &root.path().join("not-opened.wav"), "zh", "fixture", None).is_err());
    assert!(!root.path().join("tools").exists());
    assert_eq!(std::fs::read_dir(&models).unwrap().count(), 1);
}

#[test]
fn asr_preparation_uses_its_stage_backend_instead_of_other_stages() {
    let root = tempfile::tempdir().unwrap();
    let models = selection(
        root.path(),
        json!({"local_backend":"gpu", "asr_backend":"cpu", "sep_backend":"gpu", "diar_backend":"gpu"}),
    );
    // Parakeet v3 runs in the server's processor build
    let cpu = crate::engines::acpp::component(crate::engines::acpp::build_for("cpu").unwrap()).to_string();
    assert_eq!(missing_parts(root.path(), &models, "parakeet"), ["parakeet".to_string(), cpu]);
    selection(
        root.path(),
        json!({"local_backend":"cpu", "asr_backend":"gpu", "sep_backend":"cpu", "diar_backend":"cpu"}),
    );
    // CrisperWhisper: its weights, the language id on transcribe.cpp, and the server build of the card with its runtime
    let mut whisper: Vec<String> =
        ["crisperwhisper-turbo", "langid", crate::engines::models::tcpp_build(&models).dir()].map(String::from).to_vec();
    if let Ok(build) = crate::engines::acpp::build_for("gpu") {
        whisper.push(crate::engines::acpp::component(build).to_string());
        whisper.extend(crate::engines::acpp::runtime_component(build).map(String::from));
    }
    assert_eq!(missing_parts(root.path(), &models, "whisper"), whisper);
}

/// Russian speech VoxLingua107 names Belarusian goes to the model that knows Russian, in Russian, and so does speech
/// whose second candidate the model knows; speech in a language far from all of the model's (Georgian, Chinese) is
/// named as it is, for CrisperWhisper or a refusal by name.
#[test]
fn a_close_language_the_model_lacks_is_read_in_the_one_it_knows() {
    let parakeet = ["en", "ru", "uk", "de", "hr", "pl"];
    let ranked = |xs: &[(&str, f32)]| xs.iter().map(|(c, p)| (c.to_string(), *p)).collect::<Vec<_>>();
    assert_eq!(routed_language(&ranked(&[("be", 0.94), ("ru", 0.04), ("uk", 0.01)]), &parakeet).as_deref(), Some("ru"));
    assert_eq!(routed_language(&ranked(&[("be", 0.99), ("lt", 0.004), ("lv", 0.003)]), &parakeet).as_deref(), Some("ru"), "Belarusian alone: read as Russian");
    assert_eq!(routed_language(&ranked(&[("sl", 0.70), ("hr", 0.25), ("sr", 0.02)]), &parakeet).as_deref(), Some("hr"), "the second candidate is known");
    assert_eq!(routed_language(&ranked(&[("ka", 0.97), ("hy", 0.01), ("az", 0.01), ("ru", 0.005)]), &parakeet).as_deref(), Some("ka"), "Georgian is not read as Russian");
    assert_eq!(routed_language(&ranked(&[("zh", 0.90), ("yue", 0.05), ("ja", 0.03)]), &parakeet).as_deref(), Some("zh"));
    assert_eq!(routed_language(&ranked(&[("be", 0.94), ("ru", 0.04)]), &[]).as_deref(), Some("be"), "a recogniser that reads every language gets the language heard");
}

/// A project's language is the voice's only when the detector holds it likely: an English voice cloned into a Russian
/// project stays English, Russian heard as Belarusian is Russian, a project in «auto» names nothing.
#[test]
fn a_project_s_language_is_taken_only_when_the_detector_holds_it_likely() {
    let ranked = |xs: &[(&str, f32)]| xs.iter().map(|(c, p)| (c.to_string(), *p)).collect::<Vec<_>>();
    assert_eq!(hinted_language(&ranked(&[("en", 0.95), ("cy", 0.02), ("ga", 0.01), ("ru", 0.005)]), "ru"), None);
    assert_eq!(hinted_language(&ranked(&[("be", 0.60), ("ru", 0.40)]), "ru").as_deref(), Some("ru"));
    assert_eq!(hinted_language(&ranked(&[("be", 0.97), ("lt", 0.01), ("pl", 0.01)]), "ru").as_deref(), Some("ru"), "taken for its close language");
    assert_eq!(hinted_language(&ranked(&[("en", 0.95)]), "auto"), None);
}

#[test]
fn an_explicit_missing_recognizer_returns_an_error_without_installing() {
    let _language = crate::i18n::test_language("ru");
    let root = tempfile::tempdir().unwrap();
    let models = selection(root.path(), json!({"local_backend":"cpu", "asr_engine":"parakeet"}));
    let before = std::fs::read(models.join("active.json")).unwrap();
    assert_eq!(
        choice_of(root.path(), &models, "en", "voice", "whisper").unwrap_err(),
        t!("listen-whisper-missing")
    );
    assert!(!root.path().join("tools").exists());
    assert!(!models.join("whisper").exists());
    assert_eq!(std::fs::read(models.join("active.json")).unwrap(), before);
}

#[test]
fn each_request_resolves_current_selection_without_changing_previous_specification() {
    let root = tempfile::tempdir().unwrap();
    let models = selection(root.path(), json!({"local_backend":"cpu", "asr":"int8"}));
    for id in ["transcribe-engine-cpu", "parakeet", "parakeet-ultra"] {
        // installed means the markers at their pinned size: the content is not read here
        for m in crate::setup::manifest().iter().find(|c| c.id == id).unwrap().markers {
            let path = root.path().join(m.rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::File::create(path).unwrap().set_len(m.expect).unwrap();
        }
    }
    let first = choice(root.path(), &models, "en", "voice").unwrap();
    selection(root.path(), json!({"local_backend":"cpu", "asr":"ultra-int8"}));
    let second = choice(root.path(), &models, "en", "voice").unwrap();
    assert!(
        matches!(first, crate::engines::asr::AsrChoice::Server {model, choice: "cpu", ..} if model.id == "parakeet-v3")
    );
    assert!(
        matches!(second, crate::engines::asr::AsrChoice::Ggml {model, build: crate::engines::tcpp_asr::Build::Cpu, ..} if model.id == "parakeet-ultra")
    );
    assert_ne!(first.label(), second.label());
}

#[test]
fn an_explicit_engine_language_error_keeps_the_requested_engine() {
    let _language = crate::i18n::test_language("ru");
    let root = tempfile::tempdir().unwrap();
    let models = selection(root.path(), json!({"local_backend":"cpu"}));
    let err = choice_of(root.path(), &models, "zz", "voice", "nemotron").unwrap_err();
    assert_eq!(
        err,
        t!(
            "listen-gguf-lang",
            engine = crate::engines::tcpp_asr::model("nemotron").unwrap().name,
            lang = "zz".to_string()
        )
    );
}

#[test]
fn missing_parts_name_the_chosen_recogniser() {
    let root = tempfile::tempdir().unwrap();
    let models = root.path().join("models");
    let whisper = super::missing_parts(root.path(), &models, "whisper");
    assert!(whisper.iter().any(|id| id == "crisperwhisper-turbo"), "{whisper:?}");
    assert!(whisper.iter().any(|id| id == "langid"), "{whisper:?}");
    let nemotron = super::missing_parts(root.path(), &models, "nemotron");
    assert!(nemotron.iter().any(|id| id == "asr-gguf-nemotron"), "{nemotron:?}");
    assert!(!nemotron.iter().any(|id| id.starts_with("crisperwhisper")), "{nemotron:?}");
}

/// Outside the model's own languages the recording goes to CrisperWhisper, so «auto» picks the likeliest language it
/// can read: VoxLingua107 also names languages Whisper has no token for (Esperanto, Guarani, Interlingua).
#[test]
fn a_language_no_recogniser_knows_gives_way_to_the_likeliest_one_it_does() {
    let ranked = |cs: &[(&str, f32)]| cs.iter().map(|(c, p)| ((*c).to_string(), *p)).collect::<Vec<_>>();
    assert_eq!(recognisable_language(&ranked(&[("eo", 0.5), ("zh", 0.3), ("ru", 0.2)])).as_deref(), Some("zh"));
    assert_eq!(recognisable_language(&ranked(&[("ru", 0.6), ("be", 0.4)])).as_deref(), Some("ru"));
    // all candidates outside any recogniser: the top is named, to be refused by name
    assert_eq!(recognisable_language(&ranked(&[("gn", 0.7), ("ia", 0.3)])).as_deref(), Some("gn"));
    assert_eq!(recognisable_language(&[]), None);
}

#[test]
fn acting_secondary_does_not_reuse_automatic_whisper_fallback_as_independent() {
    let root=tempfile::tempdir().unwrap();
    let models=selection(root.path(),json!({"asr_engine":"parakeet","asr_backend":"cpu"}));
    let fake=models.join(crate::engines::acpp::CRISPERWHISPER_DIR);
    std::fs::create_dir(&fake).unwrap();
    std::fs::write(fake.join("model.safetensors"),b"test marker, not a model").unwrap();
    assert!(matches!(choice(root.path(),&models,"zh","performance").unwrap(),
        crate::engines::models::AsrChoice::CrisperWhisper{..}));
    let audio=root.path().join("must-not-read.wav");
    assert!(second_opinion_installed(root.path(),&models,&audio,"zh").unwrap().is_none());
    assert!(!root.path().join("tools").exists());
    assert!(!audio.exists());
}
