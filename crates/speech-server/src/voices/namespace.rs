//! Raw voice writer namespace. Reader visibility is deliberately not an occupancy test.
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use crate::speech::archive_import::{lock_voice_namespace, voice_slot, NamespaceGuard};

const SIDECARS: &[&str] = &[
    "wav",
    "mp3",
    "flac",
    "m4a",
    "ogg",
    "jpg",
    "png",
    "webp",
    "txt",
    "lab",
    "json",
    "words.json",
    "wav.txt",
    "mp3.txt",
    "flac.txt",
    "m4a.txt",
    "ogg.txt",
];

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    if super::library::check_name(name)? != name
        || name.ends_with('.')
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(t!("voices-bad-name"));
    }
    let first = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        first.as_str(),
        "AUX" | "CON" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].into_iter().any(|prefix| {
        first.strip_prefix(prefix).is_some_and(|n| {
            n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
        })
    }) {
        return Err(t!("voices-bad-name"));
    }
    Ok(())
}

// A filename can be a card/transcript for one name and legacy timings/transcript
// for another. Writers and allocation must honor both logical slots.
fn file_slots(leaf: &str) -> impl Iterator<Item = String> + '_ {
    let leaf = leaf.trim_end_matches(['.', ' ']);
    SIDECARS.iter().filter_map(move |ext| {
        let prefix = leaf.len().checked_sub(ext.len() + 1)?;
        (leaf.as_bytes().get(prefix) == Some(&b'.')
            && leaf.get(prefix + 1..)?.eq_ignore_ascii_case(ext))
        .then(|| voice_slot(&leaf[..prefix]))
    })
}

pub(crate) fn voice_alias_slots(name: &str) -> HashSet<String> {
    SIDECARS
        .iter()
        .flat_map(|ext| file_slots(&format!("{name}.{ext}")).collect::<Vec<_>>())
        .collect()
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            let special = {
                use std::os::windows::fs::MetadataExt;
                meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
            };
            #[cfg(not(windows))]
            let special = false;
            if meta.file_type().is_symlink() || special {
                return Err(format!(
                    "voice storage refuses a linked path: {}",
                    path.display()
                ));
            }
            Ok(Some(meta))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

pub(super) fn check_directory(path: &Path) -> Result<bool, String> {
    match metadata(path)? {
        Some(meta) if !meta.is_dir() => Err(format!("{} is not a directory", path.display())),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

pub(super) fn regular_file(path: &Path) -> Result<bool, String> {
    match metadata(path)? {
        Some(meta) if !meta.is_file() => Err(format!("{} is not a regular file", path.display())),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

/// The caller must hold this library's NamespaceGuard while consulting raw occupancy
/// for allocation. We count sidecars, links and directories, not only readable audio.
pub(crate) fn raw_occupied_slots(dir: &Path) -> Result<HashSet<String>, String> {
    Ok(raw_entries(dir)?
        .into_iter()
        .flat_map(|entry| entry.slots)
        .collect())
}

pub(super) struct RawEntry {
    pub(super) path: PathBuf,
    pub(super) slots: HashSet<String>,
}

pub(super) fn raw_entries(dir: &Path) -> Result<Vec<RawEntry>, String> {
    let mut entries = Vec::new();
    for folder in [dir.to_path_buf(), dir.join(".originals")] {
        if !check_directory(&folder)? {
            continue;
        }
        for item in fs::read_dir(&folder).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            let leaf = item.file_name();
            if let Some(leaf) = leaf.to_str() {
                let slots: HashSet<_> = file_slots(leaf).collect();
                if !slots.is_empty() {
                    entries.push(RawEntry {
                        path: item.path(),
                        slots,
                    });
                }
            }
        }
    }
    entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

pub(super) fn leaf_slots(leaf: &str) -> HashSet<String> {
    file_slots(leaf).collect()
}

pub(crate) fn slots_overlap(occupied: &HashSet<String>, name: &str) -> bool {
    voice_alias_slots(name)
        .iter()
        .any(|slot| occupied.contains(slot))
}

pub(super) struct Writer<'a> {
    dir: &'a Path,
    namespace: NamespaceGuard,
}

impl<'a> Writer<'a> {
    pub(super) fn lock(dir: &'a Path) -> Result<Self, String> {
        check_directory(dir)?;
        let namespace = lock_voice_namespace(dir).map_err(|e| e.to_string())?;
        Ok(Self { dir, namespace })
    }

    fn claimed(&self, name: &str) -> Result<bool, String> {
        let slots = voice_alias_slots(name);
        let slots: Vec<_> = slots.iter().map(String::as_str).collect();
        self.namespace
            .any_voice_claimed(&slots)
            .map_err(|e| e.to_string())
    }

    pub(super) fn require(&self, name: &str) -> Result<(), String> {
        validate_name(name)?;
        if self.claimed(name)? {
            return Err(
                "voice is temporarily reserved by a project import; retry after it finishes".into(),
            );
        }
        Ok(())
    }

    pub(super) fn free_name(&self, base: &str) -> Result<String, String> {
        let base = if base.is_empty() { "Voice" } else { base };
        validate_name(base)?;
        let occupied = raw_occupied_slots(self.dir)?;
        for i in 1..=100_000 {
            let name = if i == 1 {
                base.to_string()
            } else {
                format!("{base} {i}")
            };
            if !slots_overlap(&occupied, &name) && !self.claimed(&name)? {
                return Ok(name);
            }
        }
        Err("no unreserved voice name is available".into())
    }

    pub(super) fn require_unused(&self, name: &str) -> Result<(), String> {
        self.require(name)?;
        if slots_overlap(&raw_occupied_slots(self.dir)?, name) {
            return Err(format!(
                "a voice file or sidecar named {name} already exists"
            ));
        }
        Ok(())
    }

    pub(super) fn require_file(&self, leaf: &str) -> Result<PathBuf, String> {
        let path = self.checked_path(leaf)?;
        let slots: Vec<_> = file_slots(leaf.strip_prefix(".originals/").unwrap_or(leaf)).collect();
        let slots: Vec<_> = slots.iter().map(String::as_str).collect();
        if self
            .namespace
            .any_voice_claimed(&slots)
            .map_err(|e| e.to_string())?
        {
            return Err(
                "voice is temporarily reserved by a project import; retry after it finishes".into(),
            );
        }
        Ok(path)
    }

    pub(super) fn checked_path(&self, relative: &str) -> Result<PathBuf, String> {
        checked_path(self.dir, relative)
    }
}

/// Only a regular recognized library leaf, optionally under the fixed originals sibling.
pub(super) fn checked_path(dir: &Path, relative: &str) -> Result<PathBuf, String> {
    let (folder, leaf) = match relative.strip_prefix(".originals/") {
        Some(leaf) => {
            let originals = dir.join(".originals");
            check_directory(&originals)?;
            (originals, leaf)
        }
        None => (dir.to_owned(), relative),
    };
    let stem = leaf
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or_default();
    validate_name(stem)?;
    if leaf.contains(['/', '\\', ':'])
        || file_slots(leaf).next().is_none()
        || leaf.ends_with(['.', ' '])
    {
        return Err(t!("voices-bad-name"));
    }
    let path = folder.join(leaf);
    regular_file(&path)?;
    Ok(path)
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct FileStamp {
    identity: (u64, u64),
    len: u64,
    modified: std::time::SystemTime,
}

pub(super) fn file_stamp(path: &Path) -> Result<Option<FileStamp>, String> {
    if !regular_file(path)? {
        return Ok(None);
    }
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    let id = file_identity(&file, &metadata).map_err(|e| e.to_string())?;
    Ok(Some(FileStamp {
        identity: id,
        len: metadata.len(),
        modified: metadata.modified().map_err(|e| e.to_string())?,
    }))
}

#[cfg(unix)]
fn file_identity(_file: &fs::File, metadata: &fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_identity(file: &fs::File, _metadata: &fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut id = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: the borrowed handle and writable output live across the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), id.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: success initializes the Win32 output record.
    let id = unsafe { id.assume_init() };
    Ok((
        u64::from(id.dwVolumeSerialNumber),
        (u64::from(id.nFileIndexHigh) << 32) | u64::from(id.nFileIndexLow),
    ))
}

fn publish_new(source: &Path, dest: &Path) -> Result<FileStamp, String> {
    let stamp =
        file_stamp(source)?.ok_or_else(|| format!("missing staged file: {}", source.display()))?;
    match fs::hard_link(source, dest) {
        Ok(()) => Ok(stamp),
        #[cfg(windows)]
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
            ) =>
        {
            // Some Windows volumes and restricted sessions disallow creating hard links.
            // A private copy on the same volume can still be published with a no-replace rename.
            tracing::warn!(
                "hard link unavailable for {} ({e}), publishing a private copy",
                dest.display()
            );
            let parent = dest.parent().ok_or_else(|| dest.display().to_string())?;
            let copy = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
            fs::copy(source, copy.path()).map_err(|e| format!("{}: {e}", dest.display()))?;
            let stamp = file_stamp(copy.path())?.ok_or_else(|| dest.display().to_string())?;
            copy.persist_noclobber(dest)
                .map_err(|e| format!("{}: {e}", dest.display()))?;
            Ok(stamp)
        }
        Err(e) => Err(format!("{}: {e}", dest.display())),
    }
}

pub(super) fn link_new(files: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let mut done: Vec<(FileStamp, &Path)> = Vec::new();
    for (source, dest) in files {
        match publish_new(source, dest) {
            Ok(stamp) => done.push((stamp, dest)),
            Err(mut message) => {
                for (stamp, dest) in done.into_iter().rev() {
                    let rollback = match file_stamp(dest) {
                        Ok(Some(actual)) if actual.identity == stamp.identity => {
                            fs::remove_file(dest)
                        }
                        Ok(None) => Ok(()),
                        _ => Err(io::Error::other(
                            "published voice name no longer belongs to this operation",
                        )),
                    };
                    if let Err(e) = rollback {
                        message.push_str(&format!("; rollback {}: {e}", dest.display()));
                    }
                }
                return Err(message);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_names_include_orphan_sidecars_aliases_and_originals() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".originals")).unwrap();
        for leaf in ["nARRator.MP3.TXT", ".originals/Second.words.json"] {
            fs::write(dir.path().join(leaf), b"existing").unwrap();
        }
        // A directory at a public leaf occupies it even though no reader returns it.
        fs::create_dir(dir.path().join("Third.WAV")).unwrap();
        let scope = Writer::lock(dir.path()).unwrap();
        for (name, expected) in [
            ("Narrator", "Narrator 2"),
            ("Narrator.mp3", "Narrator.mp3 2"),
            ("SECOND", "SECOND 2"),
            ("Second.words", "Second.words 2"),
            ("Third", "Third 2"),
        ] {
            assert!(scope.require_unused(name).is_err(), "{name}");
            assert_eq!(scope.free_name(name).unwrap(), expected);
        }
        for invalid in [
            "..",
            "Trail.",
            "CON.foo",
            "COM¹.foo",
            "folder/file",
            "v:stream",
            "A*B",
        ] {
            assert!(scope.free_name(invalid).is_err(), "{invalid}");
        }
        assert!(scope.checked_path(".originals/../victim.wav").is_err());
        assert!(scope.checked_path("Third.wav").is_err() || !cfg!(windows));
        assert_eq!(
            fs::read(dir.path().join("nARRator.MP3.TXT")).unwrap(),
            b"existing"
        );
    }

    #[test]
    fn pending_voice_and_sidecar_aliases_refuse_legacy_mutators() {
        use crate::speech::archive_import::{reserve_fixture_pending, ArchiveStores};
        let dirs = tempfile::tempdir().unwrap();
        let voices = dirs.path().join("voices");
        fs::create_dir(&voices).unwrap();
        let stores = ArchiveStores::open(&dirs.path().join("workspace"), &voices).unwrap();
        reserve_fixture_pending(&stores, "1234567890", &["Target"]).unwrap();

        // Mimic a committed-but-not-complete voice's flat projection plus an ordinary voice.
        fs::write(voices.join("Target.wav"), b"transaction-owned").unwrap();
        fs::write(
            voices.join("Target.WAV.txt"),
            b"transaction-owned transcript",
        )
        .unwrap();
        fs::write(voices.join("Ordinary.wav"), b"ordinary").unwrap();

        let card = super::super::library::VoiceCard::default();
        use super::super::library as lib;
        assert!(lib::write_card(&voices, "TARGET", &card).is_err());
        assert!(lib::write_words(&voices, "Target", &[]).is_err());
        assert!(lib::write_transcript(&voices, "Target.wav", "wrong").is_err());
        assert!(lib::set_photo(&voices, "Target", b"new", "png").is_err());
        assert!(lib::rename(&voices, "Target", "Moved").is_err());
        assert!(lib::rename(&voices, "Ordinary", "TARGET").is_err());
        assert!(lib::delete(&voices, "Target").is_err());
        assert!(lib::restore_original(&voices, "Target").is_err());
        assert!(lib::apply_ref(&voices, "Target", 0.0, 1.0, None, None, None).is_err());

        assert_eq!(
            fs::read(voices.join("Target.wav")).unwrap(),
            b"transaction-owned"
        );
        assert_eq!(
            fs::read(voices.join("Target.WAV.txt")).unwrap(),
            b"transaction-owned transcript"
        );
        assert!(!voices.join("Target.json").exists());
        lib::write_transcript(&voices, "Ordinary", "normal edit").unwrap();
        assert_eq!(
            lib::read_transcript(&voices, "Ordinary").as_deref(),
            Some("normal edit")
        );
        let writer = Writer::lock(&voices).unwrap();
        assert_eq!(writer.free_name("target").unwrap(), "target 2");
    }

    #[test]
    fn link_batch_rolls_back_its_sidecars_without_clobbering_an_occupied_target() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("stage");
        let dest = root.path().join("dest");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(src.join("V.txt"), b"ours transcript").unwrap();
        fs::write(src.join("V.wav"), b"ours voice").unwrap();
        fs::write(dest.join("V.wav"), b"another voice").unwrap();
        let files = ["V.txt", "V.wav"].map(|leaf| (src.join(leaf), dest.join(leaf)));
        assert!(link_new(&files).is_err());
        assert!(!dest.join("V.txt").exists());
        assert_eq!(fs::read(dest.join("V.wav")).unwrap(), b"another voice");
        assert_eq!(fs::read(src.join("V.txt")).unwrap(), b"ours transcript");
    }

    #[test]
    fn another_process_contends_on_the_namespace_and_observes_the_lease() {
        use crate::speech::archive_import::{reserve_fixture_pending, ArchiveStores};
        use std::{
            process::Command,
            time::{Duration, Instant},
        };
        let scratch = tempfile::tempdir().unwrap();
        let voices = scratch.path().join("voices");
        let stores = ArchiveStores::open(&scratch.path().join("workspace"), &voices).unwrap();
        reserve_fixture_pending(&stores, "1234567890", &["Reserved"]).unwrap();
        let lock = Writer::lock(&voices).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "voices::namespace::tests::namespace_contention_probe",
            ])
            .env("SPEECH_STUDIO_TEST_VOICE_NAMESPACE", scratch.path())
            .spawn()
            .unwrap();
        let before = Instant::now();
        let ack = scratch.path().join("contended");
        while !ack.exists()
            && before.elapsed() < Duration::from_secs(20)
            && child.try_wait().unwrap().is_none()
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let contended = ack.exists();
        drop(lock);
        let outcome = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status.success();
            }
            if before.elapsed() >= Duration::from_secs(25) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            contended && outcome,
            "child must prove actual lock contention then safe allocation"
        );
        assert!(!voices.join("Reserved.wav").exists());
    }

    #[test]
    #[ignore = "internal subprocess for namespace lock test"]
    fn namespace_contention_probe() {
        let scratch = PathBuf::from(
            std::env::var_os("SPEECH_STUDIO_TEST_VOICE_NAMESPACE").expect("parent fixture"),
        );
        let voices = scratch.join("voices");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(voices.join(".speech-archive-import/namespace.lock"))
            .unwrap();
        assert!(
            file.try_lock().is_err(),
            "a separate process already owns the write slot"
        );
        fs::File::create_new(scratch.join("contended")).unwrap();
        drop(file);
        let writer = Writer::lock(&voices).unwrap();
        assert!(writer.require("reserved").is_err());
        assert_eq!(writer.free_name("Reserved").unwrap(), "Reserved 2");
    }
}
