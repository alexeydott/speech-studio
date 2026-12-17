//! Cross-process authority and namespace visibility for paired archive imports.
//! Product package publication and reader/writer callers must all use these gates.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[path = "package/transaction_journal.rs"]
pub(crate) mod journal;

const PRIVATE: &str = ".speech-archive-import";
const PROJECT_CLAIMS: &str = "project-claims";
const LOCK: &str = "namespace.lock";
const INDEX: &str = "placements.json";
const MAX_INDEX: u64 = 4 * 1024 * 1024;
const MAX_RECORD: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ImportVisibility {
    Legacy,
    Pending,
    Ready,
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveStores {
    workspace: PathBuf,
    library: PathBuf,
}

pub(crate) struct NamespaceGuard {
    root: PathBuf,
    _lock: File,
}

pub(crate) struct ReadScope<'a> {
    workspace: Option<&'a Path>,
    root: &'a Path,
    index: PlacementIndex,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Placement {
    pub(crate) tx: journal::Id,
    pub(crate) workspace_key: String,
    pub(crate) pid: String,
    pub(crate) voices: Vec<String>,
    pub(crate) reused: Vec<String>,
    pub(crate) request_key: Option<String>,
    pub(crate) returned_voices: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PlacementIndex {
    pending: Vec<Placement>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ProjectClaim {
    tx: journal::Id,
    pid: String,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    tx: journal::Id,
    placement_sha: [u8; 32],
    commit_sha: [u8; 32],
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn interrupted() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "archive publication changed during the read; retry",
    )
}

fn safe_metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(invalid("archive authority refuses reparse paths"));
                }
            }
            if meta.file_type().is_symlink() {
                return Err(invalid("archive authority refuses symbolic links"));
            }
            Ok(Some(meta))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn existing_directory(path: &Path) -> io::Result<bool> {
    match safe_metadata(path)? {
        Some(meta) if !meta.is_dir() => {
            Err(invalid("archive authority location is not a directory"))
        }
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

fn document<T: for<'a> Deserialize<'a>>(path: &Path, max: u64) -> io::Result<Option<T>> {
    let Some(meta) = safe_metadata(path)? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > max {
        return Err(invalid("invalid archive authority record file"));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(invalid("archive authority record exceeds limit"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("invalid archive authority record"))
}

fn serialize<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| invalid("cannot encode archive authority record"))
}

fn record_sha<T: Serialize>(value: &T) -> io::Result<[u8; 32]> {
    Ok(Sha256::digest(serialize(value)?).into())
}

pub(crate) fn voice_slot(name: &str) -> String {
    name.trim().trim_end_matches(['.', ' ']).to_uppercase()
}

fn validate_pid(pid: &str) -> io::Result<()> {
    if !crate::platform::workspace::is_pid(pid) {
        return Err(invalid("invalid archive project id"));
    }
    Ok(())
}

pub(crate) fn workspace_key(workspace: &Path) -> io::Result<String> {
    let path = fs::canonicalize(workspace)?;
    let mut hash = Sha256::new();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for code in path.as_os_str().encode_wide() {
            hash.update(code.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        hash.update(path.as_os_str().as_bytes());
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn validate_placement(p: &Placement) -> io::Result<()> {
    p.tx.validate()?;
    validate_pid(&p.pid)?;
    if p.workspace_key.len() != 64 || !p.workspace_key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("invalid archive workspace identity"));
    }
    if p.request_key
        .as_ref()
        .is_some_and(|key| key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()))
        || p.returned_voices
            .iter()
            .any(|name| !p.voices.contains(name))
    {
        return Err(invalid("invalid archive request receipt"));
    }
    let mut aliases = std::collections::BTreeSet::new();
    if p.voices.iter().chain(&p.reused).any(|name| {
        crate::voices::check_name(name).as_deref() != Ok(name.as_str())
            || !aliases.insert(voice_slot(name))
    }) {
        return Err(invalid("invalid or duplicate pending voice name"));
    }
    Ok(())
}

fn placement_aliases(p: &Placement) -> std::collections::HashSet<String> {
    p.voices
        .iter()
        .chain(&p.reused)
        .flat_map(|name| crate::voices::namespace::voice_alias_slots(name))
        .collect()
}

fn read_index(root: &Path) -> io::Result<PlacementIndex> {
    let index: PlacementIndex = document(&root.join(INDEX), MAX_INDEX)?.unwrap_or_default();
    let mut txs = std::collections::BTreeSet::new();
    let mut projects = std::collections::BTreeSet::new();
    let mut voices = std::collections::HashSet::new();
    for placement in &index.pending {
        validate_placement(placement)?;
        if !txs.insert(&placement.tx)
            || !projects.insert((&placement.workspace_key, placement.pid.to_ascii_uppercase()))
            || !voices.is_disjoint(&placement_aliases(placement))
        {
            return Err(invalid("conflicting archive namespace reservations"));
        }
        voices.extend(placement_aliases(placement));
    }
    Ok(index)
}

fn project_claim_path(workspace: &Path, pid: &str) -> io::Result<PathBuf> {
    validate_pid(pid)?;
    Ok(workspace
        .join(PRIVATE)
        .join(PROJECT_CLAIMS)
        .join(format!("{}.json", pid.to_ascii_lowercase())))
}

fn read_project_claim(workspace: &Path, pid: &str) -> io::Result<Option<ProjectClaim>> {
    let path = project_claim_path(workspace, pid)?;
    for dir in [
        workspace.join(PRIVATE),
        workspace.join(PRIVATE).join(PROJECT_CLAIMS),
    ] {
        if !existing_directory(&dir)? {
            return Ok(None);
        }
    }
    let claim: Option<ProjectClaim> = document(&path, MAX_RECORD)?;
    if let Some(claim) = &claim {
        claim.tx.validate()?;
        if !claim.pid.eq_ignore_ascii_case(pid) {
            return Err(invalid("project reservation identity mismatch"));
        }
    }
    Ok(claim)
}

fn complete(root: &Path, p: &Placement) -> io::Result<bool> {
    let completions = root.join("complete");
    if !existing_directory(&completions)? {
        return Ok(false);
    }
    let Some(receipt) = document::<Completion>(
        &completions.join(format!("{}.json", p.tx.as_str())),
        MAX_RECORD,
    )?
    else {
        return Ok(false);
    };
    let decision = journal::Journal::open(&root.join("decisions"))?.decision(&p.tx)?;
    let journal::Decision::Committed(manifest) = decision else {
        return Err(invalid("archive completion without authoritative commit"));
    };
    if receipt.tx != p.tx
        || receipt.placement_sha != record_sha(p)?
        || manifest.placement_sha != receipt.placement_sha
        || receipt.commit_sha != record_sha(&manifest)?
    {
        return Err(invalid(
            "archive completion does not match the paired commit",
        ));
    }
    Ok(true)
}

impl ArchiveStores {
    pub(crate) fn open(workspace: &Path, library: &Path) -> io::Result<Self> {
        if workspace.as_os_str().is_empty() || library.as_os_str().is_empty() {
            return Err(invalid("archive stores need explicitly configured roots"));
        }
        Ok(Self {
            workspace: workspace.into(),
            library: library.into(),
        })
    }

    pub(crate) fn with_read_scope<T>(
        &self,
        read: impl FnOnce(&ReadScope<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        read_scope(Some(&self.workspace), &self.library, read)
    }

    pub(crate) fn project_visibility(&self, pid: &str) -> io::Result<ImportVisibility> {
        self.with_read_scope(|scope| scope.project(pid))
    }

    pub(crate) fn voice_visibility(&self, name: &str) -> io::Result<ImportVisibility> {
        self.with_read_scope(|scope| scope.voice(name))
    }

    pub(crate) fn lock_namespace(&self) -> io::Result<NamespaceGuard> {
        lock_voice_namespace(&self.library)
    }
}

fn read_scope<T>(
    workspace: Option<&Path>,
    library: &Path,
    read: impl FnOnce(&ReadScope<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let root = library.join(PRIVATE);
    if !existing_directory(&root)? {
        let value = read(&ReadScope {
            workspace,
            root: &root,
            index: PlacementIndex::default(),
        })?;
        // A creator may have raced the read. Never return the raw result if an
        // authority appeared during it; retry under the stable lock.
        if existing_directory(&root)? {
            return Err(interrupted());
        }
        return Ok(value);
    }
    let lock = root.join(LOCK);
    let Some(meta) = safe_metadata(&lock)? else {
        return Err(interrupted());
    };
    if !meta.is_file() {
        return Err(invalid("invalid archive namespace lock"));
    }
    let file = OpenOptions::new().read(true).write(true).open(lock)?;
    file.lock_shared()?;
    read(&ReadScope {
        workspace,
        root: &root,
        index: read_index(&root)?,
    })
}

impl ReadScope<'_> {
    pub(crate) fn project(&self, pid: &str) -> io::Result<ImportVisibility> {
        let workspace = self
            .workspace
            .ok_or_else(|| invalid("unbound project visibility check"))?;
        let Some(claim) = read_project_claim(workspace, pid)? else {
            return Ok(ImportVisibility::Legacy);
        };
        let key = workspace_key(workspace)?;
        let Some(p) = self
            .index
            .pending
            .iter()
            .find(|p| p.tx == claim.tx && p.pid == claim.pid && p.workspace_key == key)
        else {
            return Ok(ImportVisibility::Pending);
        };
        Ok(if complete(self.root, p)? {
            ImportVisibility::Ready
        } else {
            ImportVisibility::Pending
        })
    }

    pub(crate) fn voice(&self, name: &str) -> io::Result<ImportVisibility> {
        let aliases = crate::voices::namespace::voice_alias_slots(name);
        let Some(p) = self.index.pending.iter().find(|p| {
            p.voices.iter().any(|name| {
                !aliases.is_disjoint(&crate::voices::namespace::voice_alias_slots(name))
            })
        }) else {
            return Ok(ImportVisibility::Legacy);
        };
        Ok(if complete(self.root, p)? {
            ImportVisibility::Ready
        } else {
            ImportVisibility::Pending
        })
    }
}

pub(crate) fn with_voice_read_scope<T>(
    library: &Path,
    read: impl FnOnce(&ReadScope<'_>) -> io::Result<T>,
) -> io::Result<T> {
    read_scope(None, library, read)
}

pub(crate) fn voice_visibility_at(library: &Path, name: &str) -> io::Result<ImportVisibility> {
    with_voice_read_scope(library, |scope| scope.voice(name))
}

pub(crate) fn project_visibility_unbound(
    workspace: &Path,
    pid: &str,
) -> io::Result<ImportVisibility> {
    Ok(if read_project_claim(workspace, pid)?.is_some() {
        ImportVisibility::Pending
    } else {
        ImportVisibility::Legacy
    })
}

pub(crate) fn with_project_read_scope_unbound<T>(
    workspace: &Path,
    pid: &str,
    read: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    if project_visibility_unbound(workspace, pid)? == ImportVisibility::Pending {
        return Err(interrupted());
    }
    let value = read()?;
    if project_visibility_unbound(workspace, pid)? == ImportVisibility::Pending {
        return Err(interrupted());
    }
    Ok(value)
}

pub(crate) fn lock_voice_namespace(library: &Path) -> io::Result<NamespaceGuard> {
    fs::create_dir_all(library)?;
    let root = library.join(PRIVATE);
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !existing_directory(&root)? {
        return Err(invalid("invalid archive authority location"));
    }
    let lock = root.join(LOCK);
    if safe_metadata(&lock)?.is_some_and(|meta| !meta.is_file()) {
        return Err(invalid("invalid archive namespace lock"));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    file.lock()?;
    Ok(NamespaceGuard { root, _lock: file })
}

impl NamespaceGuard {
    pub(crate) fn voice_claimed(&self, name: &str) -> io::Result<bool> {
        self.any_voice_claimed(&[name])
    }

    pub(crate) fn project_claimed(&self, workspace: &Path, pid: &str) -> io::Result<bool> {
        Ok(read_project_claim(workspace, pid)?.is_some())
    }
}
fn ensure_private(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let dir = parent.join(name);
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !existing_directory(&dir)? {
        return Err(invalid("invalid private archive directory"));
    }
    Ok(dir)
}

fn persist_document<T: Serialize>(
    target: &Path,
    value: &T,
    replace: bool,
    max: u64,
) -> io::Result<()> {
    let bytes = serialize(value)?;
    if bytes.len() as u64 > max {
        return Err(invalid("archive authority record exceeds limit"));
    }
    persist_bytes(target, &bytes, replace, || Ok(()))
}

/// Publish an already validated private record only after its complete bytes
/// have been flushed. Never expose a truncated final-name token on interruption.
pub(super) fn persist_bytes(
    target: &Path,
    bytes: &[u8],
    replace: bool,
    before_install: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let dir = target
        .parent()
        .ok_or_else(|| invalid("invalid archive authority destination"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    use std::io::Write;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    before_install()?;
    let temp_path = temp.into_temp_path();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let utf16 = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        let source = utf16(temp_path.as_ref());
        let target = utf16(target);
        let flags = MOVEFILE_WRITE_THROUGH
            | if replace {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(windows))]
    {
        if replace {
            fs::rename(&temp_path, target)?;
        } else {
            fs::hard_link(&temp_path, target)?;
        }
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

impl NamespaceGuard {
    /// Leases are private metadata. The caller must compute name allocation from
    /// the actual raw namespace while holding this same guard.
    pub(crate) fn reserve(
        &self,
        workspace: &Path,
        pid: &str,
        tx: journal::Id,
        voices: Vec<String>,
        reused: Vec<String>,
        request_key: Option<String>,
        returned_voices: Vec<String>,
    ) -> io::Result<Placement> {
        validate_pid(pid)?;
        fs::create_dir_all(workspace)?;
        let placement = Placement {
            tx,
            workspace_key: workspace_key(workspace)?,
            pid: pid.into(),
            voices,
            reused,
            request_key,
            returned_voices,
        };
        validate_placement(&placement)?;
        if self.project_claimed(workspace, pid)? || safe_metadata(&workspace.join(pid))?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "project archive destination already reserved",
            ));
        }
        let mut index = read_index(&self.root)?;
        let new_names = placement_aliases(&placement);
        if index.pending.iter().any(|entry| {
            entry.tx == placement.tx
                || (entry.workspace_key == placement.workspace_key
                    && entry.pid.eq_ignore_ascii_case(&placement.pid))
                || (entry.workspace_key == placement.workspace_key
                    && placement.request_key.is_some()
                    && entry.request_key == placement.request_key)
                || !placement_aliases(entry).is_disjoint(&new_names)
        }) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "voice archive namespace already reserved",
            ));
        }
        let private = ensure_private(workspace, PRIVATE)?;
        let _claims = ensure_private(&private, PROJECT_CLAIMS)?;
        index.pending.push(placement.clone());
        persist_document(&self.root.join(INDEX), &index, true, MAX_INDEX)?;
        // Both readers see a reservation before any physical adoption. A
        // persisted index with missing local claim is unfinished; never publish.
        persist_document(
            &project_claim_path(workspace, pid)?,
            &ProjectClaim {
                tx: placement.tx.clone(),
                pid: pid.into(),
            },
            false,
            MAX_RECORD,
        )?;
        Ok(placement)
    }

    pub(super) fn pending_request(
        &self,
        workspace: &Path,
        key: &str,
    ) -> io::Result<Option<Placement>> {
        let binding = workspace_key(workspace)?;
        Ok(read_index(&self.root)?
            .pending
            .into_iter()
            .find(|p| p.workspace_key == binding && p.request_key.as_deref() == Some(key)))
    }

    pub(crate) fn journal(&self) -> io::Result<journal::Journal> {
        journal::Journal::open(&ensure_private(&self.root, "decisions")?)
    }
}

#[cfg(test)]
pub(crate) fn reserve_fixture_pending(
    stores: &ArchiveStores,
    pid: &str,
    voices: &[&str],
) -> io::Result<()> {
    stores.lock_namespace()?.reserve(
        &stores.workspace,
        pid,
        journal::Id::new(),
        voices.iter().map(|name| name.to_string()).collect(),
        Vec::new(),
        None,
        Vec::new(),
    )?;
    Ok(())
}
impl ArchiveStores {
    pub(super) fn authority(&self) -> PathBuf {
        self.library.join(PRIVATE)
    }

    pub(super) fn pending(&self) -> io::Result<Vec<Placement>> {
        with_voice_read_scope(&self.library, |scope| {
            let key = workspace_key(&self.workspace)?;
            Ok(scope
                .index
                .pending
                .iter()
                .filter(|p| p.workspace_key == key)
                .cloned()
                .collect())
        })
    }

    pub(super) fn staging_roots(&self) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
        let workspace_control = ensure_private(&self.workspace, PRIVATE)?;
        let library_control = self.authority();
        Ok((
            ensure_private(&library_control, "decisions")?,
            ensure_private(&workspace_control, "stages")?,
            ensure_private(&library_control, "stages")?,
        ))
    }

    /// One process owns the long-running stage/finalize work for this ID. An
    /// OS-released lock allows recovery after process death. It is not the
    /// shared namespace lock, so unrelated uploads/readers aren't blocked.
    pub(super) fn operation_lock(&self, tx: &journal::Id) -> io::Result<File> {
        tx.validate()?;
        let ops = ensure_private(&self.authority(), "operations")?;
        let path = ops.join(format!("{}.lock", tx.as_str()));
        if safe_metadata(&path)?.is_some_and(|meta| !meta.is_file()) {
            return Err(invalid("invalid archive operation lock"));
        }
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        guard.lock()?;
        Ok(guard)
    }
}

impl NamespaceGuard {
    pub(super) fn finish(
        &self,
        workspace: &Path,
        placement: &Placement,
        committed: &journal::Manifest,
    ) -> io::Result<()> {
        if committed.tx != placement.tx || committed.placement_sha != record_sha(placement)? {
            return Err(invalid("paired commit placement mismatch"));
        }
        let index = read_index(&self.root)?;
        if !index.pending.contains(placement) {
            return Err(invalid("paired commit has no active reservation"));
        }
        let journal::Decision::Committed(on_disk) = self.journal()?.decision(&placement.tx)? else {
            return Err(invalid("paired import is not committed"));
        };
        if on_disk != *committed {
            return Err(invalid("paired import decision mismatch"));
        }
        let dir = ensure_private(&self.root, "complete")?;
        let target = dir.join(format!("{}.json", placement.tx.as_str()));
        let body = Completion {
            tx: placement.tx.clone(),
            placement_sha: committed.placement_sha,
            commit_sha: record_sha(committed)?,
        };
        match document::<Completion>(&target, MAX_RECORD)? {
            Some(existing) if existing != body => {
                return Err(invalid("incorrect paired completion receipt"))
            }
            Some(_) => {}
            None => persist_document(&target, &body, false, MAX_RECORD)?,
        }
        self.retire(workspace, placement)
    }

    /// Completion is the irreversible end of materialization, even if a
    /// previous process could not remove the last private reservation. A visible
    /// project or voice may already have been intentionally edited or removed.
    pub(super) fn retire_if_completed(
        &self,
        workspace: &Path,
        placement: &Placement,
    ) -> io::Result<bool> {
        if !complete(&self.root, placement)? {
            return Ok(false);
        }
        self.retire(workspace, placement)?;
        Ok(true)
    }

    pub(super) fn abort_before_commit(
        &self,
        workspace: &Path,
        placement: &Placement,
    ) -> io::Result<()> {
        if matches!(
            self.journal()?.decision(&placement.tx)?,
            journal::Decision::Committed(_)
        ) {
            return Err(invalid("committed import cannot abort"));
        }
        self.retire(workspace, placement)
    }

    fn retire(&self, workspace: &Path, placement: &Placement) -> io::Result<()> {
        if workspace_key(workspace)? != placement.workspace_key {
            return Err(invalid("project claim belongs to a different workspace"));
        }
        // Only our private namespace claim is removed, never a project/voice
        // or a public file. A interrupted retire is safely retried under lock.
        if let Some(claim) = read_project_claim(workspace, &placement.pid)? {
            if claim.tx != placement.tx || claim.pid != placement.pid {
                return Err(invalid("project claim changed"));
            }
            fs::remove_file(project_claim_path(workspace, &placement.pid)?)?;
        }
        let mut index = read_index(&self.root)?;
        index.pending.retain(|entry| entry != placement);
        persist_document(&self.root.join(INDEX), &index, true, MAX_INDEX)
    }
}

pub(super) fn placement_sha(placement: &Placement) -> io::Result<[u8; 32]> {
    record_sha(placement)
}
impl ArchiveStores {
    pub(super) fn try_operation_lock(&self, tx: &journal::Id) -> io::Result<Option<File>> {
        tx.validate()?;
        let ops = ensure_private(&self.authority(), "operations")?;
        let path = ops.join(format!("{}.lock", tx.as_str()));
        if safe_metadata(&path)?.is_some_and(|meta| !meta.is_file()) {
            return Err(invalid("invalid archive operation lock"));
        }
        let guard = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match guard.try_lock() {
            Ok(()) => Ok(Some(guard)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

impl NamespaceGuard {
    pub(crate) fn any_voice_claimed(&self, names: &[&str]) -> io::Result<bool> {
        let slots: std::collections::HashSet<_> = names
            .iter()
            .flat_map(|name| crate::voices::namespace::voice_alias_slots(name))
            .collect();
        Ok(read_index(&self.root)?
            .pending
            .iter()
            .any(|p| !slots.is_disjoint(&placement_aliases(p))))
    }
}
