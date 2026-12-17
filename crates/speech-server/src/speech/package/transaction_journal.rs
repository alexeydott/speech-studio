//! Scratch-only: immutable package transaction decisions, not live archive wiring.
//! The caller owns stage sealing, namespace reservations and all reader visibility.
use serde::{Deserialize, Serialize};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const SCHEMA: u32 = 1;
const MAX_RECORD: usize = 1024 * 1024;
const MAX_VOICES: usize = 4096;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Id(String);

impl Id {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
    pub(crate) fn new() -> Self {
        Self(uuid::Uuid::new_v4().simple().to_string())
    }

    pub(crate) fn validate(&self) -> io::Result<()> {
        let id = uuid::Uuid::parse_str(&self.0).map_err(|_| invalid("invalid object ID"))?;
        if id.get_version_num() != 4
            || id.get_variant() != uuid::Variant::RFC4122
            || self.0 != id.simple().to_string()
        {
            return Err(invalid("noncanonical object ID"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArtifactReceipt {
    pub(crate) id: Id,
    pub(crate) bytes: u64,
    pub(crate) sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub(crate) schema: u32,
    pub(crate) tx: Id,
    pub(crate) placement_sha: [u8; 32],
    // These are store-relative object IDs; no journal input composes file paths
    // other than the validated transaction ID in the journal's own directory.
    pub(crate) workspace_project: ArtifactReceipt,
    pub(crate) library_voices: Vec<ArtifactReceipt>,
}

impl Manifest {
    fn validate(&self, tx: &Id) -> io::Result<()> {
        self.tx.validate()?;
        if self.schema != SCHEMA || self.tx != *tx || self.library_voices.len() > MAX_VOICES {
            return Err(invalid("invalid archive transaction manifest"));
        }
        for item in std::iter::once(&self.workspace_project).chain(&self.library_voices) {
            item.id.validate()?;
            if item.bytes == 0 {
                return Err(invalid("empty staged artifact receipt"));
            }
        }
        if self
            .library_voices
            .windows(2)
            .any(|pair| pair[0].id >= pair[1].id)
        {
            return Err(invalid("voice receipts must be unique and ordered"));
        }
        Ok(())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Decision {
    Absent,
    Prepared(Manifest),
    Committed(Manifest),
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes directory junctions; symlink_metadata alone also needs this.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) struct Journal {
    root: PathBuf,
}

impl Journal {
    // Requires an already provisioned app-owned private directory; callers
    // must protect its ancestors and require a supported local filesystem.
    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(root)?;
        if !metadata.is_dir() || reparse(&metadata) {
            return Err(invalid("journal root is not a private directory"));
        }
        Ok(Self { root: root.into() })
    }

    fn lock(&self, shared: bool) -> io::Result<File> {
        let path = self.root.join("journal.lock");
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() || reparse(&meta) => {
                return Err(invalid("invalid journal lock file"))
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        // Never unlink/replace this file: every process locks the same object.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if shared {
            file.lock_shared()?;
        } else {
            file.lock()?;
        }
        Ok(file)
    }

    fn record_path(&self, tx: &Id, committed: bool) -> PathBuf {
        let suffix = if committed { "committed" } else { "prepared" };
        self.root.join(format!("{}.{suffix}.json", tx.0))
    }

    fn read_record(&self, tx: &Id, committed: bool) -> io::Result<Option<Manifest>> {
        let path = self.record_path(tx, committed);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !metadata.is_file() || reparse(&metadata) || metadata.len() > MAX_RECORD as u64 {
            return Err(invalid("invalid journal record file"));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_RECORD as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_RECORD {
            return Err(invalid("bounded journal record exceeds limit"));
        }
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid journal record body"))?;
        manifest.validate(tx)?;
        Ok(Some(manifest))
    }

    fn decision_locked(&self, tx: &Id) -> io::Result<Decision> {
        tx.validate()?;
        let prepared = self.read_record(tx, false)?;
        let committed = self.read_record(tx, true)?;
        match (prepared, committed) {
            (None, None) => Ok(Decision::Absent),
            (Some(manifest), None) => Ok(Decision::Prepared(manifest)),
            (Some(prepared), Some(committed)) if prepared == committed => {
                Ok(Decision::Committed(committed))
            }
            _ => Err(invalid("commit does not match prepared transaction")),
        }
    }

    pub(crate) fn decision(&self, tx: &Id) -> io::Result<Decision> {
        let _lock = self.lock(true)?;
        self.decision_locked(tx)
    }

    fn write_record(&self, manifest: &Manifest, committed: bool) -> io::Result<()> {
        let bytes =
            serde_json::to_vec(manifest).map_err(|_| invalid("invalid receipt serialization"))?;
        if bytes.len() > MAX_RECORD {
            return Err(invalid("bounded journal record exceeds limit"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        publish_record(
            temp.into_temp_path(),
            &self.record_path(&manifest.tx, committed),
            &self.root,
        )
    }

    pub(crate) fn prepare(&self, manifest: &Manifest) -> io::Result<()> {
        manifest.validate(&manifest.tx)?;
        let _lock = self.lock(false)?;
        match self.decision_locked(&manifest.tx)? {
            Decision::Absent => self.write_record(manifest, false),
            Decision::Prepared(existing) | Decision::Committed(existing)
                if existing == *manifest =>
            {
                Ok(())
            }
            _ => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "different import manifest for transaction",
            )),
        }
    }

    pub(crate) fn commit(
        &self,
        tx: &Id,
        verify_seal: impl FnOnce(&Manifest) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let _lock = self.lock(false)?;
        match self.decision_locked(tx)? {
            Decision::Absent => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no prepared transaction",
            )),
            Decision::Committed(manifest) => Ok(manifest),
            Decision::Prepared(manifest) => {
                // Short validation only; the transaction caller must hold
                // namespace ownership and seal stages before entering here.
                verify_seal(&manifest)?;
                self.write_record(&manifest, true)?;
                Ok(manifest)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn recover(
        &self,
        tx: &Id,
        forward: impl FnOnce(&Manifest) -> io::Result<()>,
    ) -> io::Result<Decision> {
        let decision = self.decision(tx)?;
        if let Decision::Committed(manifest) = &decision {
            // Decisions are immutable. The forward materializer separately
            // owns OS namespace locking and id-independent no-clobber checks.
            forward(manifest)?;
        }
        Ok(decision)
    }
}

fn publish_record(source: tempfile::TempPath, target: &Path, _root: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        let utf16 = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let source_wide = utf16(source.as_ref());
        let target_wide = utf16(target);
        // Existing storage::replace_file uses the same primitive. Deliberately
        // omit REPLACE_EXISTING and COPY_ALLOWED; both paths are in one directory.
        if unsafe {
            MoveFileExW(
                source_wide.as_ptr(),
                target_wide.as_ptr(),
                MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(&source, target)?;
        File::open(_root)?.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt() -> ArtifactReceipt {
        ArtifactReceipt {
            id: Id::new(),
            bytes: 42,
            sha256: [0x42; 32],
        }
    }

    fn fixture() -> Manifest {
        Manifest {
            schema: SCHEMA,
            tx: Id::new(),
            placement_sha: [0; 32],
            workspace_project: receipt(),
            library_voices: vec![receipt()],
        }
    }

    #[test]
    fn archive_journal_commit_survives_reopen_and_forward_is_retryable() {
        let dir = tempfile::tempdir().unwrap();
        let draft = fixture();
        let journal = Journal::open(dir.path()).unwrap();
        assert_eq!(journal.decision(&draft.tx).unwrap(), Decision::Absent);
        journal.prepare(&draft).unwrap();
        journal.prepare(&draft).unwrap();
        assert!(journal
            .commit(&draft.tx, |_| Err(invalid("injected stale seal")))
            .is_err());
        assert_eq!(
            journal.recover(&draft.tx, |_| panic!("invisible")).unwrap(),
            Decision::Prepared(draft.clone())
        );
        assert_eq!(
            journal
                .commit(&draft.tx, |candidate| {
                    assert_eq!(*candidate, draft);
                    Ok(())
                })
                .unwrap(),
            draft
        );
        drop(journal);

        let reopened = Journal::open(dir.path()).unwrap();
        assert_eq!(
            reopened
                .commit(&draft.tx, |_| panic!("already committed"))
                .unwrap(),
            draft
        );
        assert!(reopened
            .recover(&draft.tx, |_| Err(invalid(
                "injected materialization failure"
            )))
            .is_err());
        assert_eq!(
            reopened.decision(&draft.tx).unwrap(),
            Decision::Committed(draft.clone())
        );
        assert_eq!(
            reopened
                .recover(&draft.tx, |candidate| {
                    assert_eq!(*candidate, draft);
                    Ok(())
                })
                .unwrap(),
            Decision::Committed(draft)
        );
    }

    #[test]
    fn archive_journal_refuses_malformed_inconsistent_or_unowned_records() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::open(dir.path()).unwrap();
        let mut draft = fixture();
        let mut unsupported = draft.clone();
        unsupported.schema += 1;
        assert!(journal.prepare(&unsupported).is_err());
        assert!(journal.decision(&Id("../external".into())).is_err());
        let mut duplicate = draft.clone();
        duplicate
            .library_voices
            .push(duplicate.library_voices[0].clone());
        assert!(journal.prepare(&duplicate).is_err());
        journal.prepare(&draft).unwrap();
        draft.workspace_project.sha256 = [0x23; 32];
        assert_eq!(
            journal.prepare(&draft).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let path = journal.record_path(&draft.tx, true);
        fs::write(&path, serde_json::to_vec(&draft).unwrap()).unwrap();
        assert!(journal.decision(&draft.tx).is_err());
        File::create(path)
            .unwrap()
            .set_len(MAX_RECORD as u64 + 1)
            .unwrap();
        assert!(journal.decision(&draft.tx).is_err());
    }

    #[test]
    fn archive_journal_immutable_publication_never_clobbers_a_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::open(dir.path()).unwrap();
        let draft = fixture();
        journal.write_record(&draft, false).unwrap();
        let mut conflicting = draft.clone();
        conflicting.library_voices.clear();
        assert!(journal.write_record(&conflicting, false).is_err());
        assert_eq!(journal.read_record(&draft.tx, false).unwrap(), Some(draft));
    }

    const CHILD_ROOT: &str = "SPEECH_TEST_ARCHIVE_JOURNAL_CHILD_ROOT";

    #[test]
    fn archive_journal_child_writer() {
        let Some(root) = std::env::var_os(CHILD_ROOT) else {
            return;
        };
        let root = PathBuf::from(root);
        let journal = Journal::open(&root).unwrap();
        fs::write(root.join("child-started"), b"starting").unwrap();
        let _lock = journal.lock(false).unwrap();
        fs::write(root.join("child-acquired"), b"acquired").unwrap();
    }

    #[test]
    fn archive_journal_lock_blocks_another_process() {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::open(dir.path()).unwrap();
        let lock = journal.lock(false).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(
                module_path!()
                    .strip_prefix("speech_server::")
                    .unwrap_or(module_path!())
                    .to_owned()
                    + "::archive_journal_child_writer",
            )
            .env(CHILD_ROOT, dir.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(8);
        while !dir.path().join("child-started").exists() && Instant::now() < until {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let started = dir.path().join("child-started").exists();
        // Give the independent process time to attempt the held lock.
        std::thread::sleep(Duration::from_millis(100));
        let blocked =
            !dir.path().join("child-acquired").exists() && child.try_wait().unwrap().is_none();
        drop(lock);
        let until = Instant::now() + Duration::from_secs(8);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= until {
                let _ = child.kill();
                let _ = child.wait();
                panic!("independent journal writer did not resume");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(started && blocked && dir.path().join("child-acquired").exists());
    }

    /// Child deliberately remains alive immediately after commit. Parent kills it to
    /// exercise reopen recovery without relying on process destructors.
    #[test]
    fn archive_journal_child_commit() {
        let Some(root) = std::env::var_os(CHILD_ROOT) else {
            return;
        };
        let root = PathBuf::from(root);
        let journal = Journal::open(&root).unwrap();
        let tx = Id(fs::read_to_string(root.join("test-operation")).unwrap());
        journal.commit(&tx, |_| Ok(())).unwrap();
        fs::write(root.join("child-committed"), b"committed").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(30));
        panic!("parent should kill child after durable commit");
    }

    #[test]
    fn archive_journal_recovers_after_committing_process_is_killed() {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::open(dir.path()).unwrap();
        let draft = fixture();
        journal.prepare(&draft).unwrap();
        fs::write(dir.path().join("test-operation"), &draft.tx.0).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(
                module_path!()
                    .strip_prefix("speech_server::")
                    .unwrap_or(module_path!())
                    .to_owned()
                    + "::archive_journal_child_commit",
            )
            .env(CHILD_ROOT, dir.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(8);
        while !dir.path().join("child-committed").exists() && Instant::now() < until {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let committed = dir.path().join("child-committed").exists();
        let killed = child.kill().is_ok();
        let status = child.wait().unwrap();
        assert!(committed && killed && !status.success());
        drop(journal);

        let reopened = Journal::open(dir.path()).unwrap();
        assert_eq!(
            reopened
                .recover(&draft.tx, |candidate| {
                    assert_eq!(*candidate, draft);
                    Ok(())
                })
                .unwrap(),
            Decision::Committed(draft)
        );
    }
}
