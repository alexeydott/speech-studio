//! A bounded, user-invoked observation of one saved take. No recognizer,
//! models, temporary playback file, publication, or take authority.
use super::*;
use crate::{
    audio::qc,
    performance::{alignment::Projection, compound_qc, prosody_qc},
    speech::acting::raw_take,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_WORDS: usize = 512;
const ANALYSIS_RATE: u32 = 16_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProsodyRequest {
    take: u32,
    expected_revision: u64,
}

fn source<'a>(
    project: &'a SpeechProject,
    bid: &str,
    number: u32,
) -> Result<(&'a Block, &'a Take), String> {
    let block = project
        .blocks()
        .find(|block| block.id == bid && !block.hidden)
        .ok_or_else(changed)?;
    let take = block
        .takes
        .iter()
        .find(|take| take.n == number)
        .ok_or_else(changed)?;
    Ok((block, take))
}

fn current(p: &SpeechPaths, pid: &str, expected: u64) -> Result<SpeechProject, String> {
    let (project, revision) =
        storage::load_with_revision(&p.workspace, pid).map_err(|_| changed())?;
    if revision != expected {
        return Err(changed());
    }
    Ok(project)
}

// Reuse the same language selection as ordinary queued text checking, not the
// interface language or the detector's guess. Unknown never establishes proof.
fn checked_language(project: &SpeechProject, block: &Block) -> Option<String> {
    let lang = crate::text::prep::block_lang(&block.text, project.lang_of(block));
    (!matches!(lang.as_str(), "" | "auto" | "und")).then_some(lang)
}

fn observed_words(check: &qc::Check, duration: f64) -> bool {
    let mut last_end = 0.;
    !check.timed.is_empty()
        && check.timed.len() <= MAX_WORDS
        && check.timed.iter().all(|(word, start, end)| {
            let valid = !word.trim().is_empty()
                && start.is_finite()
                && end.is_finite()
                && *start >= last_end
                && *end > *start
                && *end <= duration + 0.005;
            last_end = *end;
            valid
        })
}

fn exact_reading(
    p: &SpeechPaths,
    project: &SpeechProject,
    block: &Block,
    take: &Take,
    lang: &str,
) -> Option<Projection> {
    if take.text != block.text
        || take.spoken.trim().is_empty()
        || !speech_jobs::block_key(p, project, block).is_ok_and(|key| key == take.key)
    {
        return None;
    }
    let projection =
        speech_jobs::acting::author_projection(p, project, block, &block.text, lang).ok()?;
    // Ignore only the combining stress annotation. Case, spelling, compound
    // spelling and punctuation remain exact; no transcript text leaves the job.
    let without_stress = |s: &str| s.chars().filter(|&c| c != '\u{0301}').collect::<String>();
    (without_stress(&crate::speech::text::visible(&projection.engine))
        == without_stress(&take.spoken))
    .then_some(projection)
}

fn run(p: &SpeechPaths, pid: &str, bid: &str, req: ProsodyRequest) -> Result<Value, String> {
    run_bound(p, pid, bid, req, || {})
}

fn run_bound(
    p: &SpeechPaths,
    pid: &str,
    bid: &str,
    req: ProsodyRequest,
    before_postcheck: impl FnOnce(),
) -> Result<Value, String> {
    jobs::check_cancelled()?;
    let project = current(p, pid, req.expected_revision)?;
    let (block, take) = source(&project, bid, req.take)?;
    let snapshot =
        json!({"projectId":pid,"blockId":bid,"revision":req.expected_revision,"take":req.take});
    let unavailable = |reason| -> Result<Value, String> {
        jobs::check_cancelled()?;
        current(p, pid, req.expected_revision)?;
        Ok(json!({"schema":1,"snapshot":snapshot,"status":"unavailable","reason":reason}))
    };
    if !raw_take::timing_candidate(take)
        || block.text.len() > MAX_TEXT_BYTES
        || take.spoken.len() > MAX_TEXT_BYTES
    {
        return unavailable("ineligibleTake");
    }
    let Some(check) = take
        .qc
        .as_ref()
        .filter(|check| check.ok() && check.text_checked && check.timing_proof.is_some())
    else {
        return unavailable("freshTimingRequired");
    };
    let Some(lang) = checked_language(&project, block) else {
        return unavailable("freshTimingRequired");
    };
    let Some(projection) = exact_reading(p, &project, block, take, &lang) else {
        return unavailable("freshTimingRequired");
    };
    let Ok((pcm, rate, digest)) = raw_take::decode_kept_take_hashed(p, pid, take, MAX_BYTES) else {
        return unavailable("freshTimingRequired");
    };
    jobs::check_cancelled()?;
    let duration = pcm.len() as f64 / f64::from(rate);
    if !observed_words(check, duration)
        || qc::timing_proof(&digest, &lang, &check.timed).as_ref() != check.timing_proof.as_ref()
    {
        return unavailable("freshTimingRequired");
    }
    let compound =
        (lang == "ru").then(|| compound_qc::inspect(&projection, &check.timed, &pcm, rate));
    let signal = if rate == ANALYSIS_RATE {
        Some(pcm)
    } else {
        audio_post::resample::mono(&pcm, rate, ANALYSIS_RATE).ok()
    };
    let acoustic = signal
        .as_ref()
        .and_then(|samples| prosody_qc::inspect(samples, ANALYSIS_RATE, jobs::cancelled).ok());

    // Reopen the current take through the bounded path after local analysis.
    // A replaced underlying file or changed project never inherits this result.
    jobs::check_cancelled()?;
    before_postcheck();
    let post_hash = raw_take::hash_kept_take_source(p, pid, take, MAX_BYTES);
    jobs::check_cancelled()?;
    if !post_hash.is_ok_and(|hash| hash == digest) {
        return Err(changed());
    }
    let fresh = current(p, pid, req.expected_revision)?;
    let (fresh_block, fresh_take) = source(&fresh, bid, req.take)?;
    if !exact_reading(p, &fresh, fresh_block, fresh_take, &lang)
        .is_some_and(|fresh| fresh.engine == projection.engine)
    {
        return Err(changed());
    }
    Ok(
        json!({"schema":1,"snapshot":snapshot,"status":"ready","language":lang,
        "checkedWords":check.timed.len(),"compound":compound,"acoustic":acoustic}),
    )
}

pub(crate) async fn assess(
    State(st): State<AppState>,
    actor: Option<axum::Extension<crate::app::McpCall>>,
    AxPath((pid, bid)): AxPath<(String, String)>,
    Json(request): Json<ProsodyRequest>,
) -> Response {
    if actor.is_some() {
        return refuse(
            StatusCode::FORBIDDEN,
            "director_review",
            t!("director-review-request"),
        );
    }
    if request.take == 0 || request.expected_revision == 0 || !project::is_pid(&pid) {
        return refuse(
            StatusCode::BAD_REQUEST,
            "director_review",
            t!("director-review-request"),
        );
    }
    let p = paths(&st);
    let id = pid.clone();
    start_job(
        &st,
        &pid,
        jobs::JobKind::Analyze,
        Box::new(move |progress| {
            progress(json!({"stage":"director_review","msg":t!("director-review-listening")}));
            run(&p, &id, &bid, request)
        }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prosody_is_bound_to_one_verified_saved_take_and_does_not_publish() {
        let root = tempfile::tempdir().unwrap();
        let p = SpeechPaths {
            workspace: root.path().join("workspace"),
            voices_dir: root.path().join("voices"),
            models_root: root.path().join("models"),
            repo_root: root.path().into(),
        };
        let pid = "tiny";
        let mut project = project::from_text("Test", "A short line.", "Narrator");
        project.settings.lang = "en".into();
        project.settings.auto_stress = false;
        let block = &project.chapters[0].blocks[0];
        let id = block.id.clone();
        let mut take = Take {
            n: 1,
            file: "voice.wav".into(),
            source: "synth".into(),
            duration: 1.,
            text: block.text.clone(),
            fit_stretch: 1.,
            native_speed: 1.,
            spoken: crate::speech::text::visible(
                &speech_jobs::acting::author_projection(&p, &project, block, &block.text, "en")
                    .unwrap()
                    .engine,
            ),
            key: speech_jobs::block_key(&p, &project, block).unwrap(),
            ..Default::default()
        };
        let dir = p.workspace.join(pid).join("takes");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(&take.file);
        let write = |frequency: f32| {
            let pcm: Vec<_> = (0..16000)
                .map(|i| 0.2 * (i as f32 * frequency * std::f32::consts::TAU / 16000.).sin())
                .collect();
            crate::audio::wavio::write_mono_f32(&file, &pcm, 16000).unwrap();
        };
        write(220.);
        let original = raw_take::hash_kept_take_source(&p, pid, &take, MAX_BYTES).unwrap();
        let timings = vec![
            ("A".into(), 0.05, 0.15),
            ("short".into(), 0.3, 0.5),
            ("line".into(), 0.55, 0.9),
        ];
        let proof = qc::timing_proof(&original, "en", &timings).unwrap();
        take.qc = Some(qc::Check {
            text_checked: true,
            passed: true,
            timed: timings,
            ..Default::default()
        });
        project.chapters[0].blocks[0].takes.push(take);
        storage::save(&p.workspace, pid, &project).unwrap();
        let rev = || storage::load_with_revision(&p.workspace, pid).unwrap().1;
        let request = |expected_revision| ProsodyRequest {
            take: 1,
            expected_revision,
        };
        let prior = run(&p, pid, &id, request(rev())).unwrap();
        assert_eq!(prior["reason"], "freshTimingRequired");

        project.chapters[0].blocks[0].takes[0]
            .qc
            .as_mut()
            .unwrap()
            .timing_proof = Some(proof);
        storage::save(&p.workspace, pid, &project).unwrap();
        let revision = rev();
        let receipt = run(&p, pid, &id, request(revision)).unwrap();
        assert_eq!(receipt["status"], "ready", "{receipt}");
        assert_eq!(receipt["checkedWords"], 3);
        assert_eq!(receipt["compound"], Value::Null);
        assert_eq!(receipt["snapshot"]["take"], 1);
        assert!(!receipt.to_string().contains("A short line"));
        assert!(!receipt.to_string().contains("voice.wav"));
        assert_eq!(revision, rev());
        assert!(!p.workspace.join(pid).join("director-review").exists());
        assert!(run(&p, pid, &id, request(revision + 1)).is_err());

        let raced = run_bound(&p, pid, &id, request(revision), || write(230.));
        assert_eq!(raced.unwrap_err(), changed());
        let changed_audio = run(&p, pid, &id, request(revision)).unwrap();
        assert_eq!(changed_audio["reason"], "freshTimingRequired");
        assert_eq!(revision, rev());
    }
}
