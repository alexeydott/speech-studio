use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{library as lib, prepare_reference};
use crate::engines::{qwen_tts, tts_host};

const MAX_CHARS: usize = 240;
const PREVIEW_ID_LEN: usize = 20;
const PREVIEW_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const AUDIO_FILE: &str = "sample.wav";
const METADATA_FILE: &str = "sample.json";

#[derive(Deserialize, Serialize)]
struct Preview {
    card: lib::VoiceCard,
    text: String,
}

pub(super) fn model_installed(models: &Path) -> bool {
    qwen_tts::installed(
        models,
        &crate::engines::models::qwen_quant(models),
        true,
        false,
    )
}

pub(super) fn validate_text(lang: &str, text: &str) -> Result<(), String> {
    if !qwen_tts::LANGS.contains(&lang) {
        return Err(t!("voice-transfer-language"));
    }
    if text.chars().count() > MAX_CHARS
        || text.contains('\0')
        || !text.chars().any(char::is_alphanumeric)
    {
        return Err(t!("voice-transfer-text", max = MAX_CHARS as i64));
    }
    Ok(())
}

fn preview_root(voices: &Path) -> PathBuf {
    voices.join(".work").join("transfers")
}

fn valid_id(id: &str) -> bool {
    id.len() == PREVIEW_ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

pub(super) fn preview_audio(voices: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let path = preview_root(voices).join(id).join(AUDIO_FILE);
    path.is_file().then_some(path)
}

fn prune_previews(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && valid_id(&entry.file_name().to_string_lossy())
            && entry
                .metadata()?
                .modified()?
                .elapsed()
                .is_ok_and(|age| age > PREVIEW_LIFETIME)
        {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

pub(super) fn generate(
    models: &Path,
    voices: &Path,
    source: &str,
    lang: &str,
    text: &str,
    progress: &dyn Fn(Value),
) -> Result<Value, String> {
    progress(json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-preparing"), "pct": 5 }));
    let original = lib::read_card(voices, source)?;
    let (reference, _) = prepare_reference(voices, source, 12.0, 1)?;
    crate::jobs::check_cancelled()?;

    progress(
        json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-generating"), "pct": 25 }),
    );
    let engine = tts_host::qwen(models, true, false)?;
    let params =
        crate::engines::recommended_sampling(qwen_tts::ENGINE, &tts_host::Params::default());
    let audio = tts_host::synth(
        &engine,
        &tts_host::Request {
            pace: 1.0,
            text,
            lang,
            ref_wav: Some(&reference),
            // Conditioning on the speaker alone keeps the source language out of the spoken prompt.
            ref_text: None,
            preset: None,
            instruct: None,
            params: &params,
            recommended: &params,
            fresh_seed: uuid::Uuid::new_v4().as_u128() as u64,
            live: None,
            operation: "voice-transfer",
            phrase_index: 1,
            phrase_count: 1,
        },
    )?;
    if let Some(defect) = audio.flawed {
        return Err(tts_host::defect_name(defect));
    }
    crate::jobs::check_cancelled()?;

    progress(
        json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-finishing"), "pct": 90 }),
    );
    let root = preview_root(voices);
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    if let Err(e) = prune_previews(&root) {
        tracing::warn!("voice transfer preview cleanup: {}: {e}", root.display());
    }
    let dir = tempfile::Builder::new()
        .prefix("")
        .rand_bytes(PREVIEW_ID_LEN)
        .tempdir_in(&root)
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let raw_dir = tempfile::tempdir_in(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let raw = raw_dir.path().join(AUDIO_FILE);
    crate::audio::wavio::write_mono_f32(&raw, &audio.samples, audio.sr as u32)?;
    lib::normalize_reference(&raw, &dir.path().join(AUDIO_FILE))?;

    let card = lib::VoiceCard {
        lang: lang.into(),
        source: "transfer".into(),
        gender: original.gender,
        age: original.age,
        tags: original.tags,
        consent: original.consent,
        license: original.license,
        description: original.description,
        birth_year: original.birth_year,
        duration_s: Some(audio.samples.len() as f64 / f64::from(audio.sr)),
        ..Default::default()
    };
    let metadata = serde_json::to_vec(&Preview {
        card,
        text: text.into(),
    })
    .map_err(|e| e.to_string())?;
    let path = dir.path().join(METADATA_FILE);
    fs::write(&path, metadata).map_err(|e| format!("{}: {e}", path.display()))?;
    crate::jobs::check_cancelled()?;
    let dir = dir.keep();
    let id = dir
        .file_name()
        .expect("temporary directory has a name")
        .to_string_lossy();
    Ok(json!({ "id": id }))
}

pub(super) fn keep(voices: &Path, id: &str, name: &str) -> Result<lib::Voice, String> {
    let sample = preview_audio(voices, id).ok_or_else(|| t!("voice-transfer-gone"))?;
    let path = sample.with_file_name(METADATA_FILE);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let preview: Preview =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let card = serde_json::to_vec_pretty(&preview.card).map_err(|e| e.to_string())?;
    let stage = tempfile::tempdir_in(voices).map_err(|e| e.to_string())?;
    for (leaf, bytes) in [("voice.json", card.as_slice()), ("voice.txt", preview.text.as_bytes())] {
        fs::write(stage.path().join(leaf), bytes).map_err(|e| e.to_string())?;
    }
    let staged_audio = stage.path().join("voice.wav");
    fs::copy(&sample, &staged_audio).map_err(|e| format!("{}: {e}", sample.display()))?;
    {
        let writer = super::namespace::Writer::lock(voices)?;
        writer.require_unused(name)?;
        let paths = ["json", "txt", "wav"].into_iter().map(|ext| {
            Ok((stage.path().join(format!("voice.{ext}")), writer.checked_path(&format!("{name}.{ext}"))?))
        }).collect::<Result<Vec<_>, String>>()?;
        super::namespace::link_new(&paths)?;
    }
    lib::get(voices, name)
}
