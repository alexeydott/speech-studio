use super::boundary_tests::{legacy_package, paths};
use super::*;
use crate::performance::types::{Availability, Performance, Purpose, Route, Storage};
use crate::speech::storage;

fn fixture() -> (SpeechProject, Vec<u8>) {
    let text = "Я же сказал, что вернусь";
    let mut project = sp::from_text("Style", text, "A");
    let b = &mut project.chapters[0].blocks[0];
    b.id = "b17".into();
    b.review = "approved".into();
    b.active = Some(1);
    b.approved_take = Some(1);
    b.pinned = Some(1);
    b.takes.push(sp::Take {
        n: 1,
        file: "take.flac".into(),
        duration: 1.0,
        ..Default::default()
    });
    let mut p: Performance = serde_json::from_str(include_str!(
        "../../../../../contracts/performance-v1/example.json"
    ))
    .unwrap();
    // The wire example also covers a separate multi-block scene. This archive
    // fixture represents only b17, with no scene or other chapter blocks.
    p.scenes = None;
    let sample = &mut p.samples.as_mut().unwrap()[0];
    sample.purpose = Purpose::Style;
    sample.reading = None;
    sample.transcript.as_mut().unwrap().text = "PRIVATE_SAMPLE_TEXT".into();
    sample.audio.from = 0;
    sample.audio.to = 4;
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: 1,
            sample_rate: 24000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    let mut hash = Sha256::new();
    hash.update(b"pcm_s16le_mono\0");
    hash.update(24000u32.to_le_bytes());
    for x in [1i16, 2, 3, 4] {
        writer.write_sample(x).unwrap();
        hash.update(x.to_le_bytes());
    }
    writer.finalize().unwrap();
    sample.audio.hash = hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let plan = &mut p.plans.as_mut().unwrap()[0];
    plan.route = Route::TtsStyle;
    plan.sample.as_mut().unwrap().purpose = Purpose::Style;
    let binding = &mut p.bindings.as_mut().unwrap()[0];
    binding.sample.as_mut().unwrap().purpose = Purpose::Style;
    binding.reading = Some(plan.snapshot.reading.clone());
    project
        .reading_revisions
        .insert("b17@1".into(), text.into());
    project.performance = Some(p);
    (project, bytes.into_inner())
}

fn sample(project: &SpeechProject) -> &crate::performance::types::PerformanceSample {
    &project
        .performance
        .as_ref()
        .unwrap()
        .samples
        .as_ref()
        .unwrap()[0]
}

#[test]
fn acting_legacy_exact_wire_and_batch_keys() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let legacy = include_str!("../../../../../contracts/performance-v1/legacy.json").trim_end();
    let mut project: SpeechProject = serde_json::from_str(legacy).unwrap();
    for section in [
        None,
        Some(serde_json::from_str(r#"{"schema":1,"styles":[]}"#).unwrap()),
    ] {
        project.performance = section;
        assert_eq!(serde_json::to_string(&project).unwrap(), legacy);
        let keys = crate::speech::jobs::keys(&p, &project);
        for (b, key) in project.blocks().zip([
            "a3a6c59fdc009651d819",
            "aa0857782cf038fc52e9",
            "4064669c2b589bb63516",
        ]) {
            assert_eq!(keys[&b.id], key);
            assert_eq!(
                crate::speech::jobs::block_key(&p, &project, b).unwrap(),
                key
            );
        }
    }
}

#[test]
fn acting_upgrade_undo_and_failed_publication() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path();
    let (mut project, wav) = fixture();
    let mut old = project.clone();
    old.performance = None;
    old.reading_revisions.clear();
    storage::save(ws, "actingmigration", &old).unwrap();
    storage::save_samples(ws, "actingmigration", &project, &[(sample(&project), &wav)]).unwrap();
    let copy: SpeechProject = serde_json::from_slice(
        &std::fs::read(ws.join("actingmigration/project.before-performance-v1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(copy, old);
    assert!(storage::save(ws, "actingmigration", &old).is_err());
    let prior = storage::load_with_revision(ws, "actingmigration").unwrap();
    assert_eq!(prior.0, project);
    let mut changed = project.clone();
    changed
        .performance
        .as_mut()
        .unwrap()
        .styles
        .as_mut()
        .unwrap()[0]
        .name = "revision rewritten".into();
    assert!(storage::save(ws, "actingmigration", &changed).is_err());
    let mut lang = project.clone();
    lang.performance
        .as_mut()
        .unwrap()
        .characters
        .as_mut()
        .unwrap()[0]
        .speech_lang = Some("zh".into());
    storage::save(ws, "actingmigration", &lang).unwrap();
    assert_eq!(storage::load(ws, "actingmigration").unwrap(), lang);
    storage::save(ws, "actingmigration", &project).unwrap();
    assert_eq!(storage::load(ws, "actingmigration").unwrap(), project);
    let before = storage::load_with_revision(ws, "actingmigration").unwrap();
    let file = storage::asset_path(&ws.join("actingmigration"), sample(&project)).unwrap();
    let mut one = sample(&project).clone();
    one.id = "second".into();
    one.asset_id = Some("second".into());
    let mut two = one.clone();
    two.id = "third".into();
    two.asset_id = Some("third".into());
    project
        .performance
        .as_mut()
        .unwrap()
        .samples
        .as_mut()
        .unwrap()
        .extend([one.clone(), two.clone()]);
    let next_file = storage::asset_path(&ws.join("actingmigration"), &one).unwrap();
    let taken = storage::asset_path(&ws.join("actingmigration"), &two).unwrap();
    std::fs::write(&taken, b"prior").unwrap();
    assert!(storage::save_samples(
        ws,
        "actingmigration",
        &project,
        &[(&one, &wav), (&two, &wav)]
    )
    .is_err());
    assert!(!next_file.exists());
    assert_eq!(std::fs::read(taken).unwrap(), b"prior");
    assert_eq!(std::fs::read(&file).unwrap(), wav);
    assert_eq!(
        storage::load_with_revision(ws, "actingmigration").unwrap(),
        before
    );
    assert!(storage::delete_sample(ws, "actingmigration", "demo-17", prior.1).is_err());
    assert!(file.exists());
    storage::delete_sample(ws, "actingmigration", "demo-17", before.1).unwrap();
    let back = storage::load(ws, "actingmigration").unwrap();
    assert!(!file.exists());
    assert_eq!(sample(&back).availability, Availability::Deleted);
    assert!(sample(&back).transcript.is_none());
    assert_eq!(back.chapters, old.chapters);
    assert!(!back.performance.unwrap().takes.unwrap()[0].reproducible);
}

#[test]
fn acting_duplicate_ids_assets_sessions_and_damaged_packages_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    let (project, wav) = fixture();
    for change_id in [false, true] {
        let mut copy = project.clone();
        let mut other = sample(&copy).clone();
        if change_id {
            other.id = "different".into();
            other.asset_id = Some("LINE-ASSET".into());
        } else {
            other.asset_id = Some("different".into());
        }
        copy.performance
            .as_mut()
            .unwrap()
            .samples
            .as_mut()
            .unwrap()
            .push(other);
        assert!(crate::speech::validate(&copy).is_err());
    }
    let mut temp = project.clone();
    temp.performance.as_mut().unwrap().samples.as_mut().unwrap()[0].storage = Storage::Session;
    assert!(storage::save(root.path(), "scratch", &temp).is_err());
    let missing = legacy_package(
        &serde_json::to_vec(&project).unwrap(),
        &[("performance/sample-line-asset.wav", &wav)],
    );
    assert!(unpack(&paths, &missing)
        .unwrap_err()
        .contains("missing take audio"));
    let mut unsafe_cover = project.clone();
    unsafe_cover.book = Some(sp::BookMeta {
        cover: Some("PROJECT.before-performance-v1.json".into()),
        ..Default::default()
    });
    assert!(check_project_asset_names(&project_assets(&unsafe_cover)).is_err());
    let wire = serde_json::to_value(&project).unwrap();
    for (path, value) in [
        ("/performance/schema", serde_json::json!(2)),
        ("/reading_revisions/b17@1", serde_json::json!("stale")),
        (
            "/performance/samples/0/audio/hash",
            serde_json::json!("a".repeat(64)),
        ),
    ] {
        let mut broken = wire.clone();
        *broken.pointer_mut(path).unwrap() = value;
        let bytes = legacy_package(
            &serde_json::to_vec(&broken).unwrap(),
            &[
                ("performance/sample-line-asset.wav", &wav),
                ("audio/take.flac", b"approved"),
            ],
        );
        assert!(unpack(&paths, &bytes).is_err());
        assert!(!paths.workspace.exists());
    }
}

#[test]
fn acting_package_default_detaches_opt_in_checks_and_legacy_rolls_back() {
    let root = tempfile::tempdir().unwrap();
    let paths = paths(root.path());
    let (project, wav) = fixture();
    let dir = paths.workspace.join("actingpack");
    std::fs::create_dir_all(dir.join("takes")).unwrap();
    std::fs::write(dir.join("takes/take.flac"), b"approved").unwrap();
    storage::save_samples(
        &paths.workspace,
        "actingpack",
        &project,
        &[(sample(&project), &wav)],
    )
    .unwrap();
    let selected = vec!["demo-17".to_string()];
    let revision = storage::load_with_revision(&paths.workspace, "actingpack")
        .unwrap()
        .1;
    assert!(pack_reviewed(&paths, "actingpack", true, &selected, false, None).is_err());
    assert!(pack_reviewed(
        &paths,
        "actingpack",
        true,
        &selected,
        false,
        Some(revision + 1)
    )
    .is_err());
    let mut public_name = None;
    for (include, legacy) in [(false, false), (true, false), (false, true)] {
        let ids: &[String] = if include { &selected } else { &[] };
        let (name, _) =
            pack_reviewed(&paths, "actingpack", true, ids, legacy, Some(revision)).unwrap();
        if include {
            assert_ne!(public_name.as_ref(), Some(&name));
        } else {
            public_name = Some(name.clone());
        }
        let bytes = std::fs::read(dir.join("exports").join(name)).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        assert_eq!(
            zip.file_names()
                .any(|n| n.unwrap().starts_with("performance/")),
            include
        );
        let mut data = String::new();
        zip.by_name("project.json")
            .unwrap()
            .read_to_string(&mut data)
            .unwrap();
        assert_eq!(data.contains("PRIVATE_SAMPLE_TEXT"), include);
        if include {
            assert!(unpack_reviewed(&paths, &bytes, ids, None).is_err());
            assert!(unpack_reviewed(&paths, &bytes, ids, Some("stale")).is_err());
        }
        let (id, _) = unpack_reviewed(&paths, &bytes, ids, Some(&sha(&bytes))).unwrap();
        let back = storage::load(&paths.workspace, &id).unwrap();
        assert_eq!(back.chapters, project.chapters);
        assert_eq!(
            std::fs::read(paths.workspace.join(&id).join("takes/take.flac")).unwrap(),
            b"approved"
        );
        if legacy {
            assert!(back.performance.is_none() && back.reading_revisions.is_empty());
            continue;
        }
        assert_eq!(
            back.performance.as_ref().unwrap().takes.as_ref().unwrap()[0].reproducible,
            include
        );
        if include {
            assert_eq!(
                std::fs::read(
                    storage::asset_path(&paths.workspace.join(&id), sample(&back)).unwrap()
                )
                .unwrap(),
                wav
            );
            let (default_id, _) = unpack(&paths, &bytes).unwrap();
            let detached = storage::load(&paths.workspace, &default_id).unwrap();
            assert_eq!(sample(&detached).availability, Availability::Detached);
            assert!(!paths
                .workspace
                .join(default_id)
                .join("performance")
                .exists());
        } else {
            assert_eq!(sample(&back).availability, Availability::Detached);
            assert!(sample(&back).transcript.is_none());
        }
    }
}

#[test]
fn acting_legacy_split_rename_conflict_and_detached_copy_preserve_approved_history() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path();
    let (mut project, wav) = fixture();
    let b = &mut project.chapters[0].blocks[0];
    b.match_previous = true;
    b.takes[0].alignment = Some(sp::Alignment {
        block: "source".into(),
        take: 3,
        fingerprint: "historical".into(),
        rate: 1.15,
    });
    b.takes.push(sp::Take {
        n: 2,
        file: "archive.flac".into(),
        duration: 2.,
        ..Default::default()
    });
    b.pinned = Some(2);
    storage::save_samples(ws, "actingedit", &project, &[(sample(&project), &wav)]).unwrap();
    let before = storage::load_with_revision(ws, "actingedit").unwrap();
    let mut renamed = project.clone();
    renamed.chapters[0].blocks[0].speaker = "B".into();
    assert!(storage::save(ws, "actingedit", &renamed)
        .unwrap_err()
        .contains("conflict"));
    let mut split = project.clone();
    split.chapters[0].blocks[0].text = "Я же сказал,".into();
    split.chapters[0].blocks.push(sp::Block {
        id: "new".into(),
        text: "что вернусь".into(),
        speaker: "A".into(),
        ..Default::default()
    });
    assert!(storage::save(ws, "actingedit", &split)
        .unwrap_err()
        .contains("conflict"));
    assert_eq!(
        storage::load_with_revision(ws, "actingedit").unwrap(),
        before
    );
    renamed
        .performance
        .as_mut()
        .unwrap()
        .characters
        .as_mut()
        .unwrap()[0]
        .speaker = "B".into();
    storage::save(ws, "actingedit", &renamed).unwrap();
    assert_eq!(storage::load(ws, "actingedit").unwrap(), renamed);
    storage::save(ws, "actingedit", &project).unwrap();
    // Disable the old selection atomically; the second part gets no recording, take or live link.
    split.performance.as_mut().unwrap().bindings = None;
    storage::save(ws, "actingedit", &split).unwrap();
    let reopened = storage::load(ws, "actingedit").unwrap();
    assert_eq!(reopened, split);
    let next = &reopened.chapters[0].blocks[1];
    assert!(!next.match_previous && next.takes.is_empty() && next.approved_take.is_none());
    assert_eq!(
        reopened.chapters[0].blocks[0].takes,
        project.chapters[0].blocks[0].takes
    );
    storage::save(ws, "actingedit", &project).unwrap();
    assert_eq!(storage::load(ws, "actingedit").unwrap(), project);
    assert_eq!(
        std::fs::read(storage::asset_path(&ws.join("actingedit"), sample(&project)).unwrap())
            .unwrap(),
        wav
    );
}

#[test]
fn acting_failed_upgrade_and_retry_keep_both_rollback_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path();
    let dir = ws.join("actingretry");
    let (mut project, wav) = fixture();
    let mut old = project.clone();
    old.performance = None;
    old.reading_revisions.clear();
    storage::save(ws, "actingretry", &old).unwrap();
    std::fs::create_dir(dir.join("project.json.tmp")).unwrap();
    assert!(
        storage::save_samples(ws, "actingretry", &project, &[(sample(&project), &wav)]).is_err()
    );
    assert_eq!(storage::load(ws, "actingretry").unwrap(), old);
    assert!(!storage::asset_path(&dir, sample(&project))
        .unwrap()
        .exists());
    std::fs::remove_dir(dir.join("project.json.tmp")).unwrap();
    let original = std::fs::read(dir.join("project.before-performance-v1.json")).unwrap();
    old.name = "renamed".into();
    storage::save(ws, "actingretry", &old).unwrap();
    project.name = old.name.clone();
    storage::save_samples(ws, "actingretry", &project, &[(sample(&project), &wav)]).unwrap();
    assert_eq!(
        std::fs::read(dir.join("project.before-performance-v1.json")).unwrap(),
        original
    );
    let backup = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("project.before-performance-v1-")
        })
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<SpeechProject>(&std::fs::read(backup.path()).unwrap()).unwrap(),
        old
    );
}

#[cfg(windows)]
#[test]
fn acting_locked_recording_deletion_reopens_and_retries_without_leaking() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let pid = "actinglocked";
    let dir = p.workspace.join(pid);
    let (project, wav) = fixture();
    std::fs::create_dir_all(dir.join("takes")).unwrap();
    std::fs::write(dir.join("takes/take.flac"), b"approved sound").unwrap();
    storage::save_samples(&p.workspace, pid, &project, &[(sample(&project), &wav)]).unwrap();
    let file = storage::asset_path(&dir, sample(&project)).unwrap();
    let unrelated = file.with_file_name("unrelated.wav");
    std::fs::write(&unrelated, b"unrelated").unwrap();
    // FILE_SHARE_READ | FILE_SHARE_WRITE, deliberately no FILE_SHARE_DELETE.
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&file)
        .unwrap();
    let before = storage::load_with_revision(&p.workspace, pid).unwrap().1;
    let error = storage::delete_sample(&p.workspace, pid, "demo-17", before).unwrap_err();
    assert!(error.contains("deletion committed"));
    assert!(file.exists());
    assert!(dir.join("performance/sample-cleanup.json").exists());
    let (deleted, rev) = storage::load_with_revision(&p.workspace, pid).unwrap();
    assert!(rev > before);
    assert_eq!(sample(&deleted).availability, Availability::Deleted);
    assert_eq!(deleted.chapters, project.chapters);
    let (name, _) = pack(&p, pid, true).unwrap();
    let zip = std::fs::read(dir.join("exports").join(name)).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    assert!(!zip
        .file_names()
        .any(|n| n.unwrap().starts_with("performance/")));
    let mut archived = String::new();
    zip.by_name("project.json")
        .unwrap()
        .read_to_string(&mut archived)
        .unwrap();
    assert!(!archived.contains("PRIVATE_SAMPLE_TEXT"));
    assert!(storage::delete_sample(&p.workspace, pid, "demo-17", rev).is_err());
    drop(handle);
    storage::delete_sample(&p.workspace, pid, "demo-17", rev).unwrap();
    assert!(!file.exists());
    assert!(!dir.join("performance/sample-cleanup.json").exists());
    assert_eq!(std::fs::read(unrelated).unwrap(), b"unrelated");
    assert_eq!(
        std::fs::read(dir.join("takes/take.flac")).unwrap(),
        b"approved sound"
    );
    assert_eq!(
        storage::load_with_revision(&p.workspace, pid).unwrap(),
        (deleted, rev)
    );
}

#[test]
fn acting_rejected_deletion_keeps_the_referenced_recording() {
    let root = tempfile::tempdir().unwrap();
    let ws = root.path();
    let pid = "actingundeleted";
    let (project, wav) = fixture();
    storage::save_samples(ws, pid, &project, &[(sample(&project), &wav)]).unwrap();
    let dir = ws.join(pid);
    let file = storage::asset_path(&dir, sample(&project)).unwrap();
    let before = storage::load_with_revision(ws, pid).unwrap();
    std::fs::create_dir(dir.join("project.json.tmp")).unwrap();
    assert!(storage::delete_sample(ws, pid, "demo-17", before.1).is_err());
    assert_eq!(storage::load_with_revision(ws, pid).unwrap(), before);
    assert_eq!(std::fs::read(file).unwrap(), wav);
    assert!(!dir.join("performance/sample-cleanup.json").exists());
}

#[test]
fn acting_line_archive_keeps_rendered_take_without_transfer_of_review_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(tmp.path());
    let pid = "a03linearchive";
    let (mut project, wav) = fixture();
    let dir = p.workspace.join(pid);
    std::fs::create_dir_all(dir.join("takes")).unwrap();
    std::fs::write(dir.join("takes/take.flac"), b"approved").unwrap();
    let perf = project.performance.as_mut().unwrap();
    let plan = &mut perf.plans.as_mut().unwrap()[0];
    let b = &mut perf.bindings.as_mut().unwrap()[0];
    let s = &mut perf.samples.as_mut().unwrap()[0];
    s.purpose = Purpose::Line;
    s.reading = Some(plan.snapshot.reading.selected.clone());
    plan.route = Route::TtsLine;
    plan.sample.as_mut().unwrap().purpose = Purpose::Line;
    b.sample.as_mut().unwrap().purpose = Purpose::Line;
    storage::save_samples(&p.workspace, pid, &project, &[(sample(&project), &wav)]).unwrap();
    let expected = storage::load_with_revision(&p.workspace, pid).unwrap().1;
    for retain in [false, true] {
        let include = if retain {
            vec![sample(&project).id.clone()]
        } else {
            vec![]
        };
        let (name, _) = pack_reviewed(&p, pid, true, &include, false, Some(expected)).unwrap();
        let zip = std::fs::read(dir.join("exports").join(name)).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
        assert_eq!(
            archive
                .file_names()
                .any(|n| n.unwrap().starts_with("performance/")),
            retain
        );
        let mut json = String::new();
        archive
            .by_name("project.json")
            .unwrap()
            .read_to_string(&mut json)
            .unwrap();
        assert!(!json.contains("PRIVATE_SAMPLE_TEXT") && !json.contains("pronunciationConfirmed"));
        let (id, _) = unpack_reviewed(&p, &zip, &include, Some(&sha(&zip))).unwrap();
        let reopened = storage::load(&p.workspace, &id).unwrap();
        assert_eq!(reopened.chapters, project.chapters);
        assert_eq!(
            std::fs::read(p.workspace.join(&id).join("takes/take.flac")).unwrap(),
            b"approved"
        );
        assert_eq!(
            sample(&reopened).availability,
            if retain {
                Availability::Available
            } else {
                Availability::Detached
            }
        );
        assert!(sample(&reopened).transcript.is_none());
        assert!(!reopened.performance.unwrap().takes.unwrap()[0].reproducible);
    }
    assert_eq!(
        storage::load_with_revision(&p.workspace, pid).unwrap(),
        (project, expected)
    );
}

#[test]
fn a13_shared_style_edit_archive_reopens_without_private_source_or_take_drift() {
    use crate::speech::acting::style;
    let host = tempfile::tempdir().unwrap();
    let p = paths(host.path());
    let (mut project, private) = fixture();
    let pid = "a13archive";
    let project_dir = p.workspace.join(pid);
    let old_id = project.chapters[0].blocks[0].id.clone();
    let mut b = sp::from_text("scratch", "Я слушаю.", "B")
        .chapters
        .remove(0)
        .blocks
        .remove(0);
    b.id = "b29".into();
    project.chapters[0].blocks.push(b);
    let second_id = "b29".to_string();

    // The original authority comes from the synthetic archive fixture, not an
    // API bypass or approval of an actual candidate. The source WAV and the
    // separately retained approved take are deliberately distinguishable.
    let approved_pcm = crate::audio::wavio::encode_wav(
        &(0..2400)
            .map(|i| (i as f32 * 0.03).sin() * 0.18)
            .collect::<Vec<_>>(),
        24_000,
        1,
    );
    let old_name = "take.wav";
    project.chapters[0].blocks[0].takes[0].file = old_name.into();
    let old_hash = sha(&approved_pcm);
    std::fs::create_dir_all(project_dir.join("takes")).unwrap();
    std::fs::write(project_dir.join("takes").join(old_name), &approved_pcm).unwrap();

    let section = project.performance.as_mut().unwrap();
    let first = section.characters.as_ref().unwrap()[0].clone();
    let shared = first.default_style_rev.clone().unwrap();
    let mut second = first.clone();
    second.id = "a13second".into();
    second.speaker = "B".into();
    section.characters.as_mut().unwrap().push(second.clone());
    let mut later = section.styles.as_ref().unwrap()[0].clone();
    later.id = "a13alternate".into();
    later.rev = 1;
    later.name = "Alternate synthetic style".into();
    section.styles.as_mut().unwrap().push(later);
    let private_path = r"C:\PRIVATE_A13_DO_NOT_EXPORT\demo.wav";
    section.samples.as_mut().unwrap()[0]
        .transcript
        .as_mut()
        .unwrap()
        .text = format!("PRIVATE_SAMPLE_TEXT {private_path}");
    storage::save_samples(&p.workspace, pid, &project, &[(sample(&project), &private)]).unwrap();
    let (before, rev) = storage::load_with_revision(&p.workspace, pid).unwrap();
    let before_first = before.blocks().find(|b| b.id == old_id).unwrap().clone();

    let edit: style::StyleEdit = serde_json::from_value(serde_json::json!({
        "target": "character", "mode": "explicit", "styleRev": "a13alternate@1", "unlink": false
    }))
    .unwrap();
    let preview = style::preview(&p.workspace, pid, &second_id, rev, edit, None).unwrap();
    assert!(preview.can_apply);
    assert_eq!(preview.affected, [second_id.clone()]);
    style::apply(&p.workspace, pid, rev, &preview, &[second_id.clone()], None).unwrap();
    let (after, changed_rev) = storage::load_with_revision(&p.workspace, pid).unwrap();
    assert_eq!(changed_rev, rev + 1);
    assert_eq!(
        after.blocks().find(|b| b.id == old_id).unwrap(),
        &before_first
    );
    let after_section = after.performance.as_ref().unwrap();
    let roles = after_section.characters.as_ref().unwrap();
    assert_eq!(roles.iter().find(|r| r.id == first.id), Some(&first));
    assert_eq!(
        roles
            .iter()
            .find(|r| r.id == second.id)
            .unwrap()
            .default_style_rev
            .as_deref(),
        Some("a13alternate@1")
    );
    assert_eq!(
        before
            .performance
            .as_ref()
            .unwrap()
            .characters
            .as_ref()
            .unwrap()[1]
            .default_style_rev
            .as_deref(),
        Some(shared.as_str())
    );
    assert_eq!(
        sha(&std::fs::read(project_dir.join("takes").join(old_name)).unwrap()),
        old_hash
    );

    let (name, _) = pack_reviewed(&p, pid, true, &[], false, Some(changed_rev)).unwrap();
    let bytes = std::fs::read(project_dir.join("exports").join(name)).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(zip
        .file_names()
        .map(|n| n.unwrap())
        .all(|n| !n.starts_with("performance/") && !n.contains(':') && !n.contains('\\')));
    let mut json = String::new();
    zip.by_name("project.json")
        .unwrap()
        .read_to_string(&mut json)
        .unwrap();
    assert!(!json.contains("PRIVATE_SAMPLE_TEXT") && !json.contains("PRIVATE_A13_DO_NOT_EXPORT"));
    assert!(!json.contains("line-asset"));
    let (reopened_id, _) = unpack(&p, &bytes).unwrap();
    let reopened = storage::load(&p.workspace, &reopened_id).unwrap();
    assert_eq!(reopened.chapters, after.chapters);
    assert_eq!(
        reopened.performance.as_ref().unwrap().characters,
        after_section.characters
    );
    assert_eq!(sample(&reopened).availability, Availability::Detached);
    assert!(sample(&reopened).transcript.is_none() && sample(&reopened).asset_id.is_none());
    let reopened_dir = p.workspace.join(reopened_id);
    assert!(!reopened_dir.join("performance").exists());
    assert_eq!(
        sha(&std::fs::read(reopened_dir.join("takes").join(old_name)).unwrap()),
        old_hash
    );
}

#[test]
fn acting_text_only_copy_clears_audio_approval_but_keeps_the_edit_and_source_history() {
    let root = tempfile::tempdir().unwrap();
    let p = paths(root.path());
    let (mut project, wav) = fixture();
    let choice = &mut project.chapters[0].blocks[0];
    choice.note = "Keep this note".into();
    choice.marker = "blue".into();
    let mut repair = sp::Block { id: "b18".into(), text: "Review this".into(), ..Default::default() };
    repair.review = "fix".into();
    project.chapters[0].blocks.push(repair);
    let dir = p.workspace.join("textonly");
    std::fs::create_dir_all(dir.join("takes")).unwrap();
    std::fs::write(dir.join("takes/take.flac"), b"kept").unwrap();
    storage::save_samples(&p.workspace, "textonly", &project, &[(sample(&project), &wav)]).unwrap();
    let (file, _) = pack(&p, "textonly", false).unwrap();
    let archive = std::fs::read(dir.join("exports").join(file)).unwrap();
    let (pid, _) = unpack(&p, &archive).unwrap();
    let copy = storage::load(&p.workspace, &pid).unwrap();
    let one = &copy.chapters[0].blocks[0];
    assert!(one.takes.is_empty());
    assert!(one.review.is_empty());
    assert_eq!((one.active, one.approved_take, one.pinned), (None, None, None));
    assert_eq!((&one.note, &one.marker), (&project.chapters[0].blocks[0].note, &project.chapters[0].blocks[0].marker));
    assert_eq!(copy.chapters[0].blocks[1].review, "fix");
    assert!(copy.performance.as_ref().unwrap().takes.is_none());
    assert!(copy.performance.as_ref().unwrap().plans.is_none());
    assert_eq!(copy.reading_revisions, project.reading_revisions);
    assert_eq!(storage::load(&p.workspace, "textonly").unwrap(), project);
    assert_eq!(std::fs::read(dir.join("takes/take.flac")).unwrap(), b"kept");
}
