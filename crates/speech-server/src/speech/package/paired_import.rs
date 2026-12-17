use super::paired_stage::{self, PairRoots};
use super::*;
use crate::{
    speech::archive_import::{self as control, journal},
    voices::zip_plan,
};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

fn io_error(error: String) -> io::Error {
    io::Error::other(error)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DedupFile {
    path: PathBuf,
    id: (u64, u64),
    size: u64,
    modified: SystemTime,
}

fn stamp(library: &Path, name: &str) -> io::Result<Vec<DedupFile>> {
    let audio = ["wav", "mp3", "flac", "m4a", "ogg"];
    let transcripts = audio
        .iter()
        .flat_map(|ext| [format!("{ext}.txt"), format!("{}.txt", ext.to_uppercase())])
        .chain(["lab".into(), "txt".into(), "json".into()]);
    let mut result = Vec::new();
    for suffix in audio.iter().map(|s| s.to_string()).chain(transcripts) {
        let path = library.join(format!("{name}.{suffix}"));
        let metadata = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        result.push(DedupFile {
            id: paired_stage::file_id(&path)?,
            size: metadata.len(),
            modified: metadata.modified()?,
            path,
        });
    }
    Ok(result)
}

fn allocate_voice(
    source: &str,
    occupied: &mut HashSet<String>,
    guard: &control::NamespaceGuard,
) -> io::Result<String> {
    for number in 1..=10_000 {
        let name = if number == 1 {
            source.to_owned()
        } else {
            format!("{source} {number}")
        };
        let aliases = crate::voices::namespace::voice_alias_slots(&name);
        let candidates: Vec<_> = aliases.iter().map(String::as_str).collect();
        if aliases.is_disjoint(occupied) && !guard.any_voice_claimed(&candidates)? {
            occupied.extend(aliases);
            return Ok(name);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unreserved archive voice name",
    ))
}

fn recover_one(
    stores: &control::ArchiveStores,
    p: &SpeechPaths,
    placement: &control::Placement,
    fault: impl Fn() -> io::Result<()>,
) -> io::Result<bool> {
    // A genuine completion is authoritative for recovery even if the private
    // stages have already been cleaned or the user later edited/deleted their
    // published project. Never re-open a completed stage for materialization.
    if stores
        .lock_namespace()?
        .retire_if_completed(&p.workspace, placement)?
    {
        if let Ok(roots) = pair_roots(stores) {
            cleanup_private(&roots, &placement.tx);
        }
        return Ok(true);
    }
    let roots = pair_roots(stores)?;
    let journal = journal::Journal::open(&roots.journal)?;
    let committed = match journal.decision(&placement.tx)? {
        journal::Decision::Committed(manifest) => manifest,
        journal::Decision::Absent | journal::Decision::Prepared(_) => {
            stores
                .lock_namespace()?
                .abort_before_commit(&p.workspace, placement)?;
            cleanup_private(&roots, &placement.tx);
            return Ok(false);
        }
    };
    if committed.placement_sha != control::placement_sha(placement)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive placement changed after commit",
        ));
    }
    let view = roots
        .open_committed(&placement.tx)?
        .ok_or_else(|| io::Error::other("archive commit unavailable"))?;
    view.materialize(&p.workspace, &p.voices_dir, placement, fault)?;
    stores
        .lock_namespace()?
        .finish(&p.workspace, placement, &committed)?;
    cleanup_private(&roots, &placement.tx);
    Ok(true)
}

fn pair_roots(stores: &control::ArchiveStores) -> io::Result<PairRoots> {
    let (journal, workspace_private, library_private) = stores.staging_roots()?;
    Ok(PairRoots {
        journal,
        workspace_private,
        library_private,
    })
}

fn cleanup_private(roots: &PairRoots, tx: &journal::Id) {
    if roots.retire_private(tx).is_err() {
        tracing::warn!(
            transaction = tx.as_str(),
            "private archive stage cleanup pending"
        );
    }
}

pub(super) fn recover(p: &SpeechPaths) -> io::Result<()> {
    let stores = control::ArchiveStores::open(&p.workspace, &p.voices_dir)?;
    let mut result = Ok(());
    for placement in stores.pending()? {
        let _operation = match stores.try_operation_lock(&placement.tx) {
            Ok(Some(guard)) => guard,
            Ok(None) => continue,
            Err(error) => {
                // A broken per-transaction lock must not prevent recovery of
                // unrelated, independently owned archives in this workspace.
                result = Err(error);
                continue;
            }
        };
        if !stores.pending()?.contains(&placement) {
            continue;
        }
        if let Err(e) = recover_one(&stores, p, &placement, || Ok(())) {
            // Complete other independently owned imports even if one still
            // has an unavailable volume or an unrelated occupied destination.
            result = Err(e);
        }
    }
    result
}

pub(super) fn run<R: Read + Seek>(
    p: &SpeechPaths,
    mut plan: PreparedArchive<R>,
    fault: impl Fn() -> io::Result<()>,
) -> Result<(String, Vec<String>), String> {
    let store =
        control::ArchiveStores::open(&p.workspace, &p.voices_dir).map_err(|e| e.to_string())?;
    // Invalid/rejected ZIP and a destination that cannot even write its
    // normal project data are refused before reserving any global name.
    preflight_import_workspace(&p.workspace)?;
    let groups = plan.voice_groups()?;

    let tx = journal::Id::new();
    let pid = sp::new_id();
    // Hash/audio comparisons happen outside the short namespace lock. Bind a
    // prospective reuse to inode, size and mtime of all candidate sidecars.
    let mut prospective = BTreeMap::new();
    for group in &groups {
        let before = stamp(&p.voices_dir, &group.name).map_err(|e| e.to_string())?;
        if !before.is_empty()
            && group.same_variant_parent_as(&p.voices_dir)
            && group.same_as(&p.voices_dir)
            && stamp(&p.voices_dir, &group.name).map_err(|e| e.to_string())? == before
        {
            prospective.insert(group.name.clone(), before);
        }
    }

    // Provision the authority before acquiring the new operation lease, so
    // startup recovery and foreground imports share operation->namespace order.
    drop(store.lock_namespace().map_err(|e| e.to_string())?);
    let _operation = store.operation_lock(&tx).map_err(|e| e.to_string())?;
    let mut guard = store.lock_namespace().map_err(|e| e.to_string())?;
    if let Some(previous) = guard
        .pending_request(&p.workspace, &plan.request_key)
        .map_err(|e| e.to_string())?
    {
        drop(guard);
        let pending_message = || {
            format!(
                "speechproj: import finalization pending ({})",
                previous.tx.as_str()
            )
        };
        let Some(_previous_operation) = store
            .try_operation_lock(&previous.tx)
            .map_err(|e| e.to_string())?
        else {
            return Err(pending_message());
        };
        if store
            .pending()
            .map_err(|e| e.to_string())?
            .contains(&previous)
        {
            match recover_one(&store, p, &previous, || Ok(())) {
                Ok(true) => return Ok((previous.pid, previous.returned_voices)),
                Ok(false) => {} // Abandoned before the irreversible decision.
                Err(_) => return Err(pending_message()),
            }
        } else if matches!(
            store
                .lock_namespace()
                .and_then(|g| g.journal()?.decision(&previous.tx)),
            Ok(journal::Decision::Committed(_))
        ) {
            return Ok((previous.pid, previous.returned_voices));
        }
        guard = store.lock_namespace().map_err(|e| e.to_string())?;
    }
    let mut used = crate::voices::namespace::raw_occupied_slots(&p.voices_dir)?;
    let mut owned = BTreeMap::new();
    let mut reused = Vec::new();
    for group in groups.iter() {
        let name = &group.name;
        if let Some(before) = prospective.get(name) {
            if !guard.voice_claimed(name).map_err(|e| e.to_string())?
                && stamp(&p.voices_dir, name).map_err(|e| e.to_string())? == *before
            {
                reused.push(name.clone());
                continue;
            }
        }
        let target = allocate_voice(name, &mut used, &guard).map_err(|e| e.to_string())?;
        owned.insert(name.clone(), target);
    }
    // A reused voice's card must never be edited. If its bundled parent
    // moved, take a new copy instead of retaining a relation to a foreign
    // voice at the old name. Follow dependency chains without relinking a
    // genuinely external parent or scanning all groups for each move.
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for group in &groups {
        for parent in group.variant_parents() {
            children.entry(parent).or_default().push(group.name.as_str());
        }
    }
    let mut reused: BTreeSet<_> = reused.into_iter().collect();
    let mut moved: std::collections::VecDeque<_> = owned.iter()
        .filter(|(from, to)| *from != *to).map(|(from, _)| from.clone()).collect();
    while let Some(parent) = moved.pop_front() {
        for child in children.get(parent.as_str()).into_iter().flatten() {
            if !reused.remove(*child) {
                continue;
            }
            let target = allocate_voice(child, &mut used, &guard).map_err(|e| e.to_string())?;
            if target != *child {
                moved.push_back((*child).to_owned());
            }
            owned.insert((*child).to_owned(), target);
        }
    }
    let renamed: Vec<_> = owned
        .iter()
        .filter(|(from, to)| *from != *to)
        .map(|(_, to)| to.clone())
        .collect();
    let placement = guard
        .reserve(
            &p.workspace,
            &pid,
            tx.clone(),
            owned.values().cloned().collect(),
            reused.into_iter().collect(),
            Some(plan.request_key.clone()),
            renamed.clone(),
        )
        .map_err(|e| e.to_string())?;
    drop(guard);

    let result = (|| -> io::Result<()> {
        let (journal, workspace_private, library_private) = store.staging_roots()?;
        let roots = PairRoots {
            journal,
            workspace_private,
            library_private,
        };
        paired_stage::probe_publication(&roots.workspace_private, true)?;
        paired_stage::probe_publication(&roots.library_private, false)?;
        let voice = zip_plan::staging::seal(&roots.library_private, &groups, &owned, |_| Ok(()))
            .map_err(io_error)?;
        let new_names: BTreeSet<_> = owned.values().map(String::as_str).collect();
        for (from, to) in owned.iter().rev() {
            if from != to {
                plan.project.rename_voice(from, to);
            }
        }
        if !plan.manifest.take_keys.is_empty() {
            let resolve = |name: Option<&str>| name.is_some_and(|name| new_names.contains(name));
            restore_take_keys_using(
                p,
                &mut plan.project,
                &plan.manifest.take_keys,
                |live, name| {
                    portable_identity(if resolve(name) { voice.path() } else { live }, name)
                },
                |live, name| {
                    super::super::preparation::voice_tags(
                        if resolve(name) { voice.path() } else { live },
                        name,
                    )
                },
            );
        }
        let workspace =
            preparation_stage::stage_workspace(&roots.workspace_private, &pid, &plan, || Ok(()))
                .map_err(io_error)?;
        let voice_sha = voice.seal;
        roots.prepare(
            workspace.private,
            workspace.sha256,
            voice.into_directory(),
            voice_sha,
            &tx,
            control::placement_sha(&placement)?,
            || Ok(()),
        )?;

        // Service mutators hold the namespace guard while checking reservation.
        // Our named dedup leases therefore pin them; recheck unmanaged moves
        // before any publication rather than silently retargeting a project.
        for name in &placement.reused {
            if stamp(&p.voices_dir, name)? != prospective[name] {
                return Err(io::Error::other(
                    "reused archive voice changed before commit",
                ));
            }
        }
        roots.commit(&tx)?;
        let ready = recover_one(&store, p, &placement, fault)?;
        if !ready {
            return Err(io::Error::other("archive commit did not materialize"));
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok((pid, renamed)),
        Err(error) => {
            let guard = store.lock_namespace().map_err(|e| e.to_string())?;
            match guard.journal().and_then(|journal| journal.decision(&tx)) {
                Ok(journal::Decision::Absent | journal::Decision::Prepared(_)) => {
                    guard
                        .abort_before_commit(&p.workspace, &placement)
                        .map_err(|e| e.to_string())?;
                    drop(guard);
                    if let Ok((journal, workspace_private, library_private)) = store.staging_roots()
                    {
                        cleanup_private(
                            &PairRoots {
                                journal,
                                workspace_private,
                                library_private,
                            },
                            &tx,
                        );
                    }
                    Err(error.to_string())
                }
                Ok(journal::Decision::Committed(_)) | Err(_) => {
                    // The single authority may already have decided. Only
                    // finish forward or report pending, never compensate.
                    tracing::warn!(
                        transaction = tx.as_str(),
                        "paired archive finalization pending: {error}"
                    );
                    Err(format!(
                        "speechproj: import finalization pending ({})",
                        tx.as_str()
                    ))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn paired_dedup_requires_the_variant_parent_even_when_the_bundled_parent_keeps_its_name() {
        use crate::voices::{get, VoiceCard};

        let source_root = tempfile::tempdir().unwrap();
        let source = super::super::boundary_tests::paths(source_root.path());
        let target_root = tempfile::tempdir().unwrap();
        let target = super::super::boundary_tests::paths(target_root.path());
        for location in [&source, &target] {
            fs::create_dir_all(&location.voices_dir).unwrap();
            for (name, audio) in [
                ("Parent", b"same parent".as_slice()),
                ("Collision", b"same collision voice".as_slice()),
                ("Matching", b"same matching voice".as_slice()),
            ] {
                fs::write(location.voices_dir.join(format!("{name}.wav")), audio).unwrap();
                fs::write(location.voices_dir.join(format!("{name}.txt")), b"same reference text").unwrap();
            }
            for child in ["Collision", "Matching"] {
                let parent = if child == "Collision" && location.voices_dir == target.voices_dir {
                    "Foreign parent"
                } else {
                    "Parent"
                };
                crate::voices::write_card(&location.voices_dir, child, &VoiceCard {
                    variant_of: parent.into(), variant: "quiet".into(), ..Default::default()
                }).unwrap();
            }
        }
        fs::write(target.voices_dir.join("Foreign parent.wav"), b"unrelated local parent").unwrap();
        let old_card = fs::read(target.voices_dir.join("Collision.json")).unwrap();
        let parent_before = stamp(&target.voices_dir, "Parent").unwrap();
        let matching_before = stamp(&target.voices_dir, "Matching").unwrap();

        let mut project = sp::from_text("Synthetic cast", "A short example.", "Narrator");
        project.settings.voice = Some("Parent".into());
        project.cast.insert("Role 1".into(), "Collision".into());
        project.cast.insert("Role 2".into(), "Matching".into());
        crate::speech::save(&source.workspace, "fixture", &project).unwrap();
        let (part, _) = crate::speech::package::pack(&source, "fixture", false).unwrap();
        let archive = fs::read(source.workspace.join("fixture/exports").join(part)).unwrap();
        let (pid, renamed) = crate::speech::package::unpack(&target, &archive).unwrap();

        assert_eq!(renamed, ["Collision 2"]);
        let reopened = crate::speech::load(&target.workspace, &pid).unwrap();
        assert_eq!(reopened.settings.voice.as_deref(), Some("Parent"));
        assert_eq!(reopened.cast["Role 1"], "Collision 2");
        assert_eq!(reopened.cast["Role 2"], "Matching");
        assert_eq!(get(&target.voices_dir, "Collision 2").unwrap().card.variant_of, "Parent");
        assert_eq!(get(&target.voices_dir, "Collision").unwrap().card.variant_of, "Foreign parent");
        assert_eq!(fs::read(target.voices_dir.join("Collision.json")).unwrap(), old_card);
        assert_eq!(stamp(&target.voices_dir, "Parent").unwrap(), parent_before);
        assert_eq!(stamp(&target.voices_dir, "Matching").unwrap(), matching_before);
    }

    #[test]
    fn paired_archive_remaps_only_bundled_variant_parents_and_preserves_existing_dedup_voice() {
        use crate::voices::{get, VoiceCard};
        let source_root = tempfile::tempdir().unwrap();
        let source = super::super::boundary_tests::paths(source_root.path());
        fs::create_dir_all(&source.voices_dir).unwrap();
        for (name, audio, parent) in [
            ("Root", b"source parent".as_slice(), ""),
            ("Variant", b"same variant".as_slice(), "Root"),
            ("External variant", b"external relative".as_slice(), "External name"),
            ("Dotted.words", b"dotted literal".as_slice(), ""),
        ] {
            fs::write(source.voices_dir.join(format!("{name}.wav")), audio).unwrap();
            crate::voices::write_card(&source.voices_dir, name, &VoiceCard {
                display: format!("Imported {name}"), variant_of: parent.into(), ..Default::default()
            }).unwrap();
        }
        let mut project = sp::from_text("Synthetic cast", "A small test reading.", "Narrator");
        project.settings.voice = Some("Root".into());
        project.cast.insert("Role 1".into(), "Variant".into());
        project.cast.insert("Role 2".into(), "External variant".into());
        project.cast.insert("Role 3".into(), "Dotted.words".into());
        crate::speech::save(&source.workspace, "fixture", &project).unwrap();
        let (part, _) = crate::speech::package::pack(&source, "fixture", false).unwrap();
        let archive = fs::read(source.workspace.join("fixture/exports").join(part)).unwrap();

        let target_root = tempfile::tempdir().unwrap();
        let target = super::super::boundary_tests::paths(target_root.path());
        fs::create_dir_all(&target.voices_dir).unwrap();
        for (name, audio) in [
            ("Root", b"unrelated local root".as_slice()),
            ("Variant", b"same variant".as_slice()),
            ("External name", b"user external audio".as_slice()),
        ] {
            fs::write(target.voices_dir.join(format!("{name}.wav")), audio).unwrap();
        }
        crate::voices::write_card(&target.voices_dir, "Variant", &VoiceCard {
            display: "Original local card".into(), variant_of: "Root".into(), ..Default::default()
        }).unwrap();
        let existing = fs::read(target.voices_dir.join("Variant.json")).unwrap();
        let (pid, renamed) = crate::speech::package::unpack(&target, &archive).unwrap();
        assert_eq!(renamed, ["Root 2", "Variant 2"]);
        let reopened = crate::speech::load(&target.workspace, &pid).unwrap();
        assert_eq!(reopened.settings.voice.as_deref(), Some("Root 2"));
        assert_eq!(reopened.cast["Role 1"], "Variant 2");
        assert_eq!(reopened.cast["Role 2"], "External variant");
        assert_eq!(reopened.cast["Role 3"], "Dotted.words");
        assert_eq!(get(&target.voices_dir, "Variant 2").unwrap().card.variant_of, "Root 2");
        assert_eq!(get(&target.voices_dir, "External variant").unwrap().card.variant_of, "External name");
        assert_eq!(get(&target.voices_dir, "Dotted.words").unwrap().card.display, "Imported Dotted.words");
        assert_eq!(fs::read(target.voices_dir.join("Variant.json")).unwrap(), existing);
        assert_eq!(fs::read(target.voices_dir.join("Root.wav")).unwrap(), b"unrelated local root");
        assert_eq!(fs::read(target.voices_dir.join("External name.wav")).unwrap(), b"user external audio");
    }

    #[test]
    fn package_committed_partial_projection_keeps_both_pending_and_recovers() {
        let (root, p, package, inherited) = fixture();
        let store = control::ArchiveStores::open(&p.workspace, &p.voices_dir).unwrap();
        let interrupted = Cell::new(false);
        let result = crate::speech::import_archive_fixture_with_hook(&p, &package, || {
            interrupted.set(true);
            let placement = store.pending()?.pop().expect("pending reservation");
            assert!(p.voices_dir.join("Synthetic 2.txt").is_file()); // one physical raw link
            assert_eq!(
                store.voice_visibility("Synthetic 2")?,
                control::ImportVisibility::Pending
            );
            assert_eq!(
                store.voice_visibility("Synthetic")?,
                control::ImportVisibility::Legacy
            );
            assert_eq!(
                store.project_visibility(&placement.pid)?,
                control::ImportVisibility::Pending
            );
            assert!(!p
                .workspace
                .join(&placement.pid)
                .join("project.json")
                .exists());
            Err(io::Error::other("injected late projection failure"))
        });
        assert!(interrupted.get());
        assert!(result.unwrap_err().contains("finalization pending"));
        let [pending]: [control::Placement; 1] = store.pending().unwrap().try_into().unwrap();
        let already = crate::speech::package::unpack(&p, &package).unwrap();
        assert_eq!(already.0, pending.pid);
        assert_eq!(already.1, ["Synthetic 2"]);
        recover(&p).unwrap();
        assert!(store.pending().unwrap().is_empty());
        let (_, workspace_stage, library_stage) = store.staging_roots().unwrap();
        assert!(!workspace_stage.join(pending.tx.as_str()).exists());
        assert!(!library_stage.join(pending.tx.as_str()).exists());
        assert_eq!(
            store.voice_visibility("Synthetic 2").unwrap(),
            control::ImportVisibility::Legacy
        );
        assert_eq!(
            control::project_visibility_unbound(&p.workspace, &pending.pid).unwrap(),
            control::ImportVisibility::Legacy
        );
        let (project, rev) =
            super::super::super::storage::load_with_revision(&p.workspace, &pending.pid).unwrap();
        assert_eq!(project.settings.voice.as_deref(), Some("Synthetic 2"));
        assert_eq!(rev, 1);
        assert_eq!(
            std::fs::read(p.voices_dir.join("Synthetic.wav")).unwrap(),
            inherited
        );
        drop(root);
    }

    #[test]
    fn package_recovery_will_not_replace_an_identical_unowned_file() {
        let (_root, p, package, inherited) = fixture();
        let foreign = p.voices_dir.join("Synthetic 2.wav");
        let fault_once = Cell::new(false);
        let result = crate::speech::import_archive_fixture_with_hook(&p, &package, || {
            if !fault_once.replace(true) {
                // A raw unmanaged writer ignores reservations. Matching bytes
                // still do not prove that the file belongs to this transaction.
                std::fs::write(&foreign, b"synthetic new voice")?;
            }
            Ok(())
        });
        assert!(result.unwrap_err().contains("finalization pending"));
        assert!(recover(&p).is_err());
        let store = control::ArchiveStores::open(&p.workspace, &p.voices_dir).unwrap();
        assert_eq!(
            store.voice_visibility("Synthetic 2").unwrap(),
            control::ImportVisibility::Pending
        );
        assert_eq!(std::fs::read(&foreign).unwrap(), b"synthetic new voice");
        assert_eq!(
            std::fs::read(p.voices_dir.join("Synthetic.wav")).unwrap(),
            inherited
        );
    }

    fn fixture() -> (tempfile::TempDir, SpeechPaths, Vec<u8>, Vec<u8>) {
        let source_root = tempfile::tempdir().unwrap();
        let source = super::super::boundary_tests::paths(source_root.path());
        std::fs::create_dir(&source.voices_dir).unwrap();
        std::fs::write(
            source.voices_dir.join("Synthetic.wav"),
            b"synthetic new voice",
        )
        .unwrap();
        std::fs::write(
            source.voices_dir.join("Synthetic.txt"),
            b"synthetic transcript",
        )
        .unwrap();
        let mut project = sp::from_text("Synthetic book", "An ordinary phrase.", "Narrator");
        project.settings.voice = Some("Synthetic".into());
        super::super::super::storage::save(&source.workspace, "synthetic", &project).unwrap();
        let (file, _) = pack(&source, "synthetic", false).unwrap();
        let bytes = std::fs::read(source.workspace.join("synthetic/exports").join(file)).unwrap();
        let root = tempfile::tempdir().unwrap();
        let p = super::super::boundary_tests::paths(root.path());
        std::fs::create_dir(&p.voices_dir).unwrap();
        let inherited = b"existing unrelated voice".to_vec();
        std::fs::write(p.voices_dir.join("Synthetic.wav"), &inherited).unwrap();
        (root, p, bytes, inherited)
    }
    const CHILD_IMPORT_ROOT: &str = "SPEECH_TEST_PAIRED_IMPORT_CHILD";

    #[test]
    fn package_process_writes_one_projection_then_waits_to_be_killed() {
        let Some(root) = std::env::var_os(CHILD_IMPORT_ROOT) else {
            return;
        };
        let root = PathBuf::from(root);
        let p = super::super::boundary_tests::paths(&root);
        let package = std::fs::read(root.join("synthetic-import.speechproj")).unwrap();
        let _ = crate::speech::import_archive_fixture_with_hook(&p, &package, || {
            fs::write(root.join("child-projected"), b"one physical link")?;
            std::thread::sleep(std::time::Duration::from_secs(30));
            Err(io::Error::other("expected test parent to kill writer"))
        });
    }

    #[test]
    fn package_restart_recovers_both_stores_after_projection_process_is_killed() {
        use std::{
            process::{Command, Stdio},
            time::{Duration, Instant},
        };
        let (root, p, package, inherited) = fixture();
        fs::write(root.path().join("synthetic-import.speechproj"), &package).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(
                module_path!()
                    .strip_prefix("speech_server::")
                    .unwrap_or(module_path!())
                    .to_owned()
                    + "::package_process_writes_one_projection_then_waits_to_be_killed",
            )
            .env(CHILD_IMPORT_ROOT, root.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let marker = root.path().join("child-projected");
        let until = Instant::now() + Duration::from_secs(8);
        while !marker.is_file() && Instant::now() < until {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let projected = marker.is_file();
        let killed = child.kill().is_ok();
        let status = child.wait().unwrap();
        assert!(projected && killed && !status.success());
        let store = control::ArchiveStores::open(&p.workspace, &p.voices_dir).unwrap();
        let [pending]: [control::Placement; 1] = store.pending().unwrap().try_into().unwrap();
        assert_eq!(
            store.project_visibility(&pending.pid).unwrap(),
            control::ImportVisibility::Pending
        );
        assert_eq!(
            store.voice_visibility("Synthetic 2").unwrap(),
            control::ImportVisibility::Pending
        );
        assert!(!p.workspace.join(&pending.pid).join("project.json").exists());
        // The child held the per-operation lock until termination. Replaying
        // the identical bytes in this process must finish its existing commit,
        // never allocate new global names or a different project.
        let (resumed, added) = crate::speech::package::unpack(&p, &package).unwrap();
        assert_eq!(resumed, pending.pid);
        assert_eq!(added, ["Synthetic 2"]);
        // Normal startup recovery is a no-op after finalization.
        crate::speech::recover_archive_imports(&p).unwrap();
        let (project, revision) =
            super::super::super::storage::load_with_revision(&p.workspace, &pending.pid).unwrap();
        assert_eq!(project.settings.voice.as_deref(), Some("Synthetic 2"));
        assert_eq!(revision, 1);
        assert_eq!(
            fs::read(p.voices_dir.join("Synthetic.wav")).unwrap(),
            inherited
        );
        assert_eq!(
            fs::read(p.voices_dir.join("Synthetic 2.wav")).unwrap(),
            b"synthetic new voice"
        );
        assert!(store.pending().unwrap().is_empty());
    }
    #[test]
    fn package_interruption_before_owner_token_install_retries_without_a_partial_token() {
        let (_root, p, package, inherited) = fixture();
        let store = control::ArchiveStores::open(&p.workspace, &p.voices_dir).unwrap();
        let calls = Cell::new(0);
        let result = crate::speech::import_archive_fixture_with_hook(&p, &package, || {
            calls.set(calls.get() + 1);
            // Fixture projects exactly transcript and audio before writing the
            // owner's synced temp bytes. Stop just before the no-clobber install.
            if calls.get() == 3 {
                let pending = store.pending()?.pop().expect("pending reservation");
                let (_, workspace_stage, _) = store.staging_roots()?;
                let operation = workspace_stage.join(pending.tx.as_str());
                assert!(p.voices_dir.join("Synthetic 2.wav").is_file());
                assert!(p.voices_dir.join("Synthetic 2.txt").is_file());
                assert!(!p.workspace.join(&pending.pid).exists());
                assert!(!operation.join("project-owner-token").exists());
                return Err(io::Error::other(
                    "injected interruption before owner token install",
                ));
            }
            Ok(())
        });
        assert!(result.unwrap_err().contains("finalization pending"));
        assert_eq!(calls.get(), 3);
        let [pending]: [control::Placement; 1] = store.pending().unwrap().try_into().unwrap();
        let (_, workspace_stage, library_stage) = store.staging_roots().unwrap();
        assert!(!workspace_stage
            .join(pending.tx.as_str())
            .join("project-owner-token")
            .exists());
        recover(&p).unwrap();
        assert!(store.pending().unwrap().is_empty());
        assert!(!workspace_stage.join(pending.tx.as_str()).exists());
        assert!(!library_stage.join(pending.tx.as_str()).exists());
        assert_eq!(
            fs::read(p.voices_dir.join("Synthetic.wav")).unwrap(),
            inherited
        );
        let (project, revision) =
            super::super::super::storage::load_with_revision(&p.workspace, &pending.pid).unwrap();
        assert_eq!(project.settings.voice.as_deref(), Some("Synthetic 2"));
        assert_eq!(revision, 1);
    }

    #[cfg(windows)]
    #[test]
    fn package_completed_retirement_retry_leaves_edited_or_deleted_projects_alone() {
        use std::{cell::RefCell, os::windows::fs::OpenOptionsExt};

        for delete in [false, true] {
            let (_root, p, package, inherited) = fixture();
            let store = control::ArchiveStores::open(&p.workspace, &p.voices_dir).unwrap();
            let retirement_block = RefCell::new(None);
            let result = crate::speech::import_archive_fixture_with_hook(&p, &package, || {
                let pending = store.pending()?.pop().expect("pending reservation");
                if p.workspace
                    .join(&pending.pid)
                    .join("project.json")
                    .is_file()
                {
                    let index = store.authority().join("placements.json");
                    // FILE_SHARE_READ | FILE_SHARE_WRITE, not FILE_SHARE_DELETE:
                    // finish can read the index and persist the completion, but not
                    // replace placements.json after clearing the local claim.
                    let file = std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(3)
                        .open(index)?;
                    *retirement_block.borrow_mut() = Some(file);
                }
                Ok(())
            });
            assert!(result.unwrap_err().contains("finalization pending"));
            let [pending]: [control::Placement; 1] = store.pending().unwrap().try_into().unwrap();
            assert!(
                retirement_block.borrow().is_some(),
                "projection reached completion"
            );
            assert_eq!(
                control::project_visibility_unbound(&p.workspace, &pending.pid).unwrap(),
                control::ImportVisibility::Legacy
            );
            assert_eq!(
                store.voice_visibility("Synthetic 2").unwrap(),
                control::ImportVisibility::Ready
            );
            drop(retirement_block.into_inner());

            let project_dir = p.workspace.join(&pending.pid);
            let edited = if delete {
                // All directories and contents are owned by this test fixture.
                fs::remove_dir_all(&project_dir).unwrap();
                None
            } else {
                let mut project =
                    super::super::super::storage::load(&p.workspace, &pending.pid).unwrap();
                project.name = "User edit after completion".into();
                super::super::super::storage::save(&p.workspace, &pending.pid, &project).unwrap();
                Some(fs::read(project_dir.join("project.json")).unwrap())
            };

            let receipt = store
                .authority()
                .join("complete")
                .join(format!("{}.json", pending.tx.as_str()));
            let genuine = fs::read(&receipt).unwrap();
            fs::write(&receipt, b"{}").unwrap();
            assert!(recover(&p).is_err());
            assert_eq!(store.pending().unwrap(), [pending.clone()]);
            fs::write(&receipt, genuine).unwrap();

            let (_, workspace_stage, library_stage) = store.staging_roots().unwrap();
            recover(&p).unwrap();
            recover(&p).unwrap();
            assert!(store.pending().unwrap().is_empty());
            assert!(!workspace_stage.join(pending.tx.as_str()).exists());
            assert!(!library_stage.join(pending.tx.as_str()).exists());
            if let Some(bytes) = edited {
                assert_eq!(fs::read(project_dir.join("project.json")).unwrap(), bytes);
            } else {
                assert!(
                    !project_dir.exists(),
                    "completed deletion must not be replayed"
                );
            }
            assert_eq!(
                fs::read(p.voices_dir.join("Synthetic.wav")).unwrap(),
                inherited
            );
            assert_eq!(
                fs::read(p.voices_dir.join("Synthetic 2.wav")).unwrap(),
                b"synthetic new voice"
            );
        }
    }
}
