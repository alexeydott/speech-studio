//! A trial request describes the exact input to a native render, not its
//! pronunciation quality. Only this server may attach it to saved audio.
use super::{
    drama_ipa::{sha256, Mode, Transport},
    project::{Block, SpeechProject, Take},
};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

// Trials use short, fixed phrases. A malformed local record is not permission
// to read an arbitrarily large file. Ordinary projects never hash any audio.
const MAX_AUDIO: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    identity: String,
    audio_sha256: String,
}

/// A pre-provenance or damaged field is not a receipt. Do not make the entire
/// book unreadable just because an optional trial field has an obsolete shape.
pub(super) fn read_optional<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    reader: D,
) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(reader)?;
    Ok(serde_json::from_value(value).ok())
}

pub(super) fn clear_take(take: &mut Take) {
    if take.drama_ipa_request.is_some() {
        take.drama_ipa_request = None;
    }
    if take.drama_ipa_origin.is_some() {
        take.drama_ipa_origin = None;
    }
}

pub(super) fn strip(project: &mut SpeechProject) {
    for take in project
        .chapters
        .iter_mut()
        .flat_map(|c| &mut c.blocks)
        .flat_map(|b| &mut b.takes)
    {
        clear_take(take);
    }
}

fn valid_block_id(block_id: &str) -> bool {
    !block_id.is_empty()
        && block_id.len() <= 96
        && block_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn canonical_filename(block_id: &str, t: &Take) -> bool {
    t.n > 0 && valid_block_id(block_id) && t.file == format!("{block_id}-{}.flac", t.n)
}

/// A process can stop after publishing the FLAC but before saving its project.
/// Reserve a free slot without ever removing an existing, unrepresented file.
/// The caller holds the project writer through this and the no-replace move.
pub(super) fn next_number(dir: &Path, block: &Block) -> Result<u32, String> {
    if !valid_block_id(&block.id) {
        return Err(t!("drama-ipa-scope"));
    }
    let mut n = super::jobs::next_take_number(block)?;
    for _ in 0..1024 {
        crate::jobs::check_cancelled()?;
        let path = dir.join(format!("{}-{n}.flac", block.id));
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(n),
            Err(e) => return Err(e.to_string()),
            Ok(_) => n = n.checked_add(1).ok_or_else(|| t!("speech-take-limit"))?,
        }
    }
    Err(t!("speech-take-limit"))
}

fn allowed_take(
    block_id: &str,
    source: &str,
    mode: Option<Mode>,
    t: &Take,
    req: &Transport,
) -> bool {
    mode == Some(req.mode)
        && canonical_filename(block_id, t)
        && t.text == source
        && t.spoken == source
        && t.direction.trim().is_empty()
        && t.cut.is_none()
        && t.alignment.is_none()
        && matches!(t.source.as_str(), "synth" | "multitake" | "retry")
        && t.bytes > 0
        && t.bytes <= MAX_AUDIO
        && t.seed == req.seed
        && req.matches_fixture(source)
}

fn identity(pid: &str, bid: &str, take: &Take, req: &Transport, audio: &str) -> Option<String> {
    // Keep QC, review, names and UI state out: the app can check or select
    // a genuine take without manufacturing provenance for any other bytes.
    serde_json::to_vec(&(
        "drama-ipa-local-v1",
        pid,
        bid,
        take.n,
        &take.file,
        &take.key,
        take.bytes,
        take.created,
        &take.engine,
        &take.voice,
        audio,
        req,
    ))
    .ok()
    .map(sha256)
}

fn bound<'a>(
    pid: &str,
    bid: &str,
    source: &str,
    mode: Option<Mode>,
    take: &'a Take,
) -> Option<(&'a Transport, &'a Binding)> {
    let req = take.drama_ipa_request.as_ref()?;
    let origin = take.drama_ipa_origin.as_ref()?;
    if !allowed_take(bid, source, mode, take, req)
        || origin.audio_sha256.len() != 64
        || !origin
            .audio_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || identity(pid, bid, take, req, &origin.audio_sha256).as_ref() != Some(&origin.identity)
    {
        return None;
    }
    Some((req, origin))
}

fn ordinary_file(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_file() && !meta.is_symlink()
}

fn open_audio(path: &Path, for_delete: bool) -> io::Result<File> {
    let mut opt = OpenOptions::new();
    opt.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ,
        };
        opt.share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        if for_delete {
            opt.access_mode(FILE_GENERIC_READ | DELETE);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _ = for_delete;
        opt.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opt.open(path)
}

fn read_audio(file: &File, size: u64) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Drama trial audio");
    if !(1..=MAX_AUDIO).contains(&size) {
        return Err(invalid());
    }
    let meta = file.metadata()?;
    if !ordinary_file(&meta) || meta.len() != size {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size || !bytes.starts_with(b"fLaC") {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after = file.metadata()?;
        let changed = |m: &fs::Metadata| {
            (
                m.len(),
                m.ctime(),
                m.ctime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
            )
        };
        if changed(&after) != changed(&meta) {
            return Err(invalid());
        }
    }
    Ok(bytes)
}

pub(super) fn audio_bytes(path: &Path, size: u64) -> io::Result<Vec<u8>> {
    // Open the basename itself. On Windows the held handle also refuses
    // concurrent writes or replacement throughout the verified read.
    read_audio(&open_audio(path, false)?, size)
}

#[cfg(windows)]
type FileIdentity = (u64, [u8; 16]);

#[cfg(windows)]
fn file_identity(f: &File) -> io::Result<FileIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
    };
    let mut raw = FILE_ID_INFO::default();
    let info = (&mut raw as *mut FILE_ID_INFO).cast();
    // The open File owns a live handle; the destination is the exact C struct.
    if unsafe {
        GetFileInformationByHandleEx(
            f.as_raw_handle(),
            FileIdInfo,
            info,
            size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((raw.VolumeSerialNumber, raw.FileId.Identifier))
}

/// Only the publisher (not a serialized take) can carry this transient proof.
#[derive(Debug)]
pub(super) struct Publication {
    #[cfg(windows)]
    identity: Option<FileIdentity>,
    #[cfg(windows)]
    audio_sha256: String,
}

fn bind_encoded(
    pid: &str,
    b: &Block,
    mode: Option<Mode>,
    audio: &[u8],
    t: &mut Take,
) -> Result<(), String> {
    let Some(req) = &t.drama_ipa_request else {
        return Ok(());
    };
    if !allowed_take(&b.id, &b.text, mode, t, req) {
        return Err(t!("drama-ipa-scope"));
    }
    let audio_sha256 = sha256(audio);
    let identity =
        identity(pid, &b.id, t, req, &audio_sha256).ok_or_else(|| t!("drama-ipa-scope"))?;
    t.drama_ipa_origin = Some(Binding {
        identity,
        audio_sha256,
    });
    Ok(())
}

/// Stage and verify before publishing. A failed encoder or receipt check
/// cannot create a visible take, and an existing basename is never replaced.
pub(super) fn publish(
    pid: &str,
    b: &Block,
    mode: Mode,
    dir: &Path,
    take: &mut Take,
    encode: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Publication, String> {
    publish_with(pid, b, mode, dir, take, crate::jobs::cancelled, encode)
}

fn publish_with(
    pid: &str,
    b: &Block,
    mode: Mode,
    dir: &Path,
    take: &mut Take,
    cancelled: impl Fn() -> bool,
    encode: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Publication, String> {
    if take.drama_ipa_request.is_none() || !canonical_filename(&b.id, take) {
        return Err(t!("drama-ipa-scope"));
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let staged = tempfile::Builder::new()
        .prefix(".drama-trial-")
        .tempdir_in(dir)
        .map_err(|e| e.to_string())?;
    let file = staged.path().join(&take.file);
    encode(&file)?;
    take.bytes = fs::metadata(&file).map_err(|e| e.to_string())?.len();
    let bytes = audio_bytes(&file, take.bytes).map_err(|e| e.to_string())?;
    bind_encoded(pid, b, Some(mode), &bytes, take)?;
    publish_audio(dir, &take.file, &bytes, cancelled)
}

pub(super) fn publish_audio(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    cancelled: impl Fn() -> bool,
) -> Result<Publication, String> {
    if cancelled() {
        return Err(crate::jobs::CANCELLED.into());
    }
    // On Windows this uses a write-through, no-replace rename, not an
    // NTFS hard link (which is unavailable in some workspaces).
    #[cfg(windows)]
    let mut identity = None;
    super::archive_import::persist_bytes_with_source(
        &dir.join(name),
        bytes,
        false,
        |source| {
            if cancelled() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    crate::jobs::CANCELLED,
                ));
            }
            #[cfg(windows)]
            {
                identity = file_identity(source).ok();
            }
            #[cfg(not(windows))]
            let _ = source;
            Ok(())
        },
    )
    .map_err(|e| {
        if e.kind() == io::ErrorKind::Interrupted {
            crate::jobs::CANCELLED.into()
        } else {
            e.to_string()
        }
    })?;
    Ok(Publication {
        #[cfg(windows)]
        identity,
        #[cfg(windows)]
        audio_sha256: sha256(bytes),
    })
}

/// Roll back only a newly published file still known to be ours, only after
/// a readable project snapshot confirms no take references it.
pub(super) fn retract(
    dir: &Path,
    t: &Take,
    saved: &SpeechProject,
    publication: &Publication,
) -> Result<(), String> {
    let name = |s: &str| s.trim_end_matches([' ', '.']).to_ascii_lowercase();
    let path = dir.join(&t.file);
    let filename = name(&t.file);
    if saved
        .blocks()
        .flat_map(|b| &b.takes)
        .any(|t| name(&t.file) == filename)
    {
        return Ok(());
    }
    {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
            };
            let file = match open_audio(&path, true) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e.to_string()),
            };
            let ours = file_identity(&file)
                .ok()
                .is_some_and(|id| Some(id) == publication.identity)
                && read_audio(&file, t.bytes)
                    .ok()
                    .is_some_and(|bytes| sha256(bytes) == publication.audio_sha256);
            if !ours {
                return Err("trial audio changed before rollback; left untouched".into());
            }
            let remove = FILE_DISPOSITION_INFO { DeleteFile: true };
            // Delete through the same no-follow handle that was verified above.
            // A path-based delete after dropping that lease could remove a replacement.
            if unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfo,
                    (&remove as *const FILE_DISPOSITION_INFO).cast(),
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error().to_string());
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, publication);
            Err(
                "trial audio rollback needs a verified Windows file handle; file left untouched"
                    .into(),
            )
        }
    }
}

fn audio_matches(dir: &Path, t: &Take, proof: &Binding) -> bool {
    audio_bytes(&dir.join(&t.file), t.bytes)
        .ok()
        .is_some_and(|bytes| sha256(bytes) == proof.audio_sha256)
}

/// A hash check for an explicitly requested trial re-render, never for the
/// recent-project picker: a historical mark alone cannot certify these bytes.
#[allow(dead_code)] // Shared with the separate trial admission change.
pub(super) fn verifies_saved_audio(
    dir: &Path,
    pid: &str,
    b: &Block,
    mode: Option<Mode>,
    t: &Take,
) -> bool {
    bound(pid, &b.id, &b.text, mode, t).is_some_and(|(_, proof)| audio_matches(dir, t, proof))
}

fn repeated<T: Eq + std::hash::Hash + Clone>(items: impl Iterator<Item = T>) -> HashSet<T> {
    let mut seen = HashSet::new();
    items.filter(|item| !seen.insert(item.clone())).collect()
}

/// Exclude unbound/ambiguous records when opening the trusted local JSON.
/// Disk bytes are checked separately at each external receipt boundary, not
/// under the global project-storage lock during editor/list loading.
pub(super) fn prune(project: &mut SpeechProject, pid: &str, displayed_audio: Option<&Path>) {
    let mode = project.settings.drama_ipa_trial;
    if mode.is_none() {
        strip(project);
        return;
    }
    let duplicates = repeated(project.blocks().map(|b| b.id.clone()));
    for b in project.chapters.iter_mut().flat_map(|c| &mut c.blocks) {
        let duplicate_takes = repeated(b.takes.iter().map(|t| t.n));
        for t in &mut b.takes {
            let valid = !duplicates.contains(&b.id)
                && !duplicate_takes.contains(&t.n)
                && bound(pid, &b.id, &b.text, mode, t).is_some_and(|(_, proof)| {
                    displayed_audio.is_none_or(|dir| audio_matches(dir, t, proof))
                });
            if !valid {
                clear_take(t);
            }
        }
    }
}

/// A compatibility PUT may round-trip a record already stored for this same
/// block/take. Ignore every supplied receipt/proof, no matter how plausible.
pub(super) fn reconcile(takes_dir: &Path, pid: &str, old: &SpeechProject, new: &mut SpeechProject) {
    strip(new);
    let mode = new.settings.drama_ipa_trial;
    if mode.is_none() || old.settings.drama_ipa_trial != mode {
        return;
    }
    let old_duplicates = repeated(old.blocks().map(|b| b.id.as_str()));
    let old_blocks: HashMap<_, _> = old
        .blocks()
        .filter(|b| !old_duplicates.contains(b.id.as_str()))
        .map(|b| (b.id.as_str(), b))
        .collect();
    let new_duplicates = repeated(new.blocks().map(|b| b.id.clone()));
    for b in new
        .chapters
        .iter_mut()
        .flat_map(|c| &mut c.blocks)
        .filter(|b| !new_duplicates.contains(&b.id))
    {
        let Some(prior) = old_blocks.get(b.id.as_str()).filter(|p| p.text == b.text) else {
            continue;
        };
        let old_duplicates = repeated(prior.takes.iter().map(|t| t.n));
        let new_duplicates = repeated(b.takes.iter().map(|t| t.n));
        let old_takes: HashMap<_, _> = prior
            .takes
            .iter()
            .filter(|t| !old_duplicates.contains(&t.n))
            .map(|t| (t.n, t))
            .collect();
        for t in b
            .takes
            .iter_mut()
            .filter(|t| !new_duplicates.contains(&t.n))
        {
            let Some(previous) = old_takes.get(&t.n) else {
                continue;
            };
            let Some((req, binding)) = bound(pid, &prior.id, &prior.text, mode, previous) else {
                continue;
            };
            t.drama_ipa_request = Some(req.clone());
            t.drama_ipa_origin = Some(binding.clone());
            if &*t != *previous || !audio_matches(takes_dir, t, binding) {
                clear_take(t);
            }
        }
    }
}

/// Export from the same verified bytes, not a second open of the source file.
/// An unproven take may still be heard/exported, but no request is claimed.
pub(super) fn export_source<'a>(
    original: PathBuf,
    staged: &Path,
    pid: &str,
    b: &Block,
    mode: Option<Mode>,
    take: &'a Take,
) -> (PathBuf, Option<(&'a Transport, &'a str)>) {
    if let Some((req, proof)) = bound(pid, &b.id, &b.text, mode, take) {
        if let Ok(bytes) = audio_bytes(&original, take.bytes) {
            if sha256(&bytes) == proof.audio_sha256
                && File::options()
                    .write(true)
                    .create_new(true)
                    .open(staged)
                    .and_then(|mut f| f.write_all(&bytes))
                    .is_ok()
            {
                return (staged.to_path_buf(), Some((req, &proof.audio_sha256)));
            }
        }
    }
    (original, None)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::speech::drama_ipa::{CASES, DLL_EXPERIMENT};

    pub(in crate::speech) fn fixture_audio(
        workspace: &Path,
        pid: &str,
        project: &mut SpeechProject,
        bytes: &[u8],
    ) -> PathBuf {
        let mode = project.settings.drama_ipa_trial.unwrap();
        let b = &mut project.chapters[0].blocks[0];
        let fixture = CASES
            .iter()
            .find(|c| c.text(Mode::Plain, false) == b.text)
            .unwrap();
        let mut take = Take {
            n: 1,
            file: format!("{}-1.flac", b.id),
            key: "local-ipa-render".into(),
            bytes: bytes.len() as u64,
            text: b.text.clone(),
            spoken: b.text.clone(),
            source: "synth".into(),
            engine: "drama3".into(),
            seed: 74017,
            duration: 0.5,
            drama_ipa_request: Some(fixture.receipt(
                mode,
                DLL_EXPERIMENT,
                &sha256(b"reference"),
                &sha256(b"transcript"),
                74017,
            )),
            ..Default::default()
        };
        let dir = workspace.join(pid).join("takes");
        let file = dir.join(&take.file);
        publish(pid, b, mode, &dir, &mut take, |path| {
            fs::write(path, bytes).map_err(|e| e.to_string())
        })
        .unwrap();
        b.takes.push(take);
        b.active = Some(1);
        file
    }

    #[test]
    fn trial_provenance_legacy_and_malformed_fields_do_not_hide_the_book() {
        let raw = serde_json::json!({"n": 2, "file": "old.flac", "drama_ipa_request": [1,2], "drama_ipa_origin": "arbitrary"});
        let take: Take = serde_json::from_value(raw).unwrap();
        assert_eq!(take.file, "old.flac");
        assert!(take.drama_ipa_request.is_none() && take.drama_ipa_origin.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn drama_ipa_publication_never_clobbers_and_only_retracts_its_own_unreferenced_audio() {
        let root = tempfile::tempdir().unwrap();
        let mut project = super::super::corpus::optional_project(
            super::super::drama_ipa::CORPUS,
            "trial",
            "speaker",
        )
        .unwrap();
        project.settings.drama_ipa_trial = Some(Mode::Compat);
        let file = fixture_audio(root.path(), "p1", &mut project, b"fLaC original");
        let dir = file.parent().unwrap();
        let b = &project.chapters[0].blocks[0];
        let original = &b.takes[0];
        let publication = Publication {
            identity: Some(file_identity(&open_audio(&file, false).unwrap()).unwrap()),
            audio_sha256: sha256(b"fLaC original"),
        };
        let mut duplicate = original.clone();
        let encode = |file: &Path| fs::write(file, b"fLaC different").map_err(|e| e.to_string());
        assert!(publish("p1", b, Mode::Compat, dir, &mut duplicate, encode).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"fLaC original");

        let mut forged = original.clone();
        forged.n = 2;
        forged.file = format!("{}-2.flac", b.id);
        forged.drama_ipa_request.as_mut().unwrap().case_id = "not-a-case".into();
        assert!(publish("p1", b, Mode::Compat, dir, &mut forged, encode).is_err());
        assert!(!dir.join(&forged.file).exists());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);

        retract(dir, original, &project, &publication).unwrap();
        assert!(file.is_file()); // referenced by the committed book
        let mut old = project.clone();
        old.chapters[0].blocks[0].takes.clear();
        fs::write(&file, b"fLaC modified").unwrap();
        assert!(retract(dir, original, &old, &publication).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"fLaC modified");
        fs::write(&file, b"fLaC original").unwrap();
        let parked = root.path().join("original-object.flac");
        fs::rename(&file, &parked).unwrap();
        fs::write(&file, b"fLaC original").unwrap();
        assert!(retract(dir, original, &old, &publication).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"fLaC original");
        fs::remove_file(&file).unwrap();
        fs::rename(&parked, &file).unwrap();
        retract(dir, original, &old, &publication).unwrap();
        assert!(!file.exists());
    }

    #[cfg(windows)]
    #[test]
    fn drama_ipa_verified_open_holds_the_file_read_only() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("approved.flac");
        fs::write(&path, b"fLaC original").unwrap();
        let lease = open_audio(&path, false).unwrap();
        assert!(fs::write(&path, b"fLaC modified").is_err());
        assert!(fs::rename(&path, root.path().join("moved.flac")).is_err());
        assert_eq!(read_audio(&lease, 13).unwrap(), b"fLaC original");
        drop(lease);
        fs::write(&path, b"fLaC modified").unwrap();
        assert_eq!(audio_bytes(&path, 13).unwrap(), b"fLaC modified");
    }

    #[cfg(unix)]
    #[test]
    fn drama_ipa_open_does_not_follow_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("actual.flac");
        let alias = root.path().join("alias.flac");
        fs::write(&target, b"fLaC original").unwrap();
        std::os::unix::fs::symlink(target, &alias).unwrap();
        assert!(audio_bytes(&alias, 13).is_err());
    }

    #[test]
    fn drama_ipa_rechecks_cancel_after_sync_and_skips_orphaned_numbers() {
        let root = tempfile::tempdir().unwrap();
        let mut project = super::super::corpus::optional_project(
            super::super::drama_ipa::CORPUS,
            "trial",
            "speaker",
        )
        .unwrap();
        project.settings.drama_ipa_trial = Some(Mode::Compat);
        let file = fixture_audio(root.path(), "p1", &mut project, b"fLaC orphan");
        let dir = file.parent().unwrap();
        let b = &mut project.chapters[0].blocks[0];
        let mut next = b.takes.pop().unwrap(); // a stopped job did not save JSON
        assert_eq!(next_number(dir, b).unwrap(), 2);
        next.n = 2;
        next.file = format!("{}-2.flac", b.id);
        next.drama_ipa_origin = None;
        let encode = |path: &Path| fs::write(path, b"fLaC fresh").map_err(|e| e.to_string());
        let sync_checks = std::cell::Cell::new(0usize);
        let cancel_during_sync = || {
            sync_checks.set(sync_checks.get() + 1);
            sync_checks.get() == 2 // first check passes, after-sync hook refuses
        };
        assert_eq!(
            publish_with(
                "p1",
                b,
                Mode::Compat,
                dir,
                &mut next,
                cancel_during_sync,
                encode
            )
            .unwrap_err(),
            crate::jobs::CANCELLED
        );
        assert_eq!(sync_checks.get(), 2);
        assert!(!dir.join(&next.file).exists());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        assert_eq!(fs::read(&file).unwrap(), b"fLaC orphan");

        // A retry gets the vacant number, can publish, and does not consume or
        // overwrite the old file. The writer then makes this new take visible.
        assert_eq!(next_number(dir, b).unwrap(), 2);
        publish("p1", b, Mode::Compat, dir, &mut next, encode).unwrap();
        assert_eq!(fs::read(dir.join(&next.file)).unwrap(), b"fLaC fresh");
        assert_eq!(fs::read(&file).unwrap(), b"fLaC orphan");
    }

    #[test]
    fn trial_provenance_rejects_same_length_replacement_rebound_files_and_ambiguous_ids() {
        let root = tempfile::tempdir().unwrap();
        let mut project = super::super::corpus::optional_project(
            super::super::drama_ipa::CORPUS,
            "trial",
            "speaker",
        )
        .unwrap();
        project.settings.drama_ipa_trial = Some(Mode::Compat);
        let file = fixture_audio(root.path(), "p1", &mut project, b"fLaC original");
        let b = &project.chapters[0].blocks[0];
        let t = &b.takes[0];
        let stage = root.path().join("stage.flac");
        let (selected, metadata) =
            export_source(file.clone(), &stage, "p1", b, Some(Mode::Compat), t);
        assert_eq!(selected, stage);
        assert_eq!(metadata.unwrap().1, sha256(b"fLaC original"));
        fs::write(&file, b"fLaC modified").unwrap();
        assert_eq!(fs::read(&selected).unwrap(), b"fLaC original");
        let (_, metadata) = export_source(file.clone(), &stage, "p1", b, Some(Mode::Compat), t);
        assert!(metadata.is_none());
        let (_, metadata) = export_source(selected, &stage, "p2", b, Some(Mode::Compat), t);
        assert!(metadata.is_none());
        let mut forged = project.clone();
        let other = &mut forged.chapters[0].blocks[0].takes[0];
        other
            .drama_ipa_request
            .as_mut()
            .unwrap()
            .engine_text
            .push('x');
        prune(&mut forged, "p1", None);
        assert!(forged.chapters[0].blocks[0].takes[0]
            .drama_ipa_request
            .is_none());
        let mut altered = project.clone();
        let repeated = altered.chapters[0].blocks[0].clone();
        altered.chapters[0].blocks.push(repeated);
        prune(&mut altered, "p1", None);
        assert!(altered
            .blocks()
            .flat_map(|b| &b.takes)
            .all(|t| t.drama_ipa_request.is_none()));
        let mut altered = project.clone();
        let b = &mut altered.chapters[0].blocks[0];
        b.takes.push(t.clone());
        prune(&mut altered, "p1", None);
        assert!(altered
            .blocks()
            .flat_map(|b| &b.takes)
            .all(|t| t.drama_ipa_request.is_none()));
    }
}
