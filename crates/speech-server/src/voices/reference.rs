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
    let mut key = format!("{name}|{}|{limit:.1}|{turn}|{}|{timed}", lib.audio_revision, lib.transcript.as_deref().unwrap_or(""));
    // Old strictly bounded timed cuts could cache the whole-word text even
    // when rounding actually cut the first or last word. Leave old files and
    // non-strict library cache identities alone, but never reuse that pair.
    if matches!(ClipLimit::library(limit), ClipLimit::Hard(_)) && !timed.is_empty() {
        key.push_str("|bounded-pcm-words-v1");
    }
    // Never consume an old CJK waveform/text pair under the new selection policy,
    // even if its sidecar was non-empty. All old cache files stay as is.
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
        let clip = render(snapshot, stage.path(), &output.join("reference.wav"), ClipLimit::library(limit), turn, None)?;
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
    let text = render(snapshot, dir.path(), &tmp, ClipLimit::library(limit), turn, None)?.text;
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

/// A reviewed transfer must fit the adapter even after padding. Ordinary
/// library references keep their established tolerance except for strict Qwen RU.
#[derive(Clone, Copy)]
pub(super) enum ClipLimit {
    Hard(f64),
    Library(f64),
}

impl ClipLimit {
    fn library(seconds: f64) -> Self {
        if seconds == crate::engines::qwen_tts::STRESS_REF_SECS {
            Self::Hard(seconds)
        } else {
            Self::Library(seconds)
        }
    }
    fn seconds(self) -> f64 {
        match self {
            Self::Hard(s) | Self::Library(s) => s,
        }
    }
}

pub(super) fn render(
    mut snapshot: library::ReferenceSnapshot,
    work: &Path,
    wav: &Path,
    policy: ClipLimit,
    turn: usize,
    window: Option<(f64, f64)>,
) -> Result<Excerpt, String> {
    let staged = snapshot.stage_audio(work)?;
    let audio = staged.path();
    let (lib, words) = (snapshot.voice, snapshot.words);
    let duration = crate::audio::media::duration(audio)?;
    let limit = policy.seconds();
    let hard = matches!(policy, ClipLimit::Hard(_));
    const TIME_EPS: f64 = 1e-8;
    const MIN_WINDOW: f64 = 0.5;
    let (start, end, text) = if let Some((start, end)) = window {
        // Subtracting two decimal UI timestamps can differ by a few ulps,
        // e.g. 16.004 - 4.004. This tolerance cannot admit one PCM frame.
        if !(start >= 0. && end <= duration + TIME_EPS && end - start >= MIN_WINDOW - TIME_EPS && end - start <= limit + TIME_EPS) {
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
    } else if duration <= limit || (!hard && duration <= limit + 0.5) {
        (0.0, duration, lib.transcript.clone())
    } else if let Some(words) = words.as_deref() {
        let tmp = work.join("analysis-16k.wav");
        crate::audio::media::to_16k_mono(audio, &tmp)?;
        let (samples, sr) = crate::audio::wavio::read_mono_f32(&tmp)?;
        let choose = if hard { ref_pick::bounded_candidates } else { ref_pick::candidates };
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
    // trim_ref formats both ffmpeg timestamps to milliseconds independently.
    // A legal [0.0045,12.0045] selection can otherwise produce 12.001 s of PCM.
    let seek = format!("{start:.3}").parse::<f64>().map_err(|e| e.to_string())?;
    let mut wire_end = if hard { end.min(seek + limit) } else { end };
    if hard && window.is_some() {
        // Symmetrically, rounding [0.0005, 0.5005] must not publish a 0.499s
        // manual selection that the author cannot subsequently reopen.
        wire_end = wire_end.max((seek + MIN_WINDOW).min(duration));
    }
    crate::audio::media::trim_ref(audio, wav, start, wire_end)?;
    // The automatic picker also starts with *requested* word times. An
    // exact-budget piece may have no padding at either end: millisecond
    // seek rounding can therefore cut a word selected by the picker.
    let mut text = text;
    let mut bounds = (start, end);
    let partial = start != 0.0 || end != duration;
    if (hard && (partial || window.is_some())) || (partial && window.is_some() && text.is_some()) {
        let reader = hound::WavReader::open(wav).map_err(|e| e.to_string())?;
        let seconds = f64::from(reader.duration()) / f64::from(reader.spec().sample_rate);
        if hard && partial {
            bounds = (seek, (seek + seconds).min(duration));
        }
        if hard && window.is_some() && (seconds < MIN_WINDOW || bounds.1 - bounds.0 < MIN_WINDOW - TIME_EPS) {
            return Err(t!("voice-transfer-options"));
        }
        if let Some(candidate) = text.as_deref().filter(|_| partial) {
            let words = words.as_deref().unwrap_or_default();
            let requested = ref_pick::whole_words_in(words, duration, start, end);
            let measured = ref_pick::whole_words_in(words, duration, seek, seek + seconds);
            let proven = requested.zip(measured).is_some_and(|(wanted, heard)| {
                wanted == heard && heard.iter().all(|w| w.end - seek <= seconds)
                    && ref_pick::join_reference_words(heard.iter().map(|w| w.word.as_str())) == candidate
            });
            if !proven {
                text = None;
            }
        }
    }
    Ok(Excerpt {
        start: bounds.0,
        end: bounds.1,
        duration,
        text: text.filter(|t| !t.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests;
