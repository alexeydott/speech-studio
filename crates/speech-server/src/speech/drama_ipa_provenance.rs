//! A trial request describes the exact input to a native render, not its
//! pronunciation quality. Only this server may attach it to saved audio.
use super::{
    drama_ipa::{sha256, Mode, Transport},
    project::{Block, SpeechProject, Take},
};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

// Trials use short, fixed phrases. A malformed local record is not permission
// to read an arbitrarily large file. Ordinary projects never hash any audio.
const MAX_AUDIO: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    identity: String,
    audio_sha256: String,
}

/// A pre-provenance or damaged field is not a receipt. Do not make the entire
/// book unreadable just because an optional trial field has an obsolete shape.
pub(super) fn read_optional<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    reader: D,
) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(reader)?;
    Ok(serde_json::from_value(value).ok())
}

pub(super) fn clear_take(take: &mut Take) {
    take.drama_ipa_request = None;
    take.drama_ipa_origin = None;
}

pub(super) fn strip(project: &mut SpeechProject) {
    for take in project
        .chapters
        .iter_mut()
        .flat_map(|c| &mut c.blocks)
        .flat_map(|b| &mut b.takes)
    {
        clear_take(take);
    }
}

fn allowed_take(
    block_id: &str,
    source: &str,
    mode: Option<Mode>,
    t: &Take,
    req: &Transport,
) -> bool {
    mode == Some(req.mode)
        && t.n > 0
        && !block_id.is_empty()
        && block_id.len() <= 96
        && block_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && t.file == format!("{block_id}-{}.flac", t.n)
        && t.text == source
        && t.spoken == source
        && t.direction.trim().is_empty()
        && t.cut.is_none()
        && t.alignment.is_none()
        && matches!(t.source.as_str(), "synth" | "multitake" | "retry")
        && t.bytes > 0
        && t.bytes <= MAX_AUDIO
        && t.seed == req.seed
        && req.matches_fixture(source)
}

fn identity(pid: &str, bid: &str, take: &Take, req: &Transport, audio: &str) -> Option<String> {
    // Keep QC, review, names and UI state out: the app can check or select
    // a genuine take without manufacturing provenance for any other bytes.
    serde_json::to_vec(&(
        "drama-ipa-local-v1",
        pid,
        bid,
        take.n,
        &take.file,
        &take.key,
        take.bytes,
        take.created,
        &take.engine,
        &take.voice,
        audio,
        req,
    ))
    .ok()
    .map(sha256)
}

fn bound<'a>(
    pid: &str,
    bid: &str,
    source: &str,
    mode: Option<Mode>,
    take: &'a Take,
) -> Option<(&'a Transport, &'a Binding)> {
    let req = take.drama_ipa_request.as_ref()?;
    let origin = take.drama_ipa_origin.as_ref()?;
    if !allowed_take(bid, source, mode, take, req)
        || origin.audio_sha256.len() != 64
        || !origin
            .audio_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || identity(pid, bid, take, req, &origin.audio_sha256).as_ref() != Some(&origin.identity)
    {
        return None;
    }
    Some((req, origin))
}

fn ordinary_file(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_file() && !meta.is_symlink()
}

fn audio_bytes(path: &Path, size: u64) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Drama trial audio");
    if !(1..=MAX_AUDIO).contains(&size) {
        return Err(invalid());
    }
    let meta = fs::symlink_metadata(path)?;
    if !ordinary_file(&meta) || meta.len() != size {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !ordinary_file(&meta) || meta.len() != size {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size || !bytes.starts_with(b"fLaC") {
        return Err(invalid());
    }
    Ok(bytes)
}

/// Called by the narration job after encoding and assigning the final take
/// number/file, under the project writer. No HTTP body or archive calls this.
pub(super) fn bind_written(
    pid: &str,
    b: &Block,
    mode: Option<Mode>,
    path: &Path,
    t: &mut Take,
) -> Result<(), String> {
    let Some(req) = &t.drama_ipa_request else {
        return Ok(());
    };
    if !allowed_take(&b.id, &b.text, mode, t, req)
        || path.file_name().and_then(|s| s.to_str()) != Some(t.file.as_str())
    {
        return Err(t!("drama-ipa-scope"));
    }
    let audio_sha256 = sha256(audio_bytes(path, t.bytes).map_err(|e| e.to_string())?);
    let identity =
        identity(pid, &b.id, t, req, &audio_sha256).ok_or_else(|| t!("drama-ipa-scope"))?;
    t.drama_ipa_origin = Some(Binding {
        identity,
        audio_sha256,
    });
    Ok(())
}

fn audio_matches(dir: &Path, t: &Take, proof: &Binding) -> bool {
    audio_bytes(&dir.join(&t.file), t.bytes)
        .ok()
        .is_some_and(|bytes| sha256(bytes) == proof.audio_sha256)
}

fn repeated<T: Eq + std::hash::Hash + Clone>(items: impl Iterator<Item = T>) -> HashSet<T> {
    let mut seen = HashSet::new();
    items.filter(|item| !seen.insert(item.clone())).collect()
}

/// Exclude unbound/ambiguous records when opening the trusted local JSON.
/// Disk bytes are checked separately at each external receipt boundary, not
/// under the global project-storage lock during editor/list loading.
pub(super) fn prune(project: &mut SpeechProject, pid: &str, displayed_audio: Option<&Path>) {
    let mode = project.settings.drama_ipa_trial;
    if mode.is_none() {
        strip(project);
        return;
    }
    let duplicates = repeated(project.blocks().map(|b| b.id.clone()));
    for b in project.chapters.iter_mut().flat_map(|c| &mut c.blocks) {
        let duplicate_takes = repeated(b.takes.iter().map(|t| t.n));
        for t in &mut b.takes {
            let valid = !duplicates.contains(&b.id)
                && !duplicate_takes.contains(&t.n)
                && bound(pid, &b.id, &b.text, mode, t).is_some_and(|(_, proof)| {
                    displayed_audio.is_none_or(|dir| audio_matches(dir, t, proof))
                });
            if !valid {
                clear_take(t);
            }
        }
    }
}

/// A compatibility PUT may round-trip a record already stored for this same
/// block/take. Ignore every supplied receipt/proof, no matter how plausible.
pub(super) fn reconcile(takes_dir: &Path, pid: &str, old: &SpeechProject, new: &mut SpeechProject) {
    strip(new);
    let mode = new.settings.drama_ipa_trial;
    if mode.is_none() || old.settings.drama_ipa_trial != mode {
        return;
    }
    let old_duplicates = repeated(old.blocks().map(|b| b.id.as_str()));
    let old_blocks: HashMap<_, _> = old
        .blocks()
        .filter(|b| !old_duplicates.contains(b.id.as_str()))
        .map(|b| (b.id.as_str(), b))
        .collect();
    let new_duplicates = repeated(new.blocks().map(|b| b.id.clone()));
    for b in new
        .chapters
        .iter_mut()
        .flat_map(|c| &mut c.blocks)
        .filter(|b| !new_duplicates.contains(&b.id))
    {
        let Some(prior) = old_blocks.get(b.id.as_str()).filter(|p| p.text == b.text) else {
            continue;
        };
        let old_duplicates = repeated(prior.takes.iter().map(|t| t.n));
        let new_duplicates = repeated(b.takes.iter().map(|t| t.n));
        let old_takes: HashMap<_, _> = prior
            .takes
            .iter()
            .filter(|t| !old_duplicates.contains(&t.n))
            .map(|t| (t.n, t))
            .collect();
        for t in b
            .takes
            .iter_mut()
            .filter(|t| !new_duplicates.contains(&t.n))
        {
            let Some(previous) = old_takes.get(&t.n) else {
                continue;
            };
            let Some((req, binding)) = bound(pid, &prior.id, &prior.text, mode, previous) else {
                continue;
            };
            t.drama_ipa_request = Some(req.clone());
            t.drama_ipa_origin = Some(binding.clone());
            if &*t != *previous || !audio_matches(takes_dir, t, binding) {
                clear_take(t);
            }
        }
    }
}

/// Export from the same verified bytes, not a second open of the source file.
/// An unproven take may still be heard/exported, but no request is claimed.
pub(super) fn export_source<'a>(
    original: PathBuf,
    staged: &Path,
    pid: &str,
    b: &Block,
    mode: Option<Mode>,
    take: &'a Take,
) -> (PathBuf, Option<(&'a Transport, &'a str)>) {
    if let Some((req, proof)) = bound(pid, &b.id, &b.text, mode, take) {
        if let Ok(bytes) = audio_bytes(&original, take.bytes) {
            if sha256(&bytes) == proof.audio_sha256
                && File::options()
                    .write(true)
                    .create_new(true)
                    .open(staged)
                    .and_then(|mut f| f.write_all(&bytes))
                    .is_ok()
            {
                return (staged.to_path_buf(), Some((req, &proof.audio_sha256)));
            }
        }
    }
    (original, None)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::speech::drama_ipa::{CASES, DLL_EXPERIMENT};

    pub(in crate::speech) fn fixture_audio(
        workspace: &Path,
        pid: &str,
        project: &mut SpeechProject,
        bytes: &[u8],
    ) -> PathBuf {
        let mode = project.settings.drama_ipa_trial.unwrap();
        let b = &mut project.chapters[0].blocks[0];
        let fixture = CASES
            .iter()
            .find(|c| c.text(Mode::Plain, false) == b.text)
            .unwrap();
        let mut take = Take {
            n: 1,
            file: format!("{}-1.flac", b.id),
            key: "local-ipa-render".into(),
            bytes: bytes.len() as u64,
            text: b.text.clone(),
            spoken: b.text.clone(),
            source: "synth".into(),
            engine: "drama3".into(),
            seed: 74017,
            duration: 0.5,
            drama_ipa_request: Some(fixture.receipt(
                mode,
                DLL_EXPERIMENT,
                &sha256(b"reference"),
                &sha256(b"transcript"),
                74017,
            )),
            ..Default::default()
        };
        let dir = workspace.join(pid).join("takes");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(&take.file);
        fs::write(&file, bytes).unwrap();
        bind_written(pid, b, Some(mode), &file, &mut take).unwrap();
        b.takes.push(take);
        b.active = Some(1);
        file
    }

    #[test]
    fn trial_provenance_legacy_and_malformed_fields_do_not_hide_the_book() {
        let raw = serde_json::json!({"n": 2, "file": "old.flac", "drama_ipa_request": [1,2], "drama_ipa_origin": "arbitrary"});
        let take: Take = serde_json::from_value(raw).unwrap();
        assert_eq!(take.file, "old.flac");
        assert!(take.drama_ipa_request.is_none() && take.drama_ipa_origin.is_none());
    }

    #[test]
    fn trial_provenance_rejects_same_length_replacement_rebound_files_and_ambiguous_ids() {
        let root = tempfile::tempdir().unwrap();
        let mut project = super::super::corpus::optional_project(
            super::super::drama_ipa::CORPUS,
            "trial",
            "speaker",
        )
        .unwrap();
        project.settings.drama_ipa_trial = Some(Mode::Compat);
        let file = fixture_audio(root.path(), "p1", &mut project, b"fLaC original");
        let b = &project.chapters[0].blocks[0];
        let t = &b.takes[0];
        let stage = root.path().join("stage.flac");
        let (selected, metadata) =
            export_source(file.clone(), &stage, "p1", b, Some(Mode::Compat), t);
        assert_eq!(selected, stage);
        assert_eq!(metadata.unwrap().1, sha256(b"fLaC original"));
        fs::write(&file, b"fLaC modified").unwrap();
        assert_eq!(fs::read(&selected).unwrap(), b"fLaC original");
        let (_, metadata) = export_source(file.clone(), &stage, "p1", b, Some(Mode::Compat), t);
        assert!(metadata.is_none());
        let (_, metadata) = export_source(selected, &stage, "p2", b, Some(Mode::Compat), t);
        assert!(metadata.is_none());
        let mut forged = project.clone();
        let other = &mut forged.chapters[0].blocks[0].takes[0];
        other
            .drama_ipa_request
            .as_mut()
            .unwrap()
            .engine_text
            .push('x');
        prune(&mut forged, "p1", None);
        assert!(forged.chapters[0].blocks[0].takes[0]
            .drama_ipa_request
            .is_none());
        let mut altered = project.clone();
        let repeated = altered.chapters[0].blocks[0].clone();
        altered.chapters[0].blocks.push(repeated);
        prune(&mut altered, "p1", None);
        assert!(altered
            .blocks()
            .flat_map(|b| &b.takes)
            .all(|t| t.drama_ipa_request.is_none()));
        let mut altered = project.clone();
        let b = &mut altered.chapters[0].blocks[0];
        b.takes.push(t.clone());
        prune(&mut altered, "p1", None);
        assert!(altered
            .blocks()
            .flat_map(|b| &b.takes)
            .all(|t| t.drama_ipa_request.is_none()));
    }
}
