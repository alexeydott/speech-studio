use std::path::{Path, PathBuf};

use super::{library, ref_pick};

/// Реф голоса под лимит движка: короткий — как есть (WAV); длинный — лучший кусок по словам распознавания с его
/// текстом (у голоса с `rotate` — кусок по очереди для дубля `take`), а без таймингов — первые `limit` секунд без
/// текста (клон по одному звуку). Готовые куски кэшируются по размеру и времени файла.
pub(crate) fn prepare_reference(voices: &Path, name: &str, limit: f64, take: u32) -> Result<(PathBuf, Option<String>), String> {
    prepare_in(voices, name, limit, take, &voices.join(".work").join("refs"))
}

/// Controlled trials use a private empty cache and the same first reference on every take.
pub(crate) fn fixed_reference(voices:&Path, name:&str, limit:f64, cache:&Path) -> Result<(PathBuf,String),String> {
    let (wav,text)=prepare_in(voices,name,limit,1,cache)?;
    Ok((wav,text.ok_or_else(|| t!("drama-ipa-ref"))?))
}

const CJK_CACHE_EPOCH: &str = "cjk-sentence-end-v2";

fn cache_tag(key: &str) -> String {
    blake3::hash(key.as_bytes()).to_hex()[..16].to_string()
}

fn read_cjk_reference(dir: &Path) -> Option<(PathBuf, Option<String>)> {
    let wav = dir.join("reference.wav");
    let txt = std::fs::read_to_string(dir.join("reference.txt")).ok()?;
    wav.is_file().then(|| (wav, Some(txt).filter(|t| !t.trim().is_empty())))
}

fn publish_cjk_reference(stage: &Path, destination: &Path) -> Result<(PathBuf, Option<String>), String> {
    // Publish the two-file pair together. The destination of a concurrent
    // successful writer is non-empty; never overwrite its results or accept an orphan.
    let renamed = std::fs::rename(stage, destination);
    read_cjk_reference(destination).ok_or_else(|| match renamed {
        Ok(()) => "CJK reference cache: incomplete output".to_owned(),
        Err(e) => format!("CJK reference cache: {e}"),
    })
}

fn prepare_in(voices:&Path,name:&str,limit:f64,take:u32,cache:&Path) -> Result<(PathBuf,Option<String>),String> {
    let snapshot = library::reference_snapshot(voices, name)?;
    let lib = &snapshot.voice;
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let turn = if lib.card.rotate { take.saturating_sub(1) as usize } else { 0 };
    // the text and the word timings are in the key: a piece cut before they were edited or recognised again is stale
    let timed = snapshot.words.as_ref().map(serde_json::to_string).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
    let key = format!("{name}|{}|{limit:.1}|{turn}|{}|{timed}", lib.audio_revision, lib.transcript.as_deref().unwrap_or(""));
    // Never consume an old CJK waveform/text pair under the new selection policy,
    // even if its sidecar was non-empty. Non-CJK keys and all old cache files stay as is.
    let cjk = snapshot.words.as_deref().is_some_and(ref_pick::cjk_timed_reference);
    let tag = if cjk {
        cache_tag(&format!("{key}|{CJK_CACHE_EPOCH}"))
    } else {
        cache_tag(&key)
    };
    let destination = cache.join(format!("{tag}.cjk"));
    if cjk {
        if let Some(hit) = read_cjk_reference(&destination) {
            return Ok(hit);
        }
        let stage = tempfile::Builder::new().prefix("cjk-ref-").tempdir_in(cache).map_err(|e| e.to_string())?;
        let output = stage.path().join("output");
        std::fs::create_dir(&output).map_err(|e| e.to_string())?;
        let clip = render(snapshot, stage.path(), &output.join("reference.wav"), limit, turn, None)?;
        std::fs::write(output.join("reference.txt"), clip.text.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
        return publish_cjk_reference(&output, &destination);
    }
    let wav = cache.join(format!("{tag}.wav"));
    let txt = cache.join(format!("{tag}.txt"));
    if wav.is_file() {
        match std::fs::read_to_string(&txt) {
            Ok(text) => return Ok((wav, Some(text).filter(|t| !t.trim().is_empty()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!("incomplete reference cache: {}", txt.display())
            }
            Err(e) => return Err(format!("{}: {e}", txt.display())),
        }
    }
    let dir = tempfile::tempdir_in(cache).map_err(|e| e.to_string())?;
    let tmp = dir.path().join("ref.wav");
    let text = render(snapshot, dir.path(), &tmp, limit, turn, None)?.text;
    // A WAV is the cache hit marker. Always publish its transcript first, including an explicit empty one.
    crate::platform::fs::write_atomic(&txt, text.as_deref().unwrap_or("").as_bytes())?;
    std::fs::rename(&tmp, &wav).map_err(|e| format!("{}: {e}", wav.display()))?;
    Ok((wav, text))
}

pub(super) struct Excerpt {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
    pub text: Option<String>,
}

pub(super) fn render(
    mut snapshot: library::ReferenceSnapshot,
    work: &Path,
    wav: &Path,
    limit: f64,
    turn: usize,
    window: Option<(f64, f64)>,
) -> Result<Excerpt, String> {
    let staged = snapshot.stage_audio(work)?;
    let audio = staged.path();
    let (lib, words) = (snapshot.voice, snapshot.words);
    let duration = crate::audio::media::duration(audio)?;
    let (start, end, text) = if let Some((start, end)) = window {
        if !(start >= 0. && end <= duration && end - start >= 0.5 && end - start <= limit) {
            return Err(t!("voice-transfer-options"));
        }
        // An arbitrary cut cannot inherit a full transcript or a partially spoken word.
        let text = if start == 0.0 && end == duration {
            lib.transcript.clone()
        } else {
            words.as_ref().and_then(|words| ref_pick::whole_words_in(words, duration, start, end))
                .map(|included| ref_pick::join_reference_words(included.iter().map(|w| w.word.as_str())))
        };
        (start, end, text)
    } else if duration <= limit || (limit != crate::engines::qwen_tts::STRESS_REF_SECS && duration <= limit + 0.5) {
        (0.0, duration, lib.transcript.clone())
    } else if let Some(words) = words.as_deref() {
        let tmp = work.join("analysis-16k.wav");
        crate::audio::media::to_16k_mono(audio, &tmp)?;
        let (samples, sr) = crate::audio::wavio::read_mono_f32(&tmp)?;
        let choose = if limit == crate::engines::qwen_tts::STRESS_REF_SECS { ref_pick::bounded_candidates } else { ref_pick::candidates };
        let pieces = choose(
            words,
            &samples,
            sr,
            (limit * 0.4).min(5.0),
            limit,
            if lib.card.rotate { 4 } else { 1 },
        );
        match pieces.get(turn % pieces.len().max(1)) {
            Some(c) => (c.start, c.end, Some(c.text.clone())),
            None => (0.0, limit, None),
        }
    } else {
        (0.0, limit, None)
    };
    crate::audio::media::trim_ref(audio, wav, start, end)?;
    // A millisecond seek or resampling may cut through a word even when the requested window was safe.
    let mut text = text;
    if window.is_some() && (start != 0.0 || end != duration) && text.is_some() {
        let reader = hound::WavReader::open(wav).map_err(|e| e.to_string())?;
        let seconds = f64::from(reader.duration()) / f64::from(reader.spec().sample_rate);
        let seek = format!("{start:.3}").parse::<f64>().map_err(|e| e.to_string())?;
        let words = words.as_deref().unwrap_or_default();
        let measured = ref_pick::whole_words_in(words, duration, seek, seek + seconds);
        if measured != ref_pick::whole_words_in(words, duration, start, end)
            || measured.is_some_and(|units| units.iter().any(|w| w.end - seek > seconds))
        {
            text = None;
        }
    }
    Ok(Excerpt {
        start,
        end,
        duration,
        text: text.filter(|t| !t.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests;
