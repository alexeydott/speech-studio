//! Pin one private WAV, independent of the legacy cache keyed by timestamps.
use super::*;
use crate::{
    audio::{media, wavio},
    voices,
};
use sha2::{Digest, Sha256};

pub(super) fn hash(path: &Path) -> Result<String, String> {
    crate::setup::sha256_file(path, &crate::jobs::cancelled)
        .map_err(|_| stale())?
        .ok_or_else(|| crate::jobs::CANCELLED.into())
}

fn pcm(path: &Path, start: f64) -> Result<AudioSlice, String> {
    let mut reader = hound::WavReader::open(path).map_err(|_| stale())?;
    let spec = reader.spec();
    let sr = spec.sample_rate;
    if sr == 0 || spec.channels != 1 || spec.bits_per_sample != 16 || reader.duration() == 0 {
        return Err(stale());
    }
    let mut h = Sha256::new();
    h.update(b"pcm_s16le_mono\0");
    h.update(sr.to_le_bytes());
    let from = (start * sr as f64).round() as u32;
    let to = from.checked_add(reader.duration()).ok_or_else(stale)?;
    for sample in reader.samples::<i16>() {
        h.update(sample.map_err(|_| stale())?.to_le_bytes())
    }
    Ok(AudioSlice {
        format: "pcm_s16le_mono".into(),
        hash: h.finalize().iter().map(|x| format!("{x:02x}")).collect(),
        sample_rate: sr,
        from,
        to,
    })
}

pub(super) struct Pinned {
    pub wav: PathBuf,
    pub audio: AudioSlice,
    pub text: Option<String>,
    pub matching: Option<alignment::Reference>,
    pub previous: Option<FrozenTake>,
    pub source: Source,
    pub source_hash: String,
    _dir: tempfile::TempDir,
}

impl Pinned {
    pub fn clip(&self) -> compile::Clip<'_> {
        compile::Clip {
            audio: &self.audio,
            transcript: self.text.as_deref(),
        }
    }
    pub fn verify(&self) -> Result<(), String> {
        if pcm(
            &self.wav,
            self.audio.from as f64 / self.audio.sample_rate as f64,
        )? != self.audio
        {
            return Err(stale());
        }
        Ok(())
    }
}
fn own_path(p: &SpeechPaths, pid: &str, b: &Block) -> Result<PathBuf, String> {
    let r = b.own_ref.as_ref().ok_or_else(stale)?;
    if !crate::speech::naming::safe_file(&r.file) || r.file.contains(':') {
        return Err(stale());
    }
    let file = p.workspace.join(pid).join("refs").join(&r.file);
    for path in [file.parent().ok_or_else(stale)?, file.as_path()] {
        let meta = std::fs::symlink_metadata(path).map_err(|_| stale())?;
        if meta.is_symlink() {
            return Err(stale());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(stale());
            }
        }
    }
    Ok(file)
}
fn library(p: &SpeechPaths, v: &str) -> Result<voices::ReferenceSnapshot, String> {
    let name = voices::check_name(v)?;
    voices::require_visible_voice(&p.voices_dir, &name)?;
    // Preserve the established missing-voice status for an ordinary absent name.
    if voices::audio_path(&p.voices_dir, &name).is_none() {
        return Err(fail(Status::Inapplicable, Reason::MissingVoice));
    }
    voices::reference_snapshot(&p.voices_dir, &name)
}

fn library_origin(snapshot: &mut voices::ReferenceSnapshot) -> Result<String, String> {
    key(&(
        snapshot.sha256()?,
        snapshot.voice.card.rotate,
        snapshot.voice.transcript.as_deref(),
        snapshot.words.as_ref(),
    ))
}

pub(super) fn fingerprint(
    p: &SpeechPaths,
    pid: &str,
    b: &Block,
    v: &str,
    source: Source,
    kind: VoiceKind,
) -> Result<String, String> {
    if kind == VoiceKind::Preset {
        return Ok(digest(v));
    }
    if source == Source::OwnRef {
        return hash(&own_path(p, pid, b)?);
    }
    let audio = library(p, v)?.sha256()?;
    key(&(v, audio))
}

pub(super) fn origin(
    p: &SpeechPaths,
    pid: &str,
    project: &SpeechProject,
    b: &Block,
    v: &str,
    source: Source,
) -> Result<String, String> {
    match source {
        Source::Library => {
            library_origin(&mut library(p, v)?)
        }
        Source::OwnRef => key(&(hash(&own_path(p, pid, b)?)?, &b.own_ref)),
        _ => {
            let (left, take) = sp::continuation_source(project, b).ok_or_else(stale)?;
            let path = crate::speech::review_montage::take_path(p, pid, take)?;
            if take.key != block_key(p, project, left)? {
                return Err(stale());
            }
            key(&(left, take, hash(&path)?))
        }
    }
}

pub(super) fn select(project: &SpeechProject, b: &Block, limit: f64, kind: VoiceKind) -> Source {
    select_from(b, kind, || usable_continuation(project, b, limit).is_some())
}

pub(super) fn select_from(b: &Block, kind: VoiceKind, usable: impl FnOnce() -> bool) -> Source {
    if b.match_previous {
        Source::MatchPrevious
    } else if b.own_ref.is_some() {
        Source::OwnRef
    } else if kind == VoiceKind::Clone && usable() {
        Source::Continuation
    } else {
        Source::Library
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::speech) struct ReferenceReview {
    audio_revision: String,
    transcript_digest: Option<String>,
    consent: bool,
}

impl ReferenceReview {
    pub(in crate::speech) fn valid(&self, mode: Requested) -> bool {
        !self.audio_revision.is_empty()
            && self.audio_revision.len() <= 128
            && match (mode, &self.transcript_digest) {
                (Requested::InContext, Some(hex)) => {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }
                (Requested::XVectorOnly, None) => true,
                _ => false,
            }
    }
}

/// An editor review authorizes one observed whole clip, not arbitrary supplied language/text.
pub(super) fn reference_evidence(
    p: &SpeechPaths,
    voice: &str,
    mode: Requested,
    review: Option<&ReferenceReview>,
) -> Result<(Language, String), String> {
    let mut audio = library(p, voice)?;
    let v = &audio.voice;
    if !matches!(v.card.consent.as_str(), "own" | "permitted" | "public")
        || review.is_some_and(|r| !r.consent)
    {
        return Err(fail(Status::Inapplicable, Reason::MissingConsent));
    }
    let tag = v.card.lang.as_str();
    if tag.contains('_')
        || tag.parse::<fluent_templates::LanguageIdentifier>().is_err()
        || speech_engines::qwen::lang_name(tag.split('-').next().unwrap_or_default()).is_none()
    {
        return Err(fail(Status::Inapplicable, Reason::AmbiguousLanguage));
    }
    let transcript_digest = match mode {
        Requested::InContext => Some(
            v.transcript
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty() && !v.card.transcript_auto)
                .map(digest)
                .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingText))?,
        ),
        Requested::XVectorOnly => None,
        Requested::Auto => return Err(unsupported()),
    };
    if review.is_some_and(|r| {
        r.audio_revision != v.audio_revision || r.transcript_digest != transcript_digest
    }) {
        return Err(stale());
    }
    // Keep consent, library revision and transcript bound to the exact opened WAV.
    // Finish the read from that handle; a reclaimed public name may now resolve elsewhere.
    let tag = tag.to_owned();
    let audio_digest = audio.sha256()?;
    let v = &audio.voice;
    let proof = key(&(
        "local-reference-review-v1",
        mode,
        audio_digest,
        &v.audio_revision,
        &tag,
        &v.card.consent,
        &v.card.source,
        &v.card.source_revision,
        v.card.rotate,
        transcript_digest,
    ))?;
    let lang = Language {
        selected: tag.clone(),
        effective: tag,
        source: LanguageSource::Legacy,
        engine_code: None,
        pronunciation: None,
    };
    Ok((lang, proof))
}

pub(super) fn pin(
    p: &SpeechPaths,
    pid: &str,
    project: &SpeechProject,
    b: &Block,
    v: &str,
    kind: VoiceKind,
    n: u32,
    mode: Requested,
    lang: &LanguagePlan,
    reviewed: bool,
) -> Result<(String, Option<Pinned>), String> {
    let limit = synth_ref_limit(p, project.engine_of(b));
    let source = select(project, b, limit, kind);
    if reviewed
        && (source != Source::Library
            || kind != VoiceKind::Clone
            || !matches!(project.engine_of(b), "qwen3-tts" | "qwen3-tts-ru"))
    {
        return Err(unsupported());
    }
    let fp = fingerprint(p, pid, b, v, source, kind)?;
    if kind == VoiceKind::Preset {
        return if source == Source::Library {
            Ok((fp, None))
        } else {
            Err(unsupported())
        };
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut wav = dir.path().join("ref.wav");
    let mut previous = None;
    let mut matching = None;
    let mut start = 0.;
    let source_hash = origin(p, pid, project, b, v, source)?;
    let text = match source {
        Source::OwnRef => {
            let r = b.own_ref.as_ref().ok_or_else(stale)?;
            let file = own_path(p, pid, b)?;
            let duration = media::duration(&file)?;
            if r.whole || duration <= limit + 0.5 {
                media::extract_audio(&file, &wav, SR, 1)?;
                Some(r.text.trim().into())
            } else {
                media::trim_ref(&file, &wav, 0., limit)?;
                None
            }
        }
        Source::Library => {
            let mut snapshot = library(p, v)?;
            let staged = snapshot.stage_audio(dir.path())?;
            let file = staged.path();
            let card = snapshot.voice;
            let file_origin = key(&(hash(file)?, card.card.rotate, card.transcript.as_deref(), snapshot.words.as_ref()))?;
            if file_origin != source_hash {
                return Err(stale());
            }
            let duration = media::duration(file)?;
            let mut end = duration;
            let mut transcript = card.transcript;
            if reviewed
                && (card.card.rotate
                    || !duration.is_finite()
                    || duration <= 0.5
                    || !(duration <= limit + 0.5))
            {
                return Err(unsupported());
            }
            if duration > limit + 0.5 {
                end = limit;
                transcript = None;
                // Only timing recognition is shared by both modes. Never modify the card.
                let words = match snapshot.words {
                    Some(words) => words,
                    None => recognize(p, &file, language(lang)?)?.words,
                };
                let tmp = dir.path().join("pick.wav");
                media::to_16k_mono(&file, &tmp)?;
                let (samples, sr) = wavio::read_mono_f32(&tmp)?;
                let picks = voices::ref_pick::candidates(
                    &words,
                    &samples,
                    sr,
                    (limit * 0.4).min(5.),
                    limit,
                    if card.card.rotate { 4 } else { 1 },
                );
                let turn = if card.card.rotate {
                    n.saturating_sub(1) as usize
                } else {
                    0
                };
                if let Some(pick) = picks.get(turn % picks.len().max(1)) {
                    start = (pick.start * 1000.).round() / 1000.;
                    end = pick.end;
                    transcript = Some(pick.text.clone());
                }
            } else if !reviewed
                && compile::needs_transcript(mode)
                && transcript.as_ref().is_none_or(|x| x.trim().is_empty())
            {
                transcript = Some(recognize(p, &file, language(lang)?)?.text)
            }
            media::trim_ref(&file, &wav, start, end)?;
            transcript
        }
        _ => {
            let (left, take) = sp::continuation_source(project, b).ok_or_else(stale)?;
            let plan = ctx::frozen(project, &left.id, take.n).ok_or_else(stale)?;
            let snap = &plan.snapshot;
            let meta = project
                .performance
                .as_ref()
                .and_then(|s| s.takes.as_ref())
                .and_then(|ts| {
                    ts.iter()
                        .find(|t| t.block_id == left.id && t.take == take.n)
                })
                .ok_or_else(stale)?;
            let path = crate::speech::review_montage::take_path(p, pid, take)?;
            if snap.voice_fingerprint != fp
                || take.engine != engine_tag(p, project, project.engine_of(b))
                || plan.provenance.get("output_sha256") != Some(&hash(&path)?)
            {
                return Err(stale());
            }
            if source == Source::MatchPrevious {
                let link = alignment::linked(p, pid, project, b)?;
                wav = link.wav.clone();
                matching = Some(link);
            } else {
                media::extract_audio(&path, &wav, SR, 1)?;
            }
            let len = project
                .reading_text(&snap.reading.selected)?
                .chars()
                .count() as u32;
            let (speech, profile) =
                ctx::boundary(&snap.language_plan, len, true).ok_or_else(stale)?;
            previous = Some(FrozenTake {
                block: left.id.clone(),
                take: take.n,
                audio: pcm(&wav, 0.)?,
                recipe_hash: meta.recipe_hash.clone(),
                voice_fingerprint: fp.clone(),
                speech_lang: speech.into(),
                profile: format!("{}@{}", profile.id, profile.version),
                character_id: plan.provenance["character"].clone(),
                scene_id: plan.provenance.get("scene").cloned(),
                mood_id: plan.provenance.get("mood").cloned(),
                style_rev: plan.provenance.get("style_rev").cloned(),
            });
            Some(take.spoken.trim().into())
        }
    };
    let text = text.filter(|s| !s.trim().is_empty() && compile::needs_transcript(mode));
    let audio = pcm(&wav, start)?;
    if source_hash != origin(p, pid, project, b, v, source)?
        || fp != fingerprint(p, pid, b, v, source, kind)?
    {
        return Err(stale());
    }
    Ok((
        fp,
        Some(Pinned {
            wav,
            audio,
            text,
            matching,
            previous,
            source,
            source_hash,
            _dir: dir,
        }),
    ))
}
fn language(lang: &LanguagePlan) -> Result<&str, String> {
    lang.voice_ref_lang
        .as_ref()
        .map(|l| l.effective.as_str())
        .filter(|l| !matches!(*l, "und" | "auto" | ""))
        .ok_or_else(|| fail(Status::Inapplicable, Reason::AmbiguousLanguage))
}
