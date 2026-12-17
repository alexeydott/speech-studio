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

fn normalized_entry_name(stem: &str) -> Option<String> {
    lib::check_name(stem).ok().filter(|name| !name.contains(':'))
}

fn without_words_json(leaf: &str) -> Option<&str> {
    let split = leaf.len().checked_sub(".words.json".len())?;
    leaf.get(split..)?.eq_ignore_ascii_case(".words.json").then(|| &leaf[..split])
}

/// Old packages may omit cards and may carry unrelated or metadata-only entries.
/// Keep that decoder behavior; all recognized cards are checked before any write.
pub(crate) fn parse(bytes: &[u8]) -> Result<Vec<VoiceZipGroup>, String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    // Scan names before contents: <voice>.words.json may mean timings
    // for <voice>, or the card of a bundled voice literally named <voice>.words.
    let mut leaves = Vec::new();
    let mut audio_stems = std::collections::HashSet::new();
    let voice_slot = crate::speech::archive_import::voice_slot;
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let entry = f.name().map_err(|e| e.to_string())?;
        let Some(leaf) = Path::new(entry.as_ref()).file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((stem, ext)) = leaf.rsplit_once('.') else { continue };
        if lib::AUDIO_EXTS.iter().any(|audio| ext.eq_ignore_ascii_case(audio)) {
            if let Some(stem) = normalized_entry_name(stem) {
                audio_stems.insert(voice_slot(&stem));
            }
        }
        leaves.push((i, leaf.to_owned()));
    }
    let mut layout = Vec::new();
    for (i, leaf) in leaves {
        let Some((card_stem, ext)) = leaf.rsplit_once('.') else { continue };
        let (stem, ext) = if let Some(words_stem) = without_words_json(&leaf) {
            match (
                audio_stems.contains(&voice_slot(words_stem)),
                audio_stems.contains(&voice_slot(card_stem)),
            ) {
                (true, true) => return Err(format!("ambiguous voice ZIP entry {leaf}: both audio stems are bundled")),
                (false, true) => (card_stem, "json"),
                _ => (words_stem, "words.json"),
            }
        } else {
            (card_stem, ext)
        };
        let Some(name) = normalized_entry_name(stem) else { continue };
        let ext = ext.to_ascii_lowercase();
        let known = lib::AUDIO_EXTS.contains(&ext.as_str())
            || lib::PHOTO_EXTS.contains(&ext.as_str())
            || ext == "txt"
            || ext == "json"
            || ext == "words.json";
        if known {
            layout.push((i, name, ext));
        }
    }
    let mut groups: std::collections::BTreeMap<String, Vec<(String, Vec<u8>)>> = Default::default();
    for (i, name, ext) in layout {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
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
    pub(crate) fn variant_parents(&self) -> impl Iterator<Item = &str> {
        self.cards.values().map(|card| card.variant_of.as_str()).filter(|name| !name.is_empty())
    }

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
                    let mut card = Cow::Borrowed(card);
                    if let Some(mapped) = new_names.get(&card.variant_of).filter(|mapped| **mapped != card.variant_of) {
                        card.to_mut().variant_of = mapped.clone();
                    }
                    Cow::Owned(serde_json::to_vec_pretty(card.as_ref()).map_err(|e| e.to_string())?)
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

#[cfg(test)]
mod sidecar_layout_tests {
    use super::*;
    use std::io::Write;

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn words_json_selects_a_unique_audio_stem_and_refuses_two_possible_owners() {
        let card = br#"{"display":"Literal dotted name"}"#;
        let layout = archive(&[("A.words.json", card), ("A.words.wav", b"fake PCM")]);
        let groups = parse(&layout).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "A.words");
        assert_eq!(groups[0].cards.values().next().unwrap().display, "Literal dotted name");

        let layout = archive(&[("A.WORDS.JSON", b"[]"), ("A.wav", b"fake PCM")]);
        let groups = parse(&layout).unwrap();
        assert_eq!(groups[0].name, "A");
        assert!(groups[0].files.iter().any(|(ext, data)| ext == "words.json" && data == b"[]"));
        assert!(groups[0].cards.is_empty());

        for order in [
            [("A.words.json", card.as_slice()), ("A.wav", b"fake A"), ("A.words.wav", b"fake B")],
            [("a.words.wav", b"fake B"), ("A.wav", b"fake A"), ("A.WORDS.JSON", card.as_slice())],
        ] {
            let error = parse(&archive(&order)).err().expect("both stems are ambiguous");
            assert!(error.contains("both audio stems are bundled"), "{error}");
        }
    }
}
