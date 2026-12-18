//! Bounded Windows inventory-only digest cache for the optional Drama DLL.

use super::{lock, sha256_open_file, File, FileSpec, Mutex, Path};
use std::fs::OpenOptions;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::{
    FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_ID_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_READ,
};

const VERIFY_EVERY: Duration = Duration::from_secs(30);
static CURRENT: Mutex<Option<CachedDigest>> = Mutex::new(None);

#[derive(PartialEq, Eq)]
struct FileStamp {
    volume: u64,
    id: [u8; 16],
    created: i64,
    changed: i64,
    written: i64,
    size: u64,
}

struct CachedDigest {
    stamp: FileStamp,
    digest: String,
    verified: Instant,
}

fn file_stamp(file: &File, size: u64) -> Option<FileStamp> {
    let mut basic = FILE_BASIC_INFO::default();
    let mut identity = FILE_ID_INFO::default();
    // SAFETY: the live read handle is valid for both calls; each class
    // receives a writable buffer of its exact documented layout and size.
    let available = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut identity).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            ) != 0
    };
    // Without change time and stable identity, e.g. on some portable
    // volumes, fall back to a real hash rather than trusting write time.
    (available && basic.ChangeTime > 0 && identity.FileId.Identifier != [0; 16]).then_some(
        FileStamp {
            volume: identity.VolumeSerialNumber,
            id: identity.FileId.Identifier,
            created: basic.CreationTime,
            changed: basic.ChangeTime,
            written: basic.LastWriteTime,
            size,
        },
    )
}

/// Cheap revision for an already-open file; not evidence of contents.
pub fn windows_file_revision(file: &File) -> Option<String> {
    let s = file_stamp(file,file.metadata().ok()?.len())?;
    Some(format!("{:x}-{:x?}-{:x}-{:x}-{:x}-{:x}",s.volume,s.id,s.created,s.changed,s.written,s.size))
}

fn read_digest(file: &mut File) -> Option<String> {
    sha256_open_file(file, &|| false, &|_| {}).ok().flatten()
}

fn inventory_digest(
    path: &Path,
    expected_size: u64,
    cache: &Mutex<Option<CachedDigest>>,
    hash: impl FnOnce(&mut File) -> Option<String>,
) -> Option<String> {
    // Do not share writes while verifying. Share delete so a checked staged
    // replacement can still publish; the next poll sees the new file ID.
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() != expected_size {
        return None;
    }
    let Some(stamp) = file_stamp(&file, metadata.len()) else {
        return hash(&mut file);
    };
    let mut cache = lock(cache);
    if let Some(entry) = cache
        .as_ref()
        .filter(|entry| entry.stamp == stamp && entry.verified.elapsed() < VERIFY_EVERY)
    {
        return Some(entry.digest.clone());
    }
    let digest = hash(&mut file)?;
    if file_stamp(&file, file.metadata().ok()?.len()).as_ref() != Some(&stamp) {
        return None;
    }
    *cache = Some(CachedDigest {
        stamp,
        digest: digest.clone(),
        verified: Instant::now(),
    });
    Some(digest)
}

pub(super) fn bytes_match(path: &Path, spec: &FileSpec) -> bool {
    inventory_digest(path, spec.size, &CURRENT, read_digest)
        .is_some_and(|digest| digest == spec.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn polling_hashes_an_unchanged_dll_once_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drama_engine.dll");
        std::fs::write(&path, b"next").unwrap();
        let can_cache = file_stamp(&File::open(&path).unwrap(), 4).is_some();
        let cache = Mutex::new(None);
        let reads = Cell::new(0);
        let read = || {
            inventory_digest(&path, 4, &cache, |file| {
                reads.set(reads.get() + 1);
                read_digest(file)
            })
            .unwrap()
        };
        assert_eq!(read(), read());
        assert_eq!(
            reads.get(),
            if can_cache { 1 } else { 2 },
            "unsupported volumes must hash freshly"
        );
        if let Some(entry) = lock(&cache).as_mut() {
            entry.verified -= VERIFY_EVERY;
        }
        assert!(!read().is_empty());
        assert_eq!(reads.get(), if can_cache { 2 } else { 3 });
    }

    #[test]
    fn polling_notices_same_size_write_with_restored_mtime_and_atomic_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drama_engine.dll");
        std::fs::write(&path, b"next").unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        let cache = Mutex::new(None);
        let read = || inventory_digest(&path, 4, &cache, read_digest).unwrap();
        let original = read();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, b"prev").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
        assert_ne!(
            original,
            read(),
            "same size and restored data mtime are not enough"
        );
        let replacement = dir.path().join("replacement.dll");
        std::fs::write(&replacement, b"next").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        std::fs::rename(replacement, &path).unwrap();
        assert_eq!(original, read());
    }
}
