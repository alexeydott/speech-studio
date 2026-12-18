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

const CJK_CACHE_EPOCH: &str = "cjk-sentence-end-v1";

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
    let mut snapshot = library::reference_snapshot(voices, name)?;
    let lib = &snapshot.voice;
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let turn = if lib.card.rotate { take.saturating_sub(1) as usize } else { 0 };
    // the text and the word timings are in the key: a piece cut before they were edited or recognised again is stale
    let timed = snapshot.words.as_ref().map(|w| serde_json::to_string(w).unwrap_or_default()).unwrap_or_default();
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
    let cjk_stage = if cjk {
        if let Some(hit) = read_cjk_reference(&destination) {
            return Ok(hit);
        }
        let stage = tempfile::Builder::new().prefix("cjk-ref-").tempdir_in(cache).map_err(|e| e.to_string())?;
        std::fs::create_dir(stage.path().join("output")).map_err(|e| e.to_string())?;
        Some(stage)
    } else {
        None
    };
    let work = cjk_stage.as_ref().map_or(cache, |stage| stage.path());
    let (wav, txt) = if cjk {
        (work.join("output/reference.wav"), work.join("output/reference.txt"))
    } else {
        let wav = cache.join(format!("{tag}.wav"));
        let txt = cache.join(format!("{tag}.txt"));
        if wav.is_file() {
            return Ok((wav, std::fs::read_to_string(&txt).ok().filter(|t| !t.trim().is_empty())));
        }
        (wav, txt)
    };
    let staged = snapshot.stage_audio(work)?;
    let audio = staged.path();
    let (lib, words) = (snapshot.voice, snapshot.words);
    let duration = crate::audio::media::duration(audio)?;
    let (start, end, text) = if duration <= limit + 0.5 {
        (0.0, duration, lib.transcript.clone())
    } else if let Some(words) = words {
        let tmp = work.join(format!("{tag}-16k.wav"));
        crate::audio::media::to_16k_mono(audio, &tmp)?;
        let (samples, sr) = crate::audio::wavio::read_mono_f32(&tmp)?;
        let _ = std::fs::remove_file(&tmp);
        let pieces = ref_pick::candidates(
            &words,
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
    crate::audio::media::trim_ref(audio, &wav, start, end)?;
    std::fs::write(&txt, text.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
    if cjk {
        publish_cjk_reference(&work.join("output"), &destination)
    } else {
        Ok((wav, text.filter(|t| !t.trim().is_empty())))
    }
}

#[cfg(test)]
mod tests;
