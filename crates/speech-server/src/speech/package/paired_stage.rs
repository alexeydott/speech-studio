//! Second scratch wave: persist the two private stages, then open both
//! exclusively through one committed journal decision. No public route wiring.
use super::transaction_journal::{ArtifactReceipt, Decision, Id, Journal, Manifest, SCHEMA};
use super::*;
use std::io::{self, Read};
use std::path::PathBuf;

const TABLE_NAME: &str = ".stage-manifest.json";
const MAX_TABLE: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 16000;

struct PairRoots {
    journal: PathBuf,
    workspace_private: PathBuf,
    library_private: PathBuf,
}

struct PairView {
    workspace: PathBuf,
    library: PathBuf,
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
    fn prepare(
        &self,
        workspace: tempfile::TempDir,
        workspace_sha: [u8; 32],
        library: tempfile::TempDir,
        library_sha: [u8; 32],
        tx: &Id,
        between_stores: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let workspace_project = prepared_receipt(workspace.path(), workspace_sha)?;
        let library_bundle = prepared_receipt(library.path(), library_sha)?;
        let manifest = Manifest {
            schema: SCHEMA,
            tx: tx.clone(),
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

    fn commit(&self, tx: &Id) -> io::Result<()> {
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

    fn open_committed(&self, tx: &Id) -> io::Result<Option<PairView>> {
        match Journal::open(&self.journal)?.decision(tx)? {
            Decision::Absent | Decision::Prepared(_) => Ok(None),
            Decision::Committed(manifest) => self.checked_owned_pair(&manifest, true).map(Some),
        }
    }
}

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
        .prepare(ws, ws_sha, voice, voice_sha, &failed_tx, || Err(
            io_invalid("injected inter-store failure")
        ))
        .is_err());
    assert!(roots.open_committed(&failed_tx).unwrap().is_none());
    assert!(roots.commit(&failed_tx).is_err());
    assert!(!live.workspace.exists() && !live.voices_dir.exists());

    let tx = Id::new();
    let (pid, ws, ws_sha, voice, voice_sha) = fixture();
    let receipt = roots
        .prepare(ws, ws_sha, voice, voice_sha, &tx, || Ok(()))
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
