use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{library as lib, ref_selection::source_hash};
use crate::engines::{acpp, audio8, models, qwen_tts, tts_host, voxcpm};
use crate::engines::models::DRAMA_TTS;

mod assistant;

const MAX_CHARS: usize = 240;
const PREVIEW_ID_LEN: usize = 20;
const PREVIEW_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
const AUDIO_FILE: &str = "sample.wav";
const METADATA_FILE: &str = "sample.json";
const REFERENCE_FILE: &str = "reference.json";
const REF_LIMIT: f64 = 12.;

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Origin {
    name: String,
    stamp: String,
    parent: Option<(String, String)>,
}

fn stamp(voices: &Path, name: &str) -> Result<String, String> {
    lib::check_name(name)?;
    let voice = lib::get(voices, name)?;
    let audio = lib::audio_path(voices, name).ok_or_else(|| t!("voice-ref-source-changed"))?;
    let hash = source_hash(&audio)?;
    let words = lib::read_words(voices, name);
    let data = serde_json::to_vec(&(voice.audio_revision, hash, voice.card, voice.transcript, words)).map_err(|e| e.to_string())?;
    Ok(blake3::hash(&data).to_hex().to_string())
}

impl Origin {
    fn capture(voices: &Path, name: &str, _guard: &std::sync::MutexGuard<'_, ()>) -> Result<Self, String> {
        let stamp_value = stamp(voices, name)?;
        let parent = lib::read_card(voices, name)?.variant_of;
        let parent = if parent.is_empty() { None } else {
            Some((parent.clone(), stamp(voices, &parent)?))
        };
        Ok(Self { name: name.to_owned(), stamp: stamp_value, parent })
    }

    fn verify(&self, voices: &Path, guard: &std::sync::MutexGuard<'_, ()>) -> Result<(), String> {
        if Self::capture(voices, &self.name, guard)? == *self { Ok(()) }
        else { Err(t!("voice-ref-source-changed")) }
    }

    fn base_name(&self) -> &str {
        self.parent.as_ref().map_or(&self.name, |(name, _)| name)
    }
}

#[derive(Deserialize, Serialize)]
struct Clip {
    origin: Origin,
    hash: String,
}

#[derive(Deserialize, Serialize)]
struct Preview {
    card: lib::VoiceCard,
    text: String,
    clip: Clip,
}

pub(super) fn model_installed(models: &Path) -> bool {
    qwen_tts::installed(
        models,
        &crate::engines::models::qwen_quant(models),
        true,
        false,
    )
}

const FISH: &str = "fish-audio";

#[derive(Serialize)]
pub(super) struct Choice {
    pub id: &'static str,
    name: &'static str,
    languages: &'static [&'static str],
    max_chars: usize,
    requires_text: bool,
    max_reference_secs: f64,
    pub unavailable: Option<String>,
}

pub(super) fn choices(models: &Path) -> Vec<Choice> {
    let mut choices = Vec::new();
    let available = crate::engines::for_window(models);
    for &id in ENGINES {
        let Some(e) = available.iter().find(|e| e.id == id) else {
            continue;
        };
        let missing = if id == qwen_tts::ENGINE {
            (!model_installed(models)).then(|| t!("voice-transfer-model"))
        } else {
            e.unavailable.clone()
        };
        choices.push(Choice {
            id: e.id,
            name: e.name,
            languages: e.languages,
            max_chars: e.max_chars.min(MAX_CHARS),
            requires_text: e.ref_text_required,
            max_reference_secs: if id == qwen_tts::ENGINE_STRESS {
                qwen_tts::STRESS_REF_SECS
            } else {
                REF_LIMIT
            },
            unavailable: missing,
        });
    }
    choices.push(Choice {
        id: FISH,
        name: "Fish Audio S2 Pro",
        languages: &[],
        max_chars: MAX_CHARS,
        requires_text: true,
        max_reference_secs: REF_LIMIT,
        unavailable: crate::app::audio_tools::fish_model(models).err(),
    });
    choices
}

pub(super) fn validate_language(engine: &Choice, lang: &str) -> Result<(), String> {
    if !(2..=3).contains(&lang.len())
        || !lang.bytes().all(|c| c.is_ascii_lowercase())
        || lang == "und"
        || (!engine.languages.is_empty() && !engine.languages.contains(&lang))
    {
        return Err(t!("voice-transfer-language"));
    }
    Ok(())
}

pub(super) fn validate_text(engine: &Choice, lang: &str, text: &str) -> Result<(), String> {
    validate_language(engine, lang)?;
    if text.chars().count() > engine.max_chars
        || text.contains('\0')
        || !text.chars().any(char::is_alphanumeric)
    {
        return Err(t!("voice-transfer-text", max = engine.max_chars as i64));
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

// Published transfer references are PCM WAVs. Measure their actual sample
// count, not a display timestamp or a rounded container duration.
fn reference_seconds(path: &Path) -> Result<f64, String> {
    let wav = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sr = wav.spec().sample_rate;
    if sr == 0 {
        return Err(t!("voice-transfer-options"));
    }
    Ok(f64::from(wav.duration()) / f64::from(sr))
}

// ffmpeg's loudnorm can return a successful exit status for non-finite float
// input and produce either NaNs or silence. Never make such a take selectable.
fn valid_audition_pcm(samples: &[f32], rate: u32) -> Result<(), String> {
    if rate == 0 || samples.iter().any(|v| !v.is_finite()) {
        return Err(t!("voice-transfer-bad-pcm"));
    }
    // A normalized recording below one PCM16 quantization step is not useful
    // as a voice reference. This is not an ASR or pronunciation check.
    if !samples.iter().any(|v| v.abs() >= 1.0 / 32768.0) {
        return Err(t!("media-loudnorm-silent"));
    }
    Ok(())
}

fn validate_audition_wav(path: &Path) -> Result<(), String> {
    let (samples, rate) = crate::audio::wavio::read_mono_f32(path)?;
    valid_audition_pcm(&samples, rate)
}

fn normalize_audition(
    work: &Path,
    output: &Path,
    samples: &[f32],
    rate: u32,
) -> Result<(), String> {
    valid_audition_pcm(samples, rate)?;
    let raw = work.join("raw.wav");
    crate::audio::wavio::write_mono_f32(&raw, samples, rate)?;
    lib::normalize_reference(&raw, output)?;
    validate_audition_wav(output)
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

fn preview_dir(voices: &Path) -> Result<tempfile::TempDir, String> {
    let root = preview_root(voices);
    fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    if let Err(e) = prune_previews(&root) {
        tracing::warn!("voice transfer preview cleanup: {}: {e}", root.display());
    }
    tempfile::Builder::new()
        .prefix("")
        .rand_bytes(PREVIEW_ID_LEN)
        .tempdir_in(&root)
        .map_err(|e| format!("{}: {e}", root.display()))
}

fn publish(voices: &Path, dir: tempfile::TempDir, origin: &Origin) -> Result<String, String> {
    let writer = lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?;
    origin.verify(voices, &writer)?;
    if let Some(job) = crate::jobs::current() {
        job.begin_commit()?;
    }
    let dir = dir.keep();
    Ok(dir
        .file_name()
        .expect("temporary directory has a name")
        .to_string_lossy()
        .into_owned())
}

pub(super) fn prepare(
    models: &Path,
    voices: &Path,
    source: &str,
    revision: Option<&str>,
    window: Option<(f64, f64)>,
    for_engine: Option<&str>,
) -> Result<Value, String> {
    let choices = choices(models);
    let limit = match for_engine {
        None => REF_LIMIT,
        Some(id) => choices.iter().find(|e|e.id == id).ok_or_else(|| t!("voice-transfer-options"))?.max_reference_secs,
    };
    let guard = lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?;
    let origin = Origin::capture(voices, source, &guard)?;
    let snapshot = lib::reference_snapshot(voices, source, &guard)?;
    drop(guard);
    if revision.is_some_and(|rev| rev != snapshot.voice.audio_revision) {
        return Err(t!("voice-ref-source-changed"));
    }
    let dir = preview_dir(voices)?;
    let work = super::jobs::work_dir(voices, source, "transfer")?;
    let audio = dir.path().join(AUDIO_FILE);
    let revision = snapshot.voice.audio_revision.clone();
    let excerpt = super::reference::render(
        snapshot,
        work.path(),
        &audio,
        limit,
        0,
        window,
    )?;
    let clip = Clip {
        origin,
        hash: source_hash(&audio)?,
    };
    let data = serde_json::to_vec(&clip).map_err(|e| e.to_string())?;
    // The UI's audio_revision alone cannot identify a reviewed clip: changing
    // a parent card, the source transcript, or the actual crop also invalidates
    // the old handles. Expose the same identity as verification, not its files.
    let mut identity = blake3::Hasher::new();
    identity.update(b"speech-transfer-origin-v2");
    identity.update(&excerpt.start.to_le_bytes());
    identity.update(&excerpt.end.to_le_bytes());
    identity.update(&data);
    // With unchanged samples, a newer whole-word policy may revoke a former
    // automatic transcript; do not then reopen the stale reviewed session.
    identity.update(&serde_json::to_vec(&excerpt.text).map_err(|e| e.to_string())?);
    let origin_revision = identity.finalize().to_hex().to_string();
    fs::write(dir.path().join(REFERENCE_FILE), data).map_err(|e| e.to_string())?;
    let id = publish(voices, dir, &clip.origin)?;
    Ok(
        json!({"id": id, "transcript": excerpt.text, "base":clip.origin.base_name(), "engines": choices, "assistant":assistant::resolve(models),
            "audio_revision":revision, "origin_revision":origin_revision, "start":excerpt.start, "end":excerpt.end, "duration":excerpt.duration, "limit":limit}),
    )
}

const ENGINES: &[&str] = &[
    qwen_tts::ENGINE,
    qwen_tts::ENGINE_STRESS,
    DRAMA_TTS,
    "higgs",
    audio8::ENGINE,
    voxcpm::ENGINE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    AudioOnly,
    WithTranscript,
}

#[derive(PartialEq, Eq)]
struct ModelSelection {
    model: String,
    // A queued comparison must not silently run with changed device settings.
    // Fish carries its separate device and codec options in model; Drama uses CUDA.
    backend_choice: Option<&'static str>,
}

impl ModelSelection {
    // Include the actual loaded session (not merely the requested GUI choice).
    // The token contains no prompt, reference or seed and discloses no pathname
    // or raw settings; changing only the seed is not a configuration change.
    fn comparison_revision(
        &self,
        engine: &str,
        runtime: Option<&str>,
        params: &tts_host::Params,
        auto_stress: bool,
    ) -> Option<String> {
        let descriptor = (
            "transfer-config-v1",
            engine,
            &self.model,
            self.backend_choice,
            runtime?,
            params.temperature,
            params.top_k,
            params.top_p,
            params.max_tokens,
            params.steps,
            params.speed,
            auto_stress,
        );
        let bytes = serde_json::to_vec(&descriptor).ok()?;
        Some(blake3::hash(&bytes).to_hex().to_string())
    }
}

fn model_key(models: &Path, engine: &str) -> Result<ModelSelection, String> {
    let model = match engine {
        qwen_tts::ENGINE | qwen_tts::ENGINE_STRESS => models::qwen_quant(models),
        "higgs" => models::higgs_source(models)?.1,
        voxcpm::ENGINE => models::voxcpm_adapter_key(
            models::voxcpm_lora_source(models)
                .map_err(|path| t!("render-voxcpm-lora-missing", path = path))?
                .as_ref(),
        ),
        DRAMA_TTS => models::drama_vram_limit_mb(models).to_string(),
        FISH => {
            let (build, model) = crate::app::audio_tools::fish_model(models)?;
            format!("{build:?}:{}", json!(model.session_options))
        }
        audio8::ENGINE => audio8::ENGINE.to_string(),
        _ => return Err(t!("voice-transfer-options")),
    };
    let backend_choice =
        (!matches!(engine, DRAMA_TTS | FISH)).then(|| models::server_choice(models, "tts_backend"));
    Ok(ModelSelection {
        model,
        backend_choice,
    })
}

pub(super) struct Transfer {
    origin: Origin,
    reference: Option<(PathBuf, String)>,
    transcript: Option<String>,
    mode: Mode,
    seed: Option<u64>,
    engine: &'static str,
    operation: Operation,
}

enum Operation {
    Synthesize(ModelSelection),
    Assist(assistant::Request),
}

impl Transfer {
    pub(super) fn plan(models: &Path, voices: &Path, source: &str, engine: &Choice, body: &Value) -> Result<Self, String> {
        let invalid = || t!("voice-transfer-options");
        let mode = match body.get("reference_mode") {
            None => Mode::AudioOnly,
            Some(v) => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
        };
        let text = body.get("reference_text").map(|v| v.as_str().ok_or_else(invalid)).transpose()?.map(str::trim);
        let phrase = body["action"] == "phrase";
        if (mode == Mode::AudioOnly && (text.is_some() || (engine.requires_text && !phrase)))
            || (mode == Mode::WithTranscript && text.is_none())
            || text.is_some_and(|s| s.contains('\0') || s.chars().count() > 1024 || !s.chars().any(char::is_alphanumeric)) {
            return Err(invalid());
        }
        let seed = body.get("seed").map(|v| v.as_u64().filter(|v| *v < tts_host::SEED_RANGE).ok_or_else(invalid)).transpose()?;
        let guard = lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?;
        let (origin, reference) = if let Some(id) = body.get("reference_id") {
            let path = preview_audio(voices, id.as_str().ok_or_else(invalid)?).ok_or_else(|| t!("voice-transfer-gone"))?;
            let data = fs::read(path.with_file_name(REFERENCE_FILE)).map_err(|_| t!("voice-transfer-gone"))?;
            let clip: Clip = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
            if clip.origin.name != source || reference_seconds(&path)? > engine.max_reference_secs {
                return Err(invalid());
            }
            clip.origin.verify(voices, &guard)?;
            (clip.origin, Some((path, clip.hash)))
        } else {
            if mode == Mode::WithTranscript || engine.id != qwen_tts::ENGINE || body.get("action").is_some() { return Err(invalid()); }
            (Origin::capture(voices, source, &guard)?, None)
        };
        Ok(Self { origin, reference, transcript: text.map(str::to_owned), mode, seed, engine: engine.id, operation: if body.get("action").is_some() {
                let revision = body["assistant_revision"].as_str().ok_or_else(invalid)?;
                let confirm = body["confirm_send"] == true;
                assistant::check(models, revision, confirm)?;
                let input = match body["action"].as_str() {
                    Some("draft") if mode == Mode::WithTranscript => text.ok_or_else(invalid)?,
                    Some("phrase") if mode == Mode::AudioOnly => {
                        body["text"].as_str().ok_or_else(invalid)?.trim()
                    }
                    _ => return Err(invalid()),
                };
                Operation::Assist(assistant::Request {
                    revision: revision.into(),
                    confirm,
                    phrase,
                    input: input.to_owned(),
                })
            } else {
                Operation::Synthesize(model_key(models, engine.id)?)
            } })
    }
}

pub(super) fn draft(
    paths: &super::jobs::VoicePaths,
    llama_bin: &Path,
    plan: Transfer,
    lang: &str,
    progress: &dyn Fn(Value),
) -> Result<Value, String> {
    let Operation::Assist(request) = plan.operation else {
        return Err(t!("voice-transfer-options"));
    };
    let engine = choices(&paths.models_root)
        .into_iter()
        .find(|e| e.id == plan.engine)
        .ok_or_else(|| t!("voice-transfer-options"))?;
    request.run(
        paths,
        llama_bin,
        (
            plan.origin,
            plan.reference.ok_or_else(|| t!("voice-transfer-options"))?,
        ),
        &engine,
        lang,
        progress,
    )
}

fn compare_sound(
    models: &Path,
    work: &Path,
    reference: &Path,
    sample: &Path,
) -> Result<Value, String> {
    let analyze = |path: &Path, file: &str| -> Result<_, String> {
        let mono = work.join(file);
        crate::audio::media::to_16k_mono(path, &mono)?;
        let (pcm, sr) = crate::audio::wavio::read_mono_f32(&mono)?;
        let signal = crate::audio::observations::analyze_until(&pcm, sr, crate::jobs::cancelled)
            .map_err(|e| format!("{e:?}"))?;
        let pitch = signal.melody.as_ref().ok().map(|p| {
            json!({
                "median_hz": p.median_hz, "span_st": p.span_st, "coverage": p.coverage,
            })
        });
        let quiet_ms: usize = signal
            .gaps(&[], &[])
            .map_err(|e| format!("{e:?}"))?
            .into_iter()
            .filter(|gap| matches!(gap.kind, crate::audio::observations::GapKind::Unconfirmed))
            .map(|gap| gap.samples.len() * 1000 / crate::audio::observations::RATE)
            .filter(|ms| *ms >= 200)
            .sum();
        let stats =
            json!({"seconds": pcm.len() as f64 / sr as f64, "pitch": pitch, "quiet_ms":quiet_ms});
        Ok((stats, pcm))
    };
    let (original, a) = analyze(reference, "ref16.wav")?;
    let (generated, b) = analyze(sample, "take16.wav")?;
    let path = dub_faces::wespeaker_path(models);
    let mut out = json!({"reference":original, "sample":generated, "similarity":null});
    if path.is_file() {
        let score = (|| -> Result<_, String> {
            let mut net = dub_faces::VoiceEmbedder::load(&path).map_err(|e| e.to_string())?;
            let x = net.embed_samples(&a).map_err(|e| e.to_string())?;
            let y = net.embed_samples(&b).map_err(|e| e.to_string())?;
            {
                let usable = |v: &[f32]| !v.is_empty() && v.iter().all(|x| x.is_finite()) && v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() > 1e-12;
                if x.len() != y.len() || !usable(&x) || !usable(&y) { return Err(t!("voice-transfer-score")); }
                let score = crate::voice_gate::cosine(&x, &y);
                score.is_finite().then_some(score.clamp(-1., 1.)).ok_or_else(|| t!("voice-transfer-score"))
              }
        })();
        match score {
            Ok(score) => out["similarity"] = json!(score),
            Err(e) => out["error"] = json!(e),
        }
    }
    Ok(out)
}

fn fish(
    paths: &super::jobs::VoicePaths,
    request: &tts_host::Request<'_>,
    work: &Path,
) -> Result<(Vec<f32>, u32, u64, Option<String>), String> {
    let (build, model) = crate::app::audio_tools::fish_model(&paths.models_root)?;
    let transcript = request
        .ref_text
        .ok_or_else(|| t!("voice-transfer-options"))?;
    let reference = acpp::prepared_reference(
        work,
        request
            .ref_wav
            .ok_or_else(|| t!("voice-transfer-options"))?,
    )?;
    let seed = request.params.seed; // audition_params fixes both explicit and drawn seeds
    let body = json!({"model": FISH, "input":request.text, "response_format":"wav",
        "voice_ref":{"type":"path","path":reference}, "reference_text":transcript,
        "options":{"max_tokens":1200, "seed":seed}});
    let ctl = crate::jobs::current();
    let local = std::sync::atomic::AtomicBool::new(false);
    let stop = ctl.as_ref().map_or(&local, |job| job.cancellation_flag());
    tts_host::unload();
    acpp::wait_pending_unloads(acpp::unload_class(build.backend()))?;
    let _gate = acpp::one_at_a_time_or_cancel(acpp::backend_key(build.backend()), stop)?;
    let runtime = acpp::audition_config(build, &model);
    let server = acpp::start_audio_tool(&paths.repo_root, build, model)?;
    let url = format!("{}/v1/audio/speech", acpp::loopback_base(&server)?);
    let (audio, sr) = acpp::request_wav_with_rate(&url, &body, Duration::from_secs(480), stop)?;
    let chars = request.text.chars().filter(|c| c.is_alphanumeric()).count();
    if let Some(defect) = tts_host::defect(&audio, sr as i32, chars, request.lang, 1., 0.) {
        return Err(tts_host::defect_name(defect));
    }
    Ok((audio, sr, seed, runtime))
}

// RUAccent honours a plus before a vowel. Accept the equivalent pasted combining acute, too.
fn russian_marks(text: &str) -> String {
    let mut marked = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if speech_text::stress::is_vowel(c) && chars.peek() == Some(&'\u{301}') {
            chars.next();
            if !marked.ends_with('+') {
                marked.push('+');
            }
        }
        marked.push(c);
    }
    marked
}

fn stress_text(
    text: &str,
    auto: bool,
    annotate: impl FnOnce(&str) -> Result<speech_text::stress::Stressed, String>,
) -> Result<(String, String), String> {
    let opts = speech_engines::prepare::Opts {
        lang: "ru",
        voice: None,
        engine: qwen_tts::ENGINE_STRESS,
        entries: &[],
        normalize: true,
        normalize_off: &[],
        stress: auto,
    };
    let prepared = speech_engines::prepare::prepare(&russian_marks(text), &opts, annotate)?;
    let spoken = prepared.engine_text.replace('\u{301}', "");
    if !spoken.chars().any(char::is_alphanumeric)
        || spoken.chars().count() > MAX_CHARS
        || !prepared.ignored.unknown_tags.is_empty()
        || prepared.ignored.phonemes
    {
        return Err(t!("voice-transfer-options"));
    }
    Ok((prepared.engine_text, spoken))
}

fn audition_params(engine: &str, requested: Option<u64>, fresh: u64) -> tts_host::Params {
    let mut params = crate::engines::recommended_sampling(engine, &tts_host::Params::default());
    params.seed = requested.unwrap_or(fresh % tts_host::SEED_RANGE);
    params.seed_mode = "fixed".into();
    params
}

pub(super) fn generate(
    paths: &super::jobs::VoicePaths,
    plan: Transfer,
    lang: &str,
    text: &str,
    progress: &dyn Fn(Value),
) -> Result<Value, String> {
    let (repo, models, voices) = (&paths.repo_root, &paths.models_root, &paths.voices_dir);
    let Transfer { origin, reference, transcript, mode, seed, engine: id, operation } = plan;
    let Operation::Synthesize(key) = operation else { return Err(t!("voice-transfer-options")); };
    if key != model_key(models, id)? { return Err(t!("voice-transfer-options")); }
    progress(json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-preparing"), "pct": 5 }));
    let guard = lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?;
    origin.verify(voices, &guard)?;
    let original = lib::read_card(voices, &origin.name)?;
    let snapshot = lib::reference_snapshot(voices, &origin.name, &guard)?;
    drop(guard);
    let work = super::jobs::work_dir(voices, &origin.name, "transfer")?;
    let reviewed = reference.is_some();
    let reference = match reference {
        Some((path, hash)) => super::ref_selection::copy_checked(&path, work.path(), &hash)?,
        None => {
            let output = work.path().join("reference.wav");
            super::reference::render(snapshot, work.path(), &output, REF_LIMIT, 0, None)?;
            output
        }
    };
    origin.verify(voices, &lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?)?;
    crate::jobs::check_cancelled()?;

    progress(
        json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-generating"), "pct": 25 }),
    );
    let stressed = id == qwen_tts::ENGINE_STRESS;
    let auto = stressed && crate::engines::stress::installed(repo);
    let (engine_text, spoken) = if stressed {
        if lang != "ru" || reference_seconds(&reference)? > qwen_tts::STRESS_REF_SECS {
            return Err(t!("voice-transfer-stress-length"));
        }
        stress_text(text, auto, |input| {
            crate::engines::stress::shared(models)?.annotate(input)
        })?
    } else if lang == "ru" && speech_text::markup::has_stress(&russian_marks(text)) {
        return Err(t!("voice-transfer-stress-engine"));
    } else {
        (text.to_owned(), text.to_owned())
    };
    let params = audition_params(id, seed, uuid::Uuid::new_v4().as_u128() as u64);
    crate::jobs::check_cancelled()?;
    let request = tts_host::Request {
        pace: 1.0,
        text: &engine_text,
        lang,
        ref_wav: Some(&reference),
        ref_text: transcript.as_deref(),
        preset: None,
        instruct: None,
        params: &params,
        recommended: &params,
        fresh_seed: params.seed,
        live: None,
        operation: tts_host::VOICE_TRANSFER,
        phrase_index: 1,
        phrase_count: 1,
    };
    let (samples, rate, actual_seed, runtime) = if id == FISH {
        fish(paths, &request, work.path())?
    } else {
        let engine = match id {
            qwen_tts::ENGINE | qwen_tts::ENGINE_STRESS => tts_host::qwen_at(
                models,
                true,
                id == qwen_tts::ENGINE_STRESS,
                Some(&key.model),
            )?,
            DRAMA_TTS => tts_host::drama(models)?,
            "higgs" => tts_host::higgs_at(repo, models, Some(&key.model))?,
            voxcpm::ENGINE => tts_host::voxcpm_at(repo, models, Some(&key.model))?,
            audio8::ENGINE => tts_host::audio8(repo, models)?,
            _ => return Err(t!("voice-transfer-options")),
        };
        let audio = tts_host::synth_once(&engine, &request)?;
        if let Some(defect) = audio.flawed {
            return Err(tts_host::defect_name(defect));
        }
        let runtime = match &engine {
            tts_host::Tts::Higgs(e) => e.audition_config(),
            tts_host::Tts::Qwen(e) => e.audition_config(),
            tts_host::Tts::Audio8(e) => e.audition_config(),
            tts_host::Tts::VoxCpm(e) => e.audition_config(),
            // The ordinary Drama DLL does not expose its loaded configuration.
            // Do not substitute its configured VRAM limit or version for that evidence.
            tts_host::Tts::Drama(_) | tts_host::Tts::Supertonic(_) => None,
        };
        (audio.samples, audio.sr as u32, audio.seed, runtime)
    };
    crate::jobs::check_cancelled()?;

    progress(
        json!({ "stage": "voice_transfer", "msg": t!("voice-transfer-finishing"), "pct": 90 }),
    );
    let dir = preview_dir(voices)?;
    let output = dir.path().join(AUDIO_FILE);
    normalize_audition(work.path(), &output, &samples, rate)?;
    let metrics = reviewed.then(|| compare_sound(models, work.path(), &reference, &output).unwrap_or_else(|error| json!({"error":error})));
    crate::jobs::check_cancelled()?;
    if key != model_key(models, id)? { return Err(t!("voice-transfer-options")); }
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
        duration_s: Some(crate::audio::media::duration(&output)?),
        ..Default::default()
    };
    let preview = Preview {
        card,
        text: spoken,
        clip: Clip { origin, hash: source_hash(&output)? },
    };
    let metadata = serde_json::to_vec(&preview).map_err(|e| e.to_string())?;
    fs::write(dir.path().join(METADATA_FILE), metadata).map_err(|e| e.to_string())?;
    let mut result = json!({ "engine": id, "reference_mode": mode, "seed": actual_seed, "engine_text": engine_text, "auto_stress": auto, "metrics":metrics });
    if let Some(tag) = key.comparison_revision(id, runtime.as_deref(), &params, auto) {
        result["config_revision"] = json!(tag);
    }
    let id = publish(voices, dir, &preview.clip.origin)?;
    result["id"] = json!(id);
    Ok(result)
}

fn publish_new(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<(), String> {
    let parent = path.parent().expect("voice files are inside the library");
    let mut staged =
        tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("{}: {e}", path.display()))?;
    write(staged.as_file_mut()).map_err(|e| format!("{}: {e}", path.display()))?;
    staged
        .into_temp_path()
        .persist_noclobber(path)
        .map_err(|e| format!("{}: {}", path.display(), e.error))
}

pub(super) fn keep(voices: &Path, id: &str, name: &str, variant: Option<&str>) -> Result<lib::Voice, String> {
    lib::check_name(name)?;
    let sample = preview_audio(voices, id).ok_or_else(|| t!("voice-transfer-gone"))?;
    let bytes = fs::read(sample.with_file_name(METADATA_FILE)).map_err(|_| t!("voice-transfer-gone"))?;
    let mut preview: Preview = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if let Some(variant) = variant.map(str::trim) {
        if variant.is_empty() || variant.chars().count() > 32 || variant.chars().any(char::is_control) {
            return Err(t!("voice-transfer-options"));
        }
        preview.card.variant_of = preview.clip.origin.base_name().into();
        preview.card.variant = variant.into();
    }
    let stage = tempfile::tempdir_in(voices).map_err(|e| e.to_string())?;
    let staged_audio = stage.path().join("voice.wav");
    fs::copy(&sample, &staged_audio).map_err(|e| e.to_string())?;
    if source_hash(&staged_audio)? != preview.clip.hash { return Err(t!("voice-transfer-gone")); }
    validate_audition_wav(&staged_audio)?;
    let card = serde_json::to_vec_pretty(&preview.card).map_err(|e| e.to_string())?;
    let guard = lib::AUDIO_COMMIT.lock().map_err(|e| e.to_string())?;
    preview.clip.origin.verify(voices, &guard)?;
    if lib::audio_path(voices, name).is_some() {
        return Err(t!("voice-transfer-name-taken", name = name.to_string()));
    }
    lib::check_variant(voices, name, &preview.card)?;
    let mut published = Vec::new();
    let result = (|| {
        for (ext, bytes) in [("json", card.as_slice()), ("txt", preview.text.as_bytes())] {
            let path = voices.join(format!("{name}.{ext}"));
            publish_new(&path, |file| file.write_all(bytes))?;
            published.push(path);
        }
        let mut audio = fs::File::open(&staged_audio).map_err(|e| e.to_string())?;
        let path = voices.join(format!("{name}.wav"));
        publish_new(&path, |file| io::copy(&mut audio, file).map(|_| ()))?;
        published.push(path);
        lib::get(voices, name)
    })();
    match result {
        Ok(voice) => Ok(voice),
        Err(mut error) => {
            for path in published.into_iter().rev() {
                if let Err(e) = fs::remove_file(&path) { error.push_str(&format!("\n{}: {e}", path.display())); }
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests;
