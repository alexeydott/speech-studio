//! Scratch private workspace materialization. No calls to the live writer or
//! global revision registry before the package transaction decides visibility.
use super::*;
use std::io::Read;
use std::path::PathBuf;

#[derive(Serialize)]
struct ObjectFile {
    relative_path: String,
    len: u64,
    sha256: [u8; 32],
}

fn files_in_stage(root: &Path) -> Result<Vec<ObjectFile>, String> {
    fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let item = entry.map_err(|e| e.to_string())?;
            let ty = item.file_type().map_err(|e| e.to_string())?;
            if ty.is_dir() {
                collect(&item.path(), files)?;
            } else if ty.is_file() {
                files.push(item.path());
            } else {
                return Err("unsupported private-stage entry".into());
            }
        }
        #[cfg(not(windows))]
        std::fs::File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn digest(path: &Path) -> Result<([u8; 32], u64), String> {
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut chunk = [0; 65536];
        loop {
            let n = file.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hash.update(&chunk[..n]);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        Ok((hash.finalize().into(), total))
    }

    let mut files = Vec::new();
    collect(root, &mut files)?;
    files.sort_unstable();
    files
        .into_iter()
        .map(|path| {
            let relative_path = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_str()
                .ok_or("nonportable stage file")?
                .replace('\\', "/");
            let (sha256, len) = digest(&path)?;
            Ok(ObjectFile {
                relative_path,
                len,
                sha256,
            })
        })
        .collect()
}

pub(super) struct SealedWorkspace {
    pub(super) private: tempfile::TempDir,
    pub(super) sha256: [u8; 32],
}

pub(super) fn stage_workspace(
    volume_private_parent: &Path,
    pid: &str,
    plan: &PreparedArchive,
    before_project_metadata: impl FnOnce() -> Result<(), String>,
) -> Result<SealedWorkspace, String> {
    if !crate::platform::workspace::is_pid(pid) {
        return Err("invalid stage id".into());
    }
    let private = tempfile::Builder::new()
        .prefix("staged-workspace-")
        .tempdir_in(volume_private_parent)
        .map_err(|e| e.to_string())?;
    let project_directory = private.path().join(pid);
    std::fs::create_dir(&project_directory).map_err(|e| e.to_string())?;
    materialize_assets(&project_directory, &plan.assets, &plan.entries)?;
    before_project_metadata()?;
    let recordings: Vec<_> = plan
        .project
        .performance
        .iter()
        .flat_map(|p| p.samples.iter().flatten())
        .filter(|s| s.asset_id.is_some())
        .map(|s| (s, plan.entries[&plan.recordings[&s.id]].as_slice()))
        .collect();
    super::super::storage::write_private_import(private.path(), pid, &plan.project, &recordings)?;
    let table = serde_json::to_vec(&files_in_stage(private.path())?).map_err(|e| e.to_string())?;
    let mut manifest = std::fs::File::create_new(private.path().join(".stage-manifest.json"))
        .map_err(|e| e.to_string())?;
    manifest
        .write_all(&table)
        .and_then(|_| manifest.sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    std::fs::File::open(private.path())
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(SealedWorkspace {
        private,
        sha256: Sha256::digest(&table).into(),
    })
}

#[cfg(test)]
#[test]
fn package_project_stage_does_not_change_live_revision_dictionary_or_files() {
    use super::boundary_tests::{legacy_package, paths};
    let root = tempfile::tempdir().unwrap();
    let live = paths(root.path());
    let private_volume = root.path().join("private");
    std::fs::create_dir(&private_volume).unwrap();
    let pid = sp::new_id();
    let mut project = sp::from_text("Stage fixture", "This is synthetic.", "Narrator");
    project.dictionary.push(crate::text::pron_dict::Entry {
        id: "local-rule".into(),
        find: "word".into(),
        say: "term".into(),
        ..Default::default()
    });
    let b = &mut project.chapters[0].blocks[0];
    b.active = Some(1);
    b.takes.push(sp::Take {
        n: 1,
        file: "utterance.flac".into(),
        ..Default::default()
    });
    let zip = legacy_package(
        &serde_json::to_vec(&project).unwrap(),
        &[("audio/utterance.flac", b"fixture rendered bytes")],
    );
    let plan = prepare_archive(&zip, &[], None).unwrap();

    let result = stage_workspace(&private_volume, &pid, &plan, || {
        Err("synthetic metadata failure".into())
    });
    assert!(matches!(result, Err(error) if error == "synthetic metadata failure"));
    assert_eq!(std::fs::read_dir(&private_volume).unwrap().count(), 0);
    assert!(!live.workspace.exists());
    assert!(!live.voices_dir.exists());
    assert_eq!(crate::app::revision(&pid), 0);

    let stage = stage_workspace(&private_volume, &pid, &plan, || Ok(())).unwrap();
    assert_ne!(stage.sha256, [0; 32]);
    assert_eq!(crate::app::revision(&pid), 0);
    assert_eq!(
        std::fs::read(stage.private.path().join(&pid).join("takes/utterance.flac")).unwrap(),
        b"fixture rendered bytes"
    );
    assert_eq!(
        std::fs::read(
            stage
                .private
                .path()
                .join(".speech-revisions")
                .join(format!("{pid}.revision"))
        )
        .unwrap(),
        b"1"
    );
    assert!(!live.workspace.exists());
    assert!(!live.voices_dir.exists());
    let (loaded, rev) =
        super::super::storage::load_with_revision(stage.private.path(), &pid).unwrap();
    assert_eq!(rev, 1);
    assert_eq!(loaded.dictionary[0].say, "term");
    assert_eq!(loaded.blocks().next().unwrap().active, Some(1));
}
