//! Raw voice writer namespace. Reader visibility is deliberately not an occupancy test.
use std::{
    collections::HashSet,
    fs,
    io,
    path::{Path, PathBuf},
};

use crate::speech::archive_import::{lock_voice_namespace, NamespaceGuard};

const SIDECARS: &[&str] = &[
    "wav", "mp3", "flac", "m4a", "ogg", "jpg", "png", "webp", "txt", "lab", "json",
    "words.json", "wav.txt", "mp3.txt", "flac.txt", "m4a.txt", "ogg.txt",
];

pub(super) fn name_slot(name: &str) -> String {
    name.trim().trim_end_matches(['.', ' ']).to_uppercase()
}

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    if super::library::check_name(name)? != name
        || name.ends_with('.')
        || name.starts_with('.')
        || name.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(t!("voices-bad-name"));
    }
    let first = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    if matches!(
        first.as_str(),
        "AUX" | "CON" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].into_iter().any(|prefix| {
        first.strip_prefix(prefix).is_some_and(|n| {
            n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
        })
    }) {
        return Err(t!("voices-bad-name"));
    }
    Ok(())
}

// A filename can be a card/transcript for one name and legacy timings/transcript
// for another. Writers and allocation must honor both logical slots.
fn file_slots(leaf: &str) -> impl Iterator<Item = String> + '_ {
    let leaf = leaf.trim_end_matches(['.', ' ']);
    SIDECARS.iter().filter_map(move |ext| {
        let prefix = leaf.len().checked_sub(ext.len() + 1)?;
        (leaf.as_bytes().get(prefix) == Some(&b'.')
            && leaf.get(prefix + 1..)?.eq_ignore_ascii_case(ext))
            .then(|| name_slot(&leaf[..prefix]))
    })
}

pub(crate) fn voice_alias_slots(name: &str) -> HashSet<String> {
    SIDECARS.iter().flat_map(|ext| file_slots(&format!("{name}.{ext}")).collect::<Vec<_>>()).collect()
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(windows)]
            let special = {
                use std::os::windows::fs::MetadataExt;
                meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
            };
            #[cfg(not(windows))]
            let special = false;
            if meta.file_type().is_symlink() || special {
                return Err(format!("voice storage refuses a linked path: {}", path.display()));
            }
            Ok(Some(meta))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

pub(super) fn check_directory(path: &Path) -> Result<bool, String> {
    match metadata(path)? {
        Some(meta) if !meta.is_dir() => Err(format!("{} is not a directory", path.display())),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

pub(super) fn regular_file(path: &Path) -> Result<bool, String> {
    match metadata(path)? {
        Some(meta) if !meta.is_file() => Err(format!("{} is not a regular file", path.display())),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

/// The caller must hold this library's NamespaceGuard while consulting raw occupancy
/// for allocation. We count sidecars, links and directories, not only readable audio.
pub(crate) fn raw_occupied_slots(dir: &Path) -> Result<HashSet<String>, String> {
    let mut slots = HashSet::new();
    for folder in [dir.to_path_buf(), dir.join(".originals")] {
        if !check_directory(&folder)? {
            continue;
        }
        for path in fs::read_dir(&folder).map_err(|e| e.to_string())? {
            let leaf = path.map_err(|e| e.to_string())?.file_name();
            if let Some(leaf) = leaf.to_str() {
                slots.extend(file_slots(leaf));
            }
        }
    }
    Ok(slots)
}

pub(crate) fn slots_overlap(occupied: &HashSet<String>, name: &str) -> bool {
    voice_alias_slots(name).iter().any(|slot| occupied.contains(slot))
}

pub(super) struct Writer<'a> {
    dir: &'a Path,
    namespace: NamespaceGuard,
}

impl<'a> Writer<'a> {
    pub(super) fn lock(dir: &'a Path) -> Result<Self, String> {
        check_directory(dir)?;
        let namespace = lock_voice_namespace(dir).map_err(|e| e.to_string())?;
        Ok(Self { dir, namespace })
    }

    fn claimed(&self, name: &str) -> Result<bool, String> {
        for slot in voice_alias_slots(name) {
            if self.namespace.voice_claimed(&slot).map_err(|e| e.to_string())? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn require(&self, name: &str) -> Result<(), String> {
        validate_name(name)?;
        if self.claimed(name)? {
            return Err("voice is temporarily reserved by a project import; retry after it finishes".into());
        }
        Ok(())
    }

    pub(super) fn free_name(&self, base: &str) -> Result<String, String> {
        let base = if base.is_empty() { "Voice" } else { base };
        validate_name(base)?;
        let occupied = raw_occupied_slots(self.dir)?;
        for i in 1..=100_000 {
            let name = if i == 1 { base.to_string() } else { format!("{base} {i}") };
            if !slots_overlap(&occupied, &name) && !self.claimed(&name)? {
                return Ok(name);
            }
        }
        Err("no unreserved voice name is available".into())
    }

    pub(super) fn require_unused(&self, name: &str) -> Result<(), String> {
        self.require(name)?;
        if slots_overlap(&raw_occupied_slots(self.dir)?, name) {
            return Err(format!("a voice file or sidecar named {name} already exists"));
        }
        Ok(())
    }

    /// Only a regular recognized library leaf, optionally under the fixed originals sibling.
    pub(super) fn checked_path(&self, relative: &str) -> Result<PathBuf, String> {
        let (folder, leaf) = match relative.strip_prefix(".originals/") {
            Some(leaf) => {
                let originals = self.dir.join(".originals");
                check_directory(&originals)?;
                (originals, leaf)
            }
            None => (self.dir.to_owned(), relative),
        };
        let stem = leaf.rsplit_once('.').map(|(stem, _)| stem).unwrap_or_default();
        validate_name(stem)?;
        if leaf.contains(['/', '\\', ':'])
            || file_slots(leaf).next().is_none()
            || leaf.ends_with(['.', ' '])
        {
            return Err(t!("voices-bad-name"));
        }
        let path = folder.join(leaf);
        regular_file(&path)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_names_include_orphan_sidecars_aliases_and_originals() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".originals")).unwrap();
        for leaf in ["nARRator.MP3.TXT", ".originals/Second.words.json"] {
            fs::write(dir.path().join(leaf), b"existing").unwrap();
        }
        // A directory at a public leaf occupies it even though no reader returns it.
        fs::create_dir(dir.path().join("Third.WAV")).unwrap();
        let scope = Writer::lock(dir.path()).unwrap();
        for (name, expected) in [
            ("Narrator", "Narrator 2"),
            ("Narrator.mp3", "Narrator.mp3 2"),
            ("SECOND", "SECOND 2"),
            ("Second.words", "Second.words 2"),
            ("Third", "Third 2"),
        ] {
            assert!(scope.require_unused(name).is_err(), "{name}");
            assert_eq!(scope.free_name(name).unwrap(), expected);
        }
        for invalid in ["..", "Trail.", "CON.foo", "COM¹.foo", "folder/file", "v:stream", "A*B"] {
            assert!(scope.free_name(invalid).is_err(), "{invalid}");
        }
        assert!(scope.checked_path(".originals/../victim.wav").is_err());
        assert!(scope.checked_path("Third.wav").is_err() || !cfg!(windows));
        assert_eq!(fs::read(dir.path().join("nARRator.MP3.TXT")).unwrap(), b"existing");
    }
}
