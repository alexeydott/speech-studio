//! Receipts name only this transaction's sample assets, never paths.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};

const MAX_RECEIPT: u64 = 128 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    assets: Vec<String>,
}

fn receipt_path(dir: &Path) -> Result<PathBuf, String> {
    let folder = dir.join("performance");
    let path = folder.join("sample-cleanup.json");
    refuse_link(&folder)?;
    refuse_link(&path)?;
    Ok(path)
}

fn finish(
    dir: &Path,
    receipt: &Receipt,
    committed: Option<&SpeechProject>,
    mut remove: impl FnMut(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let live: HashSet<_> = committed
        .iter()
        .flat_map(|p| p.performance.iter())
        .flat_map(|p| p.samples.iter().flatten())
        .filter_map(|s| s.asset_id.as_deref())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut failures = 0;
    for asset in &receipt.assets {
        if live.contains(&asset.to_ascii_lowercase()) {
            continue;
        }
        let result = sample_path(dir, asset).and_then(|path| match remove(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        });
        if result.is_err() {
            failures += 1;
        }
    }
    if failures != 0 {
        return Err(format!(
            "performance: {failures} recording file(s) still pending removal"
        ));
    }
    Ok(())
}

/// Called only under PUBLISH, with metadata read from the committed file.
pub(in crate::speech::storage) fn recover(
    dir: &Path,
    committed: Option<&SpeechProject>,
) -> Result<(), String> {
    let path = receipt_path(dir)?;
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_RECEIPT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_RECEIPT {
        return Err("performance: oversized recording cleanup receipt".into());
    }
    let receipt: Receipt = serde_json::from_slice(&bytes)
        .map_err(|_| "performance: invalid recording cleanup receipt")?;
    let mut seen = HashSet::new();
    if receipt.assets.is_empty()
        || !receipt
            .assets
            .iter()
            .all(|a| graph::valid_asset(a) && seen.insert(a.to_ascii_lowercase()))
    {
        return Err("performance: invalid recording cleanup asset".into());
    }
    finish(dir, &receipt, committed, |p| fs::remove_file(p))?;
    fs::remove_file(path).map_err(|e| e.to_string())
}

pub(in crate::speech::storage) fn committed(
    workspace: &Path,
    pid: &str,
) -> Result<Option<SpeechProject>, String> {
    let file = path(workspace, pid);
    if file.try_exists().map_err(|e| e.to_string())? {
        load_unlocked(workspace, pid).map(Some)
    } else {
        Ok(None)
    }
}

pub(in crate::speech::storage) fn stage(
    dir: &Path,
    project: &SpeechProject,
    files: &[(&PerformanceSample, &[u8])],
    deleted: Option<&str>,
) -> Result<(), String> {
    let receipt_path = receipt_path(dir)?;
    let folder = receipt_path
        .parent()
        .ok_or("performance: missing sample directory")?;
    let mut assets = Vec::new();
    let mut staged = Vec::new();
    let mut seen = HashSet::new();
    if let Some(asset) = deleted {
        sample_path(dir, asset)?;
        assets.push(asset.to_string());
        seen.insert(asset.to_ascii_lowercase());
    }
    for (sample, wav) in files {
        if !project
            .performance
            .iter()
            .flat_map(|p| p.samples.iter().flatten())
            .any(|s| s == *sample)
        {
            return Err("performance: unbound sample".into());
        }
        let asset = sample
            .asset_id
            .as_deref()
            .ok_or("performance: missing asset")?;
        let dest = sample_path(dir, asset)?;
        if !seen.insert(asset.to_ascii_lowercase())
            || dest.try_exists().map_err(|e| e.to_string())?
        {
            return Err("performance: recording destination already exists".into());
        }
        check_wav(sample, wav)?;
        assets.push(asset.to_string());
        staged.push((dest, wav));
    }
    let payload = serde_json::to_vec(&Receipt { assets }).map_err(|e| e.to_string())?;
    if payload.len() as u64 > MAX_RECEIPT {
        return Err("performance: oversized recording cleanup receipt".into());
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    tmp.write_all(&payload)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(receipt_path)
        .map_err(|e| e.error.to_string())?;
    for (dest, wav) in staged {
        let mut file = fs::File::create_new(dest).map_err(|e| e.to_string())?;
        file.write_all(wav)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acting_cleanup_attempts_all_files_and_retries_only_its_receipt() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let index = receipt_path(dir).unwrap();
        fs::create_dir(index.parent().unwrap()).unwrap();
        let entry = Receipt {
            assets: vec!["first".into(), "second".into()],
        };
        fs::write(&index, serde_json::to_vec(&entry).unwrap()).unwrap();
        for id in ["first", "second", "unrelated"] {
            fs::write(sample_path(dir, id).unwrap(), id).unwrap();
        }
        let first = sample_path(dir, "first").unwrap();
        assert!(finish(dir, &entry, None, |path| {
            if path == first {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                fs::remove_file(path)
            }
        })
        .is_err());
        assert!(index.exists() && first.exists());
        assert!(!sample_path(dir, "second").unwrap().exists());
        recover(dir, None).unwrap();
        assert!(!first.exists() && !index.exists());
        assert_eq!(
            fs::read(sample_path(dir, "unrelated").unwrap()).unwrap(),
            b"unrelated"
        );
    }
}
