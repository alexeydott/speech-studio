use super::*;

const LEGACY: &[u8] = br#"{
  "kind":"speech", "version":1, "name":"Legacy", "created":1700000123,
  "chapters":[{"id":"chapter-old", "blocks":[{
    "id":"block-old", "speaker":"Anna", "text":"Hello", "active":1,
    "takes":[{"n":1,"file":"old.flac","duration":1.25,"key":"legacy-key","created":1700000456}]
  }]}]
}"#;

pub(super) fn paths(root: &std::path::Path) -> SpeechPaths {
    SpeechPaths {
        repo_root: root.into(),
        workspace: root.join("workspace"),
        voices_dir: root.join("voices"),
        models_root: root.join("models"),
    }
}

#[test]
fn export_checks_the_same_portable_limits_before_touching_the_existing_archive() {
    let root = tempfile::tempdir().unwrap();
    let from = paths(root.path());
    let pid = sp::new_id();
    let mut project = sp::from_text("Bounded archive", "A synthetic book.", "Narrator");
    project.settings.voice = Some("Narrator".into());
    let block = &mut project.chapters[0].blocks[0];
    block.active = Some(1);
    block.takes.push(sp::Take {
        n: 1,
        file: "book.flac".into(),
        ..Default::default()
    });
    super::super::storage::save(&from.workspace, &pid, &project).unwrap();
    let project_dir = from.workspace.join(&pid);
    let takes = project_dir.join("takes");
    std::fs::create_dir_all(&takes).unwrap();
    let book_audio = vec![1; 32 * 1024];
    std::fs::write(takes.join("book.flac"), &book_audio).unwrap();
    std::fs::create_dir_all(&from.voices_dir).unwrap();
    std::fs::write(from.voices_dir.join("Narrator.wav"), b"synthetic audio").unwrap();
    std::fs::write(from.voices_dir.join("Narrator.txt"), b"speech").unwrap();

    let (filename, _) = pack(&from, &pid, true).unwrap();
    let exports = project_dir.join("exports");
    let dest = exports.join(filename);
    let ordinary = std::fs::read(&dest).unwrap();
    let index = archive_read::CheckedZip::open(Cursor::new(&ordinary)).unwrap();
    let manifest = index.size("manifest.json").unwrap();
    let project = index.size("project.json").unwrap();
    let nested_zip = index.size("voices.zip").unwrap();
    let voices = crate::voices::zip_plan::VoiceLimits {
        total: 21, media_member: 15, metadata_member: 6, entries: 2,
    };
    let exact = PackageLimits { manifest, project, nested_zip, voices };
    let run = |limits| pack_with_limits(&from, &pid, (true, &[]), false, None, false, limits);
    let mut denied = Vec::new();
    denied.push((PackageLimits { manifest: manifest - 1, ..exact }, "manifest.json"));
    denied.push((PackageLimits { project: project - 1, ..exact }, "project.json"));
    denied.push((PackageLimits { nested_zip: nested_zip - 1, ..exact }, "voice archive"));
    for (counted, marker) in [
        (crate::voices::zip_plan::VoiceLimits { total: 20, ..voices }, "budget"),
        (crate::voices::zip_plan::VoiceLimits { media_member: 14, ..voices }, "budget"),
        (crate::voices::zip_plan::VoiceLimits { metadata_member: 5, ..voices }, "budget"),
        (crate::voices::zip_plan::VoiceLimits { entries: 1, ..voices }, "too many entries"),
    ] {
        denied.push((PackageLimits { voices: counted, ..exact }, marker));
    }
    for (limits, marker) in denied {
        assert!(run(limits).unwrap_err().contains(marker));
        assert_eq!(std::fs::read(&dest).unwrap(), ordinary);
        assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 1);
    }

    run(exact).unwrap();
    let zipped = std::fs::read(dest).unwrap();
    let checked = archive_read::CheckedZip::open_with_limits(Cursor::new(&zipped), exact).unwrap();
    checked.manifest().unwrap();
    checked.project().unwrap();
    assert!(checked.size("audio/book.flac").unwrap() > exact.project);
    let target_root = tempfile::tempdir().unwrap();
    let target = paths(target_root.path());
    let (imported, _) = unpack(&target, &zipped).unwrap();
    assert_eq!(std::fs::read(target.workspace.join(imported).join("takes/book.flac")).unwrap(), book_audio);
    assert_eq!(std::fs::read(target.voices_dir.join("Narrator.wav")).unwrap(), b"synthetic audio");
}

#[test]
fn export_refuses_an_ambiguous_voice_sidecar_without_overwriting_prior_archive() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let pid = sp::new_id();
    let mut project = sp::from_text("Both voices", "A synthetic book.", "Narrator");
    project.settings.voice = Some("Narrator".into());
    project.settings.lang_voices.insert("en".into(), "Narrator.words".into());
    super::super::storage::save(&p.workspace, &pid, &project).unwrap();
    std::fs::create_dir_all(&p.voices_dir).unwrap();
    for (name, bytes) in [("Narrator.wav", b"first".as_slice()), ("Narrator.words.wav", b"second".as_slice())] {
        std::fs::write(p.voices_dir.join(name), bytes).unwrap();
    }
    let (name, _) = pack(&p, &pid, false).unwrap();
    let path = p.workspace.join(&pid).join("exports").join(name);
    let previous = std::fs::read(&path).unwrap();
    // Both names are legal and can round-trip without the ambiguous sidecar.
    let imported_root = tempfile::tempdir().unwrap();
    let restored = paths(imported_root.path());
    let (imported, _) = unpack(&restored, &previous).unwrap();
    let loaded = crate::speech::load(&restored.workspace, &imported).unwrap();
    // The destination may assign a nonconflicting name for reserved sidecar aliases.
    let second = loaded.settings.lang_voices.get("en").unwrap();
    assert_eq!(std::fs::read(restored.voices_dir.join("Narrator.wav")).unwrap(), b"first");
    assert_eq!(std::fs::read(restored.voices_dir.join(format!("{second}.wav"))).unwrap(), b"second");
    std::fs::write(p.voices_dir.join("Narrator.words.json"), b"[]").unwrap();
    let error = pack(&p, &pid, false).unwrap_err();
    assert!(error.contains("ambiguous voice ZIP entry Narrator.words.json"), "{error}");
    assert_eq!(std::fs::read(path).unwrap(), previous);
}

pub(super) fn legacy_package(project: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
    legacy_package_with_method(project, extra, zip::CompressionMethod::Deflated)
}

fn legacy_package_with_method(
    project: &[u8], extra: &[(&str, &[u8])], method: zip::CompressionMethod,
) -> Vec<u8> {
    let mut files = vec![("project.json", project)];
    files.extend_from_slice(extra);
    let manifest = serde_json::json!({
        "format":"speechproj", "version":1, "app_version":"0.1.0", "created":1700000123,
        "name":"Legacy", "engines":[{"id":"higgs"}], "with_audio":!extra.is_empty(), "voices":[],
        "assets":files.iter().map(|(path, bytes)| serde_json::json!({"path":path,"size":bytes.len(),"sha256":sha(bytes)})).collect::<Vec<_>>()
    });
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    out.start_file("manifest.json", options).unwrap();
    out.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
    for (name, bytes) in files {
        out.start_file(name, options).unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn package_crc_failure_never_materializes_project_or_voice() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let marker = b"synthetic CRC mutation in stored media";
    let voices = archive_with_voice_members(&[("Synthetic.wav", b"fixture")]);
    let mut package = legacy_package_with_method(
        LEGACY, &[("voices.zip", &voices), ("audio/old.flac", marker)], zip::CompressionMethod::Stored,
    );
    let data_start = {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&package)).unwrap();
        let media = zip.by_name("audio/old.flac").unwrap();
        assert_eq!(media.compression(), zip::CompressionMethod::Stored);
        media.data_start().unwrap() as usize
    };
    assert_eq!(&package[data_start..data_start + marker.len()], marker);
    package[data_start] ^= 1;
    assert!(unpack(&p, &package).is_err());
    assert!(!p.workspace.exists() && !p.voices_dir.exists());
}

#[tokio::test]
async fn package_http_streams_chunks_and_never_imports_an_incomplete_multipart() {
    use axum::{body::{Body, Bytes, to_bytes}, http::{Request, StatusCode}};
    use std::io;
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let st = crate::AppState::new(root.path());
    let app = crate::app::build_router(st.clone());
    let package = legacy_package(LEGACY, &[("audio/old.flac", b"streamed fixture take")]);
    let mut body = b"--fixture\r\nContent-Disposition: form-data; name=\"file\"; filename=\"book.speechproj\"\r\n\r\n".to_vec();
    body.extend_from_slice(&package);
    body.extend_from_slice(b"\r\n--fixture\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nsmall trailer");
    let complete = b"\r\n--fixture--\r\n";
    let before = std::fs::read_dir(&st.workspace).unwrap().count();
    for (ending, disconnect, expected) in [
        (b"".as_slice(), false, StatusCode::BAD_REQUEST),
        (b"".as_slice(), true, StatusCode::BAD_REQUEST),
        (complete.as_slice(), false, StatusCode::OK),
    ] {
        let chunks = body.chunks(7).chain(ending.chunks(7))
            .map(|chunk| Ok::<Bytes, io::Error>(Bytes::copy_from_slice(chunk)))
            .chain(disconnect.then(|| Err(io::Error::other("synthetic transport disconnected"))))
            .collect::<Vec<_>>();
        let req = Request::post("/speechproj/import")
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("content-type", "multipart/form-data; boundary=fixture")
            .body(Body::from_stream(futures_util::stream::iter(chunks))).unwrap();
        let reply = app.clone().oneshot(req).await.unwrap();
        let status = reply.status();
        let bytes = to_bytes(reply.into_body(), 64 * 1024).await.unwrap();
        assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
        if expected != StatusCode::OK {
            assert_eq!(std::fs::read_dir(&st.workspace).unwrap().count(), before);
            continue;
        }
        let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let pid = result["project_id"].as_str().unwrap();
        assert!(result["voices_added"].as_array().unwrap().is_empty());
        assert_eq!(
            std::fs::read(st.workspace.join(pid).join("takes/old.flac")).unwrap(),
            b"streamed fixture take"
        );
    }
}

#[test]
fn old_packages_keep_project_fields_and_defaults_through_the_new_storage() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let (id, voices) = unpack(&p, &legacy_package(LEGACY, &[])).unwrap();
    assert!(voices.is_empty());
    let project = crate::speech::load(&p.workspace, &id).unwrap();
    assert_eq!(project.created, 1_700_000_123);
    assert_eq!(project.settings.engine, "higgs");
    assert_eq!(project.settings.params.top_k, 50);
    let block = project.blocks().next().unwrap();
    assert_eq!(block.id, "block-old");
    assert_eq!(block.active, Some(1));
    assert_eq!(block.takes[0].key, "legacy-key");
    assert_eq!(block.takes[0].created, 1_700_000_456);
    assert_eq!(block.takes[0].bytes, 0);
    assert!(block.takes[0].engine.is_empty());
    assert_eq!(crate::app::revision(&id), 1);
    assert_eq!(std::fs::read_dir(p.workspace.join(id)).unwrap().count(), 1);
}

#[test]
fn invalid_package_projects_are_refused_before_voice_import_or_audio_publication() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let mut project: serde_json::Value = serde_json::from_slice(LEGACY).unwrap();
    let block = project["chapters"][0]["blocks"][0].clone();
    project["chapters"][0]["blocks"].as_array_mut().unwrap().push(block);
    let bytes = serde_json::to_vec(&project).unwrap();
    let archive = legacy_package(&bytes, &[("voices.zip", b"invalid voices zip"), ("audio/old.flac", b"audio")]);
    let error = unpack(&p, &archive).unwrap_err();
    assert_eq!(error, "block id \"block-old\" is empty or repeated");
    assert!(!p.voices_dir.exists());
    assert!(!p.workspace.exists());
}

#[test]
fn audio_packages_round_trip_take_bytes_keys_and_active_selection() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let audio = b"opaque archived take bytes";
    let (id, _) = unpack(&p, &legacy_package(LEGACY, &[("audio/old.flac", audio)])).unwrap();
    let before = crate::speech::load(&p.workspace, &id).unwrap();
    let (name, _) = pack(&p, &id, true).unwrap();
    let bytes = std::fs::read(p.workspace.join(&id).join("exports").join(name)).unwrap();
    let other = tempfile::tempdir().unwrap();
    let dest = paths(other.path());
    let (copied, _) = unpack(&dest, &bytes).unwrap();
    assert_eq!(crate::speech::load(&dest.workspace, &copied).unwrap(), before);
    assert_eq!(std::fs::read(dest.workspace.join(copied).join("takes/old.flac")).unwrap(), audio);
}

#[test]
fn large_book_reopens_after_save_and_package_restore_with_continuation() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let mut project = crate::speech::project::from_text("Book", "One paragraph.", "Narrator");
    project.settings.continuation = true;
    let template = project.chapters[0].blocks[0].clone();
    project.chapters[0].blocks = (0..6000).map(|n| {
        let mut block = template.clone();
        block.id = format!("{n:010}");
        block.text = format!("Paragraph {n}. {}", "A sentence of the book. ".repeat(6));
        block
    }).collect();
    let pid = crate::speech::project::new_id();
    crate::speech::save(&p.workspace, &pid, &project).unwrap();
    let opened = crate::speech::load(&p.workspace, &pid).unwrap();
    let before = crate::speech::jobs::keys_cached(&p, &opened);
    assert_eq!(before.len(), 6000);
    let (name, _) = pack(&p, &pid, false).unwrap();
    let bytes = std::fs::read(p.workspace.join(&pid).join("exports").join(name)).unwrap();
    let (restored, _) = unpack(&p, &bytes).unwrap();
    let loaded = crate::speech::load(&p.workspace, &restored).unwrap();
    assert_eq!(loaded.chapters, opened.chapters);
    assert_eq!(crate::speech::jobs::keys_cached(&p, &loaded), before);
}

#[test]
fn a_project_package_carries_the_dictionary_and_restores_it() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let mut project = crate::speech::project::from_text("Book", "Hello", "Narrator");
    project.dictionary = vec![crate::text::pron_dict::Entry {
        id: "e1".into(),
        find: "замок".into(),
        say: "з+амок".into(),
        ..Default::default()
    }];
    let pid = crate::speech::project::new_id();
    crate::speech::save(&p.workspace, &pid, &project).unwrap();
    let (name, _) = pack(&p, &pid, false).unwrap();
    let bytes = std::fs::read(p.workspace.join(&pid).join("exports").join(name)).unwrap();
    let (restored, _) = unpack(&p, &bytes).unwrap();
    let loaded = crate::speech::load(&p.workspace, &restored).unwrap();
    assert_eq!(loaded.dictionary.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["e1"]);
}

#[test]
fn imported_voice_keeps_current_takes_and_does_not_refresh_stale_ones() {
    let src = tempfile::tempdir().unwrap();
    let pa = paths(src.path());
    let voice = "Anna (book)";
    std::fs::create_dir_all(&pa.voices_dir).unwrap();
    std::fs::write(pa.voices_dir.join(format!("{voice}.wav")), b"voice").unwrap();
    std::fs::write(pa.voices_dir.join(format!("{voice}.lab")), b"original transcript").unwrap();
    let mut project = sp::from_text("Book", "Hello.\n\nGoodbye.", "Narrator");
    project.settings.engine = "drama3".into();
    project.settings.lang = "ru".into();
    project.settings.lang_voices.insert("en".into(), voice.into());
    for block in &mut project.chapters[0].blocks {
        block.lang = "en".into();
    }
    let keys = super::super::jobs::keys(&pa, &project);
    let takes = pa.workspace.join("book/takes");
    std::fs::create_dir_all(&takes).unwrap();
    for (index, block) in project.chapters[0].blocks.iter_mut().enumerate() {
        let file = format!("take-{index}.flac");
        std::fs::write(takes.join(&file), b"take").unwrap();
        let key = if index == 0 { keys[&block.id].clone() } else { "stale-before-packing".into() };
        block.active = Some(1);
        block.takes.push(sp::Take { n: 1, file, key, voice: voice.into(), ..Default::default() });
    }
    crate::speech::save(&pa.workspace, "book", &project).unwrap();
    let (name, _) = pack(&pa, "book", true).unwrap();
    let bytes = std::fs::read(pa.workspace.join("book/exports").join(name)).unwrap();

    let dest = tempfile::tempdir().unwrap();
    let pb = paths(dest.path());
    std::fs::create_dir_all(&pb.voices_dir).unwrap();
    std::fs::write(pb.voices_dir.join(format!("{voice}.wav")), b"voice").unwrap();
    std::fs::write(pb.voices_dir.join(format!("{voice}.txt")), b"different transcript").unwrap();
    let (id, added) = unpack(&pb, &bytes).unwrap();
    let copied = crate::speech::load(&pb.workspace, &id).unwrap();
    let local_name = format!("{voice} 2");
    assert_eq!(added, [local_name.clone()]);
    assert_eq!(copied.settings.lang_voices["en"], local_name);
    assert_eq!(crate::voices::read_transcript(&pb.voices_dir, &local_name).as_deref(), Some("original transcript"));
    let keys = super::super::jobs::keys(&pb, &copied);
    let statuses: Vec<_> = copied.blocks().map(|b| sp::status(&copied, b, &keys[&b.id])).collect();
    assert_eq!(statuses, ["ready", "stale"]);
    assert_eq!(copied.chapters[0].blocks[0].takes[0].voice, local_name);
}

#[test]
fn imported_linked_takes_follow_the_rebased_predecessor_even_after_a_voice_collision() {
    let src = tempfile::tempdir().unwrap();
    let p = paths(src.path());
    let voice = "Narrator";
    let engine = crate::engines::models::DRAMA_TTS;
    std::fs::create_dir_all(&p.voices_dir).unwrap();
    std::fs::write(p.voices_dir.join("Narrator.wav"), b"source voice").unwrap();
    std::fs::write(p.voices_dir.join("Narrator.txt"), b"source transcript").unwrap();
    let mut project = sp::from_text("Book", "Hello.\n\nGoodbye.", voice);
    project.settings.engine = engine.into();
    project.settings.lang = "en".into();
    project.settings.voice = Some(voice.into());
    let takes = p.workspace.join("book/takes");
    std::fs::create_dir_all(&takes).unwrap();
    for index in 0..2 {
        let block = &mut project.chapters[0].blocks[index];
        let file = format!("take-{index}.flac");
        std::fs::write(takes.join(&file), b"take").unwrap();
        block.match_previous = index == 1;
        block.active = Some(1);
        block.takes.push(sp::Take {
            n: 1, file, voice: voice.into(), engine: engine.into(), spoken: block.text.clone(),
            duration: 1.0, ..Default::default()
        });
        let block = &project.chapters[0].blocks[index];
        let key = super::super::jobs::block_key(&p, &project, block).unwrap();
        project.chapters[0].blocks[index].takes[0].key = key;
    }
    let original = super::super::jobs::keys(&p, &project);
    crate::speech::save(&p.workspace, "book", &project).unwrap();
    let (name, _) = pack(&p, "book", true).unwrap();
    let archive = std::fs::read(p.workspace.join("book/exports").join(name)).unwrap();

    for collision in [false, true] {
        let dest = tempfile::tempdir().unwrap();
        let p = paths(dest.path());
        if collision {
            std::fs::create_dir_all(&p.voices_dir).unwrap();
            std::fs::write(p.voices_dir.join("Narrator.wav"), b"other voice").unwrap();
        }
        let (id, _) = unpack(&p, &archive).unwrap();
        let copied = crate::speech::load(&p.workspace, &id).unwrap();
        assert_eq!(copied.settings.voice.as_deref(), Some(if collision { "Narrator 2" } else { voice }));
        assert!(copied.chapters[0].blocks[1].match_previous);
        let keys = super::super::jobs::keys(&p, &copied);
        for block in copied.blocks() {
            assert_eq!(block.takes[0].key, keys[&block.id]);
            assert_eq!(sp::status(&copied, block, &keys[&block.id]), "ready");
            if collision { assert_ne!(keys[&block.id], original[&block.id]); }
        }
    }
}

#[test]
fn project_assets_are_transferred_even_without_takes() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let mut project = sp::from_text("Book", "Hello", "Narrator");
    project.book = Some(sp::BookMeta { cover: Some("cover.png".into()), ..Default::default() });
    project.chapters[0].blocks[0].own_ref = Some(sp::OwnRef { file: "reference.wav".into(), ..Default::default() });
    project.tracks.push(sp::Track {
        id: "track".into(),
        clips: vec![sp::TrackClip { id: "clip".into(), file: "music.flac".into(), duration: 1.0, ..Default::default() }],
        ..Default::default()
    });
    crate::speech::save(&p.workspace, "book", &project).unwrap();
    let files = [("cover.png", b"cover".as_slice()), ("refs/reference.wav", b"reference"), ("media/music.flac", b"music")];
    for (path, bytes) in files {
        let target = p.workspace.join("book").join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
    let (name, _) = pack(&p, "book", false).unwrap();
    let bytes = std::fs::read(p.workspace.join("book/exports").join(name)).unwrap();
    let (id, _) = unpack(&p, &bytes).unwrap();
    assert_eq!(crate::speech::load(&p.workspace, &id).unwrap(), project);
    for (path, bytes) in files {
        assert_eq!(std::fs::read(p.workspace.join(&id).join(path)).unwrap(), bytes);
    }
}

#[test]
fn portable_archive_checks_distinct_audio_spellings_before_publication() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let mut project: SpeechProject = serde_json::from_slice(LEGACY).unwrap();
    let block = &mut project.chapters[0].blocks[0];
    block.takes[0].file = "Voice.flac".into();
    let mut second = block.takes[0].clone();
    second.n = 2;
    second.file = "voice.flac".into();
    block.takes.push(second);
    let wire = serde_json::to_vec(&project).unwrap();
    let archive = legacy_package(
        &wire,
        &[("audio/Voice.flac", b"first take"), ("audio/voice.flac", b"second take")],
    );
    assert_eq!(unpack(&p, &archive).unwrap_err(), "speechproj: ambiguous portable asset destination");
    assert!(!p.workspace.exists());
    assert!(!p.voices_dir.exists());

    let p = paths(root.path());
    crate::speech::save(&p.workspace, "control", &project).unwrap();
    assert_eq!(pack(&p, "control", true).unwrap_err(), "speechproj: ambiguous portable asset destination");
    assert!(!p.workspace.join("control/exports").exists());

    project.chapters[0].blocks[0].takes[1].file = "Reply.flac".into();
    let wire = serde_json::to_vec(&project).unwrap();
    let archive = legacy_package(
        &wire,
        &[("audio/Voice.flac", b"first take"), ("audio/Reply.flac", b"second take")],
    );
    let (pid, _) = unpack(&p, &archive).unwrap();
    let take_dir = p.workspace.join(pid).join("takes");
    assert_eq!(std::fs::read(take_dir.join("Voice.flac")).unwrap(), b"first take");
    assert_eq!(std::fs::read(take_dir.join("Reply.flac")).unwrap(), b"second take");
}

#[test]
fn portable_destinations_include_windows_trailing_equivalence_and_directory_conflicts() {
    for names in [
        ["refs/Voice.wav", "refs/voice.wav. "],
        ["Takes", "takes/voice.flac"],
    ] {
        assert!(check_portable_destinations(names.map(str::to_owned)).is_err());
    }
    assert!(check_portable_destinations(["refs/Voice.wav", "media/voice.wav"].map(str::to_owned)).is_ok());
}

fn archive_with_voice_members(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut source: SpeechProject = serde_json::from_slice(LEGACY).unwrap();
    source.settings.voice = Some("Fixture".into());
    let mut voices = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in members {
        voices
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        voices.write_all(data).unwrap();
    }
    let wire = serde_json::to_vec(&source).unwrap();
    let zip = voices.finish().unwrap().into_inner();
    legacy_package(&wire, &[("voices.zip", &zip), ("audio/old.flac", b"saved take")])
}

#[test]
fn package_preflight_blocks_unwritable_workspace_before_voice_import() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    std::fs::create_dir(&p.voices_dir).unwrap();
    let existing = p.voices_dir.join("Fixture.wav");
    std::fs::write(&existing, b"existing reference").unwrap();
    std::fs::write(&p.workspace, b"not a directory").unwrap();
    let archive = archive_with_voice_members(&[("Fixture.wav", b"imported reference")]);

    let err = unpack(&p, &archive).unwrap_err();
    assert!(err.starts_with("speechproj: workspace is not writable:"));
    assert_eq!(std::fs::read(&p.workspace).unwrap(), b"not a directory");
    assert_eq!(std::fs::read(existing).unwrap(), b"existing reference");
    assert_eq!(std::fs::read_dir(&p.voices_dir).unwrap().count(), 1);
}

#[test]
fn package_voice_preflight_checks_all_relevant_cards_before_library_writes() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    std::fs::create_dir(&p.voices_dir).unwrap();
    let existing = p.voices_dir.join("Fixture.wav");
    std::fs::write(&existing, b"existing reference").unwrap();
    let invalid = archive_with_voice_members(&[
        ("Fixture.wav", b"imported reference"),
        ("Zulu.wav", b"second reference"),
        ("Zulu.json", b"invalid card"),
    ]);
    let err = unpack(&p, &invalid).unwrap_err();
    assert!(err.starts_with("Zulu.json:"));
    assert_eq!(std::fs::read(&existing).unwrap(), b"existing reference");
    assert_eq!(std::fs::read_dir(&p.voices_dir).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&p.workspace).unwrap().count(), 0);

    // No card on an actual recording is valid; metadata-only groups are ignored.
    let valid = archive_with_voice_members(&[
        ("Fixture.wav", b"imported reference"),
        ("Unused.json", b"ignored without audio"),
    ]);
    let (pid, added) = unpack(&p, &valid).unwrap();
    assert_eq!(added, ["Fixture 2"]);
    assert_eq!(
        crate::speech::load(&p.workspace, &pid).unwrap().settings.voice.as_deref(),
        Some("Fixture 2")
    );
    assert_eq!(std::fs::read(existing).unwrap(), b"existing reference");
    assert_eq!(std::fs::read(p.voices_dir.join("Fixture 2.wav")).unwrap(), b"imported reference");
    assert_eq!(std::fs::read(p.workspace.join(pid).join("takes/old.flac")).unwrap(), b"saved take");
}

#[test]
fn package_staged_voice_keys_match_final_same_volume_materialization() {
    use crate::voices::zip_plan;
    let src = tempfile::tempdir().unwrap();
    let from = paths(src.path());
    std::fs::create_dir_all(&from.voices_dir).unwrap();
    std::fs::write(from.voices_dir.join("Narrator.flac"), b"synthetic audio").unwrap();
    std::fs::write(from.voices_dir.join("Narrator.txt"), b"reference").unwrap();

    let mut project = sp::from_text("Preparation fixture", "หนึ่ง.\n\nTwo.", "Narrator");
    project.settings.engine = "higgs".into();
    project.settings.voice = Some("Narrator".into());
    let keys = super::super::jobs::keys(&from, &project);
    let portable = super::super::jobs::keys_with_portable_voice_tag(&from, &project, portable_voice_tag);
    let block = &mut project.chapters[0].blocks[0];
    let bid = block.id.clone();
    block.takes.push(sp::Take { n: 1, file: "synthetic.flac".into(), key: keys[&bid].clone(), voice: "Narrator".into(), ..Default::default() });
    let receipt = BTreeMap::from([(bid.clone(), TakeKey { original: keys[&bid].clone(), portable: portable[&bid].clone() })]);
    let bytes = crate::voices::http::export_zip(&from.voices_dir, &["Narrator".into()]).unwrap();
    let parsed = zip_plan::parse(&bytes).unwrap();

    let dst = tempfile::tempdir().unwrap();
    let p = paths(dst.path());
    let private = dst.path().join("private");
    std::fs::create_dir_all(&private).unwrap();
    std::fs::create_dir_all(&p.voices_dir).unwrap();
    std::fs::write(p.voices_dir.join("Narrator.flac"), b"distinct existing").unwrap();

    let new_name = "Narrator 2";
    assert!(project.rename_voice("Narrator", new_name));
    let owned = BTreeMap::from([("Narrator".to_owned(), new_name.to_owned())]);
    let stage = zip_plan::staging::seal(&private, &parsed, &owned, |_| Ok(())).unwrap();
    restore_take_keys_using(&p, &mut project, &receipt,
        |live, name| portable_identity(if name == Some(new_name) { stage.path() } else { live }, name),
        |live, name| crate::speech::preparation::voice_tags(if name == Some(new_name) { stage.path() } else { live }, name),
    );
    let take = &project.blocks().next().unwrap().takes[0];
    assert_ne!(take.key, keys[&bid]);
    assert!(!p.voices_dir.join("Narrator 2.flac").exists());

    // No copy+retimestamp: a same-volume hard link preserves the exact
    // synthesis revision consumed by the sealed stage before publication.
    for file in ["Narrator 2.flac", "Narrator 2.txt"] {
        std::fs::hard_link(stage.path().join(file), p.voices_dir.join(file)).unwrap();
    }
    assert_eq!(super::super::jobs::keys(&p, &project)[&bid], take.key);
    assert_eq!(std::fs::read(p.voices_dir.join("Narrator.flac")).unwrap(), b"distinct existing");
}
