//! Local observation authority only: never persisted or accepted by adoption.
use super::*;
use crate::{performance::alignment::line, speech::acting::raw_take};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

type Words = Vec<(String, f64, f64)>;
struct Receipt {
    seen: Instant,
    workspace: PathBuf,
    revision: u64,
    pid: String,
    block: String,
    number: u32,
    file: String,
    key: String,
    lang: String,
    hash: String,
    words: Words,
}
static RECEIPTS: Mutex<VecDeque<Receipt>> = Mutex::new(VecDeque::new());
const TTL: Duration = Duration::from_secs(1800);

fn plain(project: &SpeechProject, b: &Block, t: &Take) -> bool {
    !b.hidden
        && !project.settings.timeline
        && !project.settings.continuation
        && !b.match_previous
        && b.own_ref.is_none()
        && !crate::engines::is_cloud(project.engine_of(b))
        && sp::acting::binding(project, b).is_none()
        && !b.text.contains(['[', '<'])
        && b.text.len() <= 16 * 1024
        && t.source == "director_candidate"
        && t.text == b.text
        && raw_take::plain_timing_waveform(t)
}

pub(super) fn plain_request(
    project: &SpeechProject,
    b: &Block,
    t: &Take,
    voice_override: bool,
    rate_override: bool,
    matched: bool,
    source_key: &str,
    render_key: &str,
) -> bool {
    !voice_override
        && !rate_override
        && !matched
        && source_key == render_key
        && plain(project, b, t)
}

pub(super) struct Observation<'a> {
    pub(super) bid: &'a str,
    pub(super) n: u32,
    pub(super) file: &'a str,
    pub(super) key: &'a str,
    pub(super) digest: &'a str,
    pub(super) heard: Option<(String, Words)>,
}

impl Observation<'_> {
    pub(super) fn matches(&self, bid: &str, take: &Take, lang: &str) -> bool {
        matches!(lang, "ru" | "zh")
            && self.bid == bid
            && self.n == take.n
            && self.file == take.file
            && self.key == take.key
            && take.source == "director_candidate"
            && raw_take::plain_timing_waveform(take)
    }

    pub(super) fn record(
        &mut self,
        bid: &str,
        take: &Take,
        lang: &str,
        hash: &str,
        original: &crate::app::recognition::Heard,
    ) {
        if !self.matches(bid, take, lang)
            || self.digest != hash
            || original.words.len() > 512
            || original.words.iter().any(|w| w.word.len() > 256)
            || original.words.iter().map(|w| w.word.len()).sum::<usize>() > 16 * 1024
        {
            return;
        }
        self.heard = Some((
            lang.to_owned(),
            original
                .words
                .iter()
                .map(|w| (w.word.clone(), w.start, w.end))
                .collect(),
        ));
    }

    pub(super) fn seal(self, p: &SpeechPaths, pid: &str, checked: &Block) {
        let Some((lang, words)) = self.heard else {
            return;
        };
        seal_with(
            p,
            pid,
            self.bid,
            self.n,
            self.file,
            self.key,
            self.digest,
            Some(checked),
            |actual| (actual == lang).then_some(words),
        );
    }
}

#[cfg(test)]
pub(in crate::speech) fn observe_with(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    n: u32,
    file: &str,
    key: &str,
    digest: &str,
    recognize: impl FnOnce(&Path, &str) -> Option<Words>,
) {
    seal_with(p, pid, bid, n, file, key, digest, None, |lang| {
        let project = crate::speech::load(&p.workspace, pid).ok()?;
        let take = project
            .blocks()
            .find(|b| b.id == bid)?
            .takes
            .iter()
            .find(|t| t.n == n && t.file == file && t.key == key)?;
        let dir = tempfile::tempdir().ok()?;
        let (path, hash) = raw_take::stage_exact_timing_bytes(p, pid, take, dir.path()).ok()?;
        if hash != digest {
            return None;
        }
        recognize(&path, lang)
    })
}

fn seal_with(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    n: u32,
    file: &str,
    key: &str,
    digest: &str,
    checked: Option<&Block>,
    observation: impl FnOnce(&str) -> Option<Words>,
) {
    // Failure does not change normal candidate QC, acceptance or the project.
    let _ = (|| -> Option<()> {
        crate::jobs::check_cancelled().ok()?;
        let (project, revision) =
            crate::speech::storage::load_with_revision(&p.workspace, pid).ok()?;
        let block = project
            .blocks()
            .find(|b| b.id == bid && checked.is_none_or(|old| old == *b))?;
        let take = block
            .takes
            .iter()
            .find(|t| t.n == n && t.file == file && t.key == key)?;
        let lang = take_language(&project, block);
        if !matches!(lang.as_str(), "ru" | "zh") || !plain(&project, block, take) {
            return None;
        }
        let (projection, expected_key) =
            acting::author_projection_bounded(p, &project, block, &block.text, &lang, 16 * 1024)
                .ok()?;
        if expected_key != key {
            return None;
        }
        if !line::same_frozen_reading(
            &crate::speech::text::visible(&projection.engine), &take.spoken, &lang,
        ) {
            return None;
        }
        let words = observation(&lang)?;
        let hash = digest.to_owned();
        crate::jobs::check_cancelled().ok()?;
        if !crate::performance::compound_qc::admitted_words(&words)
            || !line::compare_observation_until(
                &projection,
                &words,
                Some([0., take.duration]),
                Some([0., take.duration]),
                &lang,
                &crate::jobs::cancelled,
            )
            .ok()?
            .exact()
            || raw_take::hash_kept_take_source(p, pid, take, 8 * 1024 * 1024).ok()? != hash
        {
            return None;
        }
        if crate::speech::storage::load_with_revision(&p.workspace, pid)
            .ok()?
            .1
            != revision
        {
            return None;
        }
        let mut cache = RECEIPTS.lock().ok()?;
        cache.retain(|r| r.seen.elapsed() < TTL);
        if cache.len() >= 16 {
            cache.pop_front();
        }
        cache.push_back(Receipt {
            seen: Instant::now(),
            workspace: p.workspace.clone(),
            revision,
            pid: pid.into(),
            block: bid.into(),
            number: n,
            file: file.into(),
            key: key.into(),
            lang,
            hash,
            words,
        });
        Some(())
    })();
}

/// Advisory-only lookup. The caller supplies its already verified current
/// project/revision, the current key from its bounded exact reading snapshot,
/// and the SHA-256 of the bytes actually decoded. This cache never invokes
/// an ordinary dictionary/key reload or grants independent authority.
pub(in crate::speech) fn director_candidate_timing(
    p: &SpeechPaths,
    pid: &str,
    project: &SpeechProject,
    revision: u64,
    b: &Block,
    t: &Take,
    lang: &str,
    digest: &str,
) -> Option<Words> {
    if !plain(project, b, t) || take_language(project, b) != lang {
        return None;
    }
    RECEIPTS
        .lock()
        .ok()?
        .iter()
        .rev()
        .find(|r| {
            r.seen.elapsed() < TTL
                && r.workspace == p.workspace
                && r.revision == revision
                && r.pid == pid
                && r.block == b.id
                && r.number == t.n
                && r.file == t.file
                && r.key == t.key
                && r.lang == lang
                && r.hash == digest
        })
        .map(|r| r.words.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_producer_never_marks_rate_voice_matching_or_a_different_render_key() {
        let mut p = crate::speech::project::from_text("test", "A plain line.", "A");
        p.settings.timeline = false;
        p.settings.continuation = false;
        p.settings.engine = "qwen3-tts".into();
        let b = p.blocks().next().unwrap();
        let t = Take {
            source: "director_candidate".into(),
            text: b.text.clone(),
            duration: 1.,
            fit_stretch: 1.,
            native_speed: 1.,
            ..Default::default()
        };
        assert!(plain_request(&p, b, &t, false, false, false, "key", "key"));
        for (v, r, m, key) in [
            (true, false, false, "key"),
            (false, true, false, "key"),
            (false, false, true, "key"),
            (false, false, false, "changed"),
        ] {
            assert!(!plain_request(&p, b, &t, v, r, m, "key", key));
        }
        assert!(!raw_take::timing_candidate(&t));
    }
    #[test]
    fn staged_observer_reads_authored_russian_stress_without_granting_pause_edits() {
        use crate::performance::compound_qc;
        let words = vec![
            ("в".to_owned(), 0.02, 0.10),
            ("общем".to_owned(), 0.12, 0.36),
            ("то".to_owned(), 0.68, 0.98),
        ];
        let pcm: Vec<f32> = (0..16_000)
            .map(|i| if (5760..10880).contains(&i) { 0. } else { (i as f32 * 0.08).sin() * 0.25 })
            .collect();
        for (source, acute) in [("в о\u{0301}бщем-то.", true), ("в +общем-то.", false)] {
            let dir = tempfile::tempdir().unwrap();
            let p = SpeechPaths {
                workspace: dir.path().join("workspace"),
                repo_root: dir.path().into(),
                models_root: dir.path().join("models"),
                voices_dir: dir.path().join("voices"),
            };
            let pid = "marked-candidate";
            let mut project = crate::speech::project::from_text("test", source, "А");
            project.settings.lang = "ru".into();
            project.settings.engine = "qwen3-tts".into();
            project.settings.normalize = false;
            project.settings.auto_stress = false;
            let block = project.blocks().next().unwrap();
            let bid = block.id.clone();
            let (projection, key) = acting::author_projection_bounded(
                &p, &project, block, &block.text, "ru", 16 * 1024,
            ).unwrap();
            assert_eq!(key, block_key(&p, &project, block).unwrap());
            assert_eq!(projection.source, source);
            if acute {
                assert!(projection.pronounced.contains('\u{0301}'));
                assert!(!line::compare(&projection, &words, None, None).unwrap().exact());
                assert!(!line::compare_observation_until(
                    &projection, &words, None, None, "zh", &|| false,
                ).unwrap().exact());
            }
            let spoken = crate::speech::text::visible(&projection.engine);
            let file = "marked.wav";
            std::fs::create_dir_all(takes_dir(&p, pid)).unwrap();
            let wav = takes_dir(&p, pid).join(file);
            crate::audio::wavio::write_mono_f32(&wav, &pcm, 16_000).unwrap();
            let hash = crate::setup::sha256_file(&wav, &|| false).unwrap().unwrap();
            project.block_mut(&bid).unwrap().takes.push(Take {
                n: 1,
                file: file.into(),
                source: "director_candidate".into(),
                text: source.into(),
                spoken,
                key: key.clone(),
                duration: 1.,
                bytes: std::fs::metadata(&wav).unwrap().len(),
                fit_stretch: 1.,
                native_speed: 1.,
                ..Default::default()
            });
            crate::speech::storage::save(&p.workspace, pid, &project).unwrap();
            let (observed, revision) = crate::speech::storage::load_with_revision(&p.workspace, pid).unwrap();
            let b = observed.blocks().next().unwrap();
            let from_cache = || director_candidate_timing(
                &p, pid, &observed, revision, b, &b.takes[0], "ru", &hash,
            );
            assert!(from_cache().is_none());
            observe_with(&p, pid, &bid, 1, file, &key, &hash, |staged, lang| {
                assert_eq!(lang, "ru");
                assert_eq!(std::fs::read(staged).unwrap(), std::fs::read(&wav).unwrap());
                Some(words.clone())
            });
            let timed = from_cache().unwrap_or_else(|| panic!("no sealed read-only timing for {source}"));
            assert_eq!(timed, words);
            let report = compound_qc::inspect_until(&projection, &timed, &pcm, 16_000, &|| false).unwrap();
            let json = serde_json::to_value(report).unwrap();
            assert_eq!(json["seams"][0]["status"], "quietBreak", "{source}: {json}");
            assert_eq!(json["seams"][0]["compound"], serde_json::json!([2, 11]));
            assert_eq!(json["seams"][0]["after"], 8);
            assert!(projection.pause(8).is_err() && projection.pause(9).is_err());
        }
    }

    #[test]
    fn production_observer_seals_exact_staged_bytes_but_not_a_stale_revision_or_hash() {
        let dir = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            workspace: dir.path().join("workspace"),
            repo_root: dir.path().into(),
            models_root: dir.path().join("models"),
            voices_dir: dir.path().join("voices"),
        };
        let pid = "candidate";
        let mut project = crate::speech::project::from_text("test", "Привет.", "А");
        project.settings.lang = "ru".into();
        project.settings.engine = "qwen3-tts".into();
        project.settings.auto_stress = false;
        let block = project.blocks().next().unwrap();
        let bid = block.id.clone();
        let key = block_key(&p, &project, block).unwrap();
        let file = "director-test.wav";
        std::fs::create_dir_all(takes_dir(&p, pid)).unwrap();
        let wav = takes_dir(&p, pid).join(file);
        crate::audio::wavio::write_mono_f32(&wav, &vec![0.1; 16_000], 16_000).unwrap();
        let hash = crate::setup::sha256_file(&wav, &|| false).unwrap().unwrap();
        project.block_mut(&bid).unwrap().takes.push(Take {
            n: 1,
            file: file.into(),
            source: "director_candidate".into(),
            text: "Привет.".into(),
            spoken: "Привет.".into(),
            key: key.clone(),
            duration: 1.,
            bytes: std::fs::metadata(&wav).unwrap().len(),
            fit_stretch: 1.,
            native_speed: 1.,
            ..Default::default()
        });
        crate::speech::storage::save(&p.workspace, pid, &project).unwrap();
        let (observed, rev) =
            crate::speech::storage::load_with_revision(&p.workspace, pid).unwrap();
        let check = |revision, digest: &str| {
            let b = observed.blocks().next().unwrap();
            director_candidate_timing(&p, pid, &observed, revision, b, &b.takes[0], "ru", digest)
        };
        assert!(check(rev, &hash).is_none());
        observe_with(&p, pid, &bid, 1, file, &key, &hash, |staged, lang| {
            assert_eq!(lang, "ru");
            assert_eq!(std::fs::read(staged).unwrap(), std::fs::read(&wav).unwrap());
            Some(vec![("Привет".into(), 0.1, 0.9)])
        });
        assert!(check(rev, &hash).is_some());
        assert!(check(rev + 1, &hash).is_none());
        assert!(check(rev, "another file hash").is_none());
        assert_eq!(
            crate::speech::storage::load_with_revision(&p.workspace, pid).unwrap(),
            (observed, rev)
        );
    }
    #[test]
    fn one_pass_record_requires_the_original_local_candidate_tuple() {
        let mut t = Take {
            n: 1,
            file: "director-take.wav".into(),
            key: "key".into(),
            source: "director_candidate".into(),
            duration: 1.,
            fit_stretch: 1.,
            native_speed: 1.,
            ..Default::default()
        };
        let mut scope = Observation {
            bid: "block",
            n: 1,
            file: "director-take.wav",
            key: "key",
            digest: "hash",
            heard: None,
        };
        let original = crate::app::recognition::Heard {
            text: "Привет".into(),
            words: vec![crate::voices::ref_pick::Word {
                word: "Привет".into(),
                start: 0.2,
                end: 0.8,
            }],
        };
        scope.record("block", &t, "en", "hash", &original);
        scope.record("block", &t, "ru", "not-the-staged-hash", &original);
        t.source = "acting_candidate".into();
        scope.record("block", &t, "ru", "hash", &original);
        assert!(scope.heard.is_none());
        t.source = "director_candidate".into();
        scope.record("block", &t, "ru", "hash", &original);
        assert_eq!(
            scope.heard,
            Some(("ru".into(), vec![("Привет".into(), 0.2, 0.8)]))
        );
    }
}
