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
