//! Pinned dictionary inputs for explicit retained-plan retries. This is not
//! the ordinary project cache: a same-size, same-stamp edit is still a change.
use super::{Compiled, SpeechPaths, pron_dict, stale, storage};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

// Raw JSON per file (global and local sidecar independently). The read-only
// retry holds only this buffer, not a parsed copy or a new compiled index.
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;
type Digest = Option<blake3::Hash>;

#[derive(Clone)]
pub(super) struct Pinned {
    files: [Digest; 2],
    // An idle editor may not keep an evicted dictionary index alive.
    rules: Weak<Compiled>,
}

fn files(p: &SpeechPaths, pid: &str) -> [PathBuf; 2] {
    [
        storage::dictionary_file(&p.workspace.join(pid)),
        pron_dict::global_path(&p.repo_root),
    ]
}

fn scan(
    path: &Path,
    mut consume: impl FnMut(&[u8]),
    cancelled: &dyn Fn() -> bool,
) -> Result<Digest, String> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(stale()),
    };
    let meta = f.metadata().map_err(|_| stale())?;
    if !meta.is_file() || meta.len() > MAX_JSON_BYTES {
        return Err(stale());
    }
    let mut f = f.take(MAX_JSON_BYTES + 1);
    let mut buf = [0; 64 * 1024];
    let mut digest = blake3::Hasher::new();
    loop {
        if cancelled() {
            return Err(stale());
        }
        let n = f.read(&mut buf).map_err(|_| stale())?;
        if n == 0 {
            return Ok(Some(digest.finalize()));
        }
        if f.limit() == 0 {
            return Err(stale());
        }
        digest.update(&buf[..n]);
        consume(&buf[..n]);
    }
}

fn read(path: &Path) -> Result<(Digest, Vec<u8>), String> {
    let mut bytes = Vec::new();
    let digest = scan(
        path,
        |chunk| bytes.extend_from_slice(chunk),
        &crate::jobs::cancelled,
    )?;
    Ok((digest, bytes))
}

impl Pinned {
    pub(super) fn capture(
        p: &SpeechPaths,
        pid: &str,
        effective_local: &[pron_dict::Entry],
    ) -> Result<(Vec<pron_dict::Entry>, Self), String> {
        let [local, global] = files(p, pid);
        let local_digest = {
            let (digest, raw) = read(&local)?;
            if digest.is_some() {
                let entries: Vec<pron_dict::Entry> =
                    serde_json::from_slice(&raw).map_err(|_| stale())?;
                if entries.as_slice() != effective_local {
                    // An old inline project can shadow a sidecar, or normal
                    // storage could have cached different bytes. In either
                    // case the ordinary fresh preview still works, but don't
                    // grant a replay proof for an ambiguous source.
                    return Err(stale());
                }
            }
            digest
        };
        let (global_digest, raw) = read(&global)?;
        let mut entries = effective_local.to_vec();
        if global_digest.is_some() {
            entries.extend(pron_dict::decode_global(&raw).map_err(|_| stale())?);
        }
        drop(raw);
        // At plan creation only. Keep a weak witness to the existing index,
        // not ownership beyond the normal cache's lifetime.
        let rules = Arc::downgrade(&pron_dict::compiled(&entries));
        Ok((
            entries,
            Self {
                files: [local_digest, global_digest],
                rules,
            },
        ))
    }

    pub(super) fn verify(
        &self,
        p: &SpeechPaths,
        pid: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<Compiled>, String> {
        // An evicted index requires an explicit fresh plan. A retry must
        // never rebuild it or consult the shared dictionary cache.
        let rules = self.rules.upgrade().ok_or_else(stale)?;
        self.verify_files(p, pid, cancelled)?;
        Ok(rules)
    }

    fn verify_files(
        &self,
        p: &SpeechPaths,
        pid: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        for (path, expected) in files(p, pid).iter().zip(&self.files) {
            if &scan(path, |_| (), cancelled)? != expected {
                return Err(stale());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_allow_inline_rules_but_an_ambiguous_legacy_sidecar_cannot_be_pinned() {
        let root = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            repo_root: root.path().to_owned(),
            workspace: root.path().join("workspace"),
            voices_dir: root.path().join("voices"),
            models_root: root.path().join("models"),
        };
        let entries = [pron_dict::Entry {
            id: "inline".into(),
            find: "stanza".into(),
            say: "line".into(),
            ..Default::default()
        }];
        let (effective, pinned) = Pinned::capture(&p, "fixture", &entries).unwrap();
        assert_eq!(effective.as_slice(), entries.as_slice());
        assert!(pinned.verify_files(&p, "fixture", &|| false).is_ok());

        let [local, _] = files(&p, "fixture");
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, b"[]").unwrap();
        assert!(pinned.verify_files(&p, "fixture", &|| false).is_err());
        assert!(Pinned::capture(&p, "fixture", &entries).is_err());
        let (effective, pinned) = Pinned::capture(&p, "fixture", &[]).unwrap();
        assert!(effective.is_empty());
        assert!(pinned.verify_files(&p, "fixture", &|| false).is_ok());
    }

    #[test]
    fn evicted_rules_refuse_replay_without_reading_or_recompiling_matching_files() {
        let root = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            repo_root: root.path().to_owned(),
            workspace: root.path().join("workspace"),
            voices_dir: root.path().join("voices"),
            models_root: root.path().join("models"),
        };
        let [local, _] = files(&p, "fixture");
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, b"[]").unwrap();
        let (_, mut pinned) = Pinned::capture(&p, "fixture", &[]).unwrap();

        // Model an evicted owner directly, without altering the process-wide
        // cache or racing other tests which build their own dictionaries.
        pinned.rules = Weak::new();
        assert_eq!(pinned.rules.strong_count(), 0);
        assert!(pinned.verify_files(&p, "fixture", &|| false).is_ok());
        let entered_read = std::cell::Cell::new(false);
        assert!(
            pinned
                .verify(&p, "fixture", &|| {
                    entered_read.set(true);
                    false
                })
                .is_err()
        );
        assert!(!entered_read.get());
    }
}
