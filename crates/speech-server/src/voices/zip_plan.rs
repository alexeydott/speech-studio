//! Format-checked voice ZIP payload, independent of any public voice directory.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use super::library as lib;

pub(crate) struct VoiceZipGroup {
    pub(crate) name: String,
    pub(super) files: Vec<(String, Vec<u8>)>,
    pub(super) cards: BTreeMap<usize, lib::VoiceCard>,
}

/// Old packages may omit cards and may carry unrelated or metadata-only entries.
/// Keep that decoder behavior; all recognized cards are checked before any write.
pub(crate) fn parse(bytes: &[u8]) -> Result<Vec<VoiceZipGroup>, String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut groups: std::collections::BTreeMap<String, Vec<(String, Vec<u8>)>> = Default::default();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let entry = Path::new(f.name().map_err(|e| e.to_string())?.as_ref())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let Some((stem, ext)) = entry
            .strip_suffix(".words.json")
            .map(|stem| (stem, "words.json"))
            .or_else(|| entry.rsplit_once('.'))
        else {
            continue;
        };
        let Ok(name) = lib::check_name(stem) else {
            continue;
        };
        if name.contains(':') {
            continue;
        }
        let ext = ext.to_ascii_lowercase();
        let known = lib::AUDIO_EXTS.contains(&ext.as_str())
            || lib::PHOTO_EXTS.contains(&ext.as_str())
            || ext == "txt"
            || ext == "json"
            || ext == "words.json";
        if !known {
            continue;
        }
        let mut data = Vec::new();
        f.read_to_end(&mut data).map_err(|e| e.to_string())?;
        groups.entry(name).or_default().push((ext, data));
    }
    // Parse every importable group's optional cards before touching the library.
    // Metadata-only groups remain ignored, like groups with an unknown extension.
    groups
        .into_iter()
        .filter(|(_, files)| {
            files
                .iter()
                .any(|(ext, _)| lib::AUDIO_EXTS.contains(&ext.as_str()))
        })
        .map(|(name, files)| {
            let cards = files
                .iter()
                .enumerate()
                .filter(|(_, (ext, _))| ext == "json")
                .map(|(index, (_, data))| {
                    serde_json::from_slice::<lib::VoiceCard>(data)
                        .map(|card| (index, card))
                        .map_err(|err| format!("{name}.json: {err}"))
                })
                .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?;
            Ok(VoiceZipGroup { name, files, cards })
        })
        .collect()
}
impl VoiceZipGroup {
    pub(crate) fn same_as(&self, dir: &Path) -> bool {
        let Some(existing) = lib::audio_path(dir, &self.name) else {
            return false;
        };
        let Some((_, audio)) = self
            .files
            .iter()
            .find(|(e, _)| lib::AUDIO_EXTS.contains(&e.as_str()))
        else {
            return false;
        };
        let transcript = self
            .files
            .iter()
            .find(|(ext, _)| ext == "txt")
            .and_then(|(_, data)| std::str::from_utf8(data).ok())
            .map(str::trim)
            .unwrap_or_default();
        lib::read_transcript(dir, &self.name)
            .as_deref()
            .unwrap_or_default()
            == transcript
            && std::fs::read(existing).ok().as_deref() == Some(audio.as_slice())
    }
}

// This private preparation wave deliberately does not publish to any voice
// directory yet. The future caller must obtain cross-process name reservations
// before sealing and revalidate all reused voices under the namespace lease.
pub(crate) mod staging {
    use super::*;
    use serde::Serialize;
    use sha2::{Digest, Sha256};
    use std::{borrow::Cow, collections::BTreeSet, fs, io::Write};

    #[derive(Serialize)]
    struct FileReceipt {
        relative_path: String,
        len: u64,
        sha256: [u8; 32],
    }

    pub(crate) struct SealedVoiceStage {
        directory: tempfile::TempDir,
        pub(crate) seal: [u8; 32],
    }

    impl SealedVoiceStage {
        pub(crate) fn into_directory(self) -> tempfile::TempDir {
            self.directory
        }

        pub(crate) fn path(&self) -> &Path {
            self.directory.path()
        }
    }

    fn candidate_name(n: &str) -> Result<(), String> {
        if lib::check_name(n)? != n
            || n.ends_with('.')
            || n.starts_with('.')
            || n.chars()
                .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err("unsupported transaction voice name".into());
        }
        let base = n
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            base.as_str(),
            "AUX" | "CON" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].into_iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|s| {
                matches!(
                    s,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return Err("reserved transaction voice name".into());
        }
        Ok(())
    }

    fn write_private(root: &Path, file: &str, data: &[u8]) -> Result<(), String> {
        let mut wrote = fs::File::create_new(root.join(file)).map_err(|e| e.to_string())?;
        wrote
            .write_all(data)
            .and_then(|_| wrote.sync_all())
            .map_err(|e| e.to_string())
    }

    /// The caller passes only reserved newly owned mappings; identities reused
    /// in the library are intentionally absent. No live library path is needed.
    pub(crate) fn seal(
        private_volume_root: &Path,
        entries: &[VoiceZipGroup],
        new_names: &BTreeMap<String, String>,
        hook: impl Fn(usize) -> Result<(), String>,
    ) -> Result<SealedVoiceStage, String> {
        let mut aliases = BTreeSet::new();
        for dest in new_names.values() {
            candidate_name(dest)?;
            // Coarse portable aliases plus the actual volume's no-clobber
            // open below. Authoritative namespace alias checks are separate.
            if !aliases.insert(dest.to_lowercase()) {
                return Err("ambiguous transaction voice name".into());
            }
        }
        let mut planned = BTreeMap::<String, Cow<'_, [u8]>>::new();
        for (src, dest) in new_names {
            let group = entries
                .iter()
                .find(|item| item.name == *src)
                .ok_or("missing voice ZIP group")?;
            let mut used_audio = false;
            for (index, (extension, bytes)) in group.files.iter().enumerate() {
                if lib::AUDIO_EXTS.contains(&extension.as_str()) {
                    if used_audio {
                        continue;
                    } // Legacy packages use the first recognized audio file.
                    used_audio = true;
                }
                let data = if extension == "json" {
                    let card = group
                        .cards
                        .get(&index)
                        .ok_or("missing validated voice card")?;
                    Cow::Owned(serde_json::to_vec_pretty(card).map_err(|e| e.to_string())?)
                } else {
                    Cow::Borrowed(bytes.as_slice())
                };
                if planned
                    .insert(format!("{dest}.{extension}"), data)
                    .is_some()
                {
                    return Err("ambiguous transaction voice file".into());
                }
            }
        }
        let directory = tempfile::Builder::new()
            .prefix("staged-voices-")
            .tempdir_in(private_volume_root)
            .map_err(|e| e.to_string())?;
        let mut receipts = Vec::new();
        for (index, (file, data)) in planned.iter().enumerate() {
            hook(index)?;
            write_private(directory.path(), file, data)?;
            receipts.push(FileReceipt {
                relative_path: file.clone(),
                len: data.len() as u64,
                sha256: Sha256::digest(data).into(),
            });
        }
        let manifest = serde_json::to_vec(&receipts).map_err(|e| e.to_string())?;
        write_private(directory.path(), ".stage-manifest.json", &manifest)?;
        #[cfg(not(windows))]
        fs::File::open(directory.path())
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(SealedVoiceStage {
            directory,
            seal: Sha256::digest(&manifest).into(),
        })
    }

    #[cfg(test)]
    #[test]
    fn package_voice_plan_keeps_private_stage_and_existing_voice_separate() {
        let vault = tempfile::tempdir().unwrap();
        let live = tempfile::tempdir().unwrap();
        fs::write(live.path().join("Narrator.wav"), b"ordinary audio").unwrap();
        fs::write(live.path().join("Narrator.txt"), b"original").unwrap();
        let input = VoiceZipGroup {
            name: "Narrator".into(),
            files: vec![
                ("wav".into(), b"ordinary audio".to_vec()),
                ("txt".into(), b"different".to_vec()),
            ],
            cards: BTreeMap::new(),
        };
        assert!(!input.same_as(live.path()));
        let names = BTreeMap::from([("Narrator".into(), "Narrator 2".into())]);
        let groups = [input];
        let failed = seal(vault.path(), &groups, &names, |index| {
            if index == 1 {
                Err("injected late stage write".into())
            } else {
                Ok(())
            }
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_dir(vault.path()).unwrap().count(), 0);
        let stage = seal(vault.path(), &groups, &names, |_| Ok(())).unwrap();
        assert_eq!(
            fs::read(stage.path().join("Narrator 2.wav")).unwrap(),
            b"ordinary audio"
        );
        assert_eq!(
            lib::read_transcript(stage.path(), "Narrator 2").as_deref(),
            Some("different")
        );
        assert_ne!(stage.seal, [0; 32]);
        assert!(!live.path().join("Narrator 2.wav").exists());
        assert_eq!(
            lib::read_transcript(live.path(), "Narrator").as_deref(),
            Some("original")
        );
        let [mut input] = groups;
        input.files[1].1 = b"original".to_vec();
        assert!(input.same_as(live.path()));
    }
}
