//! Работа над голосом, которая идёт задачей очереди: транскрипт рефа (выбранный локальный ASR) и очистка голоса
//! от музыки и шума (Mel-Band Roformer).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::app::Localize;
use crate::voices::library as lib;

pub struct VoicePaths {
    pub repo_root: PathBuf,
    pub models_root: PathBuf,
    pub voices_dir: PathBuf,
}

pub(super) fn work_dir(voices: &Path, name: &str, what: &str) -> Result<tempfile::TempDir, String> {
    let base = voices.join(".work");
    std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    tempfile::Builder::new().prefix(&format!("{what}-")).tempdir_in(&base).map_err(|e| format!("{name}: {e}"))
}

pub(super) fn recognise_reference(p: &VoicePaths, audio: &Path, card_lang: &str, name: &str, requested: Option<&str>) -> Result<(crate::app::recognition::Heard, Value), String> {
    let lang = reference_language(card_lang, || heard_reference_language(p, audio))?;
    crate::app::recognition::transcribe_reference(&p.repo_root, &p.models_root, audio, &lang, name, requested)
}

/// The card describes the reference audio. Auto relies on an unconstrained
/// local language detector, not on the project language or recognizer.
fn reference_language(
    card_lang: &str, detect: impl FnOnce() -> Result<Option<String>, String>,
) -> Result<String, String> {
    if let Some(lang) = reference_card_language(card_lang) {
        return Ok(lang);
    }
    match detect() {
        Ok(Some(code)) => reference_card_language(&code).ok_or_else(|| t!("voice-reference-language-needed")),
        Ok(None) => Err(t!("voice-reference-language-needed")),
        Err(e) => {
            crate::jobs::check_cancelled()?;
            tracing::warn!("voice reference language id: {e}");
            Err(t!("voice-reference-language-needed"))
        }
    }
}

pub(super) fn reference_card_language(lang: &str) -> Option<String> {
    let code = lang.trim().split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    (!code.is_empty() && code != "auto").then_some(code)
}

fn heard_reference_language(p: &VoicePaths, audio: &Path) -> Result<Option<String>, String> {
    let build = crate::engines::models::tcpp_build(&p.models_root);
    let helper = dub_asr::tcpp::helper_path(&p.models_root, &dub_asr::tcpp::LANGID);
    let engine = dub_asr::tcpp::engine_dir(&p.models_root, build);
    if !helper.is_file() || !engine.join(dub_asr::tcpp::LIBRARY).is_file() {
        return Ok(None);
    }
    let work = work_dir(&p.voices_dir, "langid", "langid")?;
    let wav = work.path().join("ref16k.wav");
    crate::audio::media::to_16k_mono(audio, &wav)?;
    crate::jobs::check_cancelled()?;
    let (pcm, _) = crate::audio::wavio::read_mono_f32_head(&wav, 30 * 16_000)?;
    if pcm.len() < dub_asr::tcpp::LANGID_MIN_SAMPLES {
        return Ok(None);
    }
    let guess = dub_asr::tcpp::detect_language(&engine, &helper, &pcm, &[])?;
    Ok(dominant_reference_language(&guess.ranked))
}

/// Conservative abstention, not a calibrated certainty claim. Do not promote
/// a model-compatible runner-up when the detector did not identify it first.
fn dominant_reference_language(ranked: &[(String, f32)]) -> Option<String> {
    let [(code, best), (_, second), ..] = ranked else { return None };
    if ranked.iter().any(|(_, p)| !p.is_finite() || !(0.0..=1.0).contains(p))
        || *best < 0.65
        || best - second < 0.25
    {
        return None;
    }
    reference_card_language(code)
}

#[cfg(test)]
#[test]
fn reference_card_language_wins_and_unknown_never_assumes_the_project_language() {
    assert_eq!(
        reference_language(" zh-CN ", || panic!("the card must bypass detection")).unwrap(),
        "zh",
    );
    assert_eq!(reference_language("AUTO", || Ok(Some("zh".into()))).unwrap(), "zh");
    assert!(reference_language("", || Ok(None)).is_err());
    assert!(reference_language("auto", || Err("no local language detector".into())).is_err());
}

#[cfg(test)]
#[test]
fn reference_detection_does_not_promote_the_globally_selected_asrs_runner_up() {
    let root = tempfile::tempdir().unwrap();
    let selection = json!({"asr_engine":"gigaam","asr":"v4","asr_backend":"cpu"});
    let configured = crate::engines::models::resolve_asr_choice(root.path(), root.path(), &selection);
    assert!(configured.knows("ru"));
    assert!(!configured.knows("zh"));
    let detect = |ranks: &[(&str, f32)]| dominant_reference_language(
        &ranks.iter().map(|(code, p)| (code.to_string(), *p)).collect::<Vec<_>>()
    );
    assert_eq!(detect(&[("en", 0.86), ("ru", 0.14)]).as_deref(), Some("en"));
    assert_eq!(detect(&[("zh", 0.86), ("ru", 0.14)]).as_deref(), Some("zh"));
    assert_eq!(detect(&[("ru", 0.89), ("en", 0.11)]).as_deref(), Some("ru"));
    assert_eq!(detect(&[("ru", 0.58), ("en", 0.12)]), None);
    assert_eq!(detect(&[("zh", 0.55), ("ru", 0.45)]), None);
    assert_eq!(detect(&[("ru", f32::NAN), ("en", 0.14)]), None);
    assert_eq!(detect(&[]), None);
}

/// Transcribe a voice in its own language; legacy callers may supply the
/// project's language but it is not evidence about the voice recording.
pub fn transcribe_in(p: &VoicePaths, name: &str, _project_language: &str, progress: &dyn Fn(Value)) -> Result<Value, String> {
    let source = lib::TranscriptSource::snapshot(&p.voices_dir, name)?;
    transcribe_snapshot(p, name, &source, None, progress)
}

pub(super) fn transcribe_snapshot(p: &VoicePaths, name: &str, source: &lib::TranscriptSource, requested: Option<&str>, progress: &dyn Fn(Value)) -> Result<Value, String> {
    source.validate(&p.voices_dir, name)?;
    let work = work_dir(&p.voices_dir, name, "transcribe")?;
    let input = super::ref_selection::copy_checked(&source.audio, work.path(), &source.hash)?;
    let card = lib::read_card(&p.voices_dir, name)?;
    let shown = if card.display.is_empty() { name.to_string() } else { card.display.clone() };
    progress(json!({ "type": "progress", "stage": "voice_transcript", "msg": t!("voice-transcribing", name = shown) }));
    crate::engines::tts_host::make_room(&p.models_root);
    let (heard, asr) = recognise_reference(p, &input, &source.lang, name, requested)?;
    let text = heard.text;
    if text.is_empty() {
        return Err(t!("voice-no-speech", name = name.to_string()));
    }
    source.commit(&p.voices_dir, name, Some(&text), &heard.words)?;
    Ok(json!({ "name": name, "transcript": text, "asr": asr }))
}

/// Тайминги слов рефа длиннее `limit`, если их нет: по ним из длинного рефа берётся кусок с его текстом, без них —
/// первые `limit` секунд без текста, а Drama 3 без текста не клонирует. Расшифровку голоса не трогает.
pub fn ensure_words(p: &VoicePaths, name: &str, limit: f64, engine: &str) -> Result<(), String> {
    ensure_words_with(p, name, limit, engine, |input, lang| {
        // Drama 3 can occupy nearly all of a 24 GB card before recognition loads.
        crate::engines::tts_host::unload();
        Ok(recognise_reference(p, input, lang, name, None)?.0.words)
    })
}

fn ensure_words_with(p: &VoicePaths, name: &str, limit: f64, engine: &str,
    align: impl FnOnce(&Path, &str) -> Result<Vec<super::ref_pick::Word>, String>) -> Result<(), String> {
    if lib::read_words(&p.voices_dir, name).is_some() {
        return Ok(());
    }
    let source = lib::TranscriptSource::snapshot(&p.voices_dir, name)?;
    // Ordinary library references keep their half-second tolerance. The
    // Russian Qwen adapter cannot condition on audio beyond its physical cap;
    // skipping alignment there drops a known transcript from the clipped WAV.
    let whole_limit = if engine == crate::engines::qwen_tts::ENGINE_STRESS {
        (limit + 0.5).min(crate::engines::qwen_tts::STRESS_REF_SECS)
    } else {
        limit + 0.5
    };
    if crate::audio::media::duration(&source.audio)? <= whole_limit {
        return Ok(());
    }
    let work = work_dir(&p.voices_dir, name, "timings")?;
    let input = super::ref_selection::copy_checked(&source.audio, work.path(), &source.hash)?;
    let words = align(&input, &source.lang)?;
    if words.is_empty() {
        return Err(t!("voice-no-speech", name = name.to_string()));
    }
    source.commit(&p.voices_dir, name, None, &words)
}

#[cfg(test)]
mod capped_clone_timing_tests {
    use super::*;
    use crate::voices::{ref_pick::Word, reference::prepare_reference};

    #[test]
    fn saved_ten_and_a_quarter_second_clone_keeps_its_matching_transcript_for_russian_qwen() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let paths = VoicePaths { repo_root: root.into(), models_root: root.into(), voices_dir: root.into() };
        let name = "Audition";
        let text = "One two three.";
        let wav = root.join("Audition.wav");
        let pcm: Vec<_> = (0..164_000).map(|n| (n as f32 * 0.09).sin() * 0.18).collect();
        crate::audio::wavio::write_mono_f32(&wav, &pcm, 16_000).unwrap();
        lib::write_card(root, name, &lib::VoiceCard { lang:"en".into(), source:"transfer".into(), ..Default::default() }).unwrap();
        lib::write_transcript(root, name, text).unwrap();
        let limit = crate::engines::qwen_tts::STRESS_REF_SECS;
        // Mimic the old crop: this selected whole take has a transcript but no timings.
        assert!(prepare_reference(root, name, limit, 0).unwrap().1.is_none());
        ensure_words_with(&paths, name, limit, "higgs", |_, _| panic!("ordinary library tolerance")).unwrap();
        assert!(lib::read_words(root, name).is_none());
        // Inject known cue boundaries, not an acoustic judgement from ASR.
        ensure_words_with(&paths, name, limit, crate::engines::qwen_tts::ENGINE_STRESS, |staged, lang| {
            assert_eq!(lang, "en");
            assert_eq!(crate::audio::media::duration(staged)?, 10.25);
            Ok(vec![
                Word {word:"One".into(), start:0.1, end:4.5},
                Word {word:"two".into(), start:5.15, end:9.1},
                Word {word:"three.".into(), start:10.0, end:10.2},
            ])
        }).unwrap();
        let (bounded, matching) = prepare_reference(root, name, limit, 0).unwrap();
        assert!(crate::audio::media::duration(&bounded).unwrap() <= limit);
        assert!(matching.is_some_and(|clip| !clip.is_empty() && clip != text));
        assert_eq!(lib::read_transcript(root, name).as_deref(), Some(text));
        assert_eq!(crate::audio::media::duration(&wav).unwrap(), 10.25);
    }
}

/// Голос без музыки и шума: Roformer отделяет вокал, он заменяет звук голоса, исходник остаётся в `.originals`.
pub fn clean(p: &VoicePaths, name: &str, expected: &str, progress: &dyn Fn(Value)) -> Result<(Value, String), String> {
    let audio = lib::audio_path(&p.voices_dir, name).ok_or_else(|| t!("voice-missing", name = name.to_string()))?;
    crate::engines::tts_host::make_room(&p.models_root);
    crate::app::ensure_job_components(&p.repo_root, &p.models_root, false, false, &|ev| progress(ev))?;
    crate::app::ensure_components(&p.repo_root, &crate::engines::models::sep_components(&p.models_root)?, &|ev| progress(ev))?;
    let sel = crate::engines::models::load_selection(&p.models_root);
    let cli = crate::engines::models::sep_cli(&p.repo_root, &p.models_root)?;
    let model = crate::engines::models::resolve_sep(&p.models_root, &sel);
    if !cli.is_file() || !model.is_file() {
        return Err(t!("voice-clean-missing"));
    }
    let work = work_dir(&p.voices_dir, name, "clean")?;
    let wav = work.path().join("mix.wav");
    progress(json!({ "type": "progress", "stage": "voice_clean", "msg": t!("voice-cleaning", name = name.to_string()) }));
    // the separator takes 44.1 kHz only and refuses a voice recorded at 48 or 24 kHz
    let input = super::ref_selection::copy_checked(&audio, work.path(), expected)?;
    crate::audio::media::extract_audio(&input, &wav, 44_100, 2)?;
    let stems = work.path().join("stems");
    tracing::info!("separation: {} ({})", cli.display(), crate::engines::models::server_choice(&p.models_root, "sep_backend"));
    let res = dub_sep::separate(&wav, &stems, &cli, &model).map_err(|e| e.localize())?;
    let hash = lib::replace_with_cleaned(&p.voices_dir, name, &res.vocals, expected)?;
    Ok((json!({ "name": name, "cleaned": true }), hash))
}

/// Голос без шума (DPDFNet): `limit_db` — предел подавления, `None` — без предела. Исходник остаётся в `.originals`.
pub fn denoise(p: &VoicePaths, name: &str, expected: &str, limit_db: Option<f32>, progress: &dyn Fn(Value)) -> Result<Value, String> {
    let audio = lib::audio_path(&p.voices_dir, name).ok_or_else(|| t!("voice-missing", name = name.to_string()))?;
    crate::app::ensure_components(&p.repo_root, &["dpdfnet"], &|ev| progress(ev))?;
    let work = work_dir(&p.voices_dir, name, "denoise")?;
    let out = work.path().join("denoised.wav");
    let msg = t!("voice-denoising", name = name.to_string());
    let input = super::ref_selection::copy_checked(&audio, work.path(), expected)?;
    crate::engines::denoise::denoise_file(&p.models_root, &input, &out, limit_db, &|f| progress(json!({ "type": "progress", "stage": "voice_clean", "msg": msg, "pct": (f * 100.0) as i64 })))?;
    lib::replace_with_cleaned(&p.voices_dir, name, &out, expected)?;
    Ok(json!({ "name": name, "denoised": true }))
}

/// Сколько кандидатов голоса по описанию за раз.
pub const DESIGN_MAX: u32 = 6;

/// Папка пачки кандидатов дизайна голоса.
pub fn design_dir(voices: &Path, id: &str) -> PathBuf {
    voices.join(".design").join(id)
}

/// Кандидаты голоса по описанию (Qwen3-TTS VoiceDesign): образец текста озвучен `count` раз разными сидами в
/// `.design/<ид>/<k>.wav`; ответ — ид пачки и длительность каждого кандидата.
pub fn design(p: &VoicePaths, description: &str, sample: &str, lang: &str, count: u32, progress: &dyn Fn(Value)) -> Result<Value, String> {
    let quant = crate::engines::models::qwen_quant(&p.models_root);
    let model = if quant == "Q8_0" { "qwen3-tts-design-q8_0" } else { "qwen3-tts-design" };
    // every build brings the codec with it
    let mut parts = vec![model];
    parts.extend(crate::engines::qwen_tts::build_components(&p.models_root)?);
    crate::app::ensure_components(&p.repo_root, &parts, &|ev| progress(ev))?;
    crate::engines::tts_host::make_room(&p.models_root);
    let engine = crate::engines::tts_host::qwen_design(&p.models_root)?;
    drop_old_designs(&p.voices_dir);
    let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
    let dir = design_dir(&p.voices_dir, &id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lang = if lang == "auto" { "" } else { lang };
    let mut params = crate::engines::tts_host::Params { seed_mode: "random".into(), ..Default::default() };
    params.temperature = 0.9;
    let mut out = Vec::new();
    for k in 0..count.clamp(1, DESIGN_MAX) {
        progress(json!({ "type": "progress", "stage": "voice_design", "msg": t!("voice-designing", n = (k + 1) as i64, total = count as i64), "pct": (k * 100 / count.max(1)) as i64 }));
        let req = crate::engines::tts_host::Request {
            pace: 1.0,
            text: sample,
            lang,
            ref_wav: None,
            ref_text: None,
            preset: None,
            instruct: Some(description),
            params: &params,
            recommended: &params,
            fresh_seed: u64::from_str_radix(&id, 16).unwrap_or(0).wrapping_add(k as u64),
            live: None,
            operation: "voice-design",
            phrase_index: k as usize + 1,
            phrase_count: count.clamp(1, DESIGN_MAX) as usize,
        };
        let s = crate::engines::tts_host::synth(&engine, &req)?;
        let file = dir.join(format!("{k}.wav"));
        crate::audio::wavio::write_mono_f32(&file, &s.samples, s.sr as u32)?;
        out.push(json!({ "k": k, "seconds": s.samples.len() as f64 / s.sr.max(1) as f64, "seed": s.seed }));
    }
    Ok(json!({ "id": id, "candidates": out }))
}

/// Кандидаты прошлых дизайнов старше суток: их уже не сохраняют, а место они занимают в папке голосов.
fn drop_old_designs(voices: &Path) {
    let Ok(rd) = std::fs::read_dir(voices.join(".design")) else { return };
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 24 * 3600);
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Кандидат дизайна — голос библиотеки: звук с громкостью рефа, текст образца — его транскрипт, описание — источник.
pub fn design_keep(p: &VoicePaths, id: &str, k: u32, name: &str, description: &str, sample: &str, lang: &str) -> Result<String, String> {
    if !id.chars().all(|c| c.is_ascii_hexdigit()) || id.is_empty() {
        return Err(t!("voice-design-gone"));
    }
    let file = design_dir(&p.voices_dir, id).join(format!("{k}.wav"));
    if !file.is_file() {
        return Err(t!("voice-design-gone"));
    }
    let card = lib::VoiceCard { kind: "design".into(), source: description.trim().to_string(), lang: if lang == "auto" { String::new() } else { lang.to_string() }, ..Default::default() };
    let made = lib::import_audio_with_reading(&p.voices_dir, &lib::sanitize(name), &file, card, sample.trim(), None)?;
    Ok(made)
}

/// Можно ли чистить голос сейчас: движок и модель Roformer на месте.
pub fn clean_ready(p: &VoicePaths) -> bool {
    let sel = crate::engines::models::load_selection(&p.models_root);
    crate::engines::models::sep_cli(&p.repo_root, &p.models_root).is_ok_and(|cli| cli.is_file())
        && crate::engines::models::resolve_sep(&p.models_root, &sel).is_file()
}

/// Куски рефа по словам распознавания, не длиннее лимита рефа движка (настройка `higgs_ref_secs`, 12 с).
pub fn ref_candidates(p: &VoicePaths, name: &str) -> Result<Value, String> {
    let audio = lib::audio_path(&p.voices_dir, name).ok_or_else(|| t!("voice-missing", name = name.to_string()))?;
    let words = lib::read_words(&p.voices_dir, name).ok_or_else(|| t!("voice-no-words", name = name.to_string()))?;
    let max_len = crate::speech::ref_limit(&p.models_root);
    let work = work_dir(&p.voices_dir, name, "pick")?;
    let wav = work.path().join("ref-16k.wav");
    crate::audio::media::to_16k_mono(&audio, &wav)?;
    let (samples, sr) = crate::audio::wavio::read_mono_f32(&wav)?;
    let found = crate::voices::ref_pick::candidates(&words, &samples, sr, (max_len * 0.4).min(5.0), max_len, 5);
    Ok(json!({ "name": name, "max_len": max_len, "duration": samples.len() as f64 / sr.max(1) as f64, "candidates": found }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An explicit card language wins even when the detector would return another language.
    #[test]
    fn a_voice_s_card_language_comes_first() {
        assert_eq!(
            reference_language("en", || Ok(Some("ru".into()))).unwrap(),
            "en",
        );
    }
}
