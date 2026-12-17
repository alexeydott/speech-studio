//! Second scratch wave: persist the two private stages, then open both
//! exclusively through one committed journal decision. No public route wiring.
use super::transaction_journal::{ArtifactReceipt, Decision, Id, Journal, Manifest, SCHEMA};
use super::*;
use std::io::{self, Read};
use std::path::PathBuf;

const TABLE_NAME: &str = ".stage-manifest.json";
const MAX_TABLE: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 16000;

pub(super) struct PairRoots {
    pub(super) journal: PathBuf,
    pub(super) workspace_private: PathBuf,
    pub(super) library_private: PathBuf,
}

pub(super) struct PairView {
    pub(super) workspace: PathBuf,
    pub(super) library: PathBuf,
}

fn io_invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn root_metadata(path: &Path) -> io::Result<std::fs::Metadata> {
    let metadata = std::fs::symlink_metadata(path)?;
    if reparse(&metadata) {
        return Err(io_invalid("unsafe private staged path"));
    }
    Ok(metadata)
}

fn object_path(root: &Path, tx: &Id, item: &ArtifactReceipt) -> io::Result<PathBuf> {
    tx.validate()?;
    item.id.validate()?;
    let operation = root.join(tx.as_str());
    for parent in [root, operation.as_path()] {
        if !root_metadata(parent)?.is_dir() {
            return Err(io_invalid("invalid private stage owner"));
        }
    }
    Ok(operation.join(item.id.as_str()))
}

fn adopt_private(
    root: &Path,
    tx: &Id,
    item: &ArtifactReceipt,
    source: tempfile::TempDir,
) -> io::Result<()> {
    tx.validate()?;
    // The operation ID is new, and nobody except this private store owns
    // this namespace. Refuse an existing reservation, never merge/overwrite.
    if !root_metadata(root)?.is_dir() {
        return Err(io_invalid("invalid private volume root"));
    }
    let operation = root.join(tx.as_str());
    std::fs::create_dir(&operation)?;
    let target = object_path(root, tx, item)?;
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
        let source_wide = utf16(source.path());
        let target_wide = utf16(&target);
        // No replace or cross-volume copying, keeping the adopted project's
        // and voice's staged ownership and identity intact.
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
    }
    #[cfg(not(windows))]
    {
        // Only this operation can create a child in the brand-new private parent.
        std::fs::rename(source.path(), &target)?;
        for dir in [&target, &operation, root] {
            std::fs::File::open(dir)?.sync_all()?;
        }
    }
    // TempDir's old random source name no longer exists. Adopted objects have
    // no automatic destructor: later failure never deletes public data.
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StageFile {
    relative_path: String,
    len: u64,
    sha256: [u8; 32],
}

fn table_bytes(root: &Path) -> io::Result<Vec<u8>> {
    if !root_metadata(root)?.is_dir() {
        return Err(io_invalid("invalid sealed stage directory"));
    }
    let table = root.join(TABLE_NAME);
    let metadata = root_metadata(&table)?;
    if !metadata.is_file() || metadata.len() > MAX_TABLE {
        return Err(io_invalid("invalid sealed stage table"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(table)?
        .take(MAX_TABLE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_TABLE {
        return Err(io_invalid("sealed stage table exceeds limit"));
    }
    Ok(bytes)
}

fn sealed_table(path: &Path, expected: &ArtifactReceipt) -> io::Result<Vec<u8>> {
    let bytes = table_bytes(path)?;
    let sum: [u8; 32] = Sha256::digest(&bytes).into();
    if bytes.len() as u64 != expected.bytes || sum != expected.sha256 {
        return Err(io_invalid("sealed stage receipt mismatch"));
    }
    Ok(bytes)
}

fn checked_tree(path: &Path, expected: &ArtifactReceipt) -> io::Result<()> {
    let bytes = sealed_table(path, expected)?;
    let listed: Vec<StageFile> =
        serde_json::from_slice(&bytes).map_err(|_| io_invalid("invalid stage table body"))?;
    if listed.len() > MAX_FILES {
        return Err(io_invalid("sealed stage file count exceeds limit"));
    }
    let mut files = BTreeSet::new();
    for file in listed {
        let segments: Vec<_> = file.relative_path.split('/').collect();
        if segments.len() > 5
            || file.relative_path == TABLE_NAME
            || segments.iter().any(|name| {
                !safe_asset_name(name) || name.contains('\\') || name.ends_with(['.', ' '])
            })
            || !files.insert(file.relative_path.clone())
        {
            return Err(io_invalid("invalid relative staged path"));
        }
        let mut target = path.to_path_buf();
        for name in segments.iter().take(segments.len() - 1) {
            target.push(name);
            if !root_metadata(&target)?.is_dir() {
                return Err(io_invalid("invalid staged path component"));
            }
        }
        target.push(segments[segments.len() - 1]);
        let metadata = root_metadata(&target)?;
        if !metadata.is_file() || metadata.len() != file.len {
            return Err(io_invalid("staged file length mismatch"));
        }
        let mut reader = std::fs::File::open(target)?;
        let mut hash = Sha256::new();
        let mut buffer = [0; 65536];
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let digest: [u8; 32] = hash.finalize().into();
        if digest != file.sha256 {
            return Err(io_invalid("staged file digest mismatch"));
        }
    }

    fn enumerate(
        root: &Path,
        dir: &Path,
        files: &mut BTreeSet<String>,
        depth: u8,
    ) -> io::Result<()> {
        if depth > 5 {
            return Err(io_invalid("invalid stage depth"));
        }
        for item in std::fs::read_dir(dir)? {
            let target = item?.path();
            let metadata = root_metadata(&target)?;
            if metadata.is_dir() {
                enumerate(root, &target, files, depth + 1)?;
            } else if metadata.is_file() {
                let name = target
                    .strip_prefix(root)
                    .map_err(|_| io_invalid("foreign stage file"))?
                    .to_str()
                    .ok_or_else(|| io_invalid("nonportable stage file"))?
                    .replace('\\', "/");
                if name != TABLE_NAME {
                    files.insert(name);
                    if files.len() > MAX_FILES {
                        return Err(io_invalid("staged file count exceeds limit"));
                    }
                }
            } else {
                return Err(io_invalid("unsupported stage file type"));
            }
        }
        Ok(())
    }

    let mut on_disk = BTreeSet::new();
    enumerate(path, path, &mut on_disk, 0)?;
    if files != on_disk {
        return Err(io_invalid("unbound files in sealed stage"));
    }
    Ok(())
}

fn prepared_receipt(path: &Path, digest: [u8; 32]) -> io::Result<ArtifactReceipt> {
    let table = table_bytes(path)?;
    let receipt = ArtifactReceipt {
        id: Id::new(),
        bytes: table.len() as u64,
        sha256: digest,
    };
    checked_tree(path, &receipt)?;
    Ok(receipt)
}

impl PairRoots {
    pub(super) fn prepare(
        &self,
        workspace: tempfile::TempDir,
        workspace_sha: [u8; 32],
        library: tempfile::TempDir,
        library_sha: [u8; 32],
        tx: &Id,
        placement_sha: [u8; 32],
        between_stores: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let workspace_project = prepared_receipt(workspace.path(), workspace_sha)?;
        let library_bundle = prepared_receipt(library.path(), library_sha)?;
        let manifest = Manifest {
            schema: SCHEMA,
            tx: tx.clone(),
            placement_sha,
            workspace_project,
            library_voices: vec![library_bundle],
        };
        let journal = Journal::open(&self.journal)?;
        journal.prepare(&manifest)?;
        adopt_private(
            &self.workspace_private,
            tx,
            &manifest.workspace_project,
            workspace,
        )?;
        between_stores()?;
        adopt_private(
            &self.library_private,
            tx,
            &manifest.library_voices[0],
            library,
        )?;
        Ok(manifest)
    }

    fn checked_owned_pair(&self, manifest: &Manifest, full: bool) -> io::Result<PairView> {
        let [library_bundle] = manifest.library_voices.as_slice() else {
            return Err(io_invalid("one private library bundle required"));
        };
        let workspace = object_path(
            &self.workspace_private,
            &manifest.tx,
            &manifest.workspace_project,
        )?;
        let library = object_path(&self.library_private, &manifest.tx, library_bundle)?;
        for (root, receipt) in [
            (&workspace, &manifest.workspace_project),
            (&library, library_bundle),
        ] {
            if full {
                checked_tree(root, receipt)?;
            } else {
                sealed_table(root, receipt)?;
            }
        }
        Ok(PairView { workspace, library })
    }

    pub(super) fn commit(&self, tx: &Id) -> io::Result<()> {
        let journal = Journal::open(&self.journal)?;
        let manifest = match journal.decision(tx)? {
            Decision::Prepared(manifest) | Decision::Committed(manifest) => manifest,
            Decision::Absent => return Err(io_invalid("missing paired prepare decision")),
        };
        // Full hashing stays outside the journal lock; only the private owner
        // may modify these stages. Acquire/verify namespace leases before
        // product integration; this scratch coordinator has no live writers.
        self.checked_owned_pair(&manifest, true)?;
        journal.commit(tx, |sealed| {
            if sealed != &manifest {
                return Err(io_invalid("paired decision changed"));
            }
            self.checked_owned_pair(sealed, false)?;
            Ok(())
        })?;
        Ok(())
    }

    pub(super) fn open_committed(&self, tx: &Id) -> io::Result<Option<PairView>> {
        match Journal::open(&self.journal)?.decision(tx)? {
            Decision::Absent | Decision::Prepared(_) => Ok(None),
            Decision::Committed(manifest) => self.checked_owned_pair(&manifest, true).map(Some),
        }
    }
}

#[cfg(test)]
#[test]
fn paired_stage_authorizes_neither_store_until_commit_and_recovers_both() {
    let root = tempfile::tempdir().unwrap();
    let roots = PairRoots {
        journal: root.path().join("journal"),
        workspace_private: root.path().join("workspace-private"),
        library_private: root.path().join("library-private"),
    };
    for dir in [
        &roots.journal,
        &roots.workspace_private,
        &roots.library_private,
    ] {
        std::fs::create_dir(dir).unwrap();
    }
    let live = boundary_tests::paths(root.path());
    let fixture = || {
        let source_root = tempfile::tempdir().unwrap();
        let source = boundary_tests::paths(source_root.path());
        std::fs::create_dir(&source.voices_dir).unwrap();
        std::fs::write(
            source.voices_dir.join("Synthetic.wav"),
            b"opaque test audio",
        )
        .unwrap();
        let mut project = sp::from_text("Pair fixture", "A synthetic phrase.", "Narrator");
        project.settings.voice = Some("Synthetic".into());
        super::super::storage::save(&source.workspace, "synthetic", &project).unwrap();
        let (file, _) = pack(&source, "synthetic", false).unwrap();
        let bytes = std::fs::read(source.workspace.join("synthetic/exports").join(file)).unwrap();
        let plan = prepare_archive(&bytes, &[], None).unwrap();
        let groups = crate::voices::zip_plan::parse(&plan.entries["voices.zip"]).unwrap();
        let pid = sp::new_id();
        let voice = crate::voices::zip_plan::staging::seal(
            &roots.library_private,
            &groups,
            &BTreeMap::from([("Synthetic".into(), "Synthetic".into())]),
            |_| Ok(()),
        )
        .unwrap();
        let ws =
            preparation_stage::stage_workspace(&roots.workspace_private, &pid, &plan, || Ok(()))
                .unwrap();
        let voice_sha = voice.seal;
        (
            pid,
            ws.private,
            ws.sha256,
            voice.into_directory(),
            voice_sha,
        )
    };

    let failed_tx = Id::new();
    let (_, ws, ws_sha, voice, voice_sha) = fixture();
    assert!(roots
        .prepare(ws, ws_sha, voice, voice_sha, &failed_tx, [0; 32], || Err(
            io_invalid("injected inter-store failure")
        ))
        .is_err());
    assert!(roots.open_committed(&failed_tx).unwrap().is_none());
    assert!(roots.commit(&failed_tx).is_err());
    assert!(!live.workspace.exists() && !live.voices_dir.exists());

    let tx = Id::new();
    let (pid, ws, ws_sha, voice, voice_sha) = fixture();
    let receipt = roots
        .prepare(ws, ws_sha, voice, voice_sha, &tx, [0; 32], || Ok(()))
        .unwrap();
    assert!(roots.open_committed(&tx).unwrap().is_none());
    let candidate = object_path(&roots.library_private, &tx, &receipt.library_voices[0])
        .unwrap()
        .join("Synthetic.wav");
    std::fs::write(&candidate, b"opaque test voice").unwrap();
    let digest_error = roots.commit(&tx).unwrap_err();
    assert_eq!(digest_error.to_string(), "staged file digest mismatch");
    assert!(roots.open_committed(&tx).unwrap().is_none());
    std::fs::write(&candidate, b"opaque test audio").unwrap();
    roots.commit(&tx).unwrap();
    roots.commit(&tx).unwrap();

    let reopened = PairRoots {
        journal: roots.journal.clone(),
        workspace_private: roots.workspace_private.clone(),
        library_private: roots.library_private.clone(),
    };
    let ready = reopened.open_committed(&tx).unwrap().unwrap();
    assert_eq!(
        std::fs::read(ready.library.join("Synthetic.wav")).unwrap(),
        b"opaque test audio"
    );
    let (project, revision) =
        super::super::storage::load_with_revision(&ready.workspace, &pid).unwrap();
    assert_eq!(project.settings.voice.as_deref(), Some("Synthetic"));
    assert_eq!(revision, 1);
    assert!(!live.workspace.exists() && !live.voices_dir.exists());
    std::fs::write(&candidate, b"opaque test voice").unwrap();
    assert!(reopened.open_committed(&tx).is_err());
}
pub(super) fn file_id(path: &Path) -> io::Result<(u64, u64)> {
    if !root_metadata(path)?.is_file() {
        return Err(io_invalid("archive artifact is not a regular file"));
    }
    let file = std::fs::File::open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((
            u64::from(info.dwVolumeSerialNumber),
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        ))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok((meta.dev(), meta.ino()))
    }
}

fn install_link(source: &Path, target: &Path) -> io::Result<()> {
    let source_id = file_id(source)?;
    match std::fs::hard_link(source, target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if file_id(target)? == source_id {
                Ok(()) // Idempotent only for this operation's identical filesystem object.
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "archive materialization found an unrelated file",
                ))
            }
        }
        Err(e) => Err(e),
    }
}

fn rename_owned_directory(from: &Path, to: &Path) -> io::Result<()> {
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
        let source = utf16(from);
        let target = utf16(to);
        if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let from = std::ffi::CString::new(from.as_os_str().as_bytes())
            .map_err(|_| io_invalid("invalid staged path"))?;
        let to = std::ffi::CString::new(to.as_os_str().as_bytes())
            .map_err(|_| io_invalid("invalid final path"))?;
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let result = -1;
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn probe_publication(private: &Path, probe_directory_move: bool) -> io::Result<()> {
    let probe = tempfile::tempdir_in(private)?;
    let source = probe.path().join("source");
    let dest = probe.path().join("target");
    std::fs::write(&source, b"archive publication capability")?;
    install_link(&source, &dest)?;
    if probe_directory_move {
        std::fs::create_dir(probe.path().join("first"))?;
        rename_owned_directory(&probe.path().join("first"), &probe.path().join("second"))?;
    }
    Ok(())
}

fn ensure_owned_directory(path: &Path) -> io::Result<()> {
    match std::fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !root_metadata(path)?.is_dir() {
        return Err(io_invalid("archive output directory was replaced"));
    }
    Ok(())
}

fn ensure_owner_token(
    target: &Path,
    tx: &Id,
    before_install: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let expected = tx.as_str().as_bytes();
    let check_existing = || {
        let metadata = root_metadata(target)?;
        if !metadata.is_file() || metadata.len() != expected.len() as u64 {
            return Err(io_invalid("invalid private project owner token"));
        }
        let mut contents = Vec::new();
        std::fs::File::open(target)?
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut contents)?;
        if contents != expected {
            return Err(io_invalid("invalid private project owner token"));
        }
        Ok(())
    };
    match root_metadata(target) {
        Ok(_) => check_existing(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            match super::super::archive_import::persist_bytes(
                target,
                expected,
                false,
                before_install,
            ) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => check_existing(),
                result => result,
            }
        }
        Err(e) => Err(e),
    }
}

impl PairView {
    // All operations are no-clobber. Keep the sealed private links until after
    // the derived complete receipt so a resumed process can prove object
    // identity without inferring ownership from an identical file checksum.
    pub(super) fn materialize(
        &self,
        workspace: &Path,
        library: &Path,
        placement: &super::super::archive_import::Placement,
        fault: impl Fn() -> io::Result<()>,
    ) -> io::Result<()> {
        let table: Vec<StageFile> = serde_json::from_slice(&table_bytes(&self.library)?)
            .map_err(|_| io_invalid("invalid committed voice table"))?;
        for entry in table {
            let suffix = [
                "words.json",
                "wav",
                "mp3",
                "flac",
                "m4a",
                "ogg",
                "jpg",
                "png",
                "webp",
                "json",
                "txt",
            ]
            .iter()
            .find_map(|ext| entry.relative_path.strip_suffix(&format!(".{ext}")))
            .ok_or_else(|| io_invalid("invalid committed voice file"))?;
            if !placement.voices.iter().any(|name| name == suffix) {
                return Err(io_invalid("unbound committed voice file"));
            }
            install_link(
                &self.library.join(&entry.relative_path),
                &library.join(&entry.relative_path),
            )?;
            fault()?;
        }

        let pid = &placement.pid;
        let operation = self
            .workspace
            .parent()
            .ok_or_else(|| io_invalid("missing transaction stage"))?;
        let source = operation.join("project-owner-token");
        ensure_owner_token(&source, &placement.tx, &fault)?;
        let project_folder = workspace.join(pid);
        let anchor = format!(".archive-owner-{}", placement.tx.as_str());
        let box_dir = self
            .workspace
            .parent()
            .ok_or_else(|| io_invalid("missing transaction stage"))?
            .join("projection-shell");
        if !project_folder.try_exists()? {
            ensure_owned_directory(&box_dir)?;
            install_link(&source, &box_dir.join(&anchor))?;
            rename_owned_directory(&box_dir, &project_folder)?;
        }
        if !root_metadata(&project_folder)?.is_dir()
            || file_id(&project_folder.join(&anchor))? != file_id(&source)?
        {
            return Err(io_invalid(
                "unrelated directory at archive project destination",
            ));
        }

        let table: Vec<StageFile> = serde_json::from_slice(&table_bytes(&self.workspace)?)
            .map_err(|_| io_invalid("invalid committed workspace table"))?;
        let mut project_json = None;
        for entry in table {
            if entry.relative_path == format!("{pid}/project.json") {
                project_json = Some(entry.relative_path);
                continue;
            }
            let target = workspace.join(&entry.relative_path);
            let mut parent = workspace.to_path_buf();
            for component in entry
                .relative_path
                .split('/')
                .take(entry.relative_path.split('/').count() - 1)
            {
                parent.push(component);
                ensure_owned_directory(&parent)?;
            }
            install_link(&self.workspace.join(&entry.relative_path), &target)?;
            fault()?;
        }
        // Keep project.json last even for legacy/external readers that don't
        // honor our ready gate. Cooperating readers still see Pending.
        let project_json =
            project_json.ok_or_else(|| io_invalid("missing committed project metadata"))?;
        install_link(
            &self.workspace.join(&project_json),
            &workspace.join(project_json),
        )?;
        fault()
    }
}

impl PairRoots {
    /// Only call with this operation's OS lease, after verifying the authority
    /// either did not commit or both public stores are completely available.
    pub(super) fn retire_private(&self, tx: &Id) -> io::Result<()> {
        tx.validate()?;
        let mut result = Ok(());
        for root in [&self.workspace_private, &self.library_private] {
            let directory = root.join(tx.as_str());
            match root_metadata(&directory) {
                Ok(metadata) if metadata.is_dir() => {
                    // Targets are exactly private-root/<validated transaction
                    // UUID>, never a project/voice name or a public path.
                    if let Err(error) = std::fs::remove_dir_all(&directory) {
                        result = Err(error);
                    }
                }
                Ok(_) => result = Err(io_invalid("invalid private archive cleanup target")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => result = Err(error),
            }
        }
        result
    }
}
