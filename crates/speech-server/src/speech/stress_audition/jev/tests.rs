use super::super::tests::{json_response, render, test_audio, Fixture};
use super::*;
use axum::http::Method as Http;
use tower::ServiceExt;

fn question_answer(options: Value, choice: usize, tie: Option<usize>) -> Value {
    let labels: Vec<String> = serde_json::from_str(options["criteria"].as_str().unwrap()).unwrap();
    let probabilities = labels
        .iter()
        .enumerate()
        .map(|(i, c)| {
            (
                c.clone(),
                json!(match (i == choice || tie == Some(i), tie.is_some()) {
                    (true, true) => 0.5,
                    (true, false) => 1.0,
                    (false, _) => 0.0,
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    json!({"custom_schema_output":{"data":{"answers":{"q1":{
        "choice":labels[choice],"probabilities":probabilities,
        "raw_response":"not a value the window should receive"
    }}}}})
}

#[test]
fn selected_occurrence_removes_all_prior_marks_and_keeps_the_beginning() {
    let source = "«За́мок, а затем зам+ок».";
    let words = words::words(source).unwrap();
    let last = words.last().unwrap();
    let target = words::listening_target(
        source,
        &words::Selection {
            start: last.start,
            end: last.end,
            vowel: 1,
            ipa: Some("not sent to Jev".into()),
        },
    )
    .unwrap();
    assert_eq!(target.line, "«Замок, а затем ⟦замок⟧».");
    assert_eq!((target.ordinal, target.expected, target.vowels), (4, 2, 2));
    assert!(target.other_words);
    assert!(!target.line.contains(['+', '\u{0301}', 'ˈ']));
}

#[test]
fn stress_can_be_clearly_wrong_and_word_clarity_is_independent() {
    let target = words::ListeningTarget {
        line: "Скажи замок, потом ⟦замок⟧.".into(),
        ordinal: 4,
        expected: 2,
        vowels: 2,
        other_words: true,
    };
    let call_count = std::cell::Cell::new(0);
    let decode = |path: &FsPath, prompt: &str, options: Value| {
        assert!(prompt.contains("Скажи замок, потом ⟦замок⟧."));
        assert!(prompt.contains("слово №4"));
        assert!(!prompt.contains("выбранная гласная"));
        assert!(!prompt.contains("пробный дубль") && !prompt.contains("сохранённый дубль"));
        let n = call_count.get();
        call_count.set(n + 1);
        assert_eq!(
            path,
            FsPath::new(if n % 2 == 0 { "left.wav" } else { "right.wav" })
        );
        assert_eq!(prompt.contains("Какой слог"), n < 2);
        let i = match n {
            0 | 2 | 3 => 0, // clearly wrong stress in the historical take
            1 | 4..=7 => 1, // distinct answer for B; some concerns on each side
            _ => unreachable!(),
        };
        Ok(question_answer(options, i, None))
    };
    let report = assess_pair(
        &decode,
        &Ok("left.wav".into()),
        &Ok("right.wav".into()),
        &target,
        Instant::now() + Duration::from_secs(3),
    );
    assert_eq!(call_count.get(), 8);
    let result = report.original;
    assert_eq!(
        (result.stress, result.heard_syllable),
        (Stress::Different, Some(1))
    );
    assert_eq!(result.prominence, Observation::Clear);
    assert_eq!(result.clarity, Observation::Unclear);
    assert_eq!(result.surroundings, Observation::Concern);
    assert_eq!(
        (report.candidate.stress, report.candidate.heard_syllable),
        (Stress::Matches, Some(2))
    );
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("raw_response"));
}

#[test]
fn exhausted_advisory_budget_does_not_prevent_scoring_both_stresses_first() {
    let target = words::ListeningTarget {
        line: "Скажи ⟦замок⟧.".into(),
        ordinal: 2,
        expected: 1,
        vowels: 2,
        other_words: true,
    };
    let call_count = std::cell::Cell::new(0);
    let decode = |_: &FsPath, _: &str, options: Value| {
        let n = call_count.get();
        call_count.set(n + 1);
        if n < 2 {
            Ok(question_answer(options, 0, None))
        } else {
            Err("time budget".into())
        }
    };
    let report = assess_pair(
        &decode,
        &Ok("a".into()),
        &Ok("b".into()),
        &target,
        Instant::now() + Duration::from_secs(3),
    );
    for side in [report.original, report.candidate] {
        assert_eq!(side.stress, Stress::Matches);
        assert_eq!(side.prominence, Observation::NoData);
        assert_eq!(side.clarity, Observation::NoData);
        assert_eq!(side.surroundings, Observation::NoData);
    }
}

#[test]
fn ambiguity_timeout_and_missing_answer_are_not_positive_results() {
    let wav = FsPath::new("test.wav");
    let labels = &["one", "two", UNSURE];
    let future = Instant::now() + Duration::from_secs(3);
    assert!(matches!(
        ask(
            &|_, _, options| Ok(question_answer(options, 2, None)),
            wav,
            "test",
            labels,
            future
        ),
        Answer::Unsure
    ));
    assert!(matches!(
        ask(
            &|_, _, options| Ok(question_answer(options, 0, Some(1))),
            wav,
            "test",
            labels,
            future
        ),
        Answer::Unsure
    ));
    assert!(matches!(
        ask(
            &|_, _, _| Err("request timed out".into()),
            wav,
            "test",
            labels,
            future
        ),
        Answer::NoData
    ));
    assert!(matches!(
        ask(
            &|_, _, _| Ok(json!({"choice":"one","raw_response":"guessed"})),
            wav,
            "test",
            labels,
            future
        ),
        Answer::NoData
    ));
    assert!(matches!(
        ask(
            &|_, _, _| panic!("deadline should skip the model"),
            wav,
            "test",
            labels,
            Instant::now()
        ),
        Answer::NoData
    ));
}

fn ready_pair(f: &Fixture) -> Uuid {
    let value = preview(
        &f.paths,
        f.scope.clone(),
        serde_json::from_value(f.select(1)).unwrap(),
    )
    .unwrap();
    let id = token(value["token"].as_str().unwrap()).unwrap();
    render(&f.paths, &f.scope, id, test_audio).unwrap();
    id
}

#[tokio::test]
async fn stages_only_whole_audio_and_missing_jev_never_touches_the_pair() {
    let f = Fixture::make();
    let id = ready_pair(&f);
    let app = crate::app::build_router(f.state.clone());
    let original_project = f.project();
    let (_plan, candidate, original) = current_pair(&f.paths, &f.scope, id).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (
        whole_wav(&original, dir.path()).unwrap(),
        whole_wav(&candidate.flac, dir.path()).unwrap(),
    );
    let (pcm_a, sr_a) = wavio::read_mono_f32(&a).unwrap();
    let (pcm_b, sr_b) = wavio::read_mono_f32(&b).unwrap();
    assert_eq!(
        (pcm_a.len(), pcm_b.len(), sr_a, sr_b),
        (16_000, 16_000, 16_000, 16_000)
    );
    assert_ne!(pcm_a, pcm_b);
    let mut overlong = original.to_vec();
    let n = u64::from_be_bytes(overlong[18..26].try_into().unwrap());
    let count_bits = (1u64 << 36) - 1;
    overlong[18..26]
        .copy_from_slice(&((n & !count_bits) | (u64::from(SR) * MAX_CLIP_SECS + 1)).to_be_bytes());
    assert_eq!(
        whole_wav(&Bytes::from(overlong), dir.path()),
        Err(Issue::Overlong)
    );
    let req = f.call(
        Http::POST,
        "jev",
        json!({"token":id.to_string()}),
        f.scope.window,
    );
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        json_response(response).await,
        json!({"status":"unavailable"})
    );
    for side in ["original", "candidate"] {
        let req = f.call(
            Http::GET,
            &format!("{id}/audio/{side}"),
            json!(null),
            f.scope.window,
        );
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK
        );
    }
    assert_eq!(f.project(), original_project);
    assert_eq!(std::fs::read(&f.source).unwrap(), original);
    assert!(!f.source.with_file_name("line-2.flac").exists());
}

async fn job_result(f: &Fixture, id: &str) -> Value {
    let mut sub = f.state.jobs.subscribe(id).await.unwrap();
    let await_terminal = async {
        if sub.terminal {
            return sub.first.unwrap();
        }
        while let Ok(event) = sub.rx.recv().await {
            if matches!(event["type"].as_str(), Some("done" | "cancelled" | "error")) {
                return event;
            }
        }
        panic!("closed before terminal advisory event");
    };
    tokio::time::timeout(Duration::from_secs(6), await_terminal)
        .await
        .unwrap()
}

fn fake_report(_: &SpeechPaths, target: &words::ListeningTarget, a: &Bytes, b: &Bytes) -> Report {
    assert_eq!((target.ordinal, target.expected), (7, 2));
    assert_ne!(a, b);
    Report {
        original: Side {
            stress: Stress::Different,
            heard_syllable: Some(1),
            ..Side::default()
        },
        candidate: Side {
            stress: Stress::Matches,
            heard_syllable: Some(2),
            ..Side::default()
        },
    }
}

#[tokio::test]
async fn report_is_private_and_late_or_modified_audio_invalidates_both_sides() {
    let f = Fixture::make();
    let id = ready_pair(&f);
    let app = crate::app::build_router(f.state.clone());
    let result = enqueue_review(
        &f.state,
        f.paths.clone(),
        f.scope.clone(),
        id,
        None,
        fake_report,
    )
    .await
    .unwrap();
    let start = json_response(result).await;
    let terminal = job_result(&f, start["job_id"].as_str().unwrap()).await;
    assert_eq!(terminal, json!({"type":"done","result":{"ready":true}}));
    let body = json!({"token":id.to_string(),"run":start["run"]});
    let request = |window| f.call(Http::POST, "jev/result", body.clone(), window);
    let mut agent = request(f.scope.window);
    agent.extensions_mut().insert(McpCall);
    assert_eq!(
        app.clone().oneshot(agent).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.clone()
            .oneshot(request(Uuid::new_v4()))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let fresh = app.clone().oneshot(request(f.scope.window)).await.unwrap();
    assert_eq!(fresh.status(), StatusCode::OK);
    assert_eq!(fresh.headers()[header::CACHE_CONTROL], "no-store");
    let value = json_response(fresh).await;
    assert_eq!(value["take"], 1);
    assert_eq!(value["revision"], f.snapshot.revision);
    assert_eq!(value["report"]["original"]["stress"], "different");
    assert_eq!(value["report"]["candidate"]["heard_syllable"], 2);
    let bytes = std::fs::read(&f.source).unwrap();
    let mut modified = bytes.clone();
    modified[12] ^= 1;
    std::fs::write(&f.source, modified).unwrap();
    assert_eq!(
        app.clone()
            .oneshot(request(f.scope.window))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    for side in ["original", "candidate"] {
        let clip = f.call(
            Http::GET,
            &format!("{id}/audio/{side}"),
            json!(null),
            f.scope.window,
        );
        assert_eq!(
            app.clone().oneshot(clip).await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
    std::fs::write(&f.source, bytes).unwrap();
    let second = ready_pair(&f);
    assert_ne!(second, id);
    assert_eq!(
        app.clone()
            .oneshot(request(f.scope.window))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let mut invalid_run = body.clone();
    invalid_run["token"] = json!(second.to_string());
    assert_eq!(
        app.oneshot(f.call(Http::POST, "jev/result", invalid_run, f.scope.window))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(f.project().blocks().next().unwrap().active, Some(1));
}

#[tokio::test]
async fn queued_jev_cancellation_releases_its_slot_and_never_stores_an_answer() {
    let f = Fixture::make();
    let id = ready_pair(&f);
    let (started_tx, started) = tokio::sync::oneshot::channel();
    let (release, release_rx) = tokio::sync::oneshot::channel();
    let blocker = f
        .state
        .jobs
        .enqueue_awaitable(
            jobs::JobMeta::new(jobs::JobKind::Synth, Some("another project")),
            Box::new(move |_| {
                let _ = started_tx.send(());
                release_rx.blocking_recv().map_err(|e| e.to_string())?;
                Ok(json!({}))
            }),
        )
        .await
        .unwrap()
        .1;
    started.await.unwrap();
    let first = enqueue_review(
        &f.state,
        f.paths.clone(),
        f.scope.clone(),
        id,
        None,
        |_, _, _, _| panic!("cancelled review must never run"),
    )
    .await
    .unwrap();
    let start = json_response(first).await;
    let job = start["job_id"].as_str().unwrap();
    f.state.jobs.cancel(job).await.unwrap();
    assert_eq!(job_result(&f, job).await["type"], "cancelled");
    let second = enqueue_review(
        &f.state,
        f.paths.clone(),
        f.scope.clone(),
        id,
        None,
        fake_report,
    )
    .await
    .unwrap();
    let retry = json_response(second).await;
    assert_ne!(start["run"], retry["run"]);
    release.send(()).unwrap();
    blocker.await.unwrap().unwrap();
    assert_eq!(
        job_result(&f, retry["job_id"].as_str().unwrap()).await["type"],
        "done"
    );
    let app = crate::app::build_router(f.state.clone());
    let stale = f.call(
        Http::POST,
        "jev/result",
        json!({"token":id.to_string(),"run":start["run"]}),
        f.scope.window,
    );
    assert_eq!(
        app.oneshot(stale).await.unwrap().status(),
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn a_cancelled_or_stale_running_review_never_publishes_its_answer() {
    let f = Fixture::make();
    let id = ready_pair(&f);
    let app = crate::app::build_router(f.state.clone());
    for cancel in [true, false] {
        let (started_tx, started) = tokio::sync::oneshot::channel();
        let (release, release_rx) = tokio::sync::oneshot::channel();
        let response = enqueue_review(
            &f.state,
            f.paths.clone(),
            f.scope.clone(),
            id,
            None,
            move |p, t, a, b| {
                started_tx.send(()).unwrap();
                release_rx.blocking_recv().unwrap();
                fake_report(p, t, a, b)
            },
        )
        .await
        .unwrap();
        let start = json_response(response).await;
        let job = start["job_id"].as_str().unwrap();
        started.await.unwrap();
        if cancel {
            f.state.jobs.cancel(job).await.unwrap();
        } else {
            let mut project = f.project();
            project.name = "Edited while listening".into();
            storage::save(&f.paths.workspace, &f.scope.pid, &project).unwrap();
        }
        release.send(()).unwrap();
        assert_eq!(
            job_result(&f, job).await["type"],
            if cancel { "cancelled" } else { "error" }
        );
        let body = json!({"token":id.to_string(),"run":start["run"]});
        let req = f.call(Http::POST, "jev/result", body, f.scope.window);
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
    assert!(!f.source.with_file_name("line-2.flac").exists());
    assert_eq!(f.project().blocks().next().unwrap().active, Some(1));
}
