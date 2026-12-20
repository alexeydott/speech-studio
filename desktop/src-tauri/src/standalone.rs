//! Windows raw-EXE assets. No installer, shell call or network here.
mod compatible_crt;
mod version;

use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

include!(concat!(env!("OUT_DIR"), "/standalone_payload.rs"));
const MAX_ASSETS: usize = 1024;
const MAX_UI_BYTES: usize = 48 * 1024 * 1024;
const CRT_NAMES: [&str; 6] = [
    "MSVCP140.dll",
    "MSVCP140_1.dll",
    "MSVCP140_ATOMIC_WAIT.dll",
    "VCOMP140.DLL",
    "VCRUNTIME140.dll",
    "VCRUNTIME140_1.dll",
];
static STAGES: AtomicU64 = AtomicU64::new(0);

fn reparse(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}
fn fail(message: &str) -> io::Error {
    io::Error::other(message.to_owned())
}
fn is_dir(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !reparse(&meta) => Ok(true),
        Ok(_) => Err(fail("standalone resource path is not a real directory")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
pub fn check_ancestors(path: &Path) -> io::Result<()> {
    for parent in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let _ = is_dir(parent)?;
    }
    Ok(())
}
fn mkdir(path: &Path) -> io::Result<()> {
    if !is_dir(path)? {
        fs::create_dir(path).or_else(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                Ok(())
            } else {
                Err(e)
            }
        })?;
        if !is_dir(path)? {
            return Err(fail("standalone directory was not created"));
        }
    }
    Ok(())
}
fn regular(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !reparse(&meta) && meta.len() > 0 => Ok(true),
        Ok(_) => Err(fail(
            "standalone resource file has an invalid type or is empty",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn same(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    if !regular(path)? {
        return Ok(false);
    }
    if fs::metadata(path)?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    Ok(fs::read(path)? == bytes)
}
fn relative(name: &str) -> Option<&str> {
    let name = name.strip_prefix('/').unwrap_or(name);
    name.split('/')
        .all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && !matches!(
                    part.split('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_uppercase()
                        .as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
        })
        .then_some(name)
}

/// A stage only cleans files it explicitly created, never a user directory.
struct Stage {
    path: PathBuf,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}
impl Stage {
    fn new(parent: &Path) -> io::Result<Self> {
        for _ in 0..30 {
            let path = parent.join(format!(
                "stage-{}-{}",
                std::process::id(),
                STAGES.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        files: vec![],
                        dirs: vec![],
                    })
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(fail("no unused standalone staging directory"))
    }
    fn write(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let mut dest = self.path.clone();
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            dest.push(part);
            if parts.peek().is_some() {
                if !is_dir(&dest)? {
                    fs::create_dir(&dest)?;
                    self.dirs.push(dest.clone());
                }
            } else {
                // Track only a path we actually created, including a partial write.
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&dest)?;
                self.files.push(dest.clone());
                file.write_all(bytes)?;
                file.sync_all()?;
                drop(file);
                if !same(&dest, bytes)? {
                    return Err(fail("standalone staging verification failed"));
                }
            }
        }
        Ok(())
    }
    fn publish_dir(&mut self, final_dir: &Path) -> io::Result<()> {
        fs::rename(&self.path, final_dir)?;
        self.files.clear();
        self.dirs.clear();
        Ok(())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        for file in self.files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        let _ = fs::remove_dir(&self.path);
    }
}

fn ui(root: &Path, files: BTreeMap<String, Vec<u8>>) -> io::Result<PathBuf> {
    let count = files.len();
    if count == 0 || count > MAX_ASSETS || !files.contains_key("index.html") {
        return Err(fail("embedded interface is missing or oversized"));
    }
    let mut total = 0usize;
    let mut safe_names = BTreeSet::new();
    let mut key = Sha256::new();
    for (name, bytes) in &files {
        total = total
            .checked_add(bytes.len())
            .ok_or_else(|| fail("embedded interface is oversized"))?;
        if total > MAX_UI_BYTES
            || name.len() > 256
            || bytes.is_empty()
            || relative(name) != Some(name.as_str())
            || !safe_names.insert(name.to_ascii_lowercase())
        {
            return Err(fail("embedded interface has invalid resources"));
        }
        key.update((name.len() as u64).to_le_bytes());
        key.update(name.as_bytes());
        key.update((bytes.len() as u64).to_le_bytes());
        key.update(bytes);
    }
    let parent = root.join(".standalone-ui-v1");
    mkdir(&parent)?;
    let mut key_hex = String::with_capacity(64);
    for b in key.finalize() {
        use std::fmt::Write as _;
        write!(&mut key_hex, "{b:02x}").expect("string")
    }
    let generation = parent.join(key_hex);
    let verify = || -> io::Result<PathBuf> {
        for (name, bytes) in &files {
            let dest = generation.join(name);
            check_ancestors(dest.parent().expect("UI file has parent"))?;
            if !same(&dest, bytes)? {
                return Err(fail(
                    "standalone UI generation differs from the embedded files",
                ));
            }
        }
        Ok(generation.clone())
    };
    if is_dir(&generation)? {
        return verify();
    }
    let mut stage = Stage::new(&parent)?;
    for (name, bytes) in &files {
        stage.write(name, bytes)?;
    }
    if let Err(error) = stage.publish_dir(&generation) {
        if is_dir(&generation)? {
            return verify();
        } // simultaneous verified publisher
        return Err(error);
    }
    verify()
}

/// Atomically publish the already flushed file, without replacing an existing
/// destination. Windows projects can use writable volumes/sandboxes that do
/// not support hard links, so use the native no-replace move on the same volume.
#[cfg(windows)]
fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }

    fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
        let folder = path.parent().ok_or_else(|| fail("missing CRT folder"))?;
        let name = path.file_name().ok_or_else(|| fail("missing CRT name"))?;
        Ok(fs::canonicalize(folder)?
            .join(name)
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect())
    }
    let from = wide_path(from)?;
    let to = wide_path(to)?;
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

#[derive(Debug)]
pub struct StageError {
    code: &'static str,
    source: io::Error,
}
impl StageError {
    fn new(code: &'static str, source: io::Error) -> Self {
        Self { code, source }
    }

    pub fn code(&self) -> &'static str {
        self.code
    }
}
impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Unable to prepare standalone Speech Studio resources ({}): {}",
            self.code, self.source
        )
    }
}

fn crt(root: &Path, files: &[(&str, &[u8])]) -> Result<(), StageError> {
    crt_with(root, files, EMBEDDED_CRT_VERSION, publish_new)
}

fn crt_with(
    root: &Path,
    files: &[(&str, &[u8])],
    embedded: Option<version::Version>,
    mut publish_file: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), StageError> {
    if files.len() != CRT_NAMES.len()
        || files
            .iter()
            .zip(CRT_NAMES)
            .any(|((name, bytes), expected)| *name != expected || bytes.is_empty())
    {
        return Err(StageError::new(
            "crt_payload_invalid",
            fail("standalone Windows build has no approved VC++ runtime payload"),
        ));
    }
    let parent = root.join("models");
    let dir = parent.join("higgs-engine");
    let directory_error = |e| StageError::new("crt_directory_failed", e);
    mkdir(&parent).map_err(directory_error)?;
    mkdir(&dir).map_err(directory_error)?;
    // Raw-EXE launches can meet here before Tauri's single-instance plugin.
    // Keep an OS lock on a stable file through verification and publication.
    let locked = |e| StageError::new("crt_lock_failed", e);
    let path = dir.join(".standalone-crt.lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Opening the lock itself must not follow a junction/symlink.
        options.custom_flags(0x0020_0000).share_mode(0x0000_0003); // OPEN_REPARSE_POINT, SHARE_READ | SHARE_WRITE
    }
    let lock = options.open(&path).map_err(locked)?;
    let meta = lock.metadata().map_err(locked)?;
    if !meta.is_file() || reparse(&meta) || meta.len() != 0 {
        return Err(locked(fail("invalid standalone runtime lock file")));
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(locked(fail(
                    "another Speech Studio launch is preparing the runtime",
                )));
            }
            Err(fs::TryLockError::Error(e)) => return Err(locked(e)),
        }
    }

    let conflict = |e| StageError::new("crt_existing_conflict", e);
    let mut present = Vec::new();
    let mut differs = false;
    for &(name, bytes) in files {
        let path = dir.join(name);
        if regular(&path).map_err(conflict)? {
            differs |= !same(&path, bytes).map_err(conflict)?;
            present.push(name);
        }
    }
    if differs {
        if present.len() != files.len() {
            return Err(conflict(fail(
                "incomplete VC++ runtime differs from the embedded set. Use a fresh EXE folder or the regular Speech Studio installer",
            )));
        }
        let version = embedded.ok_or_else(|| conflict(fail("unknown embedded VC++ version")))?;
        return compatible_crt::verify(&dir, version).map_err(|e| {
            conflict(io::Error::other(format!(
                "{e}. Use a fresh EXE folder or the regular Speech Studio installer"
            )))
        });
    }
    if present.len() == files.len() {
        return Ok(());
    }
    let staged = |e| StageError::new("crt_staging_failed", e);
    let mut stage = Stage::new(&dir).map_err(staged)?;
    for &(name, bytes) in files {
        if !present.contains(&name) {
            stage.write(name, bytes).map_err(staged)?;
        }
    }
    // Complete verified files are immutable and can be reused after a crash.
    // Never delete a destination another process (or an installer) may use.
    let publish = (|| {
        for &(name, bytes) in files {
            let path = dir.join(name);
            if present.contains(&name) {
                continue;
            }
            match publish_file(&stage.path.join(name), &path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && same(&path, bytes)? => {}
                Err(e) => return Err(e),
            }
        }
        for &(name, bytes) in files {
            if !same(&dir.join(name), bytes)? {
                return Err(fail("published VC++ runtime changed during preparation"));
            }
        }
        Ok(())
    })();
    publish.map_err(|e| StageError::new("crt_publish_failed", e))
}

pub fn prepare(root: &Path, assets: &dyn tauri::Assets<tauri::Wry>) -> Result<PathBuf, StageError> {
    use tauri::utils::assets::AssetKey;
    check_ancestors(root).map_err(|e| StageError::new("root_invalid", e))?;
    let invalid_assets = |message| StageError::new("ui_assets_invalid", fail(message));
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    for (key, _) in assets.iter() {
        let name =
            relative(&key).ok_or_else(|| invalid_assets("embedded UI contains an invalid path"))?;
        let bytes = assets
            .get(&AssetKey::from(name))
            .ok_or_else(|| invalid_assets("embedded UI is unreadable"))?;
        total = total
            .checked_add(bytes.len())
            .ok_or_else(|| invalid_assets("embedded UI is oversized"))?;
        if files.len() >= MAX_ASSETS
            || total > MAX_UI_BYTES
            || files.insert(name.to_owned(), bytes.into_owned()).is_some()
        {
            return Err(invalid_assets("embedded UI is oversized or ambiguous"));
        }
    }
    // Publish the UI only when the CRT setup is valid as well.
    crt(root, EMBEDDED_CRT)?;
    ui(root, files).map_err(|e| StageError::new("ui_staging_failed", e))
}
pub fn available() -> bool {
    !EMBEDDED_CRT.is_empty()
}
/// Opt-in check is safe even if pointed at an installed app: it can only write
/// beside a single copied executable, in a real directory tree.
pub fn fresh_exe_root(exe: &Path) -> io::Result<&Path> {
    let root = exe
        .parent()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| fail("missing executable folder"))?;
    check_ancestors(root)?;
    if !regular(exe)? {
        return Err(fail("missing copied executable"));
    }
    let mut entries = fs::read_dir(root)?;
    if !matches!(entries.next(), Some(Ok(entry)) if entry.path() == exe) || entries.next().is_some()
    {
        return Err(fail("use a new folder with only the copied EXE"));
    }
    Ok(root)
}

pub fn verify_staged_crt(root: &Path) -> io::Result<usize> {
    let dir = root.join("models/higgs-engine");
    check_ancestors(&dir)?;
    if !available() {
        return Err(fail("no embedded CRT"));
    }
    for &(name, bytes) in EMBEDDED_CRT {
        if !same(&dir.join(name), bytes)? {
            return Err(fail("staged CRT differs from embedded CRT"));
        }
    }
    Ok(EMBEDDED_CRT.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "speech-standalone-{}-{}-{name}",
            std::process::id(),
            STAGES.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        root
    }
    #[test]
    fn check_executable_folder_accepts_only_a_fresh_copy() {
        let dir = scratch("check");
        let exe = dir.join("speech-studio.exe");
        assert!(fresh_exe_root(&exe).is_err());
        fs::write(&exe, b"fixture executable").unwrap();
        assert_eq!(fresh_exe_root(&exe).unwrap(), dir);
        let user = dir.join("workspace");
        fs::create_dir(&user).unwrap();
        assert!(fresh_exe_root(&exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"fixture executable");
        fs::remove_dir(&user).unwrap();
        fs::remove_file(&exe).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    fn assets(text: &str) -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([
            ("index.html".into(), text.as_bytes().to_vec()),
            ("assets/app.js".into(), b"script".to_vec()),
        ])
    }
    #[test]
    fn bounded_ui_generation_is_reused_and_changed_without_touching_installed_frontend() {
        let root = scratch("ui");
        let user = root.join("frontend/dist");
        fs::create_dir_all(&user).unwrap();
        fs::write(user.join("index.html"), b"installed").unwrap();
        let first = ui(&root, assets("first")).unwrap();
        assert_eq!(ui(&root, assets("first")).unwrap(), first);
        let second = ui(&root, assets("second")).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(first.join("index.html")).unwrap(), b"first");
        assert_eq!(fs::read(second.join("index.html")).unwrap(), b"second");
        assert_eq!(fs::read(user.join("index.html")).unwrap(), b"installed");
        let mut forged = assets("bad");
        forged.insert("../foreign.txt".into(), b"bad".to_vec());
        assert!(ui(&root, forged).is_err());
        assert!(!root.join("foreign.txt").exists());
        fs::write(second.join("index.html"), b"edited").unwrap();
        assert!(ui(&root, assets("second")).is_err());
    }
    #[test]
    fn publish_new_never_replaces_and_moves_complete_content() {
        let root = scratch("no-replace");
        let source = root.join("source");
        let dest = root.join("dest");
        fs::write(&source, b"new bytes").unwrap();
        fs::write(&dest, b"foreign bytes").unwrap();
        let collision = publish_new(&source, &dest).unwrap_err();
        assert_eq!(collision.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&source).unwrap(), b"new bytes");
        assert_eq!(fs::read(&dest).unwrap(), b"foreign bytes");
        fs::remove_file(&dest).unwrap();
        publish_new(&source, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new bytes");
        let _ = fs::remove_file(&source);
        fs::remove_file(&dest).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn crt_resumes_a_partial_publication_and_retry_preserves_unrelated_files() {
        let root = scratch("crt");
        let dir = root.join("models/higgs-engine");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("foreign.dll"), b"user library").unwrap();
        let files: Vec<_> = CRT_NAMES
            .iter()
            .map(|n| (*n, b"fixture microsoft dll".as_slice()))
            .collect();
        let mut n = 0;
        let failure = crt_with(&root, &files, None, |from, to| {
            n += 1;
            if n == 2 {
                Err(fail("simulated sharing violation"))
            } else {
                publish_new(from, to)
            }
        })
        .unwrap_err();
        assert_eq!(failure.code(), "crt_publish_failed");
        assert!(same(&dir.join(files[0].0), files[0].1).unwrap());
        assert!(files[1..].iter().all(|(name, _)| !dir.join(name).exists()));
        assert_eq!(fs::read(dir.join("foreign.dll")).unwrap(), b"user library");
        crt(&root, &files).unwrap();
        crt(&root, &files).unwrap();
        assert!(files
            .iter()
            .all(|(name, bytes)| same(&dir.join(name), bytes).unwrap()));
        assert_eq!(fs::read(dir.join("foreign.dll")).unwrap(), b"user library");
    }
    #[test]
    fn complete_but_corrupt_runtime_is_not_accepted_or_replaced() {
        let root = scratch("corrupt-full");
        let files: Vec<_> = CRT_NAMES
            .iter()
            .map(|n| (*n, b"fixture microsoft dll".as_slice()))
            .collect();
        crt(&root, &files).unwrap();
        let dir = root.join("models/higgs-engine");
        let changed = dir.join(CRT_NAMES[1]);
        let mut corrupt = files[1].1.to_vec();
        corrupt[0] ^= 1;
        fs::write(&changed, &corrupt).unwrap();
        let failure = crt(&root, &files).unwrap_err();
        assert_eq!(failure.code(), "crt_existing_conflict");
        assert_eq!(fs::read(changed).unwrap(), corrupt);
        assert!(same(&dir.join(CRT_NAMES[0]), files[0].1).unwrap());
    }

    #[test]
    fn simultaneous_startup_does_not_publish_while_another_writer_is_inside() {
        use std::{sync::mpsc, thread, time::Duration};

        let root = scratch("parallel");
        let files: Vec<_> = CRT_NAMES
            .iter()
            .map(|n| (*n, b"fixture microsoft dll".as_slice()))
            .collect();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        thread::scope(|scope| {
            let root_first = &root;
            let files_first = &files;
            let first = scope.spawn(move || {
                let mut n = 0;
                crt_with(root_first, files_first, None, |from, to| {
                    n += 1;
                    if n == 1 {
                        publish_new(from, to)?;
                        entered_tx.send(()).unwrap();
                        resume_rx.recv_timeout(Duration::from_secs(8)).unwrap();
                        return Ok(());
                    }
                    Err(fail("forced failure after installing one file"))
                })
            });
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let root = &root;
            let files = &files;
            scope.spawn(move || {
                let result = crt(root, files);
                done_tx.send(result).unwrap();
            });
            let while_locked = done_rx.recv_timeout(Duration::from_millis(100));
            resume_tx.send(()).unwrap();
            assert!(matches!(while_locked, Err(mpsc::RecvTimeoutError::Timeout)));
            assert_eq!(
                first.join().unwrap().unwrap_err().code(),
                "crt_publish_failed"
            );
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
        });
        let dir = root.join("models/higgs-engine");
        assert!(files
            .iter()
            .all(|(name, bytes)| same(&dir.join(name), bytes).unwrap()));
    }

    #[test]
    #[cfg(standalone_crt)]
    fn signed_runtime_must_be_complete_newer_and_unchanged() {
        let root = scratch("signed-crt");
        let dir = root.join("models/higgs-engine");
        crt(&root, EMBEDDED_CRT).unwrap();
        let actual = EMBEDDED_CRT_VERSION.unwrap();
        let older = [14, 0, 0, 0];
        // Simulate a previous release without checking a second kit into git.
        let previous: Vec<_> = CRT_NAMES
            .iter()
            .map(|n| (*n, b"previous".as_slice()))
            .collect();
        let check = |floor| {
            crt_with(&root, &previous, Some(floor), |_, _| {
                panic!("unexpected write")
            })
        };
        check(older).unwrap();
        assert_eq!(verify_staged_crt(&root).unwrap(), 6);
        for floor in [actual, [14, u16::MAX, 0, 0], [13, 0, 0, 0]] {
            assert_eq!(check(floor).unwrap_err().code(), "crt_existing_conflict");
        }
        let path = dir.join(CRT_NAMES[0]);
        let rejected = |bytes: &[u8], reason: &str| {
            fs::write(&path, bytes).unwrap();
            let error = check(older).unwrap_err();
            assert_eq!(error.code(), "crt_existing_conflict");
            assert!(error.to_string().contains(reason), "{error}");
            assert!(same(&path, bytes).unwrap());
        };
        rejected(EMBEDDED_CRT[1].1, "original filename");
        let mut damaged = EMBEDDED_CRT[0].1.to_vec();
        damaged[0x500] ^= 1;
        rejected(&damaged, "Authenticode");
        let pe = u32::from_le_bytes(damaged[60..64].try_into().unwrap()) as usize;
        damaged[pe + 4..pe + 6].copy_from_slice(&0x14cu16.to_le_bytes());
        rejected(&damaged, "x64");
        fs::remove_file(&path).unwrap();
        assert_eq!(check(older).unwrap_err().code(), "crt_existing_conflict");
        assert!(!path.exists());
        crt(&root, EMBEDDED_CRT).unwrap();
        assert_eq!(verify_staged_crt(&root).unwrap(), 6);
    }

    #[cfg(standalone_crt)]
    #[test]
    #[ignore = "requires SPEECH_STUDIO_TEST_NEWER_CRT containing a newer signed x64 VC++ 14 kit"]
    fn reuse_newer_signed_runtime_without_mixing_kits() {
        let source = PathBuf::from(std::env::var_os("SPEECH_STUDIO_TEST_NEWER_CRT").unwrap());
        let root = scratch("newer-crt");
        let dir = root.join("models/higgs-engine");
        fs::create_dir_all(&dir).unwrap();
        for name in CRT_NAMES {
            fs::copy(source.join(name), dir.join(name)).unwrap();
        }
        crt(&root, EMBEDDED_CRT).unwrap();
        assert!(verify_staged_crt(&root).is_err());
        for name in CRT_NAMES {
            assert!(same(&dir.join(name), &fs::read(source.join(name)).unwrap()).unwrap());
        }
        let (name, bytes) = EMBEDDED_CRT[5];
        fs::write(dir.join(name), bytes).unwrap();
        let err = crt(&root, EMBEDDED_CRT).unwrap_err();
        assert_eq!(err.code(), "crt_existing_conflict");
        let err = compatible_crt::verify(&dir, [14, 0, 0, 0]).unwrap_err();
        assert!(err.to_string().contains("mixed"), "{err}");
        assert!(same(&dir.join(name), bytes).unwrap());
    }

    #[test]
    fn partial_foreign_runtime_is_not_overwritten() {
        let root = scratch("foreign");
        let dir = root.join("models/higgs-engine");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CRT_NAMES[0]), b"other version").unwrap();
        let files: Vec<_> = CRT_NAMES
            .iter()
            .map(|n| (*n, b"fixture microsoft dll".as_slice()))
            .collect();
        assert!(crt(&root, &files).is_err());
        assert_eq!(fs::read(dir.join(CRT_NAMES[0])).unwrap(), b"other version");
        assert!(!dir.join(CRT_NAMES[1]).exists());
    }
}
