//! Strict opt-in input for the controlled comparison. Ordinary books never call this code.
use super::{sha256, Mode, WIRE_VERSION};
use speech_setup::drama_windows::{Build, AUDITED};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub(crate) struct Dll {
    pub(crate) path: PathBuf,
    pub(crate) sha: &'static str,
    pub(crate) tag: String,
    _read_lease: File,
}

pub(crate) struct Assets {
    pub(crate) dll: Dll,
    pub(crate) mode: Mode,
    pub(crate) voice: String,
    pub(crate) voice_revision: String,
    pub(crate) params: crate::engines::tts_host::Params,
    pub(crate) wav: PathBuf,
    pub(crate) transcript: String,
    pub(crate) audio_sha: String,
    pub(crate) text_sha: String,
    // A detached but still-running native call retains this whole allocation.
    _reference_handle: File,
    _job_dir: tempfile::TempDir,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizeMatch {
    Unknown,
    Unique(Build),
    Ambiguous,
}

fn by_size(builds: &[Build], size: u64) -> SizeMatch {
    let mut matching = builds.iter().filter(|b| b.bytes == size);
    match (matching.next(), matching.next()) {
        (None, _) => SizeMatch::Unknown,
        (Some(&only), None) => SizeMatch::Unique(only),
        _ => SizeMatch::Ambiguous,
    }
}

fn by_bytes(builds: &[Build], size: u64, sha: &str) -> Option<Build> {
    builds
        .iter()
        .copied()
        .find(|b| b.bytes == size && b.sha256 == sha)
}

fn projection(
    builds: &[Build],
    size: u64,
    cached: impl FnOnce() -> Option<Build>,
) -> Option<Build> {
    match by_size(builds, size) {
        SizeMatch::Unknown => None,
        SizeMatch::Unique(build) => Some(build),
        SizeMatch::Ambiguous => by_bytes(builds, size, cached()?.sha256),
    }
}

// A fast projection, never used as evidence for loading. An exact check of
// an ambiguous-size DLL may seed it. A replaced file has a different revision.
static VERIFIED_REVISIONS: std::sync::Mutex<std::collections::VecDeque<(String, Build)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

fn remember(revision: &str, build: Build) {
    if let Ok(mut cache) = VERIFIED_REVISIONS.lock() {
        cache.retain(|(r, _)| r != revision);
        cache.push_front((revision.to_owned(), build));
        cache.truncate(8);
    }
}

fn opened(path: &Path) -> Result<File, String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // No sharing of write/delete: bytes verified via this handle cannot be replaced
        // at the final filename before or while the native loader uses it.
        opts.share_mode(1).custom_flags(0x0020_0000);
    }
    let f = opts.open(path).map_err(|_| t!("drama-ipa-runtime"))?;
    let meta = f.metadata().map_err(|_| t!("drama-ipa-runtime"))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(t!("drama-ipa-runtime"));
        }
    }
    if !meta.is_file() {
        return Err(t!("drama-ipa-runtime"));
    }
    Ok(f)
}

fn digest(f: &mut File) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut buf = [0u8; 64 * 1024];
    let mut state = Sha256::new();
    loop {
        crate::jobs::check_cancelled()?;
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(super::hex(&state.finalize()));
        }
        state.update(&buf[..n]);
    }
}

#[cfg(windows)]
fn revision(f: &File) -> Option<String> {
    speech_setup::windows_file_revision(f).map(sha256)
}
#[cfg(not(windows))]
fn revision(_: &File) -> Option<String> {
    None
}

fn tag(revision: &str, build: Build, mode: Mode) -> String {
    let wire = if mode == Mode::MandarinPinyin { "zh-pinyin/1" } else { WIRE_VERSION };
    format!("drama3:{wire}:{}:{revision}", build.sha256)
}

/// Key projection only, never a claim that the binary was verified. No reads of
/// binary contents on project open/list; compare the same native file identity
/// used for the actual checked render. Unknown identities fail closed in trials.
pub(crate) fn projected_model(root: &Path, mode: Mode) -> Option<String> {
    projected_audited(root, mode, AUDITED)
}

fn projected_audited(root: &Path, mode: Mode, builds: &[Build]) -> Option<String> {
    let file = opened(&crate::engines::models::drama_dll(root)).ok()?;
    let size = file.metadata().ok()?.len();
    let revision = revision(&file)?;
    let build = projection(builds, size, || {
        VERIFIED_REVISIONS
            .lock()
            .ok()?
            .iter()
            .find_map(|(r, b)| (r == &revision).then_some(*b))
    })?;
    mode.allows_build(build).then(|| tag(&revision, build, mode))
}

/// Only an explicitly requested audition may prime an ambiguous inventory projection.
/// Ordinary project reads and writer-lock currentness checks never hash a DLL here.
pub(in crate::speech) fn resolve_for_audition(root: &Path) -> Result<(), String> {
    // Most releases have no length collision; avoid even opening the file then.
    if !cfg!(windows)
        || !AUDITED
            .iter()
            .any(|b| by_size(AUDITED, b.bytes) == SizeMatch::Ambiguous)
    {
        return Ok(());
    }
    let file = opened(&crate::engines::models::drama_dll(root))?;
    let size = file.metadata().map_err(|_| t!("drama-ipa-runtime"))?.len();
    if by_size(AUDITED, size) == SizeMatch::Ambiguous && projected_model(root, Mode::Ipa).is_none()
    {
        Dll::verify(root, Mode::Ipa)?;
    }
    Ok(())
}

impl Dll {
    pub(crate) fn verify(root: &Path, mode: Mode) -> Result<Self, String> {
        Self::verify_audited(root, mode, AUDITED)
    }

    fn verify_audited(root: &Path, mode: Mode, builds: &[Build]) -> Result<Self, String> {
        if !cfg!(windows) {
            return Err(t!("drama-ipa-runtime"));
        }
        let candidate = crate::engines::models::drama_dll(root);
        // Resolve junctions in parent directories once (model roots may be shared).
        // Do not follow an unverified reparse point at the DLL basename.
        let path =
            std::fs::canonicalize(candidate.parent().ok_or_else(|| t!("drama-ipa-runtime"))?)
                .map_err(|_| t!("drama-ipa-runtime"))?
                .join(
                    candidate
                        .file_name()
                        .ok_or_else(|| t!("drama-ipa-runtime"))?,
                );
        let mut handle = opened(&path)?;
        let size = handle
            .metadata()
            .map_err(|_| t!("drama-ipa-runtime"))?
            .len();
        let hint = by_size(builds, size);
        if hint == SizeMatch::Unknown {
            return Err(t!("drama-ipa-runtime"));
        }
        if !builds
            .iter()
            .any(|b| b.bytes == size && mode.allows_build(*b))
        {
            return Err(t!("drama-ipa-unavailable"));
        }
        let build =
            by_bytes(builds, size, &digest(&mut handle)?).ok_or_else(|| t!("drama-ipa-runtime"))?;
        if !mode.allows_build(build) {
            return Err(t!("drama-ipa-unavailable"));
        }
        let revision = revision(&handle).ok_or_else(|| t!("drama-ipa-runtime"))?;
        if hint == SizeMatch::Ambiguous {
            remember(&revision, build);
        }
        Ok(Self {
            path,
            sha: build.sha256,
            tag: tag(&revision, build, mode),
            _read_lease: handle,
        })
    }
}

impl Assets {
    pub(crate) fn prepare(
        paths: &super::super::jobs::SpeechPaths,
        mode: Mode,
        voice: &str,
        limit: f64,
        params: &crate::engines::tts_host::Params,
    ) -> Result<Self, String> {
        let dll = Dll::verify(&paths.models_root, mode)?;
        crate::voices::require_visible_voice(&paths.voices_dir, voice)?;
        if crate::voices::read_transcript(&paths.voices_dir, voice)
            .is_none_or(|t| t.trim().is_empty())
        {
            return Err(t!("drama-ipa-ref"));
        }
        let voice_revision = crate::speech::voice_tag(&paths.voices_dir, Some(voice));
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (wav, transcript) =
            crate::voices::fixed_reference(&paths.voices_dir, voice, limit, tmp.path())?;
        if voice_revision != crate::speech::voice_tag(&paths.voices_dir, Some(voice)) {
            return Err(t!("speech-fragment-edited"));
        }
        let mut handle = opened(&wav).map_err(|_| t!("drama-ipa-ref"))?;
        Ok(Self {
            dll,
            mode,
            voice: voice.into(),
            voice_revision,
            params: params.clone(),
            audio_sha: digest(&mut handle)?,
            text_sha: sha256(&transcript),
            wav,
            transcript,
            _reference_handle: handle,
            _job_dir: tmp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DLL_EXPERIMENT, DLL_STABLE};
    use super::*;
    #[test]
    fn version_inventory_is_not_permission_to_load() {
        assert_eq!(by_size(AUDITED, 0), SizeMatch::Unknown);
        assert!(by_bytes(AUDITED, 41_653_760, DLL_EXPERIMENT).is_some());
        assert!(Mode::Plain.allows(DLL_STABLE));
        assert!(Mode::MandarinPinyin.allows(DLL_EXPERIMENT));
        assert!(!Mode::MandarinPinyin.allows(DLL_STABLE));
        let public = speech_setup::drama_windows::DOWNLOAD;
        assert!(Mode::MandarinPinyin.allows(public.sha256));
        assert_eq!(
            by_bytes(AUDITED, public.size, public.sha256),
            Some(speech_setup::drama_windows::DOT_032_1)
        );
        assert!(by_bytes(AUDITED, public.size, DLL_EXPERIMENT).is_none());
        assert!(by_bytes(AUDITED, public.size, &sha256(b"unverified")).is_none());
        assert!(!Mode::MandarinPinyin.allows(&sha256(b"unverified")));
        assert_eq!(Mode::MandarinPinyin.option(), Some(false));
        assert!(serde_json::from_str::<Mode>("\"mandarin_pinyin\"").is_err());
        assert!(!Mode::Ipa.allows(DLL_STABLE));
        assert!(!Mode::Compat.allows(DLL_STABLE));
        assert!(!Mode::Plain.allows(&sha256(b"unknown")));
    }

    #[test]
    fn equal_lengths_require_an_exact_size_and_digest_and_keep_modes_distinct() {
        use speech_setup::drama_windows::{AUDITED_LOCAL, DOT_1};
        let plain = Build { bytes: 17, ..DOT_1 };
        let ipa = Build {
            bytes: 17,
            ..AUDITED_LOCAL
        };
        for catalog in [[plain, ipa], [ipa, plain]] {
            assert_eq!(by_size(&catalog, 17), SizeMatch::Ambiguous);
            assert_eq!(projection(&catalog, 17, || None), None);
            assert_eq!(projection(&catalog, 17, || Some(plain)), Some(plain));
            assert_eq!(projection(&catalog, 17, || Some(ipa)), Some(ipa));
            assert_eq!(by_bytes(&catalog, 17, plain.sha256), Some(plain));
            assert_eq!(by_bytes(&catalog, 17, ipa.sha256), Some(ipa));
            assert!(by_bytes(&catalog, 18, ipa.sha256).is_none());
            assert!(by_bytes(&catalog, 17, "unknown").is_none());
            assert!(!Mode::Ipa.allows_build(plain) && Mode::Ipa.allows_build(ipa));
        }
    }

    #[cfg(windows)]
    #[test]
    fn ambiguous_file_is_not_identified_before_a_check_and_replacement_invalidates_the_hint() {
        let make = |bytes: &[u8], phoneme_trials| Build {
            bytes: bytes.len() as u64,
            sha256: Box::leak(sha256(bytes).into_boxed_str()),
            phoneme_trials,
        };
        let builds = [make(b"old", false), make(b"new", true)];
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = crate::engines::models::drama_dll(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"old").unwrap();
        assert!(projected_audited(root, Mode::Plain, &builds).is_none());
        assert!(Dll::verify_audited(root, Mode::Ipa, &builds).is_err());
        let plain = Dll::verify_audited(root, Mode::Plain, &builds).unwrap();
        assert_eq!(plain.sha, builds[0].sha256);
        assert_eq!(
            projected_audited(root, Mode::Plain, &builds).as_ref(),
            Some(&plain.tag)
        );
        assert!(projected_audited(root, Mode::Ipa, &builds).is_none());
        drop(plain);
        // The old file still exists under a different name, so its file ID cannot be reused.
        std::fs::rename(&path, root.join("old-runtime")).unwrap();
        std::fs::write(&path, b"new").unwrap();
        assert!(projected_audited(root, Mode::Ipa, &builds).is_none());
        let ipa = Dll::verify_audited(root, Mode::Ipa, &builds).unwrap();
        assert_eq!(ipa.sha, builds[1].sha256);
        assert_eq!(
            projected_audited(root, Mode::Ipa, &builds).as_ref(),
            Some(&ipa.tag)
        );
    }
    #[cfg(windows)]
    #[test]
    fn same_size_unverified_dll_fails_without_touching_voice_data() {
        let root = tempfile::tempdir().unwrap();
        let path = crate::engines::models::drama_dll(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(32_099_328)
            .unwrap();
        assert!(Dll::verify(root.path(), Mode::Plain).is_err());
        assert!(Dll::verify(root.path(), Mode::Ipa).is_err());
        assert!(!root.path().join("voices").exists());
    }
}
