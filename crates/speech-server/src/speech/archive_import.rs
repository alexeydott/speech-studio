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

    #[cfg(test)]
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
    let file = open_namespace_lock(&root, false)?;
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

/// Initial directory creation can survive a crash before its first lock is
/// opened. Atomically create only an absent lock; never truncate or replace a
/// real lock. A missing lock next to archive state is not a new namespace.
fn open_namespace_lock(root: &Path, writable: bool) -> io::Result<File> {
    let lock = root.join(LOCK);
    loop {
        if let Some(meta) = safe_metadata(&lock)? {
            if !meta.is_file() {
                return Err(invalid("invalid archive namespace lock"));
            }
            // An initialized namespace can be read on a read-only mounted
            // library. A writer still needs a writable handle and exclusive lock.
            return OpenOptions::new().read(true).write(writable).open(&lock);
        }
        let mut contents = fs::read_dir(root)?;
        if contents.next().transpose()?.is_some() {
            // Another process can create and open the stable inode between the
            // metadata check above and this directory read.
            if safe_metadata(&lock)?.is_some() {
                continue;
            }
            return Err(invalid("archive state exists without its namespace lock"));
        }
        match OpenOptions::new().read(true).write(true).create_new(true).open(&lock) {
            Ok(file) => return Ok(file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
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
    let file = open_namespace_lock(&root, true)?;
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

pub(crate) const PROJECT_IMPORT_PENDING: &str = "project archive import is pending";

fn open_project_mutation_slot(workspace: &Path, pid: &str) -> io::Result<File> {
    validate_pid(pid)?;
    fs::create_dir_all(workspace)?;
    let private = ensure_private(workspace, PRIVATE)?;
    let writers = ensure_private(&private, "project-writers")?;
    // Use the same case-insensitive slot as the archive project claim.
    let path = writers.join(format!("pid-{}.lock", pid.to_ascii_lowercase()));
    if safe_metadata(&path)?.is_some_and(|meta| !meta.is_file()) {
        return Err(invalid("invalid project mutation lock"));
    }
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)
}

/// Protect one project's workspace-local publication or directory mutation.
/// Callers must not acquire the voice namespace or run models while this is held.
pub(crate) fn lock_project_mutation(workspace: &Path, pid: &str) -> io::Result<File> {
    let slot = open_project_mutation_slot(workspace, pid)?;
    slot.lock()?;
    if read_project_claim(workspace, pid)?.is_some() {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, PROJECT_IMPORT_PENDING));
    }
    Ok(slot)
}

/// Keep the stable pending refusal, but retain project-path context for real I/O failures.
pub(crate) fn lock_project_publication(workspace: &Path, pid: &str) -> Result<File, String> {
    lock_project_mutation(workspace, pid).map_err(|error| {
        if error.kind() == io::ErrorKind::WouldBlock && error.to_string() == PROJECT_IMPORT_PENDING {
            PROJECT_IMPORT_PENDING.into()
        } else {
            format!("{}: {error}", workspace.join(pid).display())
        }
    })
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
    persist_bytes_with_source(target, bytes, replace, |_| before_install())
}

/// The optional consumer may bind the identity of the exact synced staging
/// object, which becomes the destination on a successful installation.
pub(super) fn persist_bytes_with_source(
    target: &Path,
    bytes: &[u8],
    replace: bool,
    before_install: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<()> {
    let dir = target
        .parent()
        .ok_or_else(|| invalid("invalid archive authority destination"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    use std::io::Write;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    before_install(temp.as_file())?;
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
        // Do not hold the global namespace while waiting behind a writer.
        // Keep this nonblocking slot through the durable local claim, closing
        // the otherwise unchecked gap between raw occupancy and reservation.
        let project_slot = open_project_mutation_slot(workspace, pid)?;
        match project_slot.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "project is currently being modified"));
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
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

#[cfg(test)]
mod mutation_gate_tests {
    use super::*;

    #[tokio::test]
    async fn empty_authority_bootstraps_one_namespace_lock_for_reads_and_recovery() {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        let voices = root.path().join("voices");
        fs::create_dir_all(voices.join(PRIVATE)).unwrap();
        fs::write(voices.join("Ordinary.wav"), b"synthetic legacy bytes").unwrap();
        assert!(!voices.join(PRIVATE).join(LOCK).exists());
        let app = crate::AppState::new(root.path());
        assert_eq!(app.voices_dir, voices, "use fixture-local voices only");
        assert!(voices.join(PRIVATE).join(LOCK).is_file(), "startup recovery must bootstrap the lock");
        let stores = ArchiveStores::open(&workspace, &voices).unwrap();
        let first_read = root.path().join("read-before-writer");
        fs::create_dir_all(first_read.join(PRIVATE)).unwrap();
        assert_eq!(voice_visibility_at(&first_read, "Legacy").unwrap(), ImportVisibility::Legacy);
        assert!(first_read.join(PRIVATE).join(LOCK).is_file());
        let race_voices = root.path().join("read-write-bootstrap");
        fs::create_dir_all(race_voices.join(PRIVATE)).unwrap();
        let race = ArchiveStores::open(&workspace, &race_voices).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
        let probes: Vec<_> = (0..6).map(|i| {
            let stores = race.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                if i % 2 == 0 {
                    assert_eq!(stores.voice_visibility("Ordinary").unwrap(), ImportVisibility::Legacy);
                } else {
                    drop(stores.lock_namespace().unwrap());
                }
            })
        }).collect();
        for probe in probes { probe.join().unwrap(); }
        assert_eq!(fs::read_dir(race_voices.join(PRIVATE)).unwrap().count(), 1);
        assert!(stores.pending().unwrap().is_empty());
        let paths = super::super::SpeechPaths {
            repo_root: app.repo_root.clone(), workspace, voices_dir: voices.clone(), models_root: app.models_root.clone(),
        };
        super::super::recover_archive_imports(&paths).unwrap();
        assert_eq!(crate::voices::audio_path(&voices, "Ordinary"), Some(voices.join("Ordinary.wav")));
        let lock = voices.join(PRIVATE).join(LOCK);
        assert!(lock.is_file());
        assert_eq!(lock.metadata().unwrap().len(), 0);
        assert_eq!(fs::read(voices.join("Ordinary.wav")).unwrap(), b"synthetic legacy bytes");
    }

    #[test]
    #[cfg(windows)]
    fn windows_shared_read_can_use_an_initialized_read_only_namespace_lock() {
        let root = tempfile::tempdir().unwrap();
        let voices = root.path().join("fixture-voices");
        drop(lock_voice_namespace(&voices).unwrap());
        let path = voices.join(PRIVATE).join(LOCK);
        let before = path.metadata().unwrap().permissions();
        let mut read_only = before.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only).unwrap();
        let write_access = OpenOptions::new().read(true).write(true).open(&path);
        let visible = voice_visibility_at(&voices, "Legacy");
        let writer = lock_voice_namespace(&voices);
        fs::set_permissions(&path, before).unwrap();
        assert!(write_access.is_err(), "the fixture must actually deny writable handles");
        assert!(writer.is_err(), "exclusive mutation must not bypass read-only protection");
        assert_eq!(visible.unwrap(), ImportVisibility::Legacy);
    }

    #[test]
    fn absent_lock_with_existing_authority_is_not_recreated() {
        let root = tempfile::tempdir().unwrap();
        let voices = root.path().join("voices");
        fs::create_dir_all(voices.join(PRIVATE)).unwrap();
        let index = voices.join(PRIVATE).join(INDEX);
        fs::write(&index, b"existing authoritative bytes").unwrap();
        assert!(voice_visibility_at(&voices, "Any").is_err());
        assert!(lock_voice_namespace(&voices).is_err());
        assert!(!voices.join(PRIVATE).join(LOCK).exists());
        assert_eq!(fs::read(index).unwrap(), b"existing authoritative bytes");
    }

    #[test]
    fn raw_project_writers_and_archive_reservation_share_a_case_insensitive_slot() {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        let voices = root.path().join("voices");
        let stores = ArchiveStores::open(&workspace, &voices).unwrap();
        let slot = lock_project_mutation(&workspace, "MixedCase").unwrap();
        let competing = reserve_fixture_pending(&stores, "mixedcase", &[]);
        assert_eq!(competing.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        drop(slot);
        reserve_fixture_pending(&stores, "mixedcase", &[]).unwrap();
        let blocked = lock_project_mutation(&workspace, "MixedCase").unwrap_err();
        assert_eq!(blocked.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(blocked.to_string(), PROJECT_IMPORT_PENDING);
        assert!(lock_project_mutation(&workspace, "Unrelated").is_ok());
        assert!(!workspace.join("MixedCase").exists());
    }
}
