//! Read only a take's kept source frames; never run the export/montage chain.
use crate::performance::capture::MAX_BYTES;
use crate::speech::{
    jobs::{self, SpeechPaths},
    project::Take,
    review_montage,
};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
    process::{Child, Stdio},
    time::{Duration, Instant},
};

const MAX_SOURCE_SECS: f64 = 600.;
const MAX_SAMPLE_SECS: f64 = 120.;
const LIMIT: &str = "sample_limit";
const FORMAT: &str = "sample_format";
const DECODE: &str = "sample_decode";

fn still_live(cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err(crate::jobs::CANCELLED.into())
    } else {
        Ok(())
    }
}

fn metadata(path: &Path) -> Result<fs::Metadata, String> {
    let m = fs::symlink_metadata(path).map_err(|_| DECODE)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(FORMAT.into());
        }
    }
    if m.is_symlink() {
        return Err(FORMAT.into());
    }
    Ok(m)
}

fn declared(take: &Take) -> Result<(), String> {
    if !take.duration.is_finite() || take.duration <= 0. {
        return Err(FORMAT.into());
    }
    if take.duration > MAX_SOURCE_SECS || take.bytes > MAX_BYTES as u64 {
        return Err(LIMIT.into());
    }
    if let Some([a, z]) = take.cut {
        if !a.is_finite() || !z.is_finite() || a < 0. || z <= a || z > take.duration + 0.05 {
            return Err(FORMAT.into());
        }
        if z - a > MAX_SAMPLE_SECS {
            return Err(LIMIT.into());
        }
    } else if take.duration > MAX_SAMPLE_SECS {
        return Err(LIMIT.into());
    }
    Ok(())
}

fn window(take: &Take, rate: u32, channels: u16, total: u64) -> Result<Range<u32>, String> {
    if !(8000..=96000).contains(&rate) || !(1..=2).contains(&channels) || total == 0 {
        return Err(FORMAT.into());
    }
    if total as f64 > MAX_SOURCE_SECS * f64::from(rate) {
        return Err(LIMIT.into());
    }
    let total = total as u32;
    let measured = f64::from(total) / f64::from(rate);
    if (measured - take.duration).abs() > 0.05 {
        return Err(FORMAT.into());
    }
    // The pair encodes boundaries on the source's original timeline, not on an
    // intermediate resampled/trimmed track.
    let kept = if let Some([a, z]) = take.cut {
        (a * f64::from(rate)).round() as u32..(z * f64::from(rate)).round() as u32
    } else {
        0..total
    };
    if kept.end > total || kept.is_empty() {
        return Err(FORMAT.into());
    }
    if kept.len() as f64 > MAX_SAMPLE_SECS * f64::from(rate)
        || kept.len().saturating_mul(2).saturating_add(64) > MAX_BYTES
    {
        return Err(LIMIT.into());
    }
    Ok(kept)
}

pub(crate) fn decode_kept_take(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
) -> Result<(Vec<f32>, u32), String> {
    let (file, bytes, format) = open_take(paths, pid, take, MAX_BYTES as u64)?;
    let (pcm, rate, _) = decode(file, bytes, &format, take, &|| false)?;
    Ok((pcm, rate))
}

fn open_take(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
    max_bytes: u64,
) -> Result<(File, u64, String), String> {
    declared(take)?;
    if !crate::platform::workspace::is_pid(pid) {
        return Err(FORMAT.into());
    }
    let path = review_montage::take_path(paths, pid, take).map_err(|_| FORMAT)?;
    let dir = jobs::takes_dir(paths, pid);
    if !metadata(&paths.workspace.join(pid))?.is_dir() || !metadata(&dir)?.is_dir() {
        return Err(FORMAT.into());
    }
    if !metadata(&path)?.is_file() {
        return Err(FORMAT.into());
    }
    let format = path
        .extension()
        .and_then(|x| x.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(format.as_deref(), Some("wav" | "flac")) {
        return Err(FORMAT.into());
    }
    let (file, bytes) = open_audio_file(&path, take.bytes, max_bytes)?;
    Ok((file, bytes, format.ok_or(FORMAT)?))
}

fn open_audio_file(path: &Path, declared_bytes: u64, max_bytes: u64) -> Result<(File, u64), String> {
    let mut open = fs::OpenOptions::new();
    open.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open without following an eventual reparse point and disallow write/delete
        // while reading the original source.
        open.custom_flags(0x00200000).share_mode(1);
    }
    let file = open.open(path).map_err(|_| DECODE)?;
    let m = file.metadata().map_err(|_| DECODE)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(FORMAT.into());
        }
    }
    let bytes = m.len();
    if !m.is_file() || bytes == 0 || (declared_bytes != 0 && declared_bytes != bytes) {
        return Err(FORMAT.into());
    }
    if bytes > max_bytes {
        return Err(LIMIT.into());
    }
    Ok((file, bytes))
}

/// Open a server-generated line-candidate FLAC, not a user path or a kept take.
pub(in crate::speech) fn staged_line_pcm(
    path: &Path,
    take: &Take,
    expected_frames: usize,
    expected_rate: u32,
    expected_hash: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<f32>, String> {
    let cap = crate::performance::prosody_qc::MAX_SECONDS;
    let name = path.file_name().and_then(|f| f.to_str()).ok_or(FORMAT)?;
    let candidate = name
        .strip_prefix("candidate-")
        .and_then(|n| n.strip_suffix(".flac"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    if !(candidate || name == "checked-line.flac")
        || take.source != "acting_candidate"
        || take.cut.is_some()
        || take.bytes == 0
        || take.duration > cap as f64
        || expected_frames > cap * expected_rate as usize
        || !dub_core::proc::ffmpeg().is_absolute()
        || !metadata(path)?.is_file()
    {
        return Err(FORMAT.into());
    }
    declared(take)?;
    let (mut file, bytes) = open_audio_file(path, take.bytes, MAX_BYTES as u64)?;
    if hash_open_take(&mut file, bytes, cancelled)? != expected_hash {
        return Err(DECODE.into());
    }
    let (samples, rate, quality) = flac(
        file.try_clone().map_err(|_| DECODE)?,
        bytes,
        take,
        cancelled,
        Some(expected_hash),
    )?;
    if !quality.acoustic
        || rate != expected_rate
        || samples.len() != expected_frames
        || hash_open_take(&mut file, bytes, cancelled)? != expected_hash
    {
        return Err(DECODE.into());
    }
    Ok(samples)
}

pub(in crate::speech) fn decode_kept_take_hashed(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
    max_bytes: u64,
) -> Result<(Vec<f32>, u32, String), String> {
    let source = decode_kept_take_with_native_evidence(paths, pid, take, max_bytes, &|| false)?;
    Ok((source.pcm, source.rate, source.digest))
}

#[derive(Debug)]
struct NativeQuality {
    channels: u16,
    acoustic: bool,
    exact_mono: bool,
}

pub(in crate::speech) struct ObservedSource {
    pub pcm: Vec<f32>,
    pub rate: u32,
    pub digest: String,
    /// Separate from clipping: an unclipped stereo downmix can cancel two audible signals.
    pub native_channels: u16,
    /// Checked before losing channel-specific evidence to mono averaging.
    /// For stereo FLAC the existing decoder only exposes the mix, so abstain.
    pub native_channels_admissible: bool,
    pub exact_native_mono: bool,
}

pub(in crate::speech) fn decode_kept_take_with_native_evidence(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
    max_bytes: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<ObservedSource, String> {
    still_live(cancelled)?;
    let (mut file, bytes, format) = open_take(paths, pid, take, max_bytes)?;
    let before = hash_open_take(&mut file, bytes, cancelled)?;
    // Only use sequentially: duplicate handles share a cursor, and hash_open_take rewinds.
    let (pcm, rate, quality) =
        decode(file.try_clone().map_err(|_| DECODE)?, bytes, &format, take, cancelled)?;
    if before != hash_open_take(&mut file, bytes, cancelled)? {
        return Err(DECODE.into());
    }
    Ok(ObservedSource {
        pcm,
        rate,
        digest: before,
        native_channels: quality.channels,
        native_channels_admissible: quality.acoustic,
        exact_native_mono: quality.exact_mono,
    })
}

/// Reopen and verify a take through the same bounded handle checks without decoding it again.
pub(in crate::speech) fn hash_kept_take_source(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
    max_bytes: u64,
) -> Result<String, String> {
    hash_kept_take_source_until(paths, pid, take, max_bytes, &|| false)
}

pub(in crate::speech) fn hash_kept_take_source_until(
    paths: &SpeechPaths,
    pid: &str,
    take: &Take,
    max_bytes: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    still_live(cancelled)?;
    let (mut file, bytes, _) = open_take(paths, pid, take, max_bytes)?;
    hash_open_take(&mut file, bytes, cancelled)
}

fn hash_open_take(file: &mut File, bytes: u64, cancelled: &dyn Fn() -> bool) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    file.rewind().map_err(|_| DECODE)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut seen = 0u64;
    loop {
        still_live(cancelled)?;
        crate::jobs::check_cancelled()?;
        let n = file.read(&mut buf).map_err(|_| DECODE)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        if seen > bytes {
            return Err(DECODE.into());
        }
        hash.update(&buf[..n]);
    }
    still_live(cancelled)?;
    if seen != bytes {
        return Err(DECODE.into());
    }
    file.rewind().map_err(|_| DECODE)?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(in crate::speech) fn timing_candidate(take: &Take) -> bool {
    take.source == "synth" && plain_timing_waveform(take)
}

pub(in crate::speech) fn plain_timing_waveform(take: &Take) -> bool {
    take.direction.trim().is_empty()
        && take.cut.is_none()
        && take.alignment.is_none()
        && (0.1..=30.).contains(&take.duration)
        && !take.fit_over
        && take.fit_stretch == 1.
        && take.fit_lead == 0.
        && take.native_speed == 1.
        && take.flawed.is_empty()
        && take.inserted_silence.unwrap_or_default() == 0.
        && take.inserted_silence_inner.unwrap_or_default() == 0.
}

/// Stage the exact bytes that the existing queued ASR check will hear.
pub(in crate::speech) fn stage_timing_input(paths: &SpeechPaths, pid: &str, take: &Take, dir: &Path) -> Result<(std::path::PathBuf, String), String> {
    if !timing_candidate(take) {
        return Err(FORMAT.into());
    }
    stage_exact_timing_bytes(paths, pid, take, dir)
}

pub(in crate::speech) fn stage_exact_timing_bytes(paths: &SpeechPaths, pid: &str, take: &Take, dir: &Path) -> Result<(std::path::PathBuf, String), String> {
    let (file, bytes, format) = open_take(paths, pid, take, 8 * 1024 * 1024)?;
    let mut input = Vec::with_capacity(bytes as usize);
    file.take(bytes + 1).read_to_end(&mut input).map_err(|_| DECODE)?;
    if input.len() as u64 != bytes { return Err(DECODE.into()); }
    let path = dir.join(format!("source.{format}"));
    fs::write(&path, &input).map_err(|_| DECODE)?;
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(&input).iter().map(|byte| format!("{byte:02x}")).collect();
    Ok((path, hash))
}

fn decode(
    file: File, bytes: u64, format: &str, take: &Take, cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<f32>, u32, NativeQuality), String> {
    still_live(cancelled)?;
    if format == "wav" {
        return wav(BufReader::new(file), bytes, take, cancelled);
    }
    flac(file, bytes, take, cancelled,None)
}

/// Read back an internally staged, bounded mono round-trip, before publication.
pub(in crate::speech) fn staged_mono_flac(path: &Path, take: &Take, expected:&str,cancelled: &dyn Fn() -> bool) -> Result<(Vec<f32>, u32), String> {
    let f = File::open(path).map_err(|_| DECODE)?;
    let n = f.metadata().map_err(|_| DECODE)?.len();
    if n == 0 || n > 8*1024*1024 || take.cut.is_some() || !(0.1..=30.).contains(&take.duration) { return Err(LIMIT.into()); }
    let (samples, rate, quality) = flac(f, n, take, cancelled, Some(expected))?;
    if quality.channels != 1 || !quality.acoustic { return Err(FORMAT.into()); }
    Ok((samples,rate))
}

fn wav<T: Read + Seek>(
    reader: T, bytes: u64, take: &Take, cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<f32>, u32, NativeQuality), String> {
    still_live(cancelled)?;
    let mut reader = hound::WavReader::new(reader).map_err(|_| FORMAT)?;
    let spec = reader.spec();
    let rate = spec.sample_rate;
    let channels = spec.channels;
    let total = u64::from(reader.duration());
    if !matches!(spec.bits_per_sample, 8 | 16 | 24 | 32)
        || total * u64::from(channels) * u64::from(spec.bits_per_sample / 8) > bytes
    {
        return Err(FORMAT.into());
    }
    let kept = window(take, rate, channels, total)?;
    reader.seek(kept.start).map_err(|_| DECODE)?;
    let mut out = Vec::with_capacity(kept.len());
    let scale = (1u64 << (spec.bits_per_sample - 1)) as f64;
    fn mono<T>(
        out: &mut Vec<f32>,
        mut input: impl Iterator<Item = Result<T, hound::Error>>,
        frames: usize,
        channels: u16,
        to_f64: impl Fn(T) -> f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        let mut native_channels_admissible = true;
        for i in 0..frames {
            if i % 4096 == 0 {
                still_live(cancelled)?;
            }
            let mut frame = 0.;
            for _ in 0..channels {
                let v = to_f64(input.next().ok_or(DECODE)?.map_err(|_| DECODE)?);
                if !v.is_finite() {
                    return Err(DECODE.into());
                }
                native_channels_admissible &=
                    !crate::performance::features::native_sample_clipped(v as f32);
                frame += v;
            }
            out.push((frame / f64::from(channels)) as f32);
        }
        Ok(native_channels_admissible)
    }
    let native_channels_admissible = match spec.sample_format {
        hound::SampleFormat::Float => mono(
            &mut out,
            reader.samples::<f32>(),
            kept.len(),
            channels,
            f64::from,
            cancelled,
        )?,
        hound::SampleFormat::Int => mono(
            &mut out,
            reader.samples::<i32>(),
            kept.len(),
            channels,
            |x| f64::from(x) / scale,
            cancelled,
        )?,
    };
    still_live(cancelled)?;
    Ok((out, rate, NativeQuality {
        channels,
        acoustic: native_channels_admissible,
        exact_mono: channels == 1 && (spec.bits_per_sample <= 24 || spec.sample_format == hound::SampleFormat::Float) && take.cut.is_none(),
    }))
}

// Preserve the same byte cap and exact-length check while allowing an editor
// request to stop across bounded reads. A single kernel I/O call is synchronous.
fn copy_until(
    input: impl Read, mut output: impl Write, cap: u64, cancelled: &dyn Fn() -> bool,mut digest:Option<&mut sha2::Sha256>,
) -> Result<u64, String> {
    use sha2::Digest;
    let mut input = input.take(cap);
    let mut buf = [0u8; 65536];
    let mut copied = 0;
    loop {
        still_live(cancelled)?;
        let n = match input.read(&mut buf) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(DECODE.into()),
        };
        if n == 0 {
            return Ok(copied);
        }
        output.write_all(&buf[..n]).map_err(|_| DECODE)?;
        if let Some(h)=digest.as_deref_mut(){h.update(&buf[..n]);}
        copied += n as u64;
    }
}

pub(in crate::speech) fn flac_streaminfo(input: impl Read) -> Result<(u32, u16, u64), String> {
    let (rate, channels, _, total) = flac_streaminfo_exact(input)?;
    Ok((rate, channels, total))
}

fn flac_streaminfo_exact(mut input: impl Read) -> Result<(u32, u16, u64, u64), String> {
    let mut header = [0u8; 42];
    input.read_exact(&mut header).map_err(|_| FORMAT)?;
    // First FLAC metadata block must be STREAMINFO (type 0, 34 bytes).
    if &header[..4] != b"fLaC" || header[4] & 0x7f != 0 || header[5..8] != [0, 0, 34] {
        return Err(FORMAT.into());
    }
    let info = u64::from_be_bytes(header[18..26].try_into().map_err(|_| FORMAT)?);
    let rate = (info >> 44) as u32;
    let channels = (((info >> 41) & 7) + 1) as u16;
    let bits = ((info >> 36) & 31) + 1;
    let total = info & ((1u64 << 36) - 1);
    Ok((rate, channels, bits, total))
}

fn flac(
    mut file: File, bytes: u64, take: &Take, cancelled: &dyn Fn() -> bool,expected:Option<&str>,
) -> Result<(Vec<f32>, u32, NativeQuality), String> {
    use sha2::Digest;
    let (rate, channels, bits, total) = flac_streaminfo_exact(&mut file)?;
    let kept = window(take, rate, channels, total)?;
    let work = tempfile::tempdir().map_err(|_| DECODE)?;
    let input = work.path().join("input.flac");
    let output = work.path().join("out.f32");
    // Isolate the external decoder from replacement/path races. Copy at most the
    // admitted compressed byte count, never decode a whole take to an intermediate WAV.
    file.seek(SeekFrom::Start(0)).map_err(|_| DECODE)?;
    let mut snapshot = File::create_new(&input).map_err(|_| DECODE)?;
    let mut digest=expected.map(|_|sha2::Sha256::new());
    if copy_until(file, &mut snapshot, bytes + 1, cancelled,digest.as_mut())? != bytes
        || expected.zip(digest).is_some_and(|(expected,actual)|actual.finalize().iter()
            .map(|b|format!("{b:02x}")).collect::<String>()!=expected) {
        return Err(FORMAT.into());
    }
    drop(snapshot);
    let seeks = format!("{:.9}", f64::from(kept.start) / f64::from(rate));
    let duration = format!("{:.9}", kept.len() as f64 / f64::from(rate));
    let want = (kept.len() * 4) as u64;
    let mut command = dub_core::proc::host_command(dub_core::proc::ffmpeg());
    command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file",
            "-f",
            "flac",
            "-ss",
            &seeks,
            "-i",
        ])
        .arg(&input)
        .args([
            "-t",
            &duration,
            "-map",
            "0:a:0",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            "-fs",
            &(want + 4096).to_string(),
        ]);
    if channels == 2 {
        command.args(["-af", "pan=mono|c0=0.5*c0+0.5*c1"]);
    }
    still_live(cancelled)?;
    let mut child = dub_core::proc::dies_with_parent(&mut command)
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DECODE)?;
    let _guard = dub_core::proc::track(child.id());
    wait_decoder(&mut child, Instant::now() + Duration::from_secs(20), cancelled)?;
    let mut raw = Vec::with_capacity(want as usize);
    if copy_until(File::open(output).map_err(|_| DECODE)?, &mut raw, want + 1, cancelled,None)? != want {
        return Err(DECODE.into());
    }
    let mut result = Vec::with_capacity(kept.len());
    let mut native_channels_admissible = channels == 1;
    for (i, frame) in raw.chunks_exact(4).enumerate() {
        if i % 4096 == 0 {
            still_live(cancelled)?;
        }
        let value = f32::from_le_bytes(frame.try_into().map_err(|_| DECODE)?);
        if !value.is_finite() {
            return Err(DECODE.into());
        }
        native_channels_admissible &= !crate::performance::features::native_sample_clipped(value);
        result.push(value);
    }
    still_live(cancelled)?;
    Ok((result, rate, NativeQuality {
        channels,
        acoustic: native_channels_admissible,
        exact_mono: channels == 1 && bits <= 24 && take.cut.is_none(),
    }))
}

fn wait_decoder(child: &mut Child, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let failure = loop {
        if let Err(error) = still_live(cancelled) {
            break error;
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return still_live(cancelled),
            Ok(Some(_)) => return Err(DECODE.into()), // Already reaped by try_wait.
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => break DECODE.into(),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor};
    fn fixture() -> (tempfile::TempDir, SpeechPaths) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = SpeechPaths {
            repo_root: tmp.path().into(),
            workspace: tmp.path().join("ws"),
            voices_dir: tmp.path().join("voices"),
            models_root: tmp.path().join("models"),
        };
        fs::create_dir_all(jobs::takes_dir(&paths, "a03raw")).unwrap();
        (tmp, paths)
    }
    fn signal(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                if i % 30 < 10 {
                    0.
                } else {
                    ((i % 73) as f32 - 36.) / 128.
                }
            })
            .collect()
    }

    #[test]
    fn rhythm_asr_snapshot_and_checked_playback_match_exact_bytes_not_duration() {
        let (_tmp, paths) = fixture();
        let name = "neutral.wav";
        let file = jobs::takes_dir(&paths, "a03raw").join(name);
        crate::audio::wavio::write_mono_f32(&file, &signal(24_000), 24_000).unwrap();
        let take = Take { file: name.into(), source: "synth".into(), duration: 1.,
            fit_stretch: 1., native_speed: 1., ..Default::default() };
        let scratch = tempfile::tempdir().unwrap();
        let (snapshot, original_hash) = stage_timing_input(&paths, "a03raw", &take, scratch.path()).unwrap();
        let reference = fs::read(&snapshot).unwrap();
        assert_eq!(reference, fs::read(&file).unwrap());
        assert_eq!(decode_kept_take_hashed(&paths, "a03raw", &take, 8 * 1024 * 1024).unwrap().2, original_hash);
        crate::audio::wavio::write_mono_f32(&file, &vec![0.25; 24_000], 24_000).unwrap();
        assert_ne!(decode_kept_take_hashed(&paths, "a03raw", &take, 8 * 1024 * 1024).unwrap().2, original_hash);
        assert_eq!(fs::read(snapshot).unwrap(), reference);
    }

    #[test]
    fn evidence_reads_native_cut_and_hashes_original_open_file() {
        use sha2::{Digest, Sha256};
        let (_tmp, paths) = fixture();
        let file = "trace.wav";
        let src = jobs::takes_dir(&paths, "a03raw").join(file);
        let pcm = signal(24000);
        crate::audio::wavio::write_mono_f32(&src, &pcm, 24000).unwrap();
        let bytes = fs::read(&src).unwrap();
        let expected = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let mut take = Take {
            file: file.into(),
            duration: 1.,
            cut: Some([49. / 24000., 175. / 24000.]),
            bytes: bytes.len() as u64,
            ..Take::default()
        };
        let (kept, sr, hash) =
            decode_kept_take_hashed(&paths, "a03raw", &take, take.bytes).unwrap();
        assert_eq!(
            (kept, sr, hash),
            (pcm[49..175].to_vec(), 24000, expected.clone())
        );
        assert_eq!(
            decode_kept_take_hashed(&paths, "a03raw", &take, take.bytes - 1).unwrap_err(),
            LIMIT
        );
        take.bytes += 1;
        assert!(decode_kept_take_hashed(&paths, "a03raw", &take, take.bytes).is_err());
        take.bytes -= 1;
        crate::audio::wavio::write_mono_f32(&src, &vec![0.; 24000], 24000).unwrap();
        assert_ne!(
            decode_kept_take_hashed(&paths, "a03raw", &take, take.bytes)
                .unwrap()
                .2,
            expected
        );
    }

    #[test]
    fn target_quiet_cannot_use_destructive_stereo_interference_as_silence() {
        let (_tmp,paths)=fixture();
        let file="antiphase.wav";
        let path=jobs::takes_dir(&paths,"a03raw").join(file);
        let mut writer=hound::WavWriter::create(&path,hound::WavSpec{channels:2,sample_rate:24000,bits_per_sample:16,sample_format:hound::SampleFormat::Int}).unwrap();
        for _ in 0..24000 { writer.write_sample(12000i16).unwrap(); writer.write_sample(-12000i16).unwrap(); }
        writer.finalize().unwrap();
        let take=Take{file:file.into(),duration:1.,..Default::default()};
        let src=decode_kept_take_with_native_evidence(&paths,"a03raw",&take,8*1024*1024,&||false).unwrap();
        assert!(src.pcm.iter().all(|&v| v==0.));
        assert!(src.native_channels_admissible);
        assert_eq!(src.native_channels,2);
    }

    #[test]
    fn acting_raw_take_keeps_exact_wav_silence_amplitude_and_boundaries() {
        let (_tmp, paths) = fixture();
        let rate = 24000;
        let file = "raw.wav";
        let src = jobs::takes_dir(&paths, "a03raw").join(file);
        let samples = signal(rate as usize);
        crate::audio::wavio::write_mono_f32(&src, &samples, rate).unwrap();
        let take = Take {
            file: file.into(),
            duration: 1.,
            cut: Some([49. / 24000., 175. / 24000.]),
            ..Default::default()
        };
        assert_eq!(
            decode_kept_take(&paths, "a03raw", &take).unwrap(),
            (samples[49..175].to_vec(), rate)
        );
        // Refuse metadata claiming more than what the source can contain, even
        // if the requested cut itself could have been decoded.
        assert!(decode_kept_take(
            &paths,
            "a03raw",
            &Take {
                duration: 2.,
                ..take.clone()
            }
        )
        .is_err());
        assert!(decode_kept_take(
            &paths,
            "a03raw",
            &Take {
                cut: Some([0., 1.01]),
                ..take
            }
        )
        .is_err());
    }

    struct Counted<'a> {
        cursor: Cursor<Vec<u8>>,
        reads: &'a Cell<usize>,
    }
    impl Read for Counted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.cursor.read(buf)?;
            self.reads.set(self.reads.get() + n);
            Ok(n)
        }
    }
    impl Seek for Counted<'_> {
        fn seek(&mut self, s: SeekFrom) -> std::io::Result<u64> {
            self.cursor.seek(s)
        }
    }
    #[test]
    fn acting_raw_take_wav_reads_header_and_kept_frames_not_whole_source() {
        let mut cursor = Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(
            &mut cursor,
            hound::WavSpec {
                channels: 1,
                sample_rate: 24000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..240000 {
            w.write_sample(1234i16).unwrap();
        }
        w.finalize().unwrap();
        cursor.set_position(0);
        let bytes = cursor.get_ref().len() as u64;
        let count = Cell::new(0);
        let (samples, _, _) = wav(
            Counted {
                cursor,
                reads: &count,
            },
            bytes,
            &Take {
                duration: 10.,
                cut: Some([8., 8.001]),
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
        assert_eq!(samples, vec![1234. / 32768.; 24]);
        assert!(count.get() < 256);
    }

    #[test]
    fn editor_cancel_interrupts_bounded_hash_and_wav_processing() {
        let (_tmp, paths) = fixture();
        let name = "cancel.wav";
        let path = jobs::takes_dir(&paths, "a03raw").join(name);
        crate::audio::wavio::write_mono_f32(&path, &signal(24_000), 24_000).unwrap();
        let snapshot = fs::read(&path).unwrap();
        let bytes = snapshot.len() as u64;
        let take = Take { file: name.into(), duration: 1., bytes, ..Default::default() };
        let polls = Cell::new(0);
        let cancel_on_third_poll = || {
            polls.set(polls.get() + 1);
            polls.get() >= 3
        };
        assert_eq!(
            hash_kept_take_source_until(&paths, "a03raw", &take, bytes, &cancel_on_third_poll).unwrap_err(),
            crate::jobs::CANCELLED
        );
        assert_eq!(polls.get(), 3);

        polls.set(0);
        let read = Cell::new(0);
        assert_eq!(
            wav(Counted { cursor: Cursor::new(snapshot.clone()), reads: &read },
                bytes, &take, &cancel_on_third_poll).unwrap_err(),
            crate::jobs::CANCELLED
        );
        assert!(read.get() > 4096 && (read.get() as u64) < bytes);
        assert_eq!(fs::read(path).unwrap(), snapshot);
    }

    #[test]
    fn editor_cancel_reaps_the_owned_decoder_child() {
        // Use this exact test binary as a stalled decoder stand-in. There is
        // no FFmpeg, model, shell, machine-global state or external target.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "speech::acting::raw_take::tests::decoder_stall_child"])
            .env("SPEECH_RAW_TAKE_STALL_FIXTURE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let polls = Cell::new(0);
        let stop = || {
            polls.set(polls.get() + 1);
            polls.get() >= 3
        };
        let outcome = wait_decoder(&mut child, Instant::now() + Duration::from_secs(2), &stop);
        assert_eq!(outcome.unwrap_err(), crate::jobs::CANCELLED);
        assert_eq!(polls.get(), 3); // Polled a running child before cancelling.
        assert!(child.try_wait().unwrap().is_some_and(|status| !status.success()));
    }

    #[test]
    #[ignore = "owned decoder child fixture"]
    fn decoder_stall_child() {
        if std::env::var_os("SPEECH_RAW_TAKE_STALL_FIXTURE").is_some() {
            std::thread::sleep(Duration::from_secs(3));
        }
    }

    #[test]
    fn acting_raw_take_refuses_limits_paths_and_malformed_source() {
        let (_tmp, paths) = fixture();
        let base = Take {
            file: "raw.wav".into(),
            duration: 1.,
            ..Default::default()
        };
        assert_eq!(
            decode_kept_take(
                &paths,
                "a03raw",
                &Take {
                    duration: 600.1,
                    ..base.clone()
                }
            )
            .unwrap_err(),
            LIMIT
        );
        assert_eq!(
            decode_kept_take(
                &paths,
                "a03raw",
                &Take {
                    duration: 200.,
                    cut: Some([0., 130.]),
                    ..base.clone()
                }
            )
            .unwrap_err(),
            LIMIT
        );
        assert_eq!(
            decode_kept_take(
                &paths,
                "a03raw",
                &Take {
                    file: "../raw.wav".into(),
                    ..base.clone()
                }
            )
            .unwrap_err(),
            FORMAT
        );
        assert_eq!(
            decode_kept_take(&paths, "../a03raw", &base).unwrap_err(),
            FORMAT
        );
        let file = File::create(jobs::takes_dir(&paths, "a03raw").join("raw.wav")).unwrap();
        file.set_len(MAX_BYTES as u64 + 1).unwrap();
        drop(file); // The decoder denies concurrent writing on Windows.
        assert_eq!(
            decode_kept_take(&paths, "a03raw", &base).unwrap_err(),
            LIMIT
        );
    }

    #[test]
    fn acting_raw_take_flac_seeks_native_samples_and_stops_at_end() {
        let (_tmp, paths) = fixture();
        let sr = jobs::SR;
        let src = jobs::takes_dir(&paths, "a03raw").join("raw.flac");
        let samples = signal(sr as usize * 5);
        jobs::write_flac(&samples, &src).unwrap();
        // Beyond one FLAC block, and on a non-millisecond-aligned boundary.
        let (from, to) = (73685usize, 75398usize);
        let take = Take {
            file: "raw.flac".into(),
            duration: 5.,
            cut: Some([from as f64 / f64::from(sr), to as f64 / f64::from(sr)]),
            ..Default::default()
        };
        let (out, rate) = decode_kept_take(&paths, "a03raw", &take).unwrap();
        assert_eq!(rate, sr);
        assert_eq!(out, samples[from..to]);
    }
}
