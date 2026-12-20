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

fn library_origin(snapshot: &voices::ReferenceSnapshot, digest: &str) -> Result<String, String> {
    key(&(
        digest,
        snapshot.voice.card.rotate,
        snapshot.voice.transcript.as_deref(),
        snapshot.words.as_ref(),
    ))
}

/// For a direct library reference, both identities depend on the same opened
/// audio. Hash it once, using the card/words from that same snapshot.
pub(super) fn library_identities(p: &SpeechPaths, v: &str) -> Result<(String, String), String> {
    let mut snapshot = library(p, v)?;
    let digest = snapshot.sha256()?;
    Ok((key(&(v, &digest))?, library_origin(&snapshot, &digest)?))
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
    rules: Option<&Compiled>,
) -> Result<String, String> {
    match source {
        Source::Library => {
            let mut snapshot = library(p, v)?;
            let digest = snapshot.sha256()?;
            library_origin(&snapshot, &digest)
        }
        Source::OwnRef => key(&(hash(&own_path(p, pid, b)?)?, &b.own_ref)),
        _ => {
            let (left, take) = sp::continuation_source(project, b).ok_or_else(stale)?;
            let path = crate::speech::review_montage::take_path(p, pid, take)?;
            let current = if let Some(rules) = rules {
                block_key_with(p, project, left, rules)
            } else {
                block_key(p, project, left)?
            };
            if take.key != current {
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
    proof: String,
    transcript_digest: Option<String>,
    consent: bool,
}

impl ReferenceReview {
    pub(in crate::speech) fn valid(&self, mode: Requested) -> bool {
        !self.audio_revision.is_empty()
            && self.audio_revision.len() <= 128
            && proof_format(&self.proof)
            && self.consent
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

pub(in crate::speech) fn proof_format(proof: &str) -> bool {
    proof.len() == 64 && proof.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(in crate::speech) struct ReferenceEvidence {
    pub language: Language,
    pub proof: String,
    pub audio_revision: String,
    pub transcript: Option<String>,
    pub audio: Vec<u8>,
}

/// An editor review refers to one verified whole WAV and its current, local permission metadata.
pub(in crate::speech) fn reviewed_reference(
    p: &SpeechPaths,
    voice: &str,
    mode: Requested,
    engine: &str,
) -> Result<ReferenceEvidence, String> {
    let mut audio = library(p, voice)?;
    let v = &audio.voice;
    if v.card.kind != "clone" || v.audio != "wav" || v.card.rotate {
        return Err(unsupported());
    }
    if !matches!(v.card.consent.as_str(), "own" | "permitted" | "public") {
        return Err(fail(Status::Inapplicable, Reason::MissingConsent));
    }
    let tag = v.card.lang.as_str();
    if tag.contains('_')
        || tag.parse::<fluent_templates::LanguageIdentifier>().is_err()
        || speech_engines::qwen::lang_name(tag.split('-').next().unwrap_or_default()).is_none()
    {
        return Err(fail(Status::Inapplicable, Reason::AmbiguousLanguage));
    }
    let transcript = match mode {
        Requested::InContext => Some(
            v.transcript
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty() && t.len() <= 16 * 1024 && !v.card.transcript_auto)
                .map(str::to_owned)
                .ok_or_else(|| fail(Status::Inapplicable, Reason::MissingText))?,
        ),
        Requested::XVectorOnly => None,
        Requested::Auto => return Err(unsupported()),
    };
    let tag = tag.to_owned();
    let bytes = audio.audio_bytes(crate::performance::capture::MAX_BYTES)
        .map_err(|_| unsupported())?;
    let duration = check_reference_wav(&bytes)?;
    check_review_duration(duration, synth_ref_limit(p, engine))?;
    let audio_digest = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let v = &audio.voice;
    let proof = reference_proof(voice, mode, v, &audio_digest)?;
    let lang = Language {
        selected: tag.clone(),
        effective: tag,
        source: LanguageSource::Legacy,
        engine_code: None,
        pronunciation: None,
    };
    Ok(ReferenceEvidence { language: lang, proof, audio_revision: v.audio_revision.clone(), transcript, audio: bytes })
}

fn reference_proof(voice: &str, mode: Requested, v: &voices::Voice, audio_digest: &str) -> Result<String, String> {
    key(&(
        "local-reference-review-v2",
        voice,
        mode,
        audio_digest,
        &v.audio_revision,
        &v.card.lang,
        &v.card.consent,
        &v.card.source,
        &v.card.source_revision,
        &v.card.kind,
        &v.card.license,
        v.card.rotate,
        v.card.transcript_auto,
        v.transcript.as_deref().map(digest),
    ))
}

fn check_review_duration(duration: f64, limit: f64) -> Result<(), String> {
    if duration.is_finite() && duration > 0.5 && duration <= limit + 0.5 {
        Ok(())
    } else {
        Err("reference_duration_out_of_range".into())
    }
}

fn check_reference_wav(bytes: &[u8]) -> Result<f64, String> {
    let mut wav = hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(|_| unsupported())?;
    let spec = wav.spec();
    if !(1..=2).contains(&spec.channels) || !(8_000..=192_000).contains(&spec.sample_rate)
        || wav.duration() == 0
    {
        return Err(unsupported());
    }
    match spec.sample_format {
        hound::SampleFormat::Int => {
            // Verify that the declared last frame exists and is decodable.
            wav.seek(wav.duration() - 1).map_err(|_| unsupported())?;
            if !wav.samples::<i32>().take(spec.channels as usize).all(|s| s.is_ok()) {
                return Err(unsupported());
            }
        }
        hound::SampleFormat::Float => {
            // A correctly shaped WAV may still contain non-finite floating point data.
            for sample in wav.samples::<f32>() {
                if !sample.map_err(|_| unsupported())?.is_finite() {
                    return Err(unsupported());
                }
            }
        }
    }
    Ok(f64::from(wav.duration()) / f64::from(spec.sample_rate))
}

pub(super) fn reference_evidence(
    p: &SpeechPaths,
    voice: &str,
    mode: Requested,
    engine: &str,
    review: Option<&ReferenceReview>,
) -> Result<(Language, String), String> {
    let evidence = reviewed_reference(p, voice, mode, engine)?;
    if review.is_some_and(|r| {
        !r.valid(mode) || r.audio_revision != evidence.audio_revision || r.proof != evidence.proof
            || r.transcript_digest != evidence.transcript.as_deref().map(digest)
    }) {
        return Err(stale());
    }
    Ok((evidence.language, evidence.proof))
}

pub(super) struct Reading<'a> {
    pub(super) mode: Requested,
    pub(super) lang: &'a LanguagePlan,
    pub(super) reviewed_proof: Option<&'a str>,
}

pub(super) fn pin(
    p: &SpeechPaths,
    pid: &str,
    (project, b): (&SpeechProject, &Block),
    (v, kind): (&str, VoiceKind),
    n: u32,
    Reading { mode, lang, reviewed_proof }: Reading<'_>,
) -> Result<(String, Option<Pinned>), String> {
    let reviewed = reviewed_proof.is_some();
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
    let source_hash = origin(p, pid, project, b, v, source, None)?;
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
            let audio_digest = hash(file)?;
            let file_origin = key(&(&audio_digest, card.card.rotate, card.transcript.as_deref(), snapshot.words.as_ref()))?;
            if let Some(expected) = reviewed_proof {
                // Check the bytes actually pinned for synthesis, not merely a fresh read of
                // the current library path. A transient replace/restore must not pass.
                if reference_proof(v, mode, &card, &audio_digest)? != expected {
                    return Err(stale());
                }
            }
            if file_origin != source_hash {
                return Err(stale());
            }
            let duration = media::duration(file)?;
            let mut end = duration;
            let mut transcript = card.transcript;
            if reviewed {
                if card.card.rotate {
                    return Err(unsupported());
                }
                check_review_duration(duration, limit)?;
            }
            if duration > limit + 0.5 {
                end = limit;
                transcript = None;
                // Only timing recognition is shared by both modes. Never modify the card.
                let words = match snapshot.words {
                    Some(words) => words,
                    None => recognize(p, file, language(lang)?)?.words,
                };
                let tmp = dir.path().join("pick.wav");
                media::to_16k_mono(file, &tmp)?;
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
                transcript = Some(recognize(p, file, language(lang)?)?.text)
            }
            media::trim_ref(file, &wav, start, end)?;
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
    if source_hash != origin(p, pid, project, b, v, source, None)?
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
