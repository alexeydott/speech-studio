//! Local observation authority only: never persisted or accepted by adoption.
use super::*;
use crate::speech::acting::raw_take;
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

pub(super) fn observe(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    n: u32,
    file: &str,
    key: &str,
    digest: &str,
) {
    // Failure does not change normal candidate QC, acceptance or the project.
    let _ = (|| -> Option<()> {
        crate::jobs::check_cancelled().ok()?;
        let (project, revision) =
            crate::speech::storage::load_with_revision(&p.workspace, pid).ok()?;
        let block = project.blocks().find(|b| b.id == bid)?;
        let take = block
            .takes
            .iter()
            .find(|t| t.n == n && t.file == file && t.key == key)?;
        let lang = take_language(&project, block);
        if !matches!(lang.as_str(), "ru" | "zh")
            || !plain(&project, block, take)
            || block_key(p, &project, block).ok()?.as_str() != key
        {
            return None;
        }
        let projection =
            acting::author_projection_bounded(p, &project, block, &block.text, &lang, 16 * 1024)
                .ok()?;
        let unstress = |x: &str| x.chars().filter(|&c| c != '\u{0301}').collect::<String>();
        if unstress(&crate::speech::text::visible(&projection.engine)) != unstress(&take.spoken) {
            return None;
        }
        let dir = tempfile::tempdir().ok()?;
        let (path, hash) = raw_take::stage_exact_timing_bytes(p, pid, take, dir.path()).ok()?;
        if hash != digest {
            return None;
        }
        let (heard, _) = crate::app::recognition::transcribe_reference(
            &p.repo_root,
            &p.models_root,
            &path,
            &lang,
            "Director observation",
            None,
        )
        .ok()?;
        crate::jobs::check_cancelled().ok()?;
        let words: Words = heard
            .words
            .into_iter()
            .map(|w| (w.word, w.start, w.end))
            .collect();
        if !crate::performance::compound_qc::admitted_words(&words)
            || !crate::performance::alignment::line::compare(
                &projection,
                &words,
                Some([0., take.duration]),
                Some([0., take.duration]),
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
/// project/revision and the SHA-256 of the bytes actually decoded.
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
    if !plain(project, b, t)
        || take_language(project, b) != lang
        || block_key(p, project, b).ok()? != t.key
    {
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
}
