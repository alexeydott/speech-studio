//! Short-lived working audio. Call from spawn_blocking, never with the project writer held.
//! The owner is a correlation nonce, NOT authorization. HTTP must enforce normal access checks.
//! HTTP validates the current revision, language profile and idempotency before admission;
//! the confirmation callback must re-check that revision inside the writer transaction.
use super::types::{AudioSlice, Availability, PerformanceSample, Purpose, Storage, TextRevision};
use crate::voices::record;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use uuid::Uuid;

const LEASE: Duration = Duration::from_secs(5);
const RECORD_LIMIT: Duration = Duration::from_secs(120);
const PREVIEW_LIMIT: Duration = Duration::from_secs(600);
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ASSETS: usize = 4;
const MAX_PER_EDITOR: usize = 2;

/// Reserve before buffering multipart or opening a checked take. Invalid or abandoned requests
/// release their slot on drop. Successful claims keep the slot through analysis and persistence.
pub struct Admission {
    capture: Capture,
    scope: Scope,
    slot: Arc<()>,
}

impl Admission {
    pub async fn upload(
        &self,
        mut field: axum::extract::multipart::Field<'_>,
    ) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|_| "sample_upload")? {
            if chunk.len() > MAX_BYTES - bytes.len() {
                return Err("sample_limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    #[cfg(test)]
    pub fn take(&self, file: impl Read) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "sample_upload")?;
        if bytes.len() > MAX_BYTES {
            return Err("sample_limit".into());
        }
        Ok(bytes)
    }

    pub fn stage(self, intent: Intent, wav: &[u8]) -> Result<Preview, String> {
        intent.validate()?;
        let asset = decode(self.scope, intent, id(), wav, self.slot)?;
        let preview = asset.preview.clone();
        self.capture
            .state()?
            .assets
            .insert(preview.asset_id.clone(), asset);
        Ok(preview)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub pid: String,
    /// Random per-editor nonce. Never log this or put it in a URL.
    pub owner: Uuid,
    pub expected_revision: u64,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Intent {
    pub purpose: Purpose,
    pub sample_lang: String,
    pub storage: Storage,
    pub consent: bool,
    #[serde(default)]
    pub reading: Option<TextRevision>,
}

impl Intent {
    fn validate(&self) -> Result<(), String> {
        if !self.consent {
            return Err("sample_consent".into());
        }
        if (self.purpose == Purpose::Line) != self.reading.is_some() {
            return Err("sample_purpose".into());
        }
        if self.sample_lang.len() > 63
            || self.sample_lang.contains('_')
            || self
                .sample_lang
                .parse::<fluent_templates::LanguageIdentifier>()
                .is_err()
        {
            return Err("sample_language".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub asset_id: String,
    pub audio: AudioSlice,
    pub peaks: Vec<f32>,
    pub quality: Vec<String>,
    pub expires_in_seconds: u64,
}

struct Recording {
    slot: Arc<()>,
    scope: Scope,
    intent: Intent,
    file: std::fs::File,
    session: String,
    deadline: Instant,
    lease: Instant,
}

impl Recording {
    fn active(&self, now: Instant) -> bool {
        self.deadline > now && self.lease > now && record::private_running(Path::new(&self.session))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if !self.session.is_empty() && record::stop_private(Path::new(&self.session)).is_err() {
            tracing::warn!("private microphone expired or disconnected");
        }
    }
}

struct Asset {
    _slot: Arc<()>,
    scope: Scope,
    intent: Intent,
    expires: Instant,
    preview: Preview,
    wav: Vec<u8>,
}

#[derive(Default)]
struct State {
    mic: Option<Recording>,
    assets: HashMap<String, Asset>,
    slots: Vec<(Uuid, std::sync::Weak<()>)>,
}

impl State {
    fn reserve(&mut self, owner: Uuid) -> Result<Arc<()>, String> {
        self.slots.retain(|(_, weak)| weak.strong_count() > 0);
        if owner.is_nil()
            || self.slots.len() >= MAX_ASSETS
            || self.slots.iter().filter(|(who, _)| *who == owner).count() >= MAX_PER_EDITOR
        {
            return Err("sample_busy".into());
        }
        let slot = Arc::new(());
        self.slots.push((owner, Arc::downgrade(&slot)));
        Ok(slot)
    }

    fn reap(&mut self, now: Instant) {
        if self.mic.as_ref().is_some_and(|mic| !mic.active(now)) {
            self.mic = None;
        }
        self.assets.retain(|_, a| a.expires > now);
    }

    fn recording(&mut self, scope: &Scope, session: &str) -> Result<&mut Recording, String> {
        self.mic
            .as_mut()
            .filter(|mic| &mic.scope == scope && mic.session == session)
            .ok_or_else(|| "sample_session".into())
    }

    fn asset(&self, scope: &Scope, id: &str) -> Result<&Asset, String> {
        self.assets
            .get(id)
            .filter(|a| &a.scope == scope)
            .ok_or_else(|| "sample_expired".into())
    }
}

/// One shared instance per server. The weak timer cannot extend its lifetime.
#[derive(Clone)]
pub struct Capture(Arc<Mutex<State>>);

impl Capture {
    pub fn new() -> Self {
        let inner = Arc::new(Mutex::new(State::default()));
        let weak = Arc::downgrade(&inner);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let Some(inner) = weak.upgrade() else { break };
            let Ok(mut state) = inner.lock() else { break };
            state.reap(Instant::now());
        });
        Self(inner)
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, String> {
        let mut state = self.0.lock().map_err(|_| "sample_state")?;
        state.reap(Instant::now());
        Ok(state)
    }

    pub fn start(
        &self,
        scope: Scope,
        intent: Intent,
        device: Option<String>,
        headers: &axum::http::HeaderMap,
    ) -> Result<String, String> {
        if headers.contains_key("x-speech-agent") {
            return Err("mic_only_person".into());
        }
        intent.validate()?;
        let mut state = self.state()?;
        if state.mic.is_some() {
            return Err("record_busy".into());
        }
        let slot = state.reserve(scope.owner)?;
        let session = id();
        let file = tempfile::tempfile().map_err(|_| "sample_temp")?;
        record::start_private(
            Path::new(&session),
            device,
            file.try_clone().map_err(|_| "sample_temp")?,
        )?;
        let now = Instant::now();
        state.mic = Some(Recording {
            slot,
            scope,
            intent,
            file,
            session: session.clone(),
            lease: now + LEASE,
            deadline: now + RECORD_LIMIT,
        });
        Ok(session)
    }

    /// Only a poll from the owning window renews the lease.
    pub fn pulse(&self, scope: &Scope, session: &str) -> Result<f32, String> {
        self.state()?.recording(scope, session)?.lease = Instant::now() + LEASE;
        Ok(record::level())
    }

    pub fn stop(&self, scope: &Scope, session: &str) -> Result<Preview, String> {
        let mut state = self.state()?;
        state.recording(scope, session)?;
        let mut mic = state.mic.take().ok_or("sample_session")?;
        mic.session.clear();
        record::stop_private(Path::new(session)).map_err(|_| "sample_device")?;
        mic.file.rewind().map_err(|_| "sample_temp")?;
        let mut wav = Vec::new();
        (&mut mic.file)
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut wav)
            .map_err(|_| "sample_temp")?;
        // Keep the same capability: a racing cancel can also discard a just-finished recording.
        let asset = decode(
            scope.clone(),
            mic.intent.clone(),
            session.to_owned(),
            &wav,
            mic.slot.clone(),
        )?;
        let preview = asset.preview.clone();
        state.assets.insert(preview.asset_id.clone(), asset);
        Ok(preview)
    }

    /// Expire only leases belonging to this server-issued editor token.
    pub(crate) fn close_owner(&self, owner: Uuid) {
        if let Ok(mut state) = self.state() {
            if state.mic.as_ref().is_some_and(|mic| mic.scope.owner == owner) {
                state.mic = None;
            }
            state.assets.retain(|_, a| a.scope.owner != owner);
        }
    }

    /// At most the editor's existing capture leases; no WAV copies or new grants.
    pub(crate) fn active_tokens(&self, owner: Uuid) -> Result<std::collections::HashSet<String>, String> {
        let state = self.state()?;
        Ok(state.assets.iter()
            .filter(|(_, asset)| asset.scope.owner == owner)
            .map(|(token, _)| token.clone())
            .chain(state.mic.iter()
                .filter(|mic| mic.scope.owner == owner)
                .map(|mic| mic.session.clone()))
            .collect())
    }

    pub fn cancel(&self, scope: &Scope, token: &str) -> Result<(), String> {
        let mut state = self.state()?;
        if state.recording(scope, token).is_ok() {
            state.mic = None;
        } else {
            state.asset(scope, token)?;
            state.assets.remove(token);
        }
        Ok(())
    }

    /// Multipart WAV or server-resolved immutable take bytes. Never accept a client path.
    #[cfg(test)]
    pub fn import(&self, scope: Scope, intent: Intent, wav: &[u8]) -> Result<Preview, String> {
        self.admit(scope)?.stage(intent, wav)
    }

    pub fn admit(&self, scope: Scope) -> Result<Admission, String> {
        let slot = self.state()?.reserve(scope.owner)?;
        Ok(Admission {
            capture: self.clone(),
            scope,
            slot,
        })
    }

    pub fn listen(&self, scope: &Scope, token: &str) -> Result<Vec<u8>, String> {
        Ok(self.state()?.asset(scope, token)?.wav.clone())
    }

    /// Linearization point: after claiming this asset cancellation cannot roll back a committed edit.
    /// A failed edit discards the private working copy; retries must re-stage the source.
    pub fn confirm<T>(
        &self,
        scope: &Scope,
        token: &str,
        trim: [u32; 2],
        consent: bool,
        commit: impl FnOnce(&PerformanceSample, &[u8], &[f32]) -> Result<T, String>,
    ) -> Result<T, String> {
        if !consent {
            return Err("sample_consent".into());
        }
        let [from, to] = trim;
        let asset = {
            let mut state = self.state()?;
            let a = state.asset(scope, token)?;
            if a.preview.asset_id != token {
                return Err("sample_consumed".into());
            }
            if from >= to || to > a.preview.audio.to {
                return Err("sample_bounds".into());
            }
            state.assets.remove(token).ok_or("sample_expired")?
        };
        let audio = AudioSlice {
            from,
            to,
            ..asset.preview.audio.clone()
        };
        let pcm = &asset.wav[44 + from as usize * 2..44 + to as usize * 2];
        let quality = observe(pcm);
        if quality.iter().any(|q| q == "silence") {
            return Err("sample_silent".into());
        }
        let signal: Vec<_> = samples(pcm).collect();
        let analysis = if audio.sample_rate == 16000 {
            signal
        } else {
            audio_post::resample::mono(&signal, audio.sample_rate, 16000)
                .map_err(|_| "sample_resample")?
        };
        let detached = asset.intent.storage == Storage::Parameters;
        let sample = PerformanceSample {
            id: id(),
            rev: 1,
            purpose: asset.intent.purpose,
            sample_lang: asset.intent.sample_lang.clone(),
            audio,
            segments: vec![],
            quality,
            transcript: None,
            consent: true,
            reading: asset.intent.reading.clone(),
            availability: if detached {
                Availability::Detached
            } else {
                Availability::Available
            },
            storage: asset.intent.storage,
            asset_id: (!detached).then(id),
        };
        sample.check().map_err(|_| "sample_invalid")?;
        if sample.storage == Storage::Session {
            let mut state = self.state()?;
            if Instant::now() >= asset.expires {
                return Err("sample_expired".into());
            }
            let key = sample.asset_id.clone().ok_or("sample_expired")?;
            state.assets.insert(key.clone(), asset);
            drop(state);
            let result = commit(&sample, &[], &analysis);
            if result.is_err() {
                self.state()?.assets.remove(&key);
            }
            return result;
        }
        commit(
            &sample,
            if sample.storage == Storage::Project {
                &asset.wav
            } else {
                &[]
            },
            &analysis,
        )
    }
}

impl Default for Capture {
    fn default() -> Self {
        Self::new()
    }
}

fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn decode(
    scope: Scope,
    intent: Intent,
    token: String,
    bytes: &[u8],
    slot: Arc<()>,
) -> Result<Asset, String> {
    let (wav, rate) = canonical(bytes)?;
    let pcm = &wav[44..];
    let mut sha = Sha256::new();
    sha.update(b"pcm_s16le_mono\0");
    sha.update(rate.to_le_bytes());
    sha.update(pcm);
    let frames = pcm.len() / 2;
    let preview = Preview {
        asset_id: token.clone(),
        audio: AudioSlice {
            hash: sha
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            format: "pcm_s16le_mono".into(),
            from: 0,
            to: frames as u32,
            sample_rate: rate,
        },
        peaks: pcm
            .chunks(frames.div_ceil(128) * 2)
            .map(|bin| samples(bin).map(f32::abs).fold(0f32, f32::max))
            .collect(),
        quality: observe(pcm),
        expires_in_seconds: PREVIEW_LIMIT.as_secs(),
    };
    Ok(Asset {
        _slot: slot,
        scope,
        intent,
        expires: Instant::now() + PREVIEW_LIMIT,
        preview,
        wav,
    })
}

fn samples(pcm: &[u8]) -> impl Iterator<Item = f32> + '_ {
    pcm.chunks_exact(2)
        .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.)
}

fn observe(pcm: &[u8]) -> Vec<String> {
    let mut flags = vec![];
    let peak = samples(pcm).map(f32::abs).fold(0f32, f32::max);
    if peak < record::SILENT_PEAK {
        flags.push("silence".into());
    }
    if peak >= 32767. / 32768. {
        flags.push("clipping".into());
    }
    if samples(pcm)
        .next()
        .into_iter()
        .chain(samples(pcm).last())
        .any(|x| x.abs() > 0.1)
    {
        flags.push("check_edges".into());
    }
    flags
}

fn canonical(input: &[u8]) -> Result<(Vec<u8>, u32), String> {
    if input.len() > MAX_BYTES {
        return Err("sample_limit".into());
    }
    let mut reader = hound::WavReader::new(Cursor::new(input)).map_err(|_| "sample_format")?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    if !(8000..=96000).contains(&rate)
        || !(1..=2).contains(&spec.channels)
        || !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32)
        || reader.duration() == 0
        || reader.duration() > 120 * rate
        || reader.duration() as usize > input.len()
    {
        return Err("sample_format".into());
    }
    let mut out = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut out,
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|_| "sample_format")?;
    let mut emit = |v: f64| -> Result<(), String> {
        if !v.is_finite() {
            return Err("sample_format".into());
        }
        writer
            .write_sample((v * 32768.).round() as i16)
            .map_err(|_| "sample_format".into())
    };
    let scale = (1u64 << (spec.bits_per_sample - 1)) as f64;
    let mut frame = 0.;
    for i in 0..reader.len() {
        let value = if spec.sample_format == hound::SampleFormat::Float {
            reader
                .samples::<f32>()
                .next()
                .ok_or("sample_format")?
                .map(f64::from)
        } else {
            reader
                .samples::<i32>()
                .next()
                .ok_or("sample_format")?
                .map(|s| s as f64 / scale)
        };
        frame += value.map_err(|_| "sample_format")?;
        if (i + 1) % u32::from(spec.channels) == 0 {
            emit(frame / f64::from(spec.channels))?;
            frame = 0.;
        }
    }
    writer.finalize().map_err(|_| "sample_format")?;
    Ok((out.into_inner(), rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::wavio::encode_wav;

    fn scope() -> Scope {
        Scope {
            pid: "fixture".into(),
            owner: Uuid::new_v4(),
            expected_revision: 1,
        }
    }
    fn intent() -> Intent {
        Intent {
            purpose: Purpose::Style,
            sample_lang: "zh-Hans-CN".into(),
            storage: Storage::Project,
            consent: true,
            reading: None,
        }
    }
    fn tone() -> Vec<u8> {
        let signal: Vec<_> = (0..48000).map(|i| 0.25 * (i as f32 * 0.1).sin()).collect();
        encode_wav(&signal, 48000, 1)
    }

    #[test]
    fn authorization_precedes_device_or_asset_access() {
        let capture = Capture::new();
        let s = scope();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-speech-agent", "1".parse().unwrap());
        assert_eq!(
            capture
                .start(s.clone(), intent(), None, &headers)
                .unwrap_err(),
            "mic_only_person"
        );
        let mut i = intent();
        i.consent = false;
        assert_eq!(
            capture.import(s.clone(), i, b"").unwrap_err(),
            "sample_consent"
        );
        assert!(capture
            .import(
                s.clone(),
                Intent {
                    purpose: Purpose::Line,
                    ..intent()
                },
                &tone()
            )
            .is_err());
        assert!(capture
            .import(
                s.clone(),
                Intent {
                    sample_lang: "__".into(),
                    ..intent()
                },
                &tone()
            )
            .is_err());
        assert!(capture.import(s.clone(), intent(), b"not a wave").is_err());
        assert!(capture.state().unwrap().assets.is_empty());
    }

    #[test]
    fn trim_preserves_native_source_and_scope_and_resamples_only_working_copy() {
        let capture = Capture::new();
        let s = scope();
        let source = tone();
        let preview = capture.import(s.clone(), intent(), &source).unwrap();
        let key = &preview.asset_id;
        assert_eq!(capture.listen(&s, key).unwrap(), source);
        for other in [
            scope(),
            Scope {
                pid: "elsewhere".into(),
                ..s.clone()
            },
            Scope {
                expected_revision: 2,
                ..s.clone()
            },
        ] {
            assert!(capture.listen(&other, key).is_err());
            assert!(capture.cancel(&other, key).is_err());
            assert!(capture
                .confirm::<()>(&other, key, [1, 24000], true, |_, _, _| panic!())
                .is_err());
        }
        assert!(capture
            .confirm::<()>(&s, key, [1, 48001], true, |_, _, _| panic!())
            .is_err());
        assert!(capture
            .confirm::<()>(&s, key, [1, 24000], false, |_, _, _| panic!())
            .is_err());
        capture
            .confirm(&s, key, [12000, 36000], true, |sample, wav, signal| {
                assert_eq!(sample.sample_lang, "zh-Hans-CN");
                assert_eq!(sample.audio.sample_rate, 48000);
                assert_eq!(sample.audio.hash, preview.audio.hash);
                assert_eq!(sample.audio.from, 12000);
                assert_eq!(wav, source);
                assert_eq!(signal.len(), 8000);
                Ok(())
            })
            .unwrap();
        assert!(capture.listen(&s, key).is_err());
    }

    #[test]
    fn lifecycle_keeps_private_audio_out_of_detached_and_expired_assets() {
        let c = Capture::new();
        let s = scope();
        let silence = encode_wav(&[0.; 100], 16000, 1);
        let silent = c.import(s.clone(), intent(), &silence).unwrap();
        assert_eq!(silent.quality, ["silence"]);
        assert_eq!(
            c.confirm::<()>(&s, &silent.asset_id, [0, 100], true, |_, _, _| panic!())
                .unwrap_err(),
            "sample_silent"
        );
        for storage in [Storage::Session, Storage::Parameters] {
            let key = c
                .import(
                    s.clone(),
                    Intent {
                        storage,
                        ..intent()
                    },
                    &tone(),
                )
                .unwrap()
                .asset_id;
            let asset = c
                .confirm(&s, &key, [0, 48000], true, |sample, wav, _| {
                    assert!(wav.is_empty());
                    Ok(sample.asset_id.clone())
                })
                .unwrap();
            assert!(c.listen(&s, &key).is_err());
            if storage == Storage::Parameters {
                assert!(asset.is_none());
            } else {
                let id = asset.unwrap();
                assert!(c.listen(&s, &id).is_ok());
                assert!(c
                    .confirm::<()>(&s, &id, [0, 48000], true, |_, _, _| panic!())
                    .is_err());
                c.state().unwrap().reap(Instant::now() + PREVIEW_LIMIT);
                assert!(c.listen(&s, &id).is_err());
            }
        }
    }

    #[test]
    fn reservation_counts_pending_and_releases_on_failure() {
        let c = Capture::new();
        let s = scope();
        let one = c.admit(s.clone()).unwrap();
        let two = c.admit(s.clone()).unwrap();
        assert!(c.admit(s.clone()).is_err());
        assert!(one
            .take(std::io::repeat(0).take((MAX_BYTES + 1) as u64))
            .is_err());
        // 90 seconds of stereo PCM16 at 96 kHz: duration is valid but the payload is too large.
        let mut high_rate = encode_wav(&[0., 0.], 96000, 2);
        let bytes = 90u32 * 96000 * 4;
        high_rate[4..8].copy_from_slice(&(bytes + 36).to_le_bytes());
        high_rate[40..44].copy_from_slice(&bytes.to_le_bytes());
        high_rate.resize(44 + bytes as usize, 0);
        assert_eq!(canonical(&high_rate).unwrap_err(), "sample_limit");
        drop(high_rate);
        let three = c.admit(scope()).unwrap();
        let four = c.admit(scope()).unwrap();
        assert!(c.admit(scope()).is_err());
        drop((one, two, three, four));
        let key = c.import(s.clone(), intent(), &tone()).unwrap().asset_id;
        let error = c.confirm::<()>(&s, &key, [0, 48000], true, |_, _, _| {
            Err("revision_conflict".into())
        });
        assert_eq!(error.unwrap_err(), "revision_conflict");
        assert!(c.listen(&s, &key).is_err());
        assert!(c
            .import(s, intent(), &encode_wav(&vec![0.; 120 * 8000 + 1], 8000, 1))
            .is_err());
    }

    #[test]
    fn synthetic_microphone_ownership() {
        // A child process gives this test a private K3 singleton and a file-only device.
        const CHILD: &str = "SPEECH_ACTING_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("synthetic.wav");
            std::fs::write(&file, tone()).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &std::thread::current().name().unwrap().to_owned(),
                    "--nocapture",
                ])
                .env(CHILD, "yes")
                .env("SPEECH_STUDIO_MIC_FILE", file)
                .status()
                .unwrap();
            assert!(status.success());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            return;
        }
        assert!(std::env::var("SPEECH_STUDIO_MIC_FILE").is_ok());
        let c = Capture::new();
        let s = scope();
        let headers = axum::http::HeaderMap::new();
        let (tx, rx) = std::sync::mpsc::channel();
        record::tap(Some(tx));
        let token = c.start(s.clone(), intent(), None, &headers).unwrap();
        assert!(record::stop().is_err());
        assert!(record::stop_only(Path::new(&token)).is_err());
        assert!(c.stop(&scope(), &token).is_err());
        assert!(c.cancel(&scope(), &token).is_err());
        assert!(record::start_test(Path::new("must-not-start.wav"), None).is_err());
        assert!(c.pulse(&s, &token).is_ok());
        std::thread::sleep(Duration::from_millis(250));
        record::tap(None);
        assert!(rx.try_recv().is_err());
        let preview = c.stop(&s, &token).unwrap();
        assert!(preview.audio.to > 0);
        assert_eq!(preview.asset_id, token);
        c.cancel(&s, &token).unwrap();
        assert!(c.listen(&s, &token).is_err());
        let token = c.start(s.clone(), intent(), None, &headers).unwrap();
        c.state().unwrap().reap(Instant::now() + LEASE);
        assert!(record::in_use().is_none());
        assert!(c.stop(&s, &token).is_err());
        let token = c.start(s.clone(), intent(), None, &headers).unwrap();
        let other = c.clone();
        let who = s.clone();
        let key = token.clone();
        std::thread::scope(|threads| {
            let stop = threads.spawn(move || other.stop(&who, &key));
            let cancel = c.cancel(&s, &token);
            let result = stop.join().unwrap();
            assert!(cancel.is_ok() || result.is_err());
        });
        assert!(record::in_use().is_none());
        assert!(c.state().unwrap().assets.is_empty());
    }
}
