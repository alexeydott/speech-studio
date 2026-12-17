//! Распознавание одного файла выбранным в настройках ASR: Parakeet, а язык, которого он не знает, — Whisper.
//! Общее для текста рефа голоса и проверки озвучки.

use std::path::Path;

use serde_json::json;

use crate::app::localize::Localize;
use crate::voices::ref_pick::Word;

pub struct Heard {
    pub text: String,
    pub words: Vec<Word>,
}

/// Many files at once, each with its language and what it is (named when no recogniser knows the language): a language's
/// files go to its recogniser in one batch (transcribe.cpp runs them in one pass, CrisperWhisper one by one in its server). Every file gets
/// its own answer.
pub fn transcribe_many(
    repo_root: &Path,
    models_root: &Path,
    files: &[(std::path::PathBuf, String, String)],
) -> Result<std::collections::HashMap<std::path::PathBuf, Result<Heard, String>>, String> {
    let mut by_lang: std::collections::BTreeMap<&str, Vec<(&std::path::PathBuf, &str)>> = Default::default();
    for (file, lang, what) in files {
        by_lang
            .entry(if lang == "auto" { "" } else { lang.as_str() })
            .or_default()
            .push((file, what.as_str()));
    }
    let work = tempfile::Builder::new().prefix("asr-many-").tempdir().map_err(|e| e.to_string())?;
    std::env::set_var("DUB_ASR_BACKEND", crate::engines::models::stage_backend(models_root, "asr_backend"));
    let mut out = std::collections::HashMap::new();
    for (lang, group) in by_lang {
        let choice = match choice(repo_root, models_root, lang, group[0].1) {
            Ok(c) => c,
            Err(e) => {
                for (file, _) in group {
                    out.insert(file.clone(), Err(e.clone()));
                }
                continue;
            }
        };
        let mut wavs = Vec::new();
        let mut ready = Vec::new();
        for (k, (file, _)) in group.iter().enumerate() {
            let wav = work.path().join(format!("{lang}-{k}.wav"));
            match crate::audio::media::to_16k_mono(file, &wav) {
                Ok(()) => {
                    wavs.push(wav);
                    ready.push(*file);
                }
                Err(e) => {
                    out.insert((*file).clone(), Err(e));
                }
            }
        }
        let mut engine = match crate::engines::asr::build_engine(&choice, None) {
            Ok(e) => e,
            Err(e) => {
                for file in ready {
                    out.insert(file.clone(), Err(e.clone()));
                }
                continue;
            }
        };
        let heard = engine.transcribe_many_words(&wavs, if lang.is_empty() { "auto" } else { lang });
        for (file, words) in ready.into_iter().zip(heard) {
            let heard = words.map_err(|e| e.localize()).map(|words| Heard {
                text: dub_asr::join_text(words.iter().map(|w| w.word.as_str())),
                words: words
                    .iter()
                    .map(|w| Word {
                        word: w.word.clone(),
                        start: w.start,
                        end: w.end,
                    })
                    .collect(),
            });
            out.insert(file.clone(), heard);
        }
    }
    Ok(out)
}

pub fn transcribe(repo_root: &Path, models_root: &Path, audio: &Path, lang: &str, what: &str) -> Result<Heard, String> {
    let choice = choice(repo_root, models_root, lang, what)?;
    run(&choice, models_root, audio, if lang == "auto" { "" } else { lang })
}

/// The exact offline variants that the reference selector supports.
const REFERENCE_MODELS: &[(&str, &str, &str)] = &[
    ("nemotron", "nemotron", ""),
    ("crisperwhisper-turbo", "whisper", ""),
    ("parakeet-v3", "parakeet", "v3"),
    ("parakeet-ultra", "parakeet", "ultra"),
    ("gigaam-v4", "gigaam", "v4"),
    ("gigaam-multilingual", "gigaam", "multilingual"),
];

pub(crate) fn parse_reference_asr(v: Option<&serde_json::Value>) -> Result<Option<&'static str>, String> {
    match v {
        None => Ok(None),
        Some(v) if v.as_str() == Some("auto") => Ok(None),
        Some(v) => REFERENCE_MODELS.iter()
            .find_map(|(id, _, _)| (v.as_str() == Some(*id)).then_some(Some(*id)))
            .ok_or_else(|| t!("voice-reference-asr-invalid")),
    }
}

fn reference_id(choice: &crate::engines::models::AsrChoice) -> &'static str {
    use crate::engines::models::AsrChoice;
    match choice {
        AsrChoice::CrisperWhisper { .. } => "crisperwhisper-turbo",
        AsrChoice::Ggml { model, .. } | AsrChoice::Server { model, .. } => model.id,
    }
}

fn reference_model(
    repo: &Path, models: &Path, selection: &serde_json::Value, id: &str,
) -> Option<crate::engines::models::AsrChoice> {
    let (_, engine, variant) = REFERENCE_MODELS.iter().find(|entry| entry.0 == id)?;
    let mut local = selection.clone();
    local["asr_engine"] = json!(engine);
    local["asr"] = json!(variant);
    let choice = crate::engines::models::resolve_asr_choice(repo, models, &local);
    (reference_id(&choice) == id).then_some(choice)
}

/// A voice-library reference can be in a different language from the project
/// and the selected job recognizer. Resolve a local model and run that exact
/// choice once, without installing components or retrying poor results.
pub(crate) fn transcribe_reference(
    repo: &Path, models: &Path, audio: &Path, lang: &str, what: &str, requested: Option<&str>,
) -> Result<(Heard, serde_json::Value), String> {
    let selection = crate::engines::models::load_selection(models);
    let choice = reference_choice(repo, models, &selection, lang, what, requested, |choice| {
        reference_choice_installed(repo, models, choice)
    })?;
    let heard = run_recognition(&choice, audio, lang, None)?;
    let receipt = json!({"id":reference_id(&choice),"label":choice.label(),"language":lang});
    Ok((heard, receipt))
}

pub(crate) fn reference_asr_options(repo: &Path, models: &Path, lang: Option<&str>) -> serde_json::Value {
    let Some(lang) = lang else {
        return json!({"language":null,"models":[],"preferred":null});
    };
    let selection = crate::engines::models::load_selection(models);
    let installed = |choice: &crate::engines::models::AsrChoice| reference_choice_installed(repo, models, choice);
    let available = REFERENCE_MODELS.iter().filter_map(|(id, _, _)| {
        let choice = reference_model(repo, models, &selection, id)?;
        (choice.knows(lang) && installed(&choice)).then(|| json!({"id":id,"label":choice.label()}))
    }).collect::<Vec<_>>();
    let preferred = reference_choice(repo, models, &selection, lang, "", None, installed)
        .ok().map(|choice| reference_id(&choice));
    json!({"language":lang,"models":available,"preferred":preferred})
}

fn reference_choice(
    repo: &Path, models: &Path, selection: &serde_json::Value, lang: &str, what: &str,
    requested: Option<&str>, installed: impl Fn(&crate::engines::models::AsrChoice) -> bool,
) -> Result<crate::engines::models::AsrChoice, String> {
    use crate::engines::models::resolve_asr_choice;
    if lang.is_empty() || lang.eq_ignore_ascii_case("auto") {
        return Err(t!("voice-reference-language-needed"));
    }
    let usable = |choice: &crate::engines::models::AsrChoice| choice.knows(lang) && installed(choice);
    if let Some(id) = requested {
        return reference_model(repo, models, selection, id).filter(usable)
            .ok_or_else(|| t!("voice-reference-asr-override", engine = id.to_owned(), lang = lang.to_owned()));
    }
    let selected = resolve_asr_choice(repo, models, selection);
    let asked_for_whisper = selection.get("asr_engine").and_then(serde_json::Value::as_str) == Some("whisper");
    if (!asked_for_whisper || reference_id(&selected) == "crisperwhisper-turbo") && usable(&selected) {
        return Ok(selected);
    }
    REFERENCE_MODELS.iter().filter_map(|(id, _, _)| reference_model(repo, models, selection, id))
        .find(usable)
        .ok_or_else(|| t!("voice-reference-asr-missing", name = what.to_owned(), lang = lang.to_owned()))
}

fn reference_choice_installed(repo: &Path, models: &Path, choice: &crate::engines::models::AsrChoice) -> bool {
    use crate::engines::{acpp, models::AsrChoice, tcpp_asr};
    let server = |choice| {
        acpp::build_for(choice).is_ok_and(|build| {
            acpp::exe(repo, build).is_file()
                && (std::env::var_os("SPEECH_STUDIO_AUDIOCPP_SERVER").is_some()
                    || acpp::missing_libraries(repo, build).is_empty())
        })
    };
    match choice {
        AsrChoice::Ggml { build, model, .. } => tcpp_asr::installed(models, *build, model),
        AsrChoice::CrisperWhisper { choice, .. } => acpp::crisperwhisper_installed(models) && server(choice),
        AsrChoice::Server { model, choice, .. } => dub_asr::tcpp::model_path(models, model).is_file() && server(choice),
    }
}

/// Optional acoustic checks can ask for a transcript. An unsupported language needs a listening
/// note instead of aborting the entire book. Required ASR and runtime failures remain strict.
pub(crate) fn supports_optional_check(repo_root: &Path, models_root: &Path, lang: &str) -> bool {
    if lang.is_empty() || lang == "auto" {
        return true;
    }
    let selection = crate::engines::models::load_selection(models_root);
    let engine = selection.get("asr_engine").and_then(serde_json::Value::as_str).unwrap_or_default();
    crate::engines::models::resolve_asr_choice(repo_root, models_root, &selection).knows(lang)
        || (matches!(engine, "" | "parakeet") && whisper_for(repo_root, models_root, selection, lang).is_some())
}

#[test]
fn installed_whisper_only_covers_its_known_languages() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(crate::engines::acpp::CRISPERWHISPER_DIR);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("model.safetensors"), []).unwrap();
    assert!(!supports_optional_check(root.path(), root.path(), "eo"));
    assert!(choice(root.path(), root.path(), "eo", "test").is_err());
    assert!(whisper_for(root.path(), root.path(), json!({}), "de").is_some());
}

fn whisper_for(repo: &Path, models: &Path, mut selection: serde_json::Value, lang: &str) -> Option<crate::engines::models::AsrChoice> {
    selection.as_object_mut()?.insert("asr_engine".into(), json!("whisper"));
    let whisper = crate::engines::models::resolve_asr_choice(repo, models, &selection);
    (matches!(whisper, crate::engines::models::AsrChoice::CrisperWhisper { .. }) && whisper.knows(lang)).then_some(whisper)
}

/// The recogniser for `lang`: the one chosen in the settings, Whisper for a language it does not know.
pub fn choice(repo_root: &Path, models_root: &Path, lang: &str, what: &str) -> Result<crate::engines::models::AsrChoice, String> {
    choice_of(repo_root, models_root, lang, what, "")
}

/// The recogniser for `lang` with `engine` (parakeet, nemotron, whisper) in place of the settings' one; empty
/// keeps it. A recogniser that was asked for but is not downloaded, or does not know the language, is an error, not
/// another recogniser; only Parakeet, the default, gives way to Whisper for a language it lacks.
pub fn choice_of(repo_root: &Path, models_root: &Path, lang: &str, what: &str, engine: &str) -> Result<crate::engines::models::AsrChoice, String> {
    let mut sel = crate::engines::models::load_selection(models_root);
    if !engine.is_empty() {
        if let Some(obj) = sel.as_object_mut() {
            obj.insert("asr_engine".into(), json!(engine));
        }
    }
    let asked = sel.get("asr_engine").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    let choice = crate::engines::models::resolve_asr_choice(repo_root, models_root, &sel);
    if asked == "whisper" && !matches!(choice, crate::engines::models::AsrChoice::CrisperWhisper { .. }) {
        return Err(t!("listen-whisper-missing"));
    }
    let lang = if lang.is_empty() || lang == "auto" { "" } else { lang };
    if !choice.knows(lang) {
        if !matches!(asked.as_str(), "" | "parakeet") {
            let name = match &choice {
                crate::engines::models::AsrChoice::Ggml { model, .. } | crate::engines::models::AsrChoice::Server { model, .. } => model.name,
                crate::engines::models::AsrChoice::CrisperWhisper { .. } => "CrisperWhisper",
            };
            return Err(t!("listen-gguf-lang", engine = name, lang = lang.to_string()));
        }
        let whisper = whisper_for(repo_root, models_root, sel, lang)
            .ok_or_else(|| t!("voice-lang-needs-whisper", name = what.to_string(), lang = lang.to_string()))?;
        return Ok(whisper);
    }
    match &choice {
        crate::engines::models::AsrChoice::Ggml { build, model, .. } if !crate::engines::tcpp_asr::installed(models_root, *build, model) => {
            return Err(t!("listen-gguf-missing", engine = model.name));
        }
        crate::engines::models::AsrChoice::Server { model, .. } if !dub_asr::tcpp::model_path(models_root, model).is_file() => {
            return Err(t!("listen-gguf-missing", engine = model.name));
        }
        _ => {}
    }
    Ok(choice)
}

/// What the recogniser `engine` (parakeet, nemotron, whisper; empty: the settings' one) needs and this computer does
/// not have yet: its model and its engine, with their CUDA libraries when recognition runs on the card.
pub fn missing_parts(repo_root: &Path, models_root: &Path, engine: &str) -> Vec<String> {
    let mut sel = crate::engines::models::load_selection(models_root);
    if !engine.is_empty() {
        if let Some(obj) = sel.as_object_mut() {
            obj.insert("asr_engine".into(), json!(engine));
        }
    }
    let mut ids: Vec<String> = Vec::new();
    if sel.get("asr_engine").and_then(serde_json::Value::as_str) == Some("whisper") {
        // its weights, and the language id (VoxLingua107) with the transcribe.cpp build it runs on for «auto»
        if !crate::engines::acpp::crisperwhisper_installed(models_root) {
            ids.push("crisperwhisper-turbo".to_string());
        }
        ids.extend(["langid".to_string(), crate::engines::models::tcpp_build(models_root).dir().to_string()]);
        if let Ok(build) = crate::engines::acpp::build_for(crate::engines::models::server_choice(models_root, "asr_backend")) {
            ids.push(crate::engines::acpp::component(build).to_string());
            ids.extend(crate::engines::acpp::runtime_component(build).map(str::to_string));
        }
    } else {
        match crate::engines::models::resolve_asr_choice(repo_root, models_root, &sel) {
            crate::engines::models::AsrChoice::Ggml { build, model, .. } => {
                ids.extend([build.dir().to_string(), model.component.to_string()]);
                if matches!(build, crate::engines::tcpp_asr::Build::Cuda) {
                    ids.push("cuda-runtime".to_string());
                }
            }
            // the model, the server build of the recognition device and its CUDA runtime
            crate::engines::models::AsrChoice::Server { model, choice, .. } => {
                ids.push(model.component.to_string());
                if let Ok(build) = crate::engines::acpp::build_for(choice) {
                    ids.push(crate::engines::acpp::component(build).to_string());
                    ids.extend(crate::engines::acpp::runtime_component(build).map(str::to_string));
                }
            }
            crate::engines::models::AsrChoice::CrisperWhisper { .. } => {}
        }
    }
    let manifest = crate::setup::manifest();
    ids.retain(|id| {
        manifest
            .iter()
            .find(|c| c.id == id.as_str())
            .is_some_and(|c| !crate::setup::component_status(repo_root, c).installed)
    });
    ids
}

/// Downloads in the running job what the recogniser `engine` lacks (see `missing_parts`).
pub fn ensure(repo_root: &Path, models_root: &Path, engine: &str, progress: &crate::setup::ProgressCb) -> Result<(), String> {
    let ids = missing_parts(repo_root, models_root, engine);
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    super::engine_setup::ensure_components(repo_root, &ids, progress)
}

fn alternate_engine(first_whisper: bool) -> &'static str {
    if first_whisper { "parakeet" } else { "whisper" }
}

/// Whisper when `transcribe` runs Parakeet or Nemotron, Parakeet when it runs Whisper, if that one is on this computer
/// and knows the language: a second opinion on a take its sound made suspect (Game Dub's checks heard a repeat one of
/// them missed). `None` when there is no such model.
pub fn second_opinion(repo_root: &Path, models_root: &Path, audio: &Path, lang: &str) -> Result<Option<Heard>, String> {
    let mut sel = crate::engines::models::load_selection(models_root);
    let first = crate::engines::models::resolve_asr_choice(repo_root, models_root, &sel);
    let lang = if lang.is_empty() || lang == "auto" { "" } else { lang };
    let first_whisper = matches!(first, crate::engines::models::AsrChoice::CrisperWhisper { .. });
    if let Some(obj) = sel.as_object_mut() {
        obj.insert("asr_engine".into(), json!(alternate_engine(first_whisper)));
    }
    let second = crate::engines::models::resolve_asr_choice(repo_root, models_root, &sel);
    if matches!(second, crate::engines::models::AsrChoice::CrisperWhisper { .. }) == first_whisper || !second.knows(lang) {
        return Ok(None);
    }
    run(&second, models_root, audio, lang).map(Some)
}

/// Acting's optional additional check must never provision an engine. Use
/// the actually selected primary (including the existing language fallback)
/// to avoid mistaking the same model for independent corroboration.
pub(crate) fn second_opinion_installed(
    repo_root: &Path, models_root: &Path, audio: &Path, lang: &str,
) -> Result<Option<Heard>, String> {
    use crate::engines::{acpp, models::AsrChoice};
    let primary=choice(repo_root,models_root,lang,"performance")?;
    let first_whisper=matches!(primary,AsrChoice::CrisperWhisper{..});
    let alternate = alternate_engine(first_whisper);
    let Ok(second)=choice_of(repo_root,models_root,lang,"performance",alternate) else{return Ok(None)};
    if matches!(second,AsrChoice::CrisperWhisper{..})==first_whisper{return Ok(None)}
    // choice_of checks model availability and supported language. The
    // audio.cpp backend executable must also exist before it can be asked.
    match &second {
        AsrChoice::CrisperWhisper{choice,..}|AsrChoice::Server{choice,..}=>{
            let Ok(build)=acpp::build_for(choice) else{return Ok(None)};
            if !acpp::exe(repo_root,build).is_file(){return Ok(None)}
        }
        AsrChoice::Ggml{..}=>{}
    }
    run(&second,models_root,audio,lang).map(Some)
}

/// Below this share of the probability in a model's own languages the recording is taken to be in another language.
/// VoxLingua107 mixes close languages (Russian FLEURS clips came out Belarusian 0.60 / Russian 0.40), so a share this
/// size still means the model's language; Chinese gives its share near zero.
const OWN_LANGUAGES_MIN: f32 = 0.1;

/// The language of 16 kHz mono speech by VoxLingua107 (its first 30 s), for a model that knows `known` (its own
/// languages): `hint` (a language the speech is expected in; empty or «auto» — none) when the detector holds it likely
/// too (`hinted_language`); else its likeliest own language while those hold a noticeable share, else
/// `routed_language` of all the candidates, so «auto» never routes a recording to a model that cannot read it (a
/// Chinese reference recognised by Parakeet, which does not know it, came back empty and was refused as silent) nor
/// Russian heard as Belarusian away from it. None for a clip too short to hear. Needs the langid helper and the tcpp
/// build on disk.
pub(crate) fn spoken_language(models_root: &Path, wav: &Path, known: &[&str], hint: &str) -> Result<Option<String>, String> {
    let (pcm, _) = crate::audio::wavio::read_mono_f32_head(wav, 30 * 16_000)?;
    if pcm.len() < dub_asr::tcpp::LANGID_MIN_SAMPLES {
        return Ok(None);
    }
    let pcm = pcm.as_slice();
    let engine = dub_asr::tcpp::engine_dir(models_root, crate::engines::models::tcpp_build(models_root));
    let model = dub_asr::tcpp::helper_path(models_root, &dub_asr::tcpp::LANGID);
    let hinted = !hint.is_empty() && hint != "auto";
    let all = if hinted { Some(dub_asr::tcpp::detect_language(&engine, &model, pcm, &[])?) } else { None };
    if let Some(lang) = all.as_ref().and_then(|all| hinted_language(&all.ranked, hint)) {
        return Ok(Some(lang));
    }
    let own = dub_asr::tcpp::detect_language(&engine, &model, pcm, known)?;
    if own.allowed_mass >= OWN_LANGUAGES_MIN {
        return Ok(own.ranked.into_iter().next().map(|(code, _)| code));
    }
    let all = match all {
        Some(all) => all,
        None => dub_asr::tcpp::detect_language(&engine, &model, pcm, &[])?,
    };
    Ok(routed_language(&all.ranked, known))
}

/// `hint` when the detector holds it likely: it, or a close language it is taken for (`CLOSE`), is among the likeliest
/// `KNOWN_AMONG` candidates. None otherwise: an English voice in a Russian project is recognised in English.
fn hinted_language(ranked: &[(String, f32)], hint: &str) -> Option<String> {
    ranked
        .iter()
        .take(KNOWN_AMONG)
        .any(|(code, _)| code == hint || CLOSE.iter().any(|(from, to)| from == code && *to == hint))
        .then(|| hint.to_string())
}

/// How many of the likeliest candidates are looked through for a language the model knows: VoxLingua107 puts a close
/// language first and the right one just after it (Russian clips came out Belarusian 0.60 / Russian 0.40), while
/// speech of a language far from all of the model's (Chinese, Georgian) has none of them this high.
const KNOWN_AMONG: usize = 3;

/// Languages VoxLingua107 takes for a close one: speech it names so is read in the other, when the model knows it.
const CLOSE: &[(&str, &str)] = &[("be", "ru"), ("uk", "ru"), ("bs", "hr"), ("sr", "hr")];

/// From language candidates ranked by likelihood, the language a model knowing `known` reads the speech in: the first
/// of the likeliest `KNOWN_AMONG` it knows, itself or as the close language it is taken for; when none of them is, the
/// likeliest a recogniser here can read (`recognisable_language`), for CrisperWhisper or a refusal by name.
fn routed_language(ranked: &[(String, f32)], known: &[&str]) -> Option<String> {
    let knows = |code: &str| known.contains(&code);
    ranked
        .iter()
        .take(KNOWN_AMONG)
        .find_map(|(code, _)| {
            if knows(code) {
                return Some(code.clone());
            }
            CLOSE.iter().find(|(from, to)| from == code && knows(to)).map(|(_, to)| to.to_string())
        })
        .or_else(|| recognisable_language(ranked))
}

/// From language candidates ranked by likelihood, the likeliest one a recogniser here can read (CrisperWhisper's
/// languages); the likeliest overall when none of them can, so a recording in a language no recogniser knows is still
/// named and refused by name rather than mis-sent.
fn recognisable_language(ranked: &[(String, f32)]) -> Option<String> {
    ranked
        .iter()
        .find(|(code, _)| acpp_server::language::whisper_code(code).is_ok())
        .or_else(|| ranked.first())
        .map(|(code, _)| code.clone())
}

fn run(choice: &crate::engines::models::AsrChoice, models_root: &Path, audio: &Path, lang: &str) -> Result<Heard, String> {
    run_recognition(choice, audio, lang, Some(models_root))
}

fn run_recognition(
    choice: &crate::engines::models::AsrChoice, audio: &Path, lang: &str, legacy_backend: Option<&Path>,
) -> Result<Heard, String> {
    if legacy_backend.is_none() { crate::jobs::check_cancelled()?; }
    let work = tempfile::Builder::new().prefix("asr-").tempdir().map_err(|e| e.to_string())?;
    let wav = work.path().join("in-16k.wav");
    crate::audio::media::to_16k_mono(audio, &wav)?;
    let mut asr = if let Some(models_root) = legacy_backend {
        std::env::set_var("DUB_ASR_BACKEND", crate::engines::models::stage_backend(models_root, "asr_backend"));
        crate::engines::asr::build_engine(choice, None)?
    } else {
        // Reference engines' build/device is explicit in AsrChoice. Do not
        // change the process environment used by the separate ONNX path.
        crate::jobs::check_cancelled()?;
        match crate::jobs::current() {
            Some(job) => crate::engines::asr::build_engine_live(choice, job.shared_cancellation_flag())?,
            None => crate::engines::asr::build_engine(choice, None)?,
        }
    };
    let segments = asr.transcribe(&wav, if lang.is_empty() { "auto" } else { lang });
    if legacy_backend.is_none() { crate::jobs::check_cancelled()?; }
    let segments = segments.map_err(|e| e.localize())?;
    let text = dub_asr::join_text(segments.iter().map(|s| s.text.as_str()));
    let words = segments.iter().flat_map(|s| s.words.iter()).map(|w| Word { word: w.word.clone(), start: w.start, end: w.end }).collect();
    Ok(Heard { text, words })
}

#[cfg(test)]
mod tests;
