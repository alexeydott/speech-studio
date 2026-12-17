//! Legacy PUT is not an alternative authority for adopting a rendered recipe.
//! Inspect the saved side too: the client can omit or relabel an entire take.
use crate::speech::project::{SpeechProject, Take};
use std::collections::{HashMap, HashSet};

fn tagged(t: &Take) -> bool {
    matches!(t.source.as_str(), "acting_candidate" | "acting")
}

pub(in crate::speech) fn managed(p: &SpeechProject, bid: &str, take: &Take) -> bool {
    tagged(take)
        || p.performance
            .iter()
            .flat_map(|x| x.takes.iter().flatten())
            .any(|r| r.block_id == bid && r.take == take.n)
}

/// A compatibility save can only carry forward proof already written by local QC.
/// Older clients need not echo it. The complete take, including timings, must
/// otherwise be unchanged; edits can still be saved but cannot authorize timing.
pub(in crate::speech) fn reconcile_timing_proofs(old: &SpeechProject, new: &mut SpeechProject) {
    let proven: HashMap<_, _> = old.blocks()
        .flat_map(|block| block.takes.iter().map(move |take| ((block.id.as_str(), take.n), take)))
        .filter(|(_, take)| take.qc.as_ref().is_some_and(|qc| qc.timing_proof.is_some()))
        .collect();
    for block in new.chapters.iter_mut().flat_map(|chapter| &mut chapter.blocks) {
        for take in &mut block.takes {
            let Some(qc) = take.qc.as_mut() else { continue; };
            let submitted = qc.timing_proof.take();
            let Some(previous) = proven.get(&(block.id.as_str(), take.n)) else { continue; };
            let Some(proof) = previous.qc.as_ref().and_then(|qc| qc.timing_proof.as_ref()) else { continue; };
            if submitted.as_ref().is_some_and(|submitted| submitted != proof) { continue; }
            qc.timing_proof = Some(proof.clone());
            if &*take != *previous {
                if let Some(qc) = &mut take.qc { qc.timing_proof = None; }
            }
        }
    }
}

/// Checked timings themselves remain portable, but local QC authority does not.
pub(in crate::speech) fn strip_timing_proofs(project: &mut SpeechProject) {
    for take in project.chapters.iter_mut().flat_map(|chapter| &mut chapter.blocks)
        .flat_map(|block| &mut block.takes)
    {
        if let Some(qc) = &mut take.qc { qc.timing_proof = None; }
    }
}

pub(in crate::speech) fn guard_put(old: &SpeechProject, new: &SpeechProject) -> Result<(), String> {
    const DENIED: &str = "performance: use a checked plan instead of replacing the project";
    if old.performance != new.performance || old.reading_revisions != new.reading_revisions {
        return Err(DENIED.into());
    }
    let records: HashSet<_> = old
        .performance
        .iter()
        .flat_map(|x| x.takes.iter().flatten())
        .map(|x| (x.block_id.as_str(), x.take))
        .collect();
    let mut frozen = HashMap::new();
    let mut files = HashSet::new();
    let name = |t: &Take| t.file.trim_end_matches([' ', '.']).to_lowercase();
    for b in old.blocks() {
        for t in &b.takes {
            let key = (b.id.as_str(), t.n);
            if tagged(t) || records.contains(&key) {
                frozen.insert(key, (b, t));
                files.insert(name(t));
            }
        }
    }
    for b in new.blocks() {
        for t in &b.takes {
            let n = Some(t.n);
            if let Some((prior, original)) = frozen.remove(&(b.id.as_str(), t.n)) {
                if t != original
                    || (b.active == n && prior.active != n)
                    || (b.pinned == n && prior.pinned != n)
                    || (b.approved_take == n && prior.approved_take != n)
                    || (b.active == n && b.review == "approved" && prior.review != "approved")
                    || (b.active == n && b.match_previous != prior.match_previous)
                {
                    return Err(DENIED.into());
                }
            } else if tagged(t) || (!files.is_empty() && files.contains(&name(t))) {
                return Err(DENIED.into());
            }
        }
    }
    if !frozen.is_empty() {
        return Err(DENIED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::project::from_text;
    #[test]
    fn compatibility_save_preserves_only_unchanged_local_timing_proof() {
        use crate::audio::qc::Check;
        fn first(p: &mut SpeechProject) -> &mut Take { &mut p.chapters[0].blocks[0].takes[0] }

        let mut saved = from_text("book", "one", "speaker");
        saved.chapters[0].blocks[0].takes.push(Take {
            n: 1,
            file: "one.wav".into(),
            qc: Some(Check {
                timed: vec![("one".into(), 0.1, 0.5)],
                timing_proof: Some("local".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        for change in ["none", "omitted", "replaced", "timings", "file", "take", "block", "new"] {
            let mut next = saved.clone();
            next.name = "renamed book".into();
            match change {
                "omitted" => first(&mut next).qc.as_mut().unwrap().timing_proof = None,
                "replaced" => first(&mut next).qc.as_mut().unwrap().timing_proof = Some("other".into()),
                "timings" => first(&mut next).qc.as_mut().unwrap().timed[0].2 = 0.6,
                "file" => first(&mut next).file = "other.wav".into(),
                "take" => first(&mut next).n = 2,
                "block" => next.chapters[0].blocks[0].id = "other-block".into(),
                _ => {}
            }
            let mut legacy = saved.clone();
            strip_timing_proofs(&mut legacy);
            reconcile_timing_proofs(if change == "new" { &legacy } else { &saved }, &mut next);
            let qc = first(&mut next).qc.as_ref().unwrap();
            let expected = matches!(change, "none" | "omitted").then_some("local");
            assert_eq!(qc.timing_proof.as_deref(), expected, "{change}");
            assert_eq!(qc.timed.len(), 1, "{change}");
        }
    }

    #[test]
    fn old_clients_cannot_relabel_renumber_or_promote_a_candidate() {
        let mut p = from_text("book", "one", "speaker");
        let b = &mut p.chapters[0].blocks[0];
        b.takes.push(Take {
            source: "acting_candidate".into(),
            file: "new.flac".into(),
            n: 3,
            ..Default::default()
        });
        for op in 0..8 {
            let mut next = p.clone();
            let b = &mut next.chapters[0].blocks[0];
            match op {
                0 => b.active = Some(3),
                1 => b.pinned = Some(3),
                2 => b.approved_take = Some(3),
                3 => b.takes.clear(),
                4 => b.takes[0].n = 4,
                5 => b.takes[0].source.clear(),
                6 => b.takes.push(Take {
                    n: 4,
                    file: "NEW.FLAC".into(),
                    ..Default::default()
                }),
                _ => b.takes[0].key = "wrong".into(),
            }
            assert!(guard_put(&p, &next).is_err(), "{op}");
        }
        let mut next = p.clone();
        next.name = "new book".into();
        guard_put(&p, &next).unwrap();
        next.reading_revisions
            .insert("forged@1".into(), "text".into());
        assert!(guard_put(&p, &next).is_err());
    }
}
