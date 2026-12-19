//! Файл проекта для переноса `.speechproj` (zip): `manifest.json` (формат, версия, нужные движки и модели, ассеты с
//! SHA-256), `project.json`, `voices.zip`, ресурсы проекта и по желанию `audio/` — дубли.
//! Импорт сверяет формат, движки и хэши и отказывает с названием причины; занятые имена голосов переименовываются,
//! ссылки проекта следуют за ними.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, Write};
#[cfg(test)]
use std::io::Cursor;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::speech::jobs::SpeechPaths;
use crate::speech::project as sp;
use crate::speech::project::SpeechProject;

pub const FORMAT: &str = "speechproj";
pub const VERSION: u32 = 1;
const SAMPLE_BUDGET: u64 = 128 * 1024 * 1024;

/// Portable metadata and bundled-reference limits. Audiobook media is not
/// covered by these limits.
#[derive(Clone, Copy)]
struct PackageLimits {
    manifest: u64,
    project: u64,
    nested_zip: u64,
    voices: crate::voices::zip_plan::VoiceLimits,
}

impl Default for PackageLimits {
    fn default() -> Self {
        Self {
            manifest: 16 * 1024 * 1024,
            project: 64 * 1024 * 1024,
            nested_zip: 512 * 1024 * 1024,
            voices: Default::default(),
        }
    }
}

fn bounded_json(value: &impl Serialize, name: &str, max: u64) -> Result<Vec<u8>, String> {
    struct Bounded {
        bytes: Vec<u8>,
        max: u64,
        exceeded: bool,
    }
    impl Write for Bounded {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if data.len() as u64 > self.max - self.bytes.len() as u64 {
                self.exceeded = true;
                return Err(std::io::Error::other("archive JSON limit exceeded"));
            }
            self.bytes.write(data)
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut out = Bounded { bytes: Vec::new(), max, exceeded: false };
    if let Err(e) = serde_json::to_writer_pretty(&mut out, value) {
        return Err(if out.exceeded {
            format!("speechproj: oversized {name}")
        } else {
            e.to_string()
        });
    }
    Ok(out.bytes)
}

mod preparation_stage;
pub(in crate::speech) mod quiet_playback;
mod paired_stage;
mod paired_import;
mod archive_read;
use super::archive_import::journal as transaction_journal;
#[cfg(test)]
mod boundary_tests;
#[cfg(test)]
mod acting_tests;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EngineNeed {
    pub id: String,
    /// Движок с моделью и квантом (`qwen3-tts:Q4_K_M`), как его пишет дубль; пусто в файлах до версий.
    #[serde(default)]
    pub version: String,
}

/// Движки проекта, его персонажей и блоков и его дублей с версиями, каждый один раз.
fn engines_of(project: &SpeechProject, current: String) -> Vec<EngineNeed> {
    let mut seen: Vec<EngineNeed> = vec![EngineNeed { id: project.settings.engine.clone(), version: current }];
    for t in project.blocks().flat_map(|b| b.takes.iter()).filter(|t| !t.engine.is_empty()) {
        let need = EngineNeed { id: t.engine.split(':').next().unwrap_or_default().to_string(), version: t.engine.clone() };
        if !seen.contains(&need) {
            seen.push(need);
        }
    }
    for b in project.blocks() {
        let own = project.engine_of(b);
        if !seen.iter().any(|e| e.id == own) {
            seen.push(EngineNeed { id: own.to_string(), version: String::new() });
        }
    }
    seen
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Asset {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub app_version: String,
    pub created: u64,
    pub name: String,
    pub engines: Vec<EngineNeed>,
    pub with_audio: bool,
    pub voices: Vec<String>,
    pub assets: Vec<Asset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    take_keys: BTreeMap<String, TakeKey>,
    /// Captions of the target character's included audio, not approval or a
    /// measurement claim. No author words, WAV or local receipts are packaged.
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")]
    quiet_captions:quiet_playback::Captions,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct TakeKey {
    original: String,
    portable: String,
}

fn sha(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Голоса, на которые ссылаются настройки проекта, языки, состав и блоки.
pub fn voices_of(project: &SpeechProject) -> Vec<String> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    set.extend(project.settings.voice.iter().cloned());
    set.extend(project.settings.lang_voices.values().cloned());
    set.extend(project.cast.values().cloned());
    set.extend(project.blocks().filter_map(|b| b.voice.clone()));
    set.into_iter().filter(|v| !v.is_empty()).collect()
}

/// A library voice keeps the same identity when copied or renamed in another library.
fn portable_voice_tag(voices: &Path, name: Option<&str>) -> super::preparation::VoiceTags {
    super::preparation::VoiceTags::portable(portable_identity(voices, name))
}

fn portable_identity(voices: &Path, name: Option<&str>) -> String {
    let Some(voice) = name else { return crate::speech::voice_tag(voices, None) };
    match crate::voices::portable_voice_identity(voices, voice) {
        Ok(Some(Ok((audio, transcript)))) => format!("package-voice:{}:{}", audio.to_hex(), transcript.to_hex()),
        Ok(Some(Err(_))) => format!("package-unreadable:{voice}"),
        Ok(None) => crate::speech::voice_tag(voices, name),
        Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {
            format!("archive-pending:{voice}")
        }
        Err(_) => format!("archive-unavailable:{voice}"),
    }
}

fn restore_take_keys(p: &SpeechPaths, project: &mut SpeechProject, archived: &BTreeMap<String, TakeKey>) {
    restore_take_keys_using(p, project, archived, portable_identity, super::preparation::voice_tags);
}

/// One source view has to cover portable identity, current keys and the old
/// predecessor compatibility pass. The normal importer passes the live view;
/// transactional preparation can pass sealed private objects instead.
fn restore_take_keys_using(
    p: &SpeechPaths, project: &mut SpeechProject, archived: &BTreeMap<String, TakeKey>,
    portable_identity: impl Fn(&Path, Option<&str>) -> String,
    voice_tags: impl Fn(&Path, Option<&str>) -> super::preparation::VoiceTags,
) {
    use super::preparation::VoiceTags;
    let portable = super::jobs::keys_with_portable_voice_tag(p, project, |voices, name| VoiceTags::portable(portable_identity(voices, name)));
    let current = super::jobs::keys_with_voice_tag(p, project, &voice_tags);
    let restore = |block: &mut sp::Block, key: &TakeKey, current: &String| {
        if let Some(error) = block.error.as_mut().filter(|error| error.key == key.original) {
            error.key.clone_from(current);
        }
        for take in block.takes.iter_mut().filter(|take| take.key == key.original) {
            take.key.clone_from(current);
        }
    };
    let legacy = project.blocks().any(|b| b.match_previous && archived.get(&b.id).is_some_and(|key| portable[&b.id] != key.portable))
        .then(|| super::jobs::keys_with_portable_voice_tag(p, project, |voices, name| super::preparation::VoiceTags::exact(portable_identity(voices, name))));
    for b in project.chapters.iter_mut().flat_map(|c| &mut c.blocks).filter(|b| !b.match_previous) {
        if let Some(key) = archived.get(&b.id).filter(|key| portable[&b.id] == key.portable) {
            restore(b, key, &current[&b.id]);
        }
    }
    if !project.blocks().any(|b| b.match_previous && archived.contains_key(&b.id)) {
        return;
    }
    // Linked take keys include the predecessor's now-restored key.
    let current = super::jobs::keys_with_voice_tag(p, project, voice_tags);
    let index=sp::acting::KeyIndex::new(project);
    let eligible: BTreeSet<_> = sp::continuation_index_for(project,index.as_ref()).into_iter()
        .filter(|(_, (left, take))| take.key == current[&left.id])
        .map(|(id, _)| id.to_owned())
        .collect();
    for b in project.chapters.iter_mut().flat_map(|c| &mut c.blocks).filter(|b| b.match_previous && eligible.contains(&b.id)) {
        if let Some(key) = archived.get(&b.id).filter(|key| portable[&b.id] == key.portable || legacy.as_ref().is_some_and(|keys| keys[&b.id] == key.portable)) {
            restore(b, key, &current[&b.id]);
        }
    }
}

fn safe_asset_name(name: &str) -> bool {
    super::naming::safe_file(name) && name != "." && !name.contains(':')
}

/// Project-relative files used by the project, paired with their names inside the archive.
fn project_assets(project: &SpeechProject) -> BTreeMap<String, String> {
    let mut assets = BTreeMap::new();
    for file in project.blocks().filter_map(|block| block.own_ref.as_ref()).map(|reference| &reference.file) {
        assets.insert(format!("refs/{file}"), format!("refs/{file}"));
    }
    for file in project.tracks.iter().flat_map(|track| &track.clips).map(|clip| &clip.file) {
        assets.insert(format!("media/{file}"), format!("media/{file}"));
    }
    if let Some(cover) = project.book.as_ref().and_then(|book| book.cover.as_ref()) {
        assets.insert(format!("cover/{cover}"), cover.clone());
    }
    assets
}

fn check_project_asset_names(assets: &BTreeMap<String, String>) -> Result<(), String> {
    for path in assets.keys() {
        let (_, name) = path.split_once('/').expect("asset prefix");
        // A cover is resolved directly in the project root. It must never alias metadata
        // or the unredacted migration snapshot, including on a case-insensitive filesystem.
        let lower = name.trim_end_matches([' ', '.']).to_ascii_lowercase();
        if !safe_asset_name(name) || (path.starts_with("cover/") &&
            (lower.starts_with("project.before-performance-") || matches!(lower.as_str(),
                "project.json" | "project.json.tmp" | "dictionary.json" | "dictionary.json.tmp" |
                "dictionary.json.bak" | "save.pending" | "save.pending.tmp"))) {
            return Err(t!("speechproj-bad-path", path = path.clone()));
        }
    }
    Ok(())
}

/// Собрать `.speechproj` проекта в его папку экспорта; ответ — имя файла и размер.
/// A package must not materialize different bytes at the same destination on
/// case-insensitive Windows, even when it was made on a case-sensitive host.
fn check_portable_destinations(paths: impl IntoIterator<Item = String>) -> Result<(), String> {
    let error = || "speechproj: ambiguous portable asset destination".to_owned();
    let mut unique = BTreeSet::new();
    for path in paths {
        let mut normalized = String::new();
        for component in path.split('/') {
            let component = component.trim_end_matches([' ', '.']);
            if !safe_asset_name(component) {
                return Err(error());
            }
            if !normalized.is_empty() {
                normalized.push('/');
            }
            normalized.push_str(&component.to_uppercase());
        }
        if !unique.insert(normalized) {
            return Err(error());
        }
    }
    for file in &unique {
        let mut remaining = file.as_str();
        while let Some((parent, _)) = remaining.rsplit_once('/') {
            if unique.contains(parent) {
                return Err(error());
            }
            remaining = parent;
        }
    }
    Ok(())
}

pub fn pack(p: &SpeechPaths, pid: &str, with_audio: bool) -> Result<(String, u64), String> {
    pack_reviewed(p, pid, with_audio, &[], false, None)
}

/// Explicitly opt in to each recording by stable id; a legacy copy never includes recordings.
pub fn pack_reviewed(
    p: &SpeechPaths, pid: &str, with_audio: bool, include: &[String], legacy: bool,
    expected_revision: Option<u64>,
) -> Result<(String, u64), String> {
    pack_inner(p,pid,with_audio,include,legacy,expected_revision,false)
}

pub(crate) fn pack_mcp(p:&SpeechPaths,pid:&str,audio:bool)->Result<(String,u64),String>{
    pack_inner(p,pid,audio,&[],true,None,true)
}

pub(crate) fn mcp_export_visible(path:&Path)->bool {
    let Some(name)=path.file_name().and_then(|f|f.to_str()) else {return false};
    let name=name.trim_end_matches(['.',' ']).to_ascii_lowercase();
    // Never expose explicit private archive names even if their bytes changed.
    if (name.starts_with("recordings-") || name.starts_with("private-pronunciation-"))
        && name.ends_with(".speechproj") {return false}
    let Ok(mut file)=std::fs::File::open(path) else {return false};
    let mut sig=[0u8;4];
    let is_zip=file.read_exact(&mut sig).is_ok() && &sig==b"PK\x03\x04";
    if !name.ends_with(".speechproj") && !is_zip{return true}
    if std::io::Seek::rewind(&mut file).is_err(){return false}
    let Ok(mut zip)=zip::ZipArchive::new(file) else{return false};
    let mut manifest = None;
    for entry in zip.file_names() {
        let Ok(path) = entry else { return false };
        let mut parts = path.split(['/', '\\']);
        let first = parts.next().unwrap_or_default();
        if std::iter::once(first).chain(parts.clone()).any(|part|
            part.eq_ignore_ascii_case("performance") || part.eq_ignore_ascii_case(".acting-local")) {
            return false;
        }
        if first.eq_ignore_ascii_case("project.json") && parts.next().is_none() {
            if manifest.replace(path.into_owned()).is_some() {
                return false;
            }
        }
    }
    let Some(manifest) = manifest else { return !name.ends_with(".speechproj") };
    let Ok(member) = zip.by_name(&manifest) else { return false };
    // Fail closed on invalid or oversized project metadata; public GET is
    // projected separately and does not share an archive's namespace.
    let max=16*1024*1024;
    if member.size()>max{return false}
    let mut data=Vec::new();
    if member.take(max+1).read_to_end(&mut data).is_err()||data.len() as u64>max{return false}
    serde_json::from_slice::<serde_json::Value>(&data).is_ok_and(|v| {
        let private = ["performance","reading_revisions","readingRevisions"].into_iter()
            .chain(super::ipa_annotations::PRIVATE_KEYS);
        v.as_object().is_some_and(|fields| fields.keys().all(|key|
            !private.clone().any(|name|key.eq_ignore_ascii_case(name))))
    })
}

fn pack_inner(
    p:&SpeechPaths,pid:&str,with_audio:bool,include:&[String],legacy:bool,
    expected_revision:Option<u64>,mcp:bool,
)->Result<(String,u64),String>{
    pack_with_limits(p,pid,with_audio,include,legacy,expected_revision,mcp,PackageLimits::default())
}

fn pack_with_limits(
    p:&SpeechPaths,pid:&str,with_audio:bool,include:&[String],legacy:bool,
    expected_revision:Option<u64>,mcp:bool,limits:PackageLimits,
)->Result<(String,u64),String>{
    let (mut project, revision) = crate::speech::load_with_revision(&p.workspace, pid)?;
    if !include.is_empty() && (legacy || expected_revision != Some(revision)) {
        return Err("performance: conflict: export needs current recording consent".into());
    }
    let mut remaining = SAMPLE_BUDGET;
    if legacy {
        project.performance = None;
        project.reading_revisions.clear();
    }
    let mut voices = Vec::new();
    for voice in voices_of(&project) {
        if crate::voices::checked_audio_path(&p.voices_dir, &voice).map_err(|e| e.to_string())?.is_some() {
            voices.push(voice);
        }
    }
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let project_dir = p.workspace.join(pid);
    for id in include {
        let s = project.performance.iter().flat_map(|perf|perf.samples.iter().flatten()).find(|s|s.id==*id && s.consent)
            .ok_or("performance: sample not authorized for export")?;
        let file = super::storage::asset_path(&project_dir,s)?;
        let mut bytes = Vec::new();
        std::fs::File::open(&file).map_err(|e| e.to_string())?.take(remaining + 1)
            .read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        remaining = remaining.checked_sub(bytes.len() as u64).ok_or("performance: archive too large")?;
        super::storage::check_wav(s, &bytes)?;
        let name = format!("performance/{}",file.file_name().unwrap().to_string_lossy());
        if files.iter().any(|(n,_)|n==&name){return Err("performance: duplicate export selection".into());}
        files.push((name,bytes));
    }
    let quiet_captions=if with_audio && !legacy {quiet_playback::captions(&project,&project_dir)?} else {Default::default()};
    if let Some(perf)=project.performance.as_mut() {
        super::acting::detach(perf,include,crate::performance::types::Availability::Detached);
        super::acting::redact_line_archive(perf);
        if !with_audio { perf.takes=None; perf.plans=None; }
    }
    let assets = project_assets(&project);
    check_project_asset_names(&assets)?;
    let mut take_files = BTreeSet::new();
    if with_audio {
        for take in project.blocks().flat_map(|b| &b.takes) {
            if !safe_asset_name(&take.file) {
                return Err(t!("speechproj-bad-path", path = take.file.clone()));
            }
            take_files.insert(&take.file);
        }
    }
    check_portable_destinations(
        assets.values().cloned().chain(take_files.iter().map(|f| format!("takes/{f}"))),
    )?;
    for (archive_path, project_path) in assets {
        let path = project_dir.join(project_path);
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push((archive_path, bytes));
    }
    if !voices.is_empty() {
        let nested = crate::voices::export_zip_with_limits(&p.voices_dir, &voices, limits.voices)?;
        if nested.len() as u64 > limits.nested_zip {
            return Err("speechproj: oversized voice archive".into());
        }
        files.push(("voices.zip".into(), nested));
    }
    let mut take_keys = BTreeMap::new();
    if with_audio {
        let checked_audio=quiet_playback::digests(&project)?;
        let takes = project_dir.join("takes");
        let current = super::jobs::keys(p, &project);
        let portable = super::jobs::keys_with_portable_voice_tag(p, &project, portable_voice_tag);
        for b in project.blocks() {
            let original = &current[&b.id];
            if b.takes.iter().any(|t| t.key == *original) && *original != portable[&b.id] {
                take_keys.insert(b.id.clone(), TakeKey { original: original.clone(), portable: portable[&b.id].clone() });
            }
        }
        for file in take_files {
            let path = takes.join(file);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if checked_audio.get(file.as_str()).is_some_and(|expected|sha(&bytes)!=*expected){
                return Err(t!("speechproj-take-playback-mismatch"));
            }
            files.push((format!("audio/{file}"), bytes));
        }
    } else {
        for c in &mut project.chapters {
            for b in &mut c.blocks {
                b.takes.clear();
                b.active = None;
                b.approved_take = None;
                b.approved_take_inferred = false;
                b.pinned = None;
                if b.review == "approved" {
                    b.review.clear();
                }
                b.error = None;
            }
        }
    }
    super::acting::strip_timing_proofs(&mut project);
    super::drama_ipa_provenance::strip(&mut project);
    project.pinyin_receipts.clear(); // Never export/import private per-take hearing records.
    if mcp {
        project.pronunciation_annotations.clear();
    } else {
        super::ipa_annotations::retain_existing(&mut project);
    }
    let private_ipa = !project.pronunciation_annotations.is_empty();
    files.push(("project.json".into(), bounded_json(&project, "project.json", limits.project)?));
    let manifest = Manifest {
        format: FORMAT.into(),
        version: VERSION,
        app_version: crate::app::service::app_version().into(),
        created: sp::now(),
        name: project.name.clone(),
        engines: engines_of(&project, crate::speech::jobs::engine_tag(p, &project, &project.settings.engine)),
        with_audio,
        voices,
        assets: files.iter().map(|(path, b)| Asset { path: path.clone(), size: b.len() as u64, sha256: sha(b) }).collect(),
        take_keys,quiet_captions,
    };
    let manifest = bounded_json(&manifest, "manifest.json", limits.manifest)?;
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("manifest.json", deflate).map_err(|e| e.to_string())?;
        zip.write_all(&manifest).map_err(|e| e.to_string())?;
        for (path, bytes) in &files {
            let opts = if path.starts_with("audio/") || path.ends_with(".zip") { stored } else { deflate };
            zip.start_file(path.as_str(), opts).map_err(|e| e.to_string())?;
            zip.write_all(bytes).map_err(|e| e.to_string())?;
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    let bytes = buf.into_inner();
    let dir = p.workspace.join(pid).join("exports");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem = crate::speech::jobs::file_stem(&project.name, None);
    if !include.is_empty() || private_ipa {
        // A private export must not overwrite an earlier sanitized download URL.
        return super::storage::with_writer(&p.workspace, pid, || {
            if crate::speech::load_with_revision(&p.workspace, pid)?.1 != revision {
                return Err("performance: conflict: project changed during export".into());
            }
            let prefix = if include.is_empty() {"private-pronunciation"} else {"recordings"};
            let name = format!("{prefix}-{}.speechproj", sp::new_id());
            // Stage outside the exports namespace. A half-written temporary ZIP
            // could otherwise be opened after an earlier successful visibility check.
            let mut staged = tempfile::NamedTempFile::new_in(p.workspace.join(pid)).map_err(|e|e.to_string())?;
            staged.write_all(&bytes).and_then(|_| staged.as_file().sync_all()).map_err(|e|e.to_string())?;
            staged.persist_noclobber(dir.join(&name)).map_err(|e|e.error.to_string())?;
            Ok((name, bytes.len() as u64))
        });
    }
    let name = if mcp {format!("agent-{stem}-{}.speechproj",sp::new_id())} else {format!("{stem}.speechproj")};
    std::fs::write(dir.join(&name), &bytes).map_err(|e| format!("{name}: {e}"))?;
    Ok((name, bytes.len() as u64))
}

/// Разобрать `.speechproj` в новый проект; ответ — его id и голоса, добавленные в библиотеку.
// Check the destination before importing any global voice data. The disposable
// probe cannot reserve later writes or make the two stores transactional.
fn preflight_import_workspace(workspace: &Path) -> Result<(), String> {
    let failure = |e: std::io::Error| format!("speechproj: workspace is not writable: {e}");
    std::fs::create_dir_all(workspace).map_err(failure)?;
    let probe_dir = tempfile::tempdir_in(workspace).map_err(failure)?;
    let mut probe = tempfile::NamedTempFile::new_in(probe_dir.path()).map_err(failure)?;
    probe.write_all(b"speechproj").map_err(failure)?;
    probe.as_file().sync_all().map_err(failure)?;
    probe.close().map_err(failure)?;
    probe_dir.close().map_err(failure)
}

#[cfg(test)]
pub fn unpack(p: &SpeechPaths, bytes: &[u8]) -> Result<(String, Vec<String>), String> {
    unpack_reviewed(p, bytes, &[], None)
}

struct PreparedArchive<R> {
    request_key: String,
    manifest: Manifest,
    project: SpeechProject,
    archive: archive_read::CheckedZip<R>,
    assets: BTreeMap<String, String>,
    recordings: BTreeMap<String, Vec<u8>>,
}

impl<R: Read + Seek> PreparedArchive<R> {
    fn voice_groups(&self) -> Result<Vec<crate::voices::zip_plan::VoiceZipGroup>, String> {
        // The nested ZIP needs random access. Use an owned unnamed temporary
        // file, not a byte vector or a user-controlled archive path.
        let mut nested = tempfile::tempfile().map_err(|e| e.to_string())?;
        self.archive.transfer("voices.zip", &mut nested)?;
        nested.rewind().map_err(|e| e.to_string())?;
        crate::voices::zip_plan::parse_reader(nested)
    }

    fn recording_bytes(&self) -> Vec<(&crate::performance::types::PerformanceSample, &[u8])> {
        self.project.performance.iter().flat_map(|p| p.samples.iter().flatten())
            .filter(|s| s.asset_id.is_some())
            .map(|s| (s, self.recordings[&s.id].as_slice()))
            .collect()
    }
}

/// Decode and validate the reviewed archive without consulting either store.
/// A later stager can consume this plan without entering the live project writer.
fn prepare_archive_reader<R: Read + Seek>(mut source: R, include: &[String], reviewed_sha256: Option<&str>) -> Result<PreparedArchive<R>, String> {
    // Both entry offsets and the review hash refer to the same owned upload
    // (or a borrowed immutable test slice), never a client-provided path.
    source.rewind().map_err(|e| e.to_string())?;
    let mut buffer = [0; 64 * 1024];
    let mut hash = Sha256::new();
    loop {
        let n = source.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        hash.update(&buffer[..n]);
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !include.is_empty() && reviewed_sha256 != Some(digest.as_str()) {
        return Err("performance: conflict: archive not reviewed".into());
    }
    source.rewind().map_err(|e| e.to_string())?;
    let archive = archive_read::CheckedZip::open(source)?;
    let manifest = archive.manifest()?;
    if manifest.format != FORMAT {
        return Err(t!("speechproj-not-a-package"));
    }
    if manifest.version > VERSION {
        return Err(t!("speechproj-too-new", version = manifest.version as i64, app = manifest.app_version.clone()));
    }
    for e in &manifest.engines {
        if crate::engines::get(&e.id).is_none() {
            return Err(t!("speechproj-engine-missing", engine = e.id.clone()));
        }
    }
    let mut declared=BTreeSet::new();
    for a in &manifest.assets {
        if !declared.insert(&a.path){return Err("speechproj: duplicate manifest entry".into());}
    }
    if archive.names().any(|k|k!="manifest.json" && !declared.contains(k)){return Err("speechproj: unlisted archive entry".into());}
    let mut project = archive.project()?;
    super::acting::strip_timing_proofs(&mut project);
    super::drama_ipa_provenance::strip(&mut project);
    project.pinyin_receipts.clear(); // Never export/import private per-take hearing records.
    super::validate(&project)?;
    let assets = project_assets(&project);
    check_project_asset_names(&assets)?;
    check_portable_destinations(assets.values().cloned().chain(
        archive.names()
            .filter_map(|path| path.strip_prefix("audio/"))
            .filter(|name| safe_asset_name(name))
            .map(|name| format!("takes/{name}")),
    ))?;
    if project.performance.is_some() {
        // Old packages could name takes even in a text-only export. Acting exports clear
        // those references, so surviving recipe, approval and pin references need real audio.
        for take in project.blocks().flat_map(|b| &b.takes) {
            let name = format!("audio/{}", take.file);
            if !manifest.with_audio || !safe_asset_name(&take.file) || archive.size(&name).unwrap_or_default() == 0 {
                return Err("performance: missing take audio".into());
            }
        }
    }
    // Validate every member, including entries not needed after parsing.
    // No visible project or library mutation begins on a CRC/hash/size failure.
    for asset in &manifest.assets {
        archive.verify(asset)?;
    }
    let mut recordings = BTreeMap::new();
    let mut seen_recordings = BTreeSet::new();
    for s in project.performance.iter().flat_map(|p|p.samples.iter().flatten()).filter(|s|s.asset_id.is_some()){
        let path = format!("performance/sample-{}.wav",s.asset_id.as_ref().unwrap());
        if !seen_recordings.insert(path.clone()) {
            return Err("performance: unexpected sample".into());
        }
        let wav = archive.bytes(&path, SAMPLE_BUDGET)?;
        super::storage::check_wav(s,&wav)?;
        if include.contains(&s.id) {
            recordings.insert(s.id.clone(),wav);
        }
    }
    if include.iter().collect::<BTreeSet<_>>().len()!=include.len() || seen_recordings.len()!=archive.names().filter(|k|k.starts_with("performance/")).count() || include.iter().any(|id|!recordings.contains_key(id)){
        return Err("performance: unexpected sample".into());
    }
    if let Some(perf)=project.performance.as_mut() {
        super::acting::detach(perf,include,crate::performance::types::Availability::Detached);
        super::acting::redact_line_archive(perf);
    }
    let approved: BTreeSet<_> = include.iter().collect();
    let request_key = sha(&serde_json::to_vec(&(digest, approved)).map_err(|e| e.to_string())?);
    Ok(PreparedArchive { request_key, manifest, project, archive, assets, recordings })
}

#[cfg(test)]
fn prepare_archive<'a>(bytes: &'a [u8], include: &[String], reviewed_sha256: Option<&str>) -> Result<PreparedArchive<Cursor<&'a [u8]>>, String> {
    prepare_archive_reader(Cursor::new(bytes), include, reviewed_sha256)
}

#[cfg(test)]
pub fn unpack_reviewed(
    p: &SpeechPaths, bytes: &[u8], include: &[String], reviewed_sha256: Option<&str>,
) -> Result<(String, Vec<String>), String> {
    unpack_reader(p, Cursor::new(bytes), include, reviewed_sha256, false)
}

pub(super) fn unpack_file(p: &SpeechPaths, upload: std::fs::File, mcp: bool) -> Result<(String, Vec<String>), String> {
    unpack_reader(p, upload, &[], None, mcp)
}

fn unpack_reader<R: Read + Seek>(
    p: &SpeechPaths, source: R, include: &[String], reviewed_sha256: Option<&str>, mcp: bool,
) -> Result<(String, Vec<String>), String> {
    let mut prepared = prepare_archive_reader(source, include, reviewed_sha256)?;
    if mcp && !prepared.project.pronunciation_annotations.is_empty() {
        return Err("Private pronunciation notes: import this project in the editor.".into());
    }
    if prepared.archive.size("voices.zip").is_some() {
        return paired_import::run(p, prepared, || Ok(()));
    }
    if !prepared.manifest.take_keys.is_empty() {
        restore_take_keys(p, &mut prepared.project, &prepared.manifest.take_keys);
    }
    let pid = sp::new_id();
    let project_dir = p.workspace.join(&pid);
    if !prepared.manifest.quiet_captions.is_empty() || !quiet_playback::digests(&prepared.project)?.is_empty(){
        // A failed media/header/caption/receipt/project write must not leave a
        // new id or a take tree. Stage on the destination volume, just as in
        // paired project/voice imports, then publish the whole staged folder.
        std::fs::create_dir_all(&p.workspace).map_err(|e|e.to_string())?;
        let tmp=tempfile::Builder::new().prefix(".speech-import-").tempdir_in(&p.workspace).map_err(|e|e.to_string())?;
        let dir=tmp.path().join(&pid);std::fs::create_dir(&dir).map_err(|e|e.to_string())?;
        materialize_assets(&dir,&prepared.assets,&prepared.archive)?;
        quiet_playback::import(&dir,&prepared.project,&prepared.manifest)?;
        super::storage::write_private_import(tmp.path(),&pid,&prepared.project,&prepared.recording_bytes())?;
        super::storage::publish_new_import(&p.workspace,&pid,||paired_stage::rename_owned_directory(&dir,&project_dir).map_err(|e|e.to_string()))?;
        return Ok((pid,Vec::new()));
    }
    materialize_assets(&project_dir, &prepared.assets, &prepared.archive)?;
    super::storage::save_samples(&p.workspace,&pid,&prepared.project,&prepared.recording_bytes())?;
    Ok((pid, Vec::new()))
}

#[cfg(test)]
pub(crate) fn import_archive_fixture_with_hook(
    p: &SpeechPaths,
    bytes: &[u8],
    fault: impl Fn() -> std::io::Result<()>,
) -> Result<(String, Vec<String>), String> {
    paired_import::run(p, prepare_archive(bytes, &[], None)?, fault)
}

pub(crate) fn recover_archive_imports(p: &SpeechPaths) -> std::io::Result<()> { paired_import::recover(p) }

fn materialize_assets<R: Read + Seek>(
    project_dir: &Path, assets: &BTreeMap<String, String>, archive: &archive_read::CheckedZip<R>,
) -> Result<(), String> {
    for (archive_path, project_path) in assets {
        if archive.size(archive_path).is_none() { continue; }
        let target = project_dir.join(project_path);
        let dir = target.parent().expect("project asset directory");
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let output = std::fs::File::create_new(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        archive.transfer(archive_path, output)?;
    }
    let takes = project_dir.join("takes");
    for path in archive.names().filter(|k| k.starts_with("audio/")) {
        let file = path.trim_start_matches("audio/");
        if !safe_asset_name(file) {
            continue;
        }
        std::fs::create_dir_all(&takes).map_err(|e| format!("{}: {e}", takes.display()))?;
        let output = std::fs::File::create_new(takes.join(file)).map_err(|e| format!("{file}: {e}"))?;
        archive.transfer(path, output)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(root: &std::path::Path) -> SpeechPaths {
        SpeechPaths {
            repo_root: root.to_path_buf(),
            workspace: root.join("workspace"),
            voices_dir: root.join("voices"),
            models_root: root.join("models"),
        }
    }

    #[test]
    fn a_package_comes_back_as_a_new_project_and_a_damaged_one_is_refused() {
        let a = tempfile::tempdir().unwrap();
        let pa = paths(a.path());
        std::fs::create_dir_all(&pa.voices_dir).unwrap();
        crate::audio::wavio::write_mono_f32(&pa.voices_dir.join("Anna.wav"), &[0.1; 2400], 24_000).unwrap();
        let mut project = sp::from_text("Тест", "Привет.\n\nПока.", "Рассказчик");
        project.settings.voice = Some("Anna".into());
        crate::speech::save(&pa.workspace, "p1", &project).unwrap();
        let (file, _) = pack(&pa, "p1", false).unwrap();
        let bytes = std::fs::read(pa.workspace.join("p1").join("exports").join(&file)).unwrap();

        let b = tempfile::tempdir().unwrap();
        let pb = paths(b.path());
        std::fs::create_dir_all(&pb.voices_dir).unwrap();
        crate::audio::wavio::write_mono_f32(&pb.voices_dir.join("Anna.wav"), &[0.5; 2400], 24_000).unwrap();
        let (pid, added) = unpack(&pb, &bytes).unwrap();
        let back = crate::speech::load(&pb.workspace, &pid).unwrap();
        assert_eq!(back.blocks().count(), 2);
        assert_eq!(added, vec!["Anna 2".to_string()]);
        assert_eq!(back.settings.voice.as_deref(), Some("Anna 2"));

        let mut broken = bytes.clone();
        let at = broken.windows(5).position(|w| w == b"\xd0\x9f\xd1\x80\xd0").unwrap_or(broken.len() / 2);
        broken[at] ^= 0xff;
        assert!(unpack(&pb, &broken).is_err());
        assert!(unpack(&pb, b"not a zip").is_err());
    }

    #[test]
    fn portable_archive_keeps_word_timings_without_local_timing_authority() {
        use crate::audio::qc::Check;
        let root = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        let mut project = sp::from_text("book", "one", "speaker");
        let qc = Check {
            text_checked: true,
            timed: vec![("one".into(), 0.05, 0.1)],
            timing_proof: Some("local-timing".into()),
            ..Default::default()
        };
        project.chapters[0].blocks[0].takes.push(sp::Take {
            n: 1, file: "take.wav".into(), qc: Some(qc.clone()), ..Default::default()
        });
        crate::speech::save(&p.workspace, "p1", &project).unwrap();
        let takes = p.workspace.join("p1/takes");
        std::fs::create_dir_all(&takes).unwrap();
        crate::audio::wavio::write_mono_f32(&takes.join("take.wav"), &[0.1; 2400], 24_000).unwrap();

        let (file, _) = pack(&p, "p1", true).unwrap();
        let bytes = std::fs::read(p.workspace.join("p1/exports").join(file)).unwrap();
        let portable = archive_read::CheckedZip::open(Cursor::new(bytes)).unwrap();
        let exported = portable.project().unwrap();
        let exported_check = exported.blocks().next().unwrap().takes[0].qc.as_ref().unwrap();
        assert_eq!(exported_check.timed, qc.timed);
        assert_eq!(exported_check.timing_proof, None);
        let original = crate::speech::load(&p.workspace, "p1").unwrap();
        assert_eq!(original.blocks().next().unwrap().takes[0].qc.as_ref(), Some(&qc));

        // An older producer may include local QC fields in its archive.
        let mut manifest = portable.manifest().unwrap();
        let mut members = Vec::new();
        for asset in &mut manifest.assets {
            let bytes = if asset.path == "project.json" {
                serde_json::to_vec(&project).unwrap()
            } else {
                portable.bytes(&asset.path, asset.size).unwrap()
            };
            asset.size = bytes.len() as u64;
            asset.sha256 = sha(&bytes);
            members.push((asset.path.clone(), bytes));
        }
        members.push(("manifest.json".into(), serde_json::to_vec(&manifest).unwrap()));
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in members {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        let archive = writer.finish().unwrap().into_inner();
        let target = paths(&root.path().join("imported"));
        let (pid, _) = unpack(&target, &archive).unwrap();
        let imported = crate::speech::load(&target.workspace, &pid).unwrap();
        let imported_check = imported.blocks().next().unwrap().takes[0].qc.as_ref().unwrap();
        assert_eq!(imported_check.timed, qc.timed);
        assert_eq!(imported_check.timing_proof, None);
    }

    #[test]
    fn drama_ipa_package_never_transfers_local_render_authority() {
        use crate::speech::{
            corpus, drama_ipa::{Mode, CORPUS}, drama_ipa_provenance::tests::fixture_audio,
        };
        let root = tempfile::tempdir().unwrap();
        let p = paths(root.path());
        let mut project = corpus::optional_project(CORPUS, "trial", "speaker").unwrap();
        project.settings.drama_ipa_trial = Some(Mode::Compat);
        fixture_audio(&p.workspace, "p1", &mut project, b"fLaC synthetic");
        crate::speech::save(&p.workspace, "p1", &project).unwrap();
        let (file, _) = pack(&p, "p1", true).unwrap();
        let portable = archive_read::CheckedZip::open(Cursor::new(
            std::fs::read(p.workspace.join("p1/exports").join(file)).unwrap()
        )).unwrap();
        let exported = portable.project().unwrap();
        assert_eq!(exported.blocks().next().unwrap().takes[0].n, 1);
        assert!(exported.blocks().next().unwrap().takes[0].drama_ipa_request.is_none());
        assert!(exported.blocks().next().unwrap().takes[0].drama_ipa_origin.is_none());
        assert!(crate::speech::load(&p.workspace, "p1").unwrap().blocks().next().unwrap().takes[0].drama_ipa_request.is_some());

        // Even externally supplied JSON with an exact copy of a real local
        // record and correct archive digests has no local render authority.
        let mut manifest = portable.manifest().unwrap();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for asset in &mut manifest.assets {
            let bytes = if asset.path == "project.json" { serde_json::to_vec(&project).unwrap() }
                else { portable.bytes(&asset.path, asset.size).unwrap() };
            asset.size = bytes.len() as u64;
            asset.sha256 = sha(&bytes);
            writer.start_file(&asset.path, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.start_file("manifest.json", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
        let archive = writer.finish().unwrap().into_inner();
        let target = paths(&root.path().join("imported"));
        let (pid, _) = unpack(&target, &archive).unwrap();
        let imported = crate::speech::load(&target.workspace, &pid).unwrap();
        let t = &imported.blocks().next().unwrap().takes[0];
        assert_eq!(std::fs::read(target.workspace.join(&pid).join("takes").join(&t.file)).unwrap(), b"fLaC synthetic");
        assert!(t.drama_ipa_request.is_none() && t.drama_ipa_origin.is_none());
        // Check the raw DB too; loading alone would prune a cross-project binding.
        let stored = std::fs::read_to_string(target.workspace.join(&pid).join("project.json")).unwrap();
        assert!(!stored.contains("\"drama_ipa_request\"") && !stored.contains("\"drama_ipa_origin\""));
    }

    #[test]
    fn the_manifest_names_each_engine_with_its_version_once() {
        let mut project = sp::from_text("Тест", "Привет.\n\nПока.", "Рассказчик");
        project.settings.engine = "qwen3-tts".into();
        let tags = ["higgs:q8_0", "qwen3-tts:Q4_K_M"];
        for (b, tag) in project.chapters[0].blocks.iter_mut().zip(tags) {
            b.takes.push(sp::Take { n: 1, engine: tag.into(), ..Default::default() });
            b.takes.push(sp::Take { n: 2, engine: tag.into(), ..Default::default() });
        }
        let need = engines_of(&project, "qwen3-tts:Q4_K_M".into());
        let got: Vec<(&str, &str)> = need.iter().map(|e| (e.id.as_str(), e.version.as_str())).collect();
        assert_eq!(got, vec![("qwen3-tts", "qwen3-tts:Q4_K_M"), ("higgs", "higgs:q8_0")]);
    }
}
