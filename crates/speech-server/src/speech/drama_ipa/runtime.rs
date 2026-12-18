//! Strict opt-in input for the controlled comparison. Ordinary books never call this code.
use super::{sha256, Mode, DLL_EXPERIMENT, DLL_STABLE, WIRE_VERSION};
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

fn expected(size: u64) -> Option<&'static str> {
    match size {
        32_099_328 => Some(DLL_STABLE),
        41_653_760 => Some(DLL_EXPERIMENT),
        _ => None,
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
fn tag(f: &File, sha: &str) -> Option<String> {
    Some(format!(
        "drama3:{WIRE_VERSION}:{sha}:{}",
        sha256(speech_setup::windows_file_revision(f)?)
    ))
}
#[cfg(not(windows))]
fn tag(_: &File, _: &str) -> Option<String> {
    None
}

/// Key projection only, never a claim that the binary was verified. No reads of
/// binary contents on project open/list; compare the same native file identity
/// used for the actual checked render. Unknown identities fail closed in trials.
pub(crate) fn projected_model(root: &Path) -> Option<String> {
    let file = opened(&crate::engines::models::drama_dll(root)).ok()?;
    tag(&file, expected(file.metadata().ok()?.len())?)
}

impl Dll {
    pub(crate) fn verify(root: &Path, mode: Mode) -> Result<Self, String> {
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
        let sha = expected(
            handle
                .metadata()
                .map_err(|_| t!("drama-ipa-runtime"))?
                .len(),
        )
        .ok_or_else(|| t!("drama-ipa-runtime"))?;
        if !mode.allows(sha) {
            return Err(t!("drama-ipa-unavailable"));
        }
        if digest(&mut handle)? != sha {
            return Err(t!("drama-ipa-runtime"));
        }
        let tag = tag(&handle, sha).ok_or_else(|| t!("drama-ipa-runtime"))?;
        Ok(Self {
            path,
            sha,
            tag,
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
    use super::*;
    #[test]
    fn version_inventory_is_not_permission_to_load() {
        assert_eq!(expected(0), None);
        assert_eq!(expected(41_653_760), Some(DLL_EXPERIMENT));
        assert!(Mode::Plain.allows(DLL_STABLE));
        assert!(!Mode::Ipa.allows(DLL_STABLE));
        assert!(!Mode::Compat.allows(DLL_STABLE));
        assert!(!Mode::Plain.allows(&sha256(b"unknown")));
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
