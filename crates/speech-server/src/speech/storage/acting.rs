use super::*;
use crate::performance::types::{Availability, PerformanceSample};
use crate::speech::acting as graph;
use sha2::{Digest, Sha256};
use std::fs;

pub(super) fn prepare_upgrade(
    workspace: &Path,
    pid: &str,
    project: &SpeechProject,
    staged: &[(&PerformanceSample, &[u8])],
    deleted: Option<&str>,
) -> Result<(), String> {
    let dir = workspace.join(pid);
    let current = path(workspace, pid);
    let check_assets = |old: Option<&SpeechProject>| -> Result<(), String> {
        for sample in project
            .performance
            .iter()
            .flat_map(|p| p.samples.iter().flatten())
        {
            let previous = old
                .and_then(|o| o.performance.as_ref())
                .and_then(|p| p.samples.iter().flatten().find(|s| s.id == sample.id));
            if previous == Some(sample) {
                continue;
            }
            if sample.availability == Availability::Available
                && !staged.iter().any(|(s, _)| *s == sample)
            {
                return Err("performance: recording requires explicit capture or import".into());
            }
            if previous.is_some_and(|s| s.availability == Availability::Available)
                && deleted != Some(sample.id.as_str())
            {
                return Err("performance: deletion requires explicit confirmation".into());
            }
        }
        Ok(())
    };
    if !current.try_exists().map_err(|e| e.to_string())? {
        return check_assets(None);
    }
    // Normal legacy saves do not parse a second copy of the whole book.
    let bytes = fs::read(&current).map_err(|e| e.to_string())?;
    let marker = b"\"performance\"";
    if !bytes.windows(marker.len()).any(|w| w == marker) && project.performance.is_none() {
        return Ok(());
    }
    let mut old: SpeechProject = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    check_assets(Some(&old))?;
    graph::check_edit(&old, project)?;
    if old.performance.is_none() && project.performance.as_ref().is_some_and(|p| !p.is_empty()) {
        if old.dictionary.is_empty() {
            old.dictionary = read_dictionary_locked(&dir)?.unwrap_or_default();
        }
        // Embed the contemporaneous dictionary so a later dictionary edit cannot change the snapshot.
        let data = serde_json::to_vec_pretty(&old).map_err(|e| e.to_string())?;
        let mut backup = dir.join("project.before-performance-v1.json");
        // A rejected first upgrade can leave a valid older backup. Never overwrite
        // it or block a later upgrade after additional ordinary edits.
        if backup.try_exists().map_err(|e| e.to_string())?
            && fs::read(&backup).map_err(|e| e.to_string())? != data
        {
            let key = Sha256::digest(&data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            backup = dir.join(format!("project.before-performance-v1-{key}.json"));
        }
        if backup.try_exists().map_err(|e| e.to_string())? {
            if fs::read(&backup).map_err(|e| e.to_string())? != data {
                return Err("performance: rollback copy mismatch".into());
            }
        } else {
            let tmp = dir.join("project.before-performance-v1.json.tmp");
            write_synced(&tmp, &data)?;
            replace_file(&tmp, &backup).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn check_wav(sample: &PerformanceSample, wav: &[u8]) -> Result<(), String> {
    let mut reader = hound::WavReader::new(std::io::Cursor::new(wav)).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    if sample.audio.format != "pcm_s16le_mono"
        || spec.sample_format != hound::SampleFormat::Int
        || spec.channels != 1
        || spec.bits_per_sample != 16
        || spec.sample_rate != sample.audio.sample_rate
        || reader.duration() < sample.audio.to
    {
        return Err("performance: invalid sample format or bounds".into());
    }
    let mut hash = Sha256::new();
    hash.update(b"pcm_s16le_mono\0");
    hash.update(spec.sample_rate.to_le_bytes());
    for v in reader.samples::<i16>() {
        hash.update(v.map_err(|e| e.to_string())?.to_le_bytes());
    }
    if hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != sample.audio.hash
    {
        return Err("performance: sample digest mismatch".into());
    }
    Ok(())
}

pub(crate) fn asset_path(dir: &Path, sample: &PerformanceSample) -> Result<PathBuf, String> {
    let asset = sample
        .asset_id
        .as_ref()
        .filter(|s| graph::valid_asset(s))
        .ok_or("performance: invalid asset")?;
    let folder = dir.join("performance");
    let file = folder.join(format!("sample-{asset}.wav"));
    for path in [&folder, &file] {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
            Ok(m) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if m.file_attributes() & 0x400 != 0 {
                        return Err("performance: asset reparse point".into());
                    }
                }
                if m.is_symlink() {
                    return Err("performance: asset link".into());
                }
            }
        }
    }
    Ok(file)
}

/// Caller holds the project writer, rechecks the revision and supplies the full updated project.
/// Publish new files exclusively, never overwriting an existing take or another capture.
pub(crate) fn save_samples(
    workspace: &Path,
    pid: &str,
    project: &SpeechProject,
    files: &[(&PerformanceSample, &[u8])],
) -> Result<(), String> {
    use std::io::Write;
    if !is_pid(pid) {
        return Err("invalid project id".into());
    }
    super::super::validation::validate(project)?;
    let dir = workspace.join(pid);
    let mut created = Vec::new();
    let result = (|| {
        for (s, wav) in files {
            if !project
                .performance
                .iter()
                .flat_map(|p| p.samples.iter().flatten())
                .any(|x| x == *s)
            {
                return Err("performance: unbound sample".into());
            }
            check_wav(s, wav)?;
            let dest = asset_path(&dir, s)?;
            fs::create_dir_all(dir.join("performance")).map_err(|e| e.to_string())?;
            let mut file = fs::File::create_new(&dest).map_err(|e| e.to_string())?;
            created.push(dest);
            file.write_all(wav)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
        }
        save_recordings(workspace, pid, project, files, None)
    })();
    if result.is_err() {
        for file in created {
            fs::remove_file(file)
                .map_err(|e| format!("performance: failed sample cleanup: {e}"))?;
        }
    }
    result
}

/// The recording is not undoable. Delete only its own file after the tombstone commits.
pub(crate) fn delete_sample(
    workspace: &Path,
    pid: &str,
    id: &str,
    expected: u64,
) -> Result<(), String> {
    with_writer(workspace, pid, || {
        let (mut project, revision) = load_with_revision(workspace, pid)?;
        if expected != revision {
            return Err("performance: stale project".into());
        }
        let p = project
            .performance
            .as_mut()
            .ok_or("performance: missing profile")?;
        let samples = p.samples.as_deref().unwrap_or_default();
        let s = samples
            .iter()
            .find(|s| s.id == id)
            .ok_or("performance: missing sample")?;
        let file = asset_path(&workspace.join(pid), s)?;
        let keep: Vec<_> = samples
            .iter()
            .filter(|s| s.id != id)
            .map(|s| s.id.clone())
            .collect();
        graph::detach(p, &keep, Availability::Deleted);
        save_recordings(workspace, pid, &project, &[], Some(id))?;
        match fs::remove_file(file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "performance: deletion committed, file cleanup failed: {e}"
            )),
        }
    })
}
