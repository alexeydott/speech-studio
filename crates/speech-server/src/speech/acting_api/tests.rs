use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use tower::ServiceExt;

#[tokio::test]
async fn ordinary_preview_ready_replay_requires_fresh_id_without_discarding_apply_receipt() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.models_root = tmp.path().join("empty-models");
    st.acting_at_startup = crate::app::acting_settings::Activation { acting: true, line: true };
    let pid = Uuid::new_v4().simple().to_string();
    let mut project = project::from_text("Readback test", "У окна стоит замок.", "Narrator");
    let bid = project.chapters[0].blocks[0].id.clone();
    project.settings.engine = "qwen3-tts".into();
    project.settings.voice = Some(crate::engines::get("qwen3-tts").unwrap().presets[0].id.into());
    project.settings.lang = "ru".into();
    project.settings.one_voice = true;
    project.settings.auto_stress = false;
    project.settings.qc.similarity = false;
    storage::save(&st.workspace, &pid, &project).unwrap();
    let app = crate::build_router(st.clone());
    let path = format!("/projects/{pid}/performance");
    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let request = |method: &str, path: &str| {
        Request::builder().method(method).uri(path)
            .header("host", "localhost:8797").header("origin", "http://localhost:8797")
            .header("x-speech-window", &window).header("x-acting-editor", &editor)
    };
    let opened = call(&app, request("GET", &path), Body::empty(), StatusCode::OK).await;
    let nonce = opened["nonce"].as_str().unwrap();
    let rev = opened["revision"].as_u64().unwrap();
    let send = |op: &str, body: &Value, status| {
        let builder = request("POST", &format!("{path}/{op}"))
            .header("x-acting-nonce", nonce).header("content-type", "application/json");
        call(&app, builder, Body::from(body.to_string()), status)
    };
    let draft = |mode, rev| json!({
        "request_id": Uuid::new_v4().to_string(), "expected_revision": rev, "block": bid,
        "edit": {"mode": mode, "target": "block", "unlink": false}
    });
    let start = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let old_request = draft("inherit", rev);
    let old = send("plan", &old_request, StatusCode::OK).await;
    assert_eq!(old["canAudition"], true, "{old}");
    let again = json!({"error":"acting_plan_refresh_required"});
    // An exact retry has not acquired any new audition authority, even if
    // nothing has changed and the original ticket is still current.
    assert_eq!(send("plan", &old_request, StatusCode::CONFLICT).await, again);

    // Change a real input without advancing this project's revision.
    let rule = crate::text::pron_dict::Entry {
        id: "replay-fixture".into(), find: "замок".into(), say: "зам+ок".into(), ..Default::default()
    };
    crate::text::pron_dict::save_global(&st.repo_root, &[rule]).unwrap();
    assert_eq!(storage::load_with_revision(&st.workspace, &pid).unwrap(), start);
    assert_eq!(send("plan", &old_request, StatusCode::CONFLICT).await, again);
    let fresh = send("plan", &draft("inherit", rev), StatusCode::OK).await;
    assert_eq!(fresh["canAudition"], true, "{fresh}");
    assert_ne!(fresh["plan"]["id"], old["plan"]["id"]);
    let digest = |v: &Value| v["plan"]["snapshot"]["dictionaryHash"].as_str().unwrap().to_owned();
    assert_ne!(digest(&fresh), digest(&old));
    assert_eq!(fresh["plan"]["snapshot"]["revision"], rev);
    assert_eq!(send("plan", &old_request, StatusCode::CONFLICT).await, again);
    assert_eq!(storage::load_with_revision(&st.workspace, &pid).unwrap(), start);

    // The denied old request did not clear the new pending plan. The actual
    // Apply mutation is still exactly-once by its own request ID.
    let apply = json!({
        "request_id": Uuid::new_v4().to_string(), "expected_revision": rev,
        "plan_id": fresh["plan"]["id"], "accepted_losses": fresh["plan"]["losses"],
        "selected_ids": fresh["affected"]
    });
    let receipt = send("apply", &apply, StatusCode::OK).await;
    let saved = storage::load_with_revision(&st.workspace, &pid).unwrap();
    assert_eq!(saved.1, rev + 1);
    assert_eq!(send("apply", &apply, StatusCode::OK).await, receipt);
    let manual_request = draft("off", saved.1);
    let manual = send("plan", &manual_request, StatusCode::OK).await;
    assert_eq!(manual["canAudition"], false, "{manual}");
    assert_eq!(send("plan", &manual_request, StatusCode::OK).await, manual);
    assert_eq!(storage::load_with_revision(&st.workspace, &pid).unwrap(), saved);
    assert!(st.jobs.list(Some(&pid)).await.is_empty());
}

async fn call(
    app: &Router,
    builder: axum::http::request::Builder,
    body: Body,
    status: StatusCode,
) -> Value {
    let r = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let got = r.status();
    let b = to_bytes(r.into_body(), 256 * 1024).await.unwrap();
    assert_eq!(got, status, "{}", String::from_utf8_lossy(&b));
    serde_json::from_slice(&b).unwrap()
}

#[tokio::test]
async fn long_batch_polls_do_not_spend_mutation_receipts_and_cancel_is_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let st = AppState::new(tmp.path());
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text("Test", "Hello.", "N");
    let chapter = &p.chapters[0];
    let bid = &chapter.blocks[0].id;
    p.performance = Some(serde_json::from_value(json!({"schema":1,"characters":[{
        "id":"a","speaker":"N","traits":[],"moods":{},"locks":[],"overrides":{},"calibrations":[]
    }],"scenes":[{"id":"scene","chapter":chapter.id,"firstBlock":bid,"lastBlock":bid,"participants":["a"],
        "addressees":[],"intent":"speak","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"
    }]})).unwrap());
    storage::save(&st.workspace, &pid, &p).unwrap();
    let capture = Capture::new();
    let rt = Arc::new(Runtime { sessions: Sessions::new(capture.clone(), false), capture });
    let app = configured_runtime(rt.clone()).with_state(st.clone());
    let base = format!("/projects/{pid}/performance");
    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let other = Uuid::new_v4().to_string();
    let req = |method, path: &str, eid: &str| {
        Request::builder().method(method).uri(path)
            .header("host", "localhost:8797").header("origin", "http://localhost:8797")
            .header("x-speech-window", &window).header("x-acting-editor", eid)
    };
    let get = || req("GET", &base, &editor);
    let view = call(&app, get(), Body::empty(), StatusCode::OK).await;
    let e = rt.sessions.get(get().headers_ref().unwrap(), &pid, true).unwrap();
    let revision = view["revision"].as_u64().unwrap();
    let batch = Uuid::new_v4().to_string();
    let (active, outcome) = batch_route::seed_test_run(&e, &batch, revision);
    let mut headers = get().headers_ref().unwrap().clone();
    headers.insert("x-acting-nonce", view["nonce"].as_str().unwrap().parse().unwrap());
    rt.sessions.store_batch(&headers, &pid, e.nonce, active).unwrap();
    let body = |id: &str, revision| json!({"request_id": Uuid::new_v4().to_string(), "expected_revision": revision, "batch_id": id});
    let post = |op: &str, eid: &str, nonce: &Value| {
        req("POST", &format!("{base}/{op}"), eid)
            .header("x-acting-nonce", nonce.as_str().unwrap()).header("content-type", "application/json")
    };
    let command = |op: &str| post(op, &editor, &view["nonce"]);
    let foreign = call(&app, req("GET", &base, &other), Body::empty(), StatusCode::OK).await;
    call(&app, post("batch/cancel", &other, &foreign["nonce"]), Body::from(body(&batch, revision).to_string()), StatusCode::NOT_FOUND).await;
    call(&app, command("batch/cancel"), Body::from(body("unrelated", revision).to_string()), StatusCode::NOT_FOUND).await;
    call(&app, command("batch/cancel"), Body::from(body(&batch, revision + 1).to_string()), StatusCode::CONFLICT).await;
    let mut invalid = body(&batch, revision);
    invalid["render"] = json!(true);
    call(&app, command("batch/status"), Body::from(invalid.to_string()), StatusCode::BAD_REQUEST).await;

    for _ in 0..640 {
        let v = call(&app, command("batch/status"), Body::from(body(&batch, revision).to_string()), StatusCode::OK).await;
        assert_eq!(v, json!({"running":true,"outcome":null,"cancel_requested":false}));
    }
    let finished = || batch::Outcome {
        stop: batch::Stop::Finished, revision, published: Vec::new(), already_current: Vec::new(), next_block: None,
    };
    *outcome.lock().unwrap() = Some(finished());
    let v = call(&app, command("batch/cancel"), Body::from(body(&batch, revision).to_string()), StatusCode::OK).await;
    assert_eq!(v["outcome"]["stop"], "finished");
    assert_eq!(v["cancel_requested"], false);
    let chapter = &p.chapters[0];
    let preview = call(&app, command("batch/preview"), Body::from(json!({
        "request_id":Uuid::new_v4().to_string(),"expected_revision":revision,"chapter":chapter.id,"selected_ids":[chapter.blocks[0].id]
    }).to_string()), StatusCode::OK).await;
    assert!(preview["batch_plan_id"].is_string());

    // Even unrelated pending mutations cannot prevent signalling cancellation.
    for _ in 1..512 {
        assert!(e.replay.begin("test", Uuid::new_v4(), blake3::hash(b"busy")).unwrap().is_none());
    }
    assert!(matches!(e.replay.begin("test", Uuid::new_v4(), blake3::hash(b"busy")), Err(Error::Busy)));
    let next = Uuid::new_v4().to_string();
    let (active, outcome) = batch_route::seed_test_run(&e, &next, revision);
    rt.sessions.store_batch(&headers, &pid, e.nonce, active).unwrap();
    call(&app, command("batch/cancel"), Body::from(body(&batch, revision).to_string()), StatusCode::NOT_FOUND).await;
    for _ in 0..2 {
        let v = call(&app, command("batch/cancel"), Body::from(body(&next, revision).to_string()), StatusCode::OK).await;
        assert_eq!(v, json!({"running":true,"outcome":null,"cancel_requested":true}));
    }
    *outcome.lock().unwrap() = Some(batch::Outcome { stop: batch::Stop::Cancelled, ..finished() });
    let v = call(&app, command("batch/status"), Body::from(body(&next, revision).to_string()), StatusCode::OK).await;
    assert_eq!(v["outcome"]["stop"], "cancelled");
    assert_eq!(v["cancel_requested"], true);
    assert_eq!(storage::load_with_revision(&st.workspace, &pid).unwrap(), (p, revision));
    assert!(st.jobs.list(Some(&pid)).await.is_empty());
}

#[tokio::test]
async fn editor_reference_review_audio_routes_are_private_and_revoke_stale_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.models_root = tmp.path().join("no-models");
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text("Test", "Hello.", "N");
    p.settings.engine = "qwen3-tts".into();
    p.settings.voice = Some("Actor".into());
    let block = p.chapters[0].blocks[0].id.clone();
    storage::save(&st.workspace, &pid, &p).unwrap();
    std::fs::create_dir_all(&st.voices_dir).unwrap();
    let card = crate::voices::VoiceCard { lang: "ru".into(), consent: "own".into(), ..Default::default() };
    crate::voices::write_card(&st.voices_dir, "Actor", &card).unwrap();
    crate::voices::write_transcript(&st.voices_dir, "Actor", "Exact source words").unwrap();
    let path = st.voices_dir.join("Actor.wav");
    let wav = crate::audio::wavio::encode_wav(&[0.1; 16_000], 16_000, 1);
    std::fs::write(&path, &wav).unwrap();
    let app = enabled().with_state(st.clone());
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let base = format!("/projects/{pid}/performance");
    let req = |method: &str, path: &str| {
        Request::builder().method(method).uri(path)
            .header("host", "localhost:8797").header("origin", "http://localhost:8797")
            .header("x-speech-window", &win).header("x-acting-editor", &editor)
    };
    let view = call(&app, req("GET", &base), Body::empty(), StatusCode::OK).await;
    let post = |suffix: &str| req("POST", &format!("{base}/{suffix}"))
        .header("x-acting-nonce", view["nonce"].as_str().unwrap()).header("content-type", "application/json");
    let body = || json!({"expected_revision":view["revision"],"request_id":Uuid::new_v4().to_string(),
        "block":block,"reference_mode":"in_context"});
    call(&app, post("reference/review").header("x-speech-agent", "1"), Body::from(body().to_string()), StatusCode::FORBIDDEN).await;
    let reply = call(&app, post("reference/review"), Body::from(body().to_string()), StatusCode::OK).await;
    assert_eq!(reply["transcript"], "Exact source words");
    assert_eq!(reply["voice"], "Actor");
    assert_eq!(reply["language"], "ru");
    let mut audio = body();
    audio["proof"] = reply["proof"].clone();
    let response = app.clone().oneshot(post("reference/audio").body(Body::from(audio.to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "audio/wav");
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(to_bytes(response.into_body(), wav.len()).await.unwrap().as_ref(), wav.as_slice());
    let too_long = crate::audio::wavio::encode_wav(&[0.1; 16_000 * 13], 16_000, 1);
    std::fs::write(&path, &too_long).unwrap();
    assert_eq!(
        call(&app, post("reference/review"), Body::from(body().to_string()), StatusCode::UNPROCESSABLE_ENTITY).await,
        json!({"error":"reference_duration_out_of_range"}),
    );
    call(&app, post("reference/audio"), Body::from(audio.to_string()), StatusCode::CONFLICT).await;
    assert!(st.jobs.list(None).await.is_empty());
    assert!(!st.models_root.exists());
    std::fs::write(&path, &wav).unwrap();
    let mut changed_revision = audio.clone();
    changed_revision["expected_revision"] = json!(view["revision"].as_u64().unwrap() + 1);
    call(&app, post("reference/audio"), Body::from(changed_revision.to_string()), StatusCode::CONFLICT).await;
    crate::voices::write_card(&st.voices_dir, "Actor", &crate::voices::VoiceCard { source: "updated".into(), ..card.clone() }).unwrap();
    call(&app, post("reference/audio"), Body::from(audio.to_string()), StatusCode::CONFLICT).await;
    crate::voices::write_card(&st.voices_dir, "Actor", &crate::voices::VoiceCard { consent: String::new(), ..card }).unwrap();
    call(&app, post("reference/audio"), Body::from(audio.to_string()), StatusCode::CONFLICT).await;
}

#[tokio::test]
async fn project_capture_real_router_replay_consent_and_analysis() {
    let tmp = tempfile::tempdir().unwrap();
    let st = AppState::new(tmp.path());
    let pid = Uuid::new_v4().simple().to_string();
    let p = project::from_text("Test", "Hello.", "N");
    storage::save(&st.workspace, &pid, &p).unwrap();
    let app = enabled()
        .route("/projects/{pid}", axum::routing::put(api::put))
        .with_state(st.clone());
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let base = format!("/projects/{pid}/performance");
    let req = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", &editor)
    };
    let view = call(&app, req("GET", &base), Body::empty(), StatusCode::OK).await;
    let safe = call(
        &app,
        req("GET", &format!("{base}/status")).header("x-speech-agent", "1"),
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        safe,
        json!({"revision":view["revision"],"blocks":[],"takes":[],"styles":0})
    );
    call(
        &app,
        req("GET", &base).header("x-speech-agent", "1"),
        Body::empty(),
        StatusCode::FORBIDDEN,
    )
    .await;
    if !available() {
        let off = routes(Default::default())
            .fallback(|| async { "desktop SPA" })
            .with_state(st.clone());
        let response = off
            .oneshot(req("GET", &base).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let rev = view["revision"].as_u64().unwrap();
    let nonce = view["nonce"].as_str().unwrap();
    assert!(!view["blocks"].to_string().contains(nonce));
    let request =
        |suffix: &str| req("POST", &format!("{base}/{suffix}")).header("x-acting-nonce", nonce);
    let post = |suffix: &str| request(suffix).header("content-type", "application/json");
    let meta = || json!({"expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
    call(
        &app,
        post("record/start").header("x-speech-agent", "1"),
        Body::from(meta().to_string()),
        StatusCode::FORBIDDEN,
    )
    .await;
    let mut upload = meta();
    upload["intent"] =
        json!({"purpose":"style","sampleLang":"ru","storage":"parameters","consent":true});
    let mut data=format!("--test\r\nContent-Disposition: form-data; name=\"meta\"\r\n\r\n{upload}\r\n--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
    let pcm: Vec<_> = (0..16000)
        .map(|i| (i as f32 * 0.075).sin() * (0.2 + 0.1 * (i as f32 * 0.001).sin()))
        .collect();
    data.extend(crate::audio::wavio::encode_wav(&pcm, 16000, 1));
    data.extend_from_slice(b"\r\n--test--\r\n");
    let preview = call(
        &app,
        request("upload").header("content-type", "multipart/form-data; boundary=test"),
        Body::from(data.clone()),
        StatusCode::OK,
    )
    .await;
    let second = Uuid::new_v4().to_string();
    let prior = upload["request_id"].as_str().unwrap().as_bytes();
    let offset = data.windows(prior.len()).position(|v| v == prior).unwrap();
    let mut next = data.clone();
    next[offset..offset + prior.len()].copy_from_slice(second.as_bytes());
    let multipart =
        || request("upload").header("content-type", "multipart/form-data; boundary=test");
    let b = call(&app, multipart(), Body::from(next), StatusCode::OK).await;
    assert_ne!(preview["assetId"], b["assetId"]);
    assert_eq!(
        call(&app, multipart(), Body::from(data.clone()), StatusCode::OK).await,
        preview
    );
    let mid = data.len() / 2;
    data[mid] ^= 1;
    call(&app, multipart(), Body::from(data), StatusCode::CONFLICT).await;
    let mut save = meta();
    save["asset"] = preview["assetId"].clone();
    save["trim"] = json!([0, 16000]);
    save["consent"] = json!(true);
    let result = call(
        &app,
        post("samples"),
        Body::from(save.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        call(
            &app,
            post("samples"),
            Body::from(save.to_string()),
            StatusCode::OK
        )
        .await,
        result
    );
    save["trim"] = json!([0, 8000]);
    call(
        &app,
        post("samples"),
        Body::from(save.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    let path = format!("samples/{}/analyze", result["sample_id"].as_str().unwrap());
    let r = call(
        &app,
        post(&path),
        Body::from(meta().to_string()),
        StatusCode::OK,
    )
    .await;
    let job = st
        .jobs
        .wait(r["job_id"].as_str().unwrap(), 20)
        .await
        .unwrap();
    assert!(
        job["result"]["style"]["features"]["contrast_db"].is_object(),
        "{job}"
    );
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap().1,
        rev
    );
    let mut plan = meta();
    let bid = &p.chapters[0].blocks[0].id;
    let style = &job["result"]["style"];
    plan["block"] = json!(bid);
    plan["edit"] = json!({"target":"block","mode":"explicit","styleRev":format!("{}@1",style["id"].as_str().unwrap()),"unlink":false});
    // Even a valid plan may not smuggle a separate command or engine override.
    // A corrected request with the same ID is still admitted.
    for (op, key) in [
        ("plan", "voice"),
        ("plan", "chapter"),
        ("candidate", "rate"),
        ("apply", "undo_id"),
        ("close", "confirmed"),
    ] {
        let mut invalid = plan.clone();
        invalid[key] = json!("unexpected");
        call(
            &app,
            post(op),
            Body::from(invalid.to_string()),
            StatusCode::BAD_REQUEST,
        )
        .await;
    }
    call(
        &app,
        post("samples/invalid/nested/analyze"),
        Body::from(meta().to_string()),
        StatusCode::NOT_FOUND,
    )
    .await;
    let preview = call(
        &app,
        post("plan"),
        Body::from(plan.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["canApply"], true, "{preview}");
    let mut apply = meta();
    apply["plan_id"] = preview["plan"]["id"].clone();
    apply["accepted_losses"] = preview["plan"]["losses"].clone();
    apply["selected_ids"] = json!([bid]);
    let result = call(
        &app,
        post("apply"),
        Body::from(apply.to_string()),
        StatusCode::OK,
    )
    .await;
    let saved = storage::load(&st.workspace, &pid).unwrap();
    let perf = saved.performance.as_ref().unwrap();
    assert_eq!(perf.bindings.as_ref().unwrap()[0].block_id, *bid);
    assert!(perf.samples.as_ref().is_none_or(Vec::is_empty));
    assert_eq!(saved.blocks().next().unwrap().active, None);
    let mut undo = meta();
    undo["expected_revision"] = result["revision"].clone();
    undo["undo_id"] = result["undo_id"].clone();
    call(
        &app,
        post("apply"),
        Body::from(undo.to_string()),
        StatusCode::OK,
    )
    .await;
    let after = storage::load(&st.workspace, &pid).unwrap();
    assert!(
        after
            .performance
            .as_ref()
            .is_none_or(|v| v.bindings.as_ref().is_none_or(Vec::is_empty))
    );
    let mut body = json!(after);
    body["name"] = json!("New title");
    let put = || req("PUT", &format!("/projects/{pid}")).header("content-type", "application/json");
    call(&app, put(), Body::from(body.to_string()), StatusCode::OK).await;
    body["reading_revisions"] = json!({"forged@1":"fake"});
    call(
        &app,
        put(),
        Body::from(body.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &app,
        post("record/start"),
        Body::from(meta().to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        storage::load(&st.workspace, &pid).unwrap().name,
        "New title"
    );
    call(
        &app,
        post("close"),
        Body::from(meta().to_string()),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        post("plan"),
        Body::from(meta().to_string()),
        StatusCode::CONFLICT,
    )
    .await;
}

#[test]
fn close_between_revision_check_and_device_admission_blocks_start() {
    let editor = Arc::new(Editor::new(Capture::new(), false));
    let (checked, wait) = std::sync::mpsc::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    let task = editor.clone();
    let driver = std::thread::spawn(move || {
        task.check().unwrap();
        checked.send(()).unwrap();
        paused.recv().unwrap();
        let _admission = task.live()?;
        Ok::<_, Error>("device would start")
    });
    wait.recv().unwrap();
    editor.revoke();
    resume.send(()).unwrap();
    assert!(matches!(driver.join().unwrap(), Err(Error::Conflict)));
}

#[tokio::test]
async fn offline_local_suggestion_and_unproven_comparison_cannot_modify_project() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.models_root = tmp.path().join("no-models");
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text("Book", "Где?", "A");
    let ch = p.chapters[0].id.clone();
    let b = p.chapters[0].blocks[0].id.clone();
    let text = &p.chapters[0].blocks[0].text;
    let h = digest(text);
    let r = json!({"id":"reading","rev":1,"digest":h});
    let language = json!({"selected":"ru","effective":"ru","source":"block"});
    p.reading_revisions.insert("reading@1".into(), text.clone());
    let scene: ScenePlan = serde_json::from_value(json!({"id":"scene","chapter":ch,
            "firstBlock":b,"lastBlock":b,"participants":["role"],"addressees":[],"intent":"ask",
            "changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"}))
    .unwrap();
    p.performance=Some(serde_json::from_value(json!({"schema":1,"scenes":[scene],"characters":[{
            "id":"role","speaker":"A","traits":[],"moods":{},"locks":[],"overrides":{},"calibrations":[]
        }],"bindings":[{"schema":1,"blockId":b,"mode":"inherit",
            "reading":{"original":r,"selected":r,"approved":true,"requiresTranslation":false,"preparedDigest":h},
            "languagePlan":{"sourceLang":language,"textLang":language,"speechLang":language,"segments":[],
                "profile":{"id":"ru","version":"1","rules":[],"segmenter":"rus","alignmentUnit":"word","metricUnit":"word","pronunciation":[]}}
        }]})).unwrap());

    storage::save(&st.workspace, &pid, &p).unwrap();
    let initial = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let app = enabled().with_state(st.clone());
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let base = format!("/projects/{pid}/performance");
    let req = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", &editor)
    };
    let view = call(&app, req("GET", &base), Body::empty(), StatusCode::OK).await;

    let post = |op: &str| {
        req("POST", &format!("{base}/{op}"))
            .header("content-type", "application/json")
            .header("x-acting-nonce", view["nonce"].as_str().unwrap())
    };
    let fake = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":initial.1,"block":b,"plan_id":"forged","confirmed":true,"selection":"approve","candidate_take":2,"approved_take":1,"mode":"neighbors","fingerprint":"no","comparison":"no"});
    let denied = call(
        &app,
        post("evidence"),
        Body::from(fake.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    assert!(denied.get("evidence").is_none());
    let body = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":initial.1,"chapter":ch,"block":b});
    let result = call(
        &app,
        post("suggest"),
        Body::from(body.to_string()),
        StatusCode::OK,
    )
    .await;
    let job = st
        .jobs
        .wait(result["job_id"].as_str().unwrap(), 10)
        .await
        .unwrap();
    assert_eq!(job["error"], "missing_model", "{job}");
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        initial
    );
}

#[tokio::test]
async fn line_http_requires_explicit_scope_and_installed_asr_without_writing_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.models_root = tmp.path().join("no-engines");
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text(
        "Line",
        "\u{41c}\u{430}\u{43c}\u{430} \u{43c}\u{44b}\u{43b}\u{430} \u{440}\u{430}\u{43c}\u{443}.",
        "A",
    );
    p.settings.lang = "ru".into();
    p.settings.auto_stress = false;
    p.settings.engine = "qwen3-tts".into();
    p.settings.voice = Some("fixture".into());
    let bid = p.chapters[0].blocks[0].id.clone();
    storage::save(&st.workspace, &pid, &p).unwrap();
    let rev = storage::load_with_revision(&st.workspace, &pid).unwrap().1;
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let req = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(format!("/projects/{pid}/performance{path}"))
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", &editor)
    };
    for on in [false, true] {
        let app = configured(on).with_state(st.clone());
        let view = call(&app, req("GET", ""), Body::empty(), StatusCode::OK).await;
        assert_eq!(view.get("lineEnabled").is_some(), on);
        assert_eq!(view.get("linePrivateAuditionEnabled").is_some(), on);
        let nonce = view["nonce"].as_str().unwrap();
        let post = |path: &str| req("POST", path).header("x-acting-nonce", nonce);
        let json_post = |path: &str| post(path).header("content-type", "application/json");
        let mut read = json!({"block":bid,"profile":"ru@1","expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        let result = call(
            &app,
            json_post("/line/reading"),
            Body::from(read.to_string()),
            if on {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            },
        )
        .await;
        let private_listen = json!({"block":bid,"audition_id":Uuid::new_v4().to_string(),
            "expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        call(
            &app,
            json_post("/line/audition/listen"),
            Body::from(private_listen.to_string()),
            if on {
                StatusCode::CONFLICT
            } else {
                StatusCode::NOT_FOUND
            },
        )
        .await;
        if !on {
            continue;
        }
        assert_eq!(result["reading"]["languages"]["profile"]["id"], "ru");
        assert!(!result.to_string().contains("fixture"));
        let meta = json!({"target_block":bid,"expected_revision":rev,"request_id":Uuid::new_v4().to_string(),
            "intent":{"purpose":"line","reading":result["reading"]["reading"],"storage":"project","sampleLang":"ru","consent":true}});
        let mut data=format!("--test\r\nContent-Disposition: form-data; name=\"meta\"\r\n\r\n{meta}\r\n--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
        let signal: Vec<_> = (0..16000).map(|i| (i as f32 * 0.09).sin() * 0.25).collect();
        data.extend(crate::audio::wavio::encode_wav(&signal, 16000, 1));
        data.extend_from_slice(b"\r\n--test--\r\n");
        let preview = call(
            &app,
            post("/upload").header("content-type", "multipart/form-data; boundary=test"),
            Body::from(data),
            StatusCode::OK,
        )
        .await;
        let mut confirm = json!({"asset":preview["assetId"],"target_block":"other","trim":[200,15000],
            "consent":true,"expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        call(
            &app,
            json_post("/samples"),
            Body::from(confirm.to_string()),
            StatusCode::CONFLICT,
        )
        .await;
        confirm["target_block"] = json!(bid);
        confirm["request_id"] = json!(Uuid::new_v4().to_string());
        let draft = call(
            &app,
            json_post("/samples"),
            Body::from(confirm.to_string()),
            StatusCode::OK,
        )
        .await;
        read["sample_id"] = draft["sample_id"].clone();
        read["request_id"] = json!(Uuid::new_v4().to_string());
        let response = call(
            &app,
            json_post("/line/analyze"),
            Body::from(read.to_string()),
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
        assert_eq!(response, json!({"error":"acting_asr_unavailable"}));
        assert!(!st.models_root.exists());
        assert!(st.jobs.list(None).await.is_empty());
        let invented = json!({"block":bid,"review":"invented","pronunciation":true,"language":true,
            "expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        call(
            &app,
            json_post("/line/plan"),
            Body::from(invented.to_string()),
            StatusCode::CONFLICT,
        )
        .await;
        call(
            &app,
            json_post("/line/audition/plan"),
            Body::from(invented.to_string()),
            StatusCode::CONFLICT,
        )
        .await;
        let private_start = json!({"block":bid,"plan_id":"invented","accepted_losses":[],
            "variant":"line","budget":1,"expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        call(
            &app,
            json_post("/line/audition/start"),
            Body::from(private_start.to_string()),
            StatusCode::CONFLICT,
        )
        .await;
        assert!(st.jobs.list(None).await.is_empty());
        let (after, revision) = storage::load_with_revision(&st.workspace, &pid).unwrap();
        assert_eq!(revision, rev);
        assert!(after.performance.is_none());
    }
}

#[tokio::test]
async fn chapter_batch_router_does_not_dispatch_mixed_missing_or_stale_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let st = AppState::new(tmp.path());
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_lines("Book", "First.\nSecond.", "A");
    let cid = p.chapters[0].id.clone();
    let a = p.chapters[0].blocks[0].id.clone();
    let b = p.chapters[0].blocks[1].id.clone();
    p.chapters[0].blocks[0].review = "approved".into();
    p.performance=Some(serde_json::from_value(json!({"schema":1,"characters":[{
        "id":"a","speaker":"A","traits":[],"moods":{},"locks":[],"overrides":{},"calibrations":[]
    }],"scenes":[{"id":"scene","chapter":cid,"firstBlock":a,"lastBlock":b,"participants":["a"],
        "addressees":[],"intent":"speak","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"
    }]})).unwrap());
    storage::save(&st.workspace, &pid, &p).unwrap();
    let app = enabled().with_state(st.clone());
    let path = format!("/projects/{pid}/performance");
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let req = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", &editor)
    };
    let init = call(&app, req("GET", &path), Body::empty(), StatusCode::OK).await;
    let rev = init["revision"].as_u64().unwrap();
    let nonce = init["nonce"].as_str().unwrap();
    let post = |suffix: &str| {
        req("POST", &format!("{path}/batch/{suffix}"))
            .header("x-acting-nonce", nonce)
            .header("content-type", "application/json")
    };
    let wants = |r| {
        json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":r,
        "chapter":cid,"selected_ids":[a,b]})
    };
    if !available() {
        let off = routes(Default::default()).with_state(st.clone());
        let response = off
            .oneshot(
                post("preview")
                    .body(Body::from(wants(rev).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    call(
        &app,
        post("preview").header("x-speech-agent", "1"),
        Body::from(wants(rev).to_string()),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &app,
        post("preview"),
        Body::from(wants(rev + 1).to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    let good = call(
        &app,
        post("preview"),
        Body::from(wants(rev).to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(good["rows"][0]["outcome"]["reason"], "protected");
    assert_eq!(good["rows"][1]["outcome"]["reason"], "no_accepted_binding");
    let start = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
        "batch_plan_id":good["batch_plan_id"],"accepted":[{"block":a,"losses":[]},{"block":b,"losses":[]}]});
    call(
        &app,
        post("start"),
        Body::from(start.to_string()),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let (after, r) = storage::load_with_revision(&st.workspace, &pid).unwrap();
    assert_eq!(r, rev);
    assert!(after.blocks().all(|b| b.takes.is_empty()));
    assert_eq!(after.chapters[0].blocks[0].review, "approved");
    assert!(st.jobs.list(Some(&pid)).await.is_empty());
}

#[tokio::test]
async fn restored_routes_never_authorize_copied_identity_or_closed_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let st = AppState::new(tmp.path());
    let pid = Uuid::new_v4().simple().to_string();
    let p = project::from_text("Test", "Hello.", "N");
    storage::save(&st.workspace, &pid, &p).unwrap();
    let before = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let disabled = disabled_routes().with_state(st.clone());
    for op in ["reattest", "reattest/compare"] {
        let request = Request::post(format!("/projects/{pid}/performance/{op}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            disabled.clone().oneshot(request).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }
    let app = configured(false).with_state(st.clone());
    let win = Uuid::new_v4().to_string();
    let a = Uuid::new_v4().to_string();
    let b = Uuid::new_v4().to_string();
    let request = |method: &str, op: &str, e: &str| {
        Request::builder()
            .method(method)
            .uri(format!("/projects/{pid}/performance{op}"))
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", e)
            .header("content-type", "application/json")
    };
    let open = call(&app, request("GET", "", &a), Body::empty(), StatusCode::OK).await;
    let nonce = open["nonce"].as_str().unwrap();
    call(&app, request("GET", "", &b), Body::empty(), StatusCode::OK).await;
    let req = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":before.1,
        "block":p.chapters[0].blocks[0].id,"candidate_take":1,"plan_id":"aaaaaaaaaa"});
    let post = |op: &str, e: &str| request("POST", op, e).header("x-acting-nonce", nonce);
    for op in ["/reattest", "/reattest/compare"] {
        call(
            &app,
            post(op, &b),
            Body::from(req.to_string()),
            StatusCode::FORBIDDEN,
        )
        .await;
    }
    for _ in [0, 1] {
        call(
            &app,
            post("/reattest/compare", &a),
            Body::from(req.to_string()),
            StatusCode::CONFLICT,
        )
        .await;
    }
    let mut changed = req.clone();
    changed["candidate_take"] = json!(2);
    call(
        &app,
        post("/reattest/compare", &a),
        Body::from(changed.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &app,
        post("/close", &a),
        Body::from(
            json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":before.1})
                .to_string(),
        ),
        StatusCode::OK,
    )
    .await;
    call(
        &app,
        post("/reattest/compare", &a),
        Body::from(req.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    assert!(st.jobs.list(None).await.is_empty());
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        before
    );
}

#[tokio::test]
async fn reattested_history_jev_requires_assisted_fresh_comparison_and_never_adopts() {
    let (_dir, st, pid, n, plan, rev) = super::super::jobs::acting::tests::history_router_fixture();
    let app = configured(false).with_state(st.clone());
    let win = Uuid::new_v4().to_string();
    let actor = Uuid::new_v4().to_string();
    let other = Uuid::new_v4().to_string();
    let request = |method: &str, op: &str, e: &str| {
        Request::builder()
            .method(method)
            .uri(format!("/projects/{pid}/performance{op}"))
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", e)
            .header("content-type", "application/json")
    };
    let open = call(
        &app,
        request("GET", "", &actor),
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let other_view = call(
        &app,
        request("GET", "", &other),
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let nonce = open["nonce"].as_str().unwrap();
    let other_nonce = other_view["nonce"].as_str().unwrap();
    let post = |op: &str| request("POST", op, &actor).header("x-acting-nonce", nonce);
    let reattach = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
        "block":"b17","candidate_take":n,"plan_id":plan});
    let result = call(
        &app,
        post("/reattest"),
        Body::from(reattach.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(result, json!({"plan_id":plan,"take":n,"restored":true}));
    let mut req = reattach.clone();
    req["request_id"] = json!(Uuid::new_v4().to_string());
    let job = call(
        &app,
        post("/reattest/compare"),
        Body::from(req.to_string()),
        StatusCode::OK,
    )
    .await;
    let done = st
        .jobs
        .wait(job["job_id"].as_str().unwrap(), 15)
        .await
        .unwrap();
    let r = &done["result"];
    assert!(r["restored_proof"].is_string(), "{done}");
    let accept = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,"block":"b17","plan_id":plan,
        "candidate_take":n,"approved_take":r["reference_take"],"mode":r["mode"],"fingerprint":r["fingerprint"],
        "comparison":r["comparison"],"selection":"approve","confirmed":true});
    call(
        &app,
        post("/accept"),
        Body::from(accept.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    let mut checked = accept;
    checked["restored_proof"] = r["restored_proof"].clone();
    checked["request_id"] = json!(Uuid::new_v4().to_string());
    call(
        &app,
        request("POST", "/evidence", &other).header("x-acting-nonce", other_nonce),
        Body::from(checked.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    call(
        &app,
        post("/evidence"),
        Body::from(checked.to_string()),
        StatusCode::OK,
    )
    .await;
    let mut advisory = checked.clone();
    advisory["request_id"] = json!(Uuid::new_v4().to_string());
    advisory["advisory"] = json!("jev");
    advisory["view"] = json!("assisted");
    // The assisted route refuses a fake approval/choice field.
    call(
        &app,
        post("/evidence"),
        Body::from(advisory.to_string()),
        StatusCode::BAD_REQUEST,
    )
    .await;
    advisory.as_object_mut().unwrap().remove("selection");
    advisory.as_object_mut().unwrap().remove("confirmed");
    let mut blind = advisory.clone();
    blind["view"] = json!("blind");
    call(
        &app,
        post("/evidence"),
        Body::from(blind.to_string()),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let admitted = call(
        &app,
        post("/evidence"),
        Body::from(advisory.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        admitted,
        call(
            &app,
            post("/evidence"),
            Body::from(advisory.to_string()),
            StatusCode::OK
        )
        .await
    );
    let report = st
        .jobs
        .wait(admitted["job_id"].as_str().unwrap(), 15)
        .await
        .unwrap();
    assert_eq!(
        report["result"]["advisory"]["status"], "unavailable",
        "{report}"
    );
    assert_eq!(report["result"]["advisory"]["mode"], "manual");
    let same_id = Uuid::new_v4().to_string();
    advisory["request_id"] = json!(same_id);
    call(
        &app,
        post("/evidence"),
        Body::from(advisory.to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap().1,
        rev
    );
    call(
        &app,
        post("/accept"),
        Body::from(checked.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        storage::load(&st.workspace, &pid)
            .unwrap()
            .blocks()
            .next()
            .unwrap()
            .approved_take,
        Some(n)
    );
}

#[tokio::test]
async fn editor_confirms_russian_author_intent_without_a_sample_and_rejects_stale_or_agent_requests()
 {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    // A short synthetic clone fixture; plan preparation only, no native call.
    st.voices_dir = tmp.path().join("voices");
    std::fs::create_dir_all(&st.voices_dir).unwrap();
    let pcm = (0..48_000)
        .map(|i| (i as f32 * 0.03).sin() * 0.2)
        .collect::<Vec<_>>();
    crate::audio::wavio::write_mono_f32(&st.voices_dir.join("Test.wav"), &pcm, 24_000).unwrap();
    crate::voices::write_transcript(&st.voices_dir, "Test", "Проверка голоса.").unwrap();
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text("Test", "Вот первый пример.", "N");
    p.settings.engine = "drama3".into();
    p.settings.one_voice = true;
    p.settings.voice = Some("Test".into());
    p.settings.lang = "ru".into();
    p.settings.auto_stress = false;
    p.settings.params.seed_mode = "fixed".into();
    p.settings.params.seed = 17;
    let bid = p.chapters[0].blocks[0].id.clone();
    storage::save(&st.workspace, &pid, &p).unwrap();
    let app = enabled().with_state(st.clone());
    let base = format!("/projects/{pid}/performance");
    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let req = |http: &str, path: &str| {
        Request::builder()
            .method(http)
            .uri(path)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &window)
            .header("x-acting-editor", &editor)
    };
    let begun = call(&app, req("GET", &base), Body::empty(), StatusCode::OK).await;
    let rev = begun["revision"].as_u64().unwrap();
    let nonce = begun["nonce"].as_str().unwrap();
    let path = format!("{base}/plan");
    let post = || {
        req("POST", &path)
            .header("content-type", "application/json")
            .header("x-acting-nonce", nonce)
    };
    let data = |intent: &str| {
        json!({"block":bid,"edit":{"target":"block","mode":"inherit","intent":intent,"unlink":false},
       "request_id": Uuid::new_v4().to_string(),"expected_revision":rev})
    };
    let cue = "Спокойно и твёрдо";
    let bare = call(
        &app,
        post(),
        Body::from(data(cue).to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(bare["canAudition"], false);
    assert_eq!(bare["plan"]["reason"], "unverified_instruction_language");

    for (lang, word, reason) in [
        ("en", cue, "instruction_language_mismatch"),
        ("ru", "fast", "instruction_text_invalid"),
        ("ru", "Тише [шум]", "instruction_text_invalid"),
    ] {
        let mut request = data(word);
        request["instruction_language"] = json!(lang);
        let failed = call(
            &app,
            post(),
            Body::from(request.to_string()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(failed["canAudition"], false);
        assert_eq!(failed["plan"]["reason"], reason);
    }
    let mut request = data(cue);
    request["instruction_language"] = json!("ru");
    call(
        &app,
        post().header("x-speech-agent", "1"),
        Body::from(request.to_string()),
        StatusCode::FORBIDDEN,
    )
    .await;
    call(
        &app,
        req("POST", &path).header("content-type", "application/json"),
        Body::from(request.to_string()),
        StatusCode::FORBIDDEN,
    )
    .await;
    let qualified = call(
        &app,
        post(),
        Body::from(request.to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(qualified["canAudition"], true, "{qualified}");
    assert_eq!(qualified["plan"]["voiceId"], "Test");
    assert_eq!(qualified["plan"]["provenance"]["axis:direction"], "native");
    assert_eq!(
        qualified["plan"]["commands"],
        json!([format!("instruction:{cue}")])
    );
    assert_eq!(
        qualified["plan"]["snapshot"]["languagePlan"]["directionLang"]["effective"],
        "ru"
    );
    assert_eq!(storage::load(&st.workspace, &pid).unwrap(), p);
    call(
        &app,
        req("POST", &format!("{base}/close"))
            .header("x-acting-nonce", nonce)
            .header("content-type", "application/json"),
        Body::from(
            json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev}).to_string(),
        ),
        StatusCode::OK,
    )
    .await;
    let mut replay = data(cue);
    replay["instruction_language"] = json!("ru");
    let rejected = app
        .clone()
        .oneshot(post().body(Body::from(replay.to_string())).unwrap())
        .await
        .unwrap();
    assert_ne!(rejected.status(), StatusCode::OK);
}

#[tokio::test]
async fn opting_out_restores_text_put_without_rewriting_acting_history() {
    use crate::performance::types::Mode;
    let (_tmp, st, pid, number, plan, rev) =
        super::super::jobs::acting::tests::history_router_fixture();
    let paths = api::paths(&st);
    let app = configured(false)
        .route("/projects/{pid}", axum::routing::put(api::put))
        .with_state(st.clone());
    let before = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let put =
        || Request::put(format!("/projects/{pid}")).header("content-type", "application/json");
    let edit = |p: &project::SpeechProject| {
        let mut next = p.clone();
        next.block_mut("b17").unwrap().text = "A completely different line.".into();
        next
    };
    let json_body = |p: &project::SpeechProject| Body::from(serde_json::to_vec(p).unwrap());
    call(
        &app,
        put(),
        json_body(&edit(&before.0)),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        before
    );

    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let request = |method: &str, suffix: &str| {
        Request::builder()
            .method(method)
            .uri(format!("/projects/{pid}/performance{suffix}"))
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("content-type", "application/json")
            .header("x-speech-window", &window)
            .header("x-acting-editor", &editor)
    };
    let open = call(&app, request("GET", ""), Body::empty(), StatusCode::OK).await;
    let nonce = open["nonce"].as_str().unwrap();
    let post = |path| request("POST", path).header("x-acting-nonce", nonce);
    let preview = call(
        &app,
        post("/plan"),
        Body::from(
            json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
            "block":"b17","edit":{"target":"block","mode":"off","unlink":false}})
            .to_string(),
        ),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["canApply"], true);
    call(
        &app, post("/apply"),
        Body::from(json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
            "plan_id":preview["plan"]["id"],"selected_ids":["b17"],"accepted_losses":preview["plan"]["losses"]}).to_string()),
        StatusCode::OK,
    ).await;
    let (off, off_revision) = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let binding = |p: &project::SpeechProject| {
        p.performance
            .as_ref()
            .unwrap()
            .bindings
            .as_ref()
            .unwrap()
            .iter()
            .find(|b| b.block_id == "b17")
            .unwrap()
            .clone()
    };
    let off_binding = binding(&off);
    assert_eq!(off_binding.mode, Mode::Off);
    assert!(
        off_binding.reading.is_some(),
        "fixture should carry previously live reading"
    );
    let off_block = off.blocks().find(|b| b.id == "b17").unwrap();
    let old_key = super::super::jobs::keys(&paths, &off)["b17"].clone();
    let takes = st.workspace.join(&pid).join("takes");
    let take_hashes = |b: &project::Block| {
        b.takes
            .iter()
            .map(|t| {
                crate::setup::sha256_file(&takes.join(&t.file), &|| false)
                    .unwrap()
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let saved_audio = take_hashes(off_block);

    let mut forged = edit(&off);
    forged.block_mut("b17").unwrap().active = Some(number);
    call(&app, put(), json_body(&forged), StatusCode::CONFLICT).await;
    forged = edit(&off);
    forged
        .performance
        .as_mut()
        .unwrap()
        .bindings
        .as_mut()
        .unwrap()[0]
        .reading = None;
    call(&app, put(), json_body(&forged), StatusCode::CONFLICT).await;
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        (off.clone(), off_revision)
    );

    call(&app, put(), json_body(&edit(&off)), StatusCode::OK).await;
    let (edited, new_revision) = storage::load_with_revision(&st.workspace, &pid).unwrap();
    assert_eq!(new_revision, off_revision + 1);
    let new_block = edited.blocks().find(|b| b.id == "b17").unwrap();
    assert_eq!(new_block.text, "A completely different line.");
    assert_eq!(new_block.takes, off_block.takes);
    assert_eq!(new_block.active, off_block.active);
    assert_eq!(new_block.approved_take, off_block.approved_take);
    assert_eq!(new_block.pinned, off_block.pinned);
    assert_eq!(take_hashes(new_block), saved_audio);
    assert_eq!(edited.reading_revisions, off.reading_revisions);
    let (old_perf, new_perf) = (
        off.performance.as_ref().unwrap(),
        edited.performance.as_ref().unwrap(),
    );
    assert_eq!(new_perf.plans, old_perf.plans);
    assert_eq!(new_perf.takes, old_perf.takes);
    assert_eq!(new_perf.samples, old_perf.samples);
    assert_eq!(binding(&edited), off_binding);
    assert_eq!(new_perf, old_perf);
    // A save queued before the first edit was acknowledged still carries
    // exactly the old (dormant) performance payload.
    let mut next = edit(&off);
    next.block_mut("b17").unwrap().text = "Another ordinary edit.".into();
    call(&app, put(), json_body(&next), StatusCode::OK).await;
    let (twice, twice_revision) = storage::load_with_revision(&st.workspace, &pid).unwrap();
    assert_eq!(twice_revision, new_revision + 1);
    assert_eq!(binding(&twice), off_binding);
    let resumed = super::super::acting::style::preview(
        &st.workspace, &pid, "b17", twice_revision,
        serde_json::from_value(json!({"target":"block","mode":"inherit","unlink":false})).unwrap(),
        None,
    ).unwrap();
    assert!(resumed.can_apply);
    assert_eq!(resumed.original.digest, digest("Another ordinary edit."));
    assert!(resumed.binding.reading.is_none() && resumed.binding.language_plan.is_none()
        && resumed.binding.sample.is_none() && resumed.binding.pauses.is_none()
        && resumed.binding.focus.is_none());
    let key = &super::super::jobs::keys(&paths, &edited)["b17"];
    assert_ne!(key, &old_key);
    assert_eq!(project::status(&edited, new_block, key), "stale");
    call(
        &app,
        post("/reattest"),
        Body::from(
            json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":twice_revision,
            "block":"b17","candidate_take":number,"plan_id":plan})
            .to_string(),
        ),
        StatusCode::CONFLICT,
    )
    .await;
    assert!(st.jobs.list(Some(&pid)).await.is_empty());
}

#[tokio::test]
async fn applied_inherit_retains_checked_original_for_batch_preview_but_not_after_an_edit() {
    use crate::engines::{acpp, models};
    use dub_asr::tcpp as tcpp_asr;
    let temp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(temp.path());
    st.models_root = temp.path().join("models");
    st.voices_dir = temp.path().join("voices");
    // Only read-only installed checks are exercised. The markers are never
    // loaded as binaries or models; no GPU, ASR or synthesis is dispatched.
    let marker = |path: std::path::PathBuf| {
        assert!(path.starts_with(temp.path()));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"test marker").unwrap();
    };
    marker(st.models_root.join("active.json"));
    std::fs::write(
        st.models_root.join("active.json"),
        r#"{"asr_engine":"parakeet","asr":"int8","asr_backend":"cpu"}"#,
    )
    .unwrap();
    marker(st.models_root.join("drama3/layer39.safetensors"));
    marker(models::drama_dll(&st.models_root));
    marker(tcpp_asr::helper_path(&st.models_root, &tcpp_asr::VAD));
    marker(tcpp_asr::engine_dir(&st.models_root, tcpp_asr::Build::Cpu).join(tcpp_asr::LIBRARY));
    let asr = tcpp_asr::model("parakeet-v3").unwrap();
    marker(tcpp_asr::model_path(&st.models_root, asr));
    marker(acpp::exe(temp.path(), acpp::build_for("cpu").unwrap()));
    std::fs::create_dir_all(&st.voices_dir).unwrap();
    let pcm = (0..48_000)
        .map(|i| (i as f32 * 0.03).sin() * 0.2)
        .collect::<Vec<_>>();
    crate::audio::wavio::write_mono_f32(&st.voices_dir.join("Test.wav"), &pcm, 24_000).unwrap();
    crate::voices::write_transcript(&st.voices_dir, "Test", "Проба голоса.").unwrap();
    let pid = Uuid::new_v4().simple().to_string();
    let mut p = project::from_text("Work", "Первая реплика.", "A");
    p.settings.engine = "drama3".into();
    p.settings.lang = "ru".into();
    p.settings.voice = Some("Test".into());
    p.settings.one_voice = true;
    p.settings.auto_stress = false;
    let cid = p.chapters[0].id.clone();
    let bid = p.chapters[0].blocks[0].id.clone();
    p.performance=Some(serde_json::from_value(json!({"schema":1,"characters":[{
        "id":"a","speaker":"A","traits":[],"moods":{},"locks":[],"overrides":{},"calibrations":[]
    }],"scenes":[{"id":"scene","chapter":cid,"firstBlock":bid,"lastBlock":bid,"participants":["a"],
        "addressees":[],"intent":"speak","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"
    }]})).unwrap());
    storage::save(&st.workspace, &pid, &p).unwrap();
    let app = enabled().with_state(st.clone());
    let path = format!("/projects/{pid}/performance");
    let win = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let request = |method: &str, uri: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &win)
            .header("x-acting-editor", &editor)
    };
    let opened = call(&app, request("GET", &path), Body::empty(), StatusCode::OK).await;
    let nonce = opened["nonce"].as_str().unwrap();
    let rev = opened["revision"].as_u64().unwrap();
    let post = |op: &str| {
        request("POST", &format!("{path}/{op}"))
            .header("content-type", "application/json")
            .header("x-acting-nonce", nonce)
    };
    let batch = |revision| json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":revision,"chapter":cid,"selected_ids":[bid]});
    let plan = |revision| {
        json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":revision,
        "block":bid,"edit":{"target":"block","mode":"inherit","unlink":false}})
    };
    let before = call(
        &app,
        post("batch/preview"),
        Body::from(batch(rev).to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        before["rows"][0]["outcome"]["reason"],
        "no_accepted_binding"
    );
    let mut live = rev;
    let mut final_undo = Value::Null;
    for undo in [true, false] {
        let draft = call(
            &app,
            post("plan"),
            Body::from(plan(live).to_string()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(draft["canApply"], true, "{draft}");
        assert_eq!(draft["canAudition"], true, "{draft}");
        let apply = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":live,"selected_ids":[bid],
            "plan_id":draft["plan"]["id"],"accepted_losses":draft["plan"]["losses"]});
        let changed = call(
            &app,
            post("apply"),
            Body::from(apply.to_string()),
            StatusCode::OK,
        )
        .await;
        live = changed["revision"].as_u64().unwrap();
        let applied = storage::load(&st.workspace, &pid).unwrap();
        let b = applied.blocks().next().unwrap();
        let accepted = project::acting::binding(&applied, b).unwrap();
        let sealed = accepted.reading.as_ref().unwrap();
        assert_eq!(sealed.original, sealed.selected);
        assert_eq!(applied.reading_text(&sealed.original).unwrap(), b.text);
        assert_eq!(
            accepted
                .language_plan
                .as_ref()
                .unwrap()
                .speech_lang
                .engine_code
                .as_deref(),
            Some("ru")
        );
        assert!(applied.performance.as_ref().unwrap().plans.is_none());
        assert!(b.takes.is_empty());
        let shown = call(
            &app,
            post("batch/preview"),
            Body::from(batch(live).to_string()),
            StatusCode::OK,
        )
        .await;
        assert_eq!(shown["rows"][0]["outcome"]["status"], "ready", "{shown}");
        if undo {
            let body = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":live,"undo_id":changed["undo_id"]});
            let undone = call(
                &app,
                post("apply"),
                Body::from(body.to_string()),
                StatusCode::OK,
            )
            .await;
            live = undone["revision"].as_u64().unwrap();
            // Detach the reverted assignment, but keep immutable source history.
            let mut expected = p.clone();
            expected.reading_revisions = applied.reading_revisions.clone();
            assert_eq!(storage::load(&st.workspace, &pid).unwrap(), expected);
        } else {
            final_undo = changed["undo_id"].clone();
        }
    }
    let frozen = storage::load(&st.workspace, &pid).unwrap();
    let mut changed = frozen.clone();
    changed.block_mut(&bid).unwrap().text = "Изменённая реплика.".into();
    assert!(
        storage::save_checked_revision(&st.workspace, &pid, &changed, live)
            .is_err_and(|e| e.contains("update reading and anchors"))
    );
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        (frozen, live)
    );
    let old_revision = live;
    let body = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":live,"undo_id":final_undo});
    let unbound = call(
        &app,
        post("apply"),
        Body::from(body.to_string()),
        StatusCode::OK,
    )
    .await;
    live = unbound["revision"].as_u64().unwrap();
    let mut changed = storage::load(&st.workspace, &pid).unwrap();
    changed.block_mut(&bid).unwrap().text = "Изменённая реплика.".into();
    storage::save_checked_revision(&st.workspace, &pid, &changed, live).unwrap();
    call(
        &app,
        post("batch/preview"),
        Body::from(batch(old_revision).to_string()),
        StatusCode::CONFLICT,
    )
    .await;
    let fresh = call(
        &app,
        post("batch/preview"),
        Body::from(batch(live + 1).to_string()),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        fresh["rows"][0]["outcome"]["reason"], "no_accepted_binding",
        "{fresh}"
    );
    assert!(st.jobs.list(Some(&pid)).await.is_empty());
}

#[tokio::test]
async fn inherited_apply_opens_private_and_retained_line_in_both_pilot_languages() {
    // All operations use the real router and storage. Only the recognizer
    // output is supplied synthetically; no binary marker is ever loaded.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mark { AsWritten, AsciiComma, AsciiCommaGradual }
    use Mark::*;
    'cases: for (lang, text, units, authored, mark) in [
        ("ru", "Мама мыла раму.", ["Мама", "мыла", "раму"], None, AsWritten),
        ("ru", "Мама, мыла раму.", ["Мама", "мыла", "раму"], None, AsWritten),
        ("zh", "把信，放在桌上。", ["把信", "放在", "桌上"], None, AsWritten),
        ("zh", "把信，放在桌上。", ["把信", "放在", "桌上"], None, AsciiComma),
        ("zh", "把信，放在桌上。", ["把信", "放在", "桌上"], None, AsciiCommaGradual),
        ("zh", "把信放在桌上。", ["把信", "放在", "桌上"], None, AsWritten),
        ("ru", "Мама мыла раму.", ["Мама", "мыла", "раму"], Some(false), AsWritten),
        ("zh", "把信放在桌上。", ["把信", "放在", "桌上"], Some(true), AsWritten),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut st = AppState::new(temp.path());
        st.models_root = temp.path().join("models");
        st.voices_dir = temp.path().join("voices");
        let marker = |path: std::path::PathBuf| {
            assert!(path.starts_with(temp.path()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"fixture only").unwrap();
        };
        use crate::engines::{acpp, models};
        use dub_asr::tcpp as tcpp_asr;
        marker(st.models_root.join("drama3/layer39.safetensors"));
        marker(models::drama_dll(&st.models_root));
        marker(tcpp_asr::helper_path(&st.models_root, &tcpp_asr::VAD));
        marker(tcpp_asr::engine_dir(&st.models_root, tcpp_asr::Build::Cpu).join(tcpp_asr::LIBRARY));
        marker(acpp::exe(temp.path(), acpp::build_for("cpu").unwrap()));
        marker(st.models_root.join("crisperwhisper2-turbo/model.safetensors"));
        std::fs::write(st.models_root.join("active.json"),
            r#"{"asr_engine":"whisper","asr_backend":"cpu","local_backend":"cpu"}"#).unwrap();
        std::fs::create_dir_all(&st.voices_dir).unwrap();
        let pcm: Vec<_> = (0..24_000).map(|i| (i as f32 * 0.1).sin() * 0.2).collect();
        crate::audio::wavio::write_mono_f32(&st.voices_dir.join("Synthetic.wav"), &pcm, 24_000)
            .unwrap();
        crate::voices::write_transcript(&st.voices_dir, "Synthetic", text).unwrap();
        let pid = Uuid::new_v4().simple().to_string();
        let authored_source = if authored == Some(true) { "Put the letter on the table." } else { text };
        let mut project = project::from_text("Test", authored_source, "A");
        project.settings.lang = if authored == Some(true) { "en" } else { lang }.into();
        project.settings.engine = "drama3".into();
        project.settings.voice = Some("Synthetic".into());
        project.settings.auto_stress = false;
        let bid = project.blocks().next().unwrap().id.clone();
        storage::save(&st.workspace, &pid, &project).unwrap();

        let capture = Capture::new();
        let rt = Arc::new(Runtime { sessions: Sessions::new(capture.clone(), true), capture });
        let app = configured_runtime(rt.clone()).with_state(st.clone());
        let path = format!("/projects/{pid}/performance");
        let win = Uuid::new_v4().to_string();
        let editor_id = Uuid::new_v4().to_string();
        let req = |method: &str, uri: &str| Request::builder().method(method).uri(uri)
            .header("host","localhost:8797").header("origin","http://localhost:8797")
            .header("x-speech-window",&win).header("x-acting-editor",&editor_id);
        let opened = call(&app, req("GET",&path), Body::empty(), StatusCode::OK).await;
        let nonce = opened["nonce"].as_str().unwrap();
        let rev = opened["revision"].as_u64().unwrap();
        let post = |op: &str| req("POST", &format!("{path}/{op}"))
            .header("x-acting-nonce",nonce).header("content-type","application/json");
        let editor_request = post("line/result").body(()).unwrap();
        let editor = rt.sessions.get(editor_request.headers(), &pid, false).unwrap();
        let meta = |rev| json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,"block":bid});
        let mut draft = meta(rev);
        draft["edit"] = json!({"target":"block","mode":"inherit","unlink":false});
        let draft = call(&app,post("plan"),Body::from(draft.to_string()),StatusCode::OK).await;
        assert_eq!(draft["canAudition"],true,"{lang}: {draft}");
        let mut apply = meta(rev);
        apply.as_object_mut().unwrap().remove("block");
        apply["selected_ids"] = json!([bid]);
        apply["plan_id"] = draft["plan"]["id"].clone();
        apply["accepted_losses"] = draft["plan"]["losses"].clone();
        let applied = call(&app,post("apply"),Body::from(apply.to_string()),StatusCode::OK).await;
        let rev = applied["revision"].as_u64().unwrap();
        let profile = format!("{lang}@1");
        let rev = if let Some(translated) = authored {
            let mut author = meta(rev);
            author["profile"] = json!(profile);
            author["text"] = json!(text);
            author["translation_confirmed"] = json!(translated);
            let selected = call(&app,post("reading/preview"),Body::from(author.to_string()),StatusCode::OK).await;
            assert_ne!(selected["annotationOnly"], true);
            let mut apply = meta(rev);
            apply["plan_id"] = selected["plan_id"].clone();
            apply["confirmed"] = json!(true);
            call(&app,post("reading/apply"),Body::from(apply.to_string()),StatusCode::OK)
                .await["revision"].as_u64().unwrap()
        } else { rev };
        let project_file = st.workspace.join(&pid).join("project.json");
        let before = std::fs::read(&project_file).unwrap();
        let applied = storage::load(&st.workspace,&pid).unwrap();
        let b = applied.blocks().next().unwrap();
        let accepted = project::acting::binding(&applied,b).unwrap();
        let old_reading = accepted.reading.clone().unwrap();
        let original_language = accepted.language_plan.clone().unwrap();
        assert_eq!(original_language.profile.id, if authored.is_some() { lang } else { "legacy-reading" });
        assert!(original_language.sample_lang.is_none());
        assert_eq!(old_reading.requires_translation, authored == Some(true));
        let mut open_line = meta(rev);
        open_line["profile"] = json!(profile);
        let view = call(&app,post("line/reading"),Body::from(open_line.to_string()),StatusCode::OK).await;
        assert_eq!(view["reading"]["languages"]["profile"]["id"],lang);
        assert!(view["reading"]["languages"]["sampleLang"].is_null());
        let reading = view["reading"]["reading"].clone();
        assert_eq!(reading, json!(old_reading.selected));
        let mut words = vec![(units[0].into(),0.05,0.2),(units[1].into(),0.4,0.55),(units[2].into(),0.63,0.9)];
        let recognized = match mark {
            AsWritten => text.to_owned(),
            AsciiComma | AsciiCommaGradual => text.replace('，', ","),
        };
        let clause = if recognized.contains(',') { Some(",") } else if recognized.contains('，') { Some("，") } else { None };
        if let Some(mark)=clause { words.insert(1,(mark.into(),0.22,0.28)); }
        // A pause may contain a verified standalone comma; a marked phrase never crosses it.
        let (phrase, focus_frame) = if clause.is_some() {(units[0],3000)}
            else if lang == "ru" {("Мама мыла",9600)} else {("把信放在",9600)};
        let focus_key = format!("focus:0:{}", phrase.chars().count());
        // Real quiet only inside the first word boundary; the second
        // reported interval is deliberately loud. The independent character
        // fixture above is not used as the source recording.
        let mut recorded = pcm.clone();
        recorded[5280..9120].fill(0.); // 220..380 ms, original frames
        if mark == AsciiCommaGradual {
            // Same words, click, rights, duration and flanks as AsciiComma. The start
            // ramps through the three masks for 50 ms, as in the real declined clip.
            for (i, sample) in recorded[5280..6480].iter_mut().enumerate() {
                *sample = pcm[5280+i] * if i < 480 { 0.0224 } else { 0.015 };
            }
        }
        let wav = crate::audio::wavio::encode_wav(&recorded,24000,1);
        let scope = Scope {pid:pid.clone(),owner:editor.nonce,expected_revision:rev};
        let check = |view: &Value, re: u64| {
            let mut v = meta(re);
            v["review"] = view["id"].clone();
            v["transcript"] = view["transcript"].clone();
            v["timings"] = json!(view["timings"].as_array().unwrap().iter().map(|t|
                json!({"id":t["id"],"from":t["from"],"to":t["to"]})).collect::<Vec<_>>());
            v["anchors"] = json!([{"kind":"pause","selection":view["timings"][0]["expected"],"audioFrame":7200},
                {"kind":"focus","selection":{"from":0,"to":phrase.chars().count(),"expected":phrase},"audioFrame":focus_frame}]);
            v
        };
        let latest;
        let mut retained_id = String::new();
        for kind in ["session","project"] {
            let upload=json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
                "target_block":bid,"intent":{"purpose":"line","sampleLang":lang,"storage":kind,"reading":reading,"consent":true}});
            let mut data=format!("--test\r\nContent-Disposition: form-data; name=\"meta\"\r\n\r\n{upload}\r\n--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.wav\"\r\nContent-Type: audio/wav\r\n\r\n").into_bytes();
            data.extend(&wav);
            data.extend(b"\r\n--test--\r\n");
            let staged = call(&app, req("POST",&format!("{path}/upload")).header("x-acting-nonce",nonce)
                .header("content-type","multipart/form-data; boundary=test"), Body::from(data), StatusCode::OK).await;
            let sample = json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
                "target_block":bid,"asset":staged["assetId"],"trim":[0,24000],"consent":true});
            let sample = call(&app,post("samples"),Body::from(sample.to_string()),StatusCode::OK).await;
            let sid = sample["sample_id"].as_str().unwrap();
            let raw = line::fixture_review(&st,&editor,&scope,&bid,&profile,sid,false,&recognized,words.clone()).unwrap();
            assert_eq!(raw["issues"],json!([]),"{lang}: {raw}");
            let selected = check(&raw,rev);
            if mark == AsciiCommaGradual {
                let denied = call(&app,post("line/recheck"),Body::from(selected.to_string()),StatusCode::UNPROCESSABLE_ENTITY).await;
                assert_eq!(denied["error"],"source_pause_unverified");
                assert!(editor.ticket.lock().unwrap().is_none());
                assert_eq!(std::fs::read(&project_file).unwrap(),before);
                continue 'cases;
            }
            // Neither the right edge of the first word nor a frame in the
            // intervening silence cites audible evidence for this phrase.
            for rejected in [4800,7000,13200] {
                let mut outside = selected.clone();
                outside["request_id"] = json!(Uuid::new_v4().to_string());
                outside["anchors"][1]["audioFrame"] = json!(rejected);
                call(&app,post("line/recheck"),Body::from(outside.to_string()),StatusCode::UNPROCESSABLE_ENTITY).await;
            }
            let rechecked = call(&app,post("line/recheck"),Body::from(selected.to_string()),StatusCode::OK).await;
            assert_eq!(rechecked["timings"], raw["timings"]);
            let mut consent=meta(rev);
            consent["review"]=rechecked["id"].clone();
            consent["language"]=json!(true);
            consent["pronunciation"]=json!(true);
            assert_eq!(std::fs::read(&project_file).unwrap(),before);
            if kind=="session" {
                let plan=call(&app,post("line/audition/plan"),Body::from(consent.to_string()),StatusCode::OK).await;
                assert_eq!(plan["listenOnly"],true);
                {
                    let ticket = editor.ticket.lock().unwrap();
                    let p = &ticket.as_ref().unwrap().plan;
                    assert_eq!(p.targets.get(&focus_key),Some(&1.));
                    // Natural quiet 160 ms, not the 200 ms ASR word gap.
                    assert!(p.targets.iter().any(|(k,v)|k.starts_with("pause:") && *v==160.));
                    assert_eq!(p.provenance["axis:focus"],"manual");
                    assert!(p.losses.iter().any(|s|s=="focus:manual_review_required"));
                    assert!(plan["plan"].get("targets").is_none(),"private plan remains redacted");
                }
                // All words still match, but the asserted 80 ms from 0.55
                // to 0.63 is loud. Real/source analogue is explicitly in
                // the acceptance notes; no private WAV is embedded here.
                let mut loud=check(&rechecked,rev);
                let last_of_middle = rechecked["timings"].as_array().unwrap().iter()
                    .rfind(|t|t["to"]==13200).unwrap()["expected"].clone();
                loud["anchors"]=json!([{"kind":"pause","selection":last_of_middle,"audioFrame":14160}]);
                let failed=call(&app,post("line/recheck"),Body::from(loud.to_string()),StatusCode::UNPROCESSABLE_ENTITY).await;
                assert_eq!(failed["error"],"source_pause_unverified");
                assert!(editor.ticket.lock().unwrap().is_none());
                consent["request_id"]=json!(Uuid::new_v4().to_string());
                let denied=call(&app,post("line/audition/plan"),Body::from(consent.to_string()),StatusCode::UNPROCESSABLE_ENTITY).await;
                assert_eq!(denied["error"],"source_pause_unverified");
                assert_eq!(std::fs::read(&project_file).unwrap(),before);
                // Omitting the disputed pause lets the person review the
                // separate focus. No previous recording or decision changed.
                let mut only_focus = check(&rechecked,rev);
                only_focus["anchors"]=json!([only_focus["anchors"][1].clone()]);
                let new_read=call(&app,post("line/recheck"),Body::from(only_focus.to_string()),StatusCode::OK).await;
                consent["review"]=new_read["id"].clone();
                consent["request_id"]=json!(Uuid::new_v4().to_string());
                let again=call(&app,post("line/recheck"),Body::from(check(&new_read,rev).to_string()),StatusCode::OK).await;
                consent["review"]=again["id"].clone();
                let listen_only=call(&app,post("line/audition/plan"),Body::from(consent.to_string()),StatusCode::OK).await;
                assert_eq!(listen_only["listenOnly"], true);
                consent["request_id"]=json!(Uuid::new_v4().to_string());
                consent["confirmed"]=json!(true);
                call(&app,post("line/retain"),Body::from(consent.to_string()),StatusCode::FORBIDDEN).await;
                assert_eq!(std::fs::read(&project_file).unwrap(),before);
            } else {
                consent["confirmed"]=json!(false);
                call(&app,post("line/retain"),Body::from(consent.to_string()),StatusCode::FORBIDDEN).await;
                assert_eq!(std::fs::read(&project_file).unwrap(),before);
                consent["request_id"]=json!(Uuid::new_v4().to_string());
                consent["confirmed"]=json!(true);
                let result = call(&app,post("line/retain"),Body::from(consent.to_string()),StatusCode::OK).await;
                assert_eq!(result["revision"],rev+1);
                retained_id = sid.into();
            }
        }
        latest = storage::load_with_revision(&st.workspace,&pid).unwrap();
        assert_eq!(latest.1,rev+1);
        let b=latest.0.blocks().next().unwrap();
        assert!(b.takes.is_empty());
        assert_eq!(b.text, authored_source);
        let binding=project::acting::binding(&latest.0,b).unwrap();
        assert_eq!(*binding.reading.as_ref().unwrap(),old_reading);
        let kept=binding.language_plan.as_ref().unwrap();
        assert_eq!(kept.profile.id,lang);
        assert_eq!(kept.sample_lang.as_ref().unwrap().effective,lang);
        if authored.is_some() {
            let mut expected = original_language;
            expected.sample_lang = kept.sample_lang.clone();
            assert_eq!(kept, &expected, "authoring fields must not change during Line retention");
        }
        // Reopening never trusts the earlier transient review, and doesn't upgrade
        // or rewrite the already verified retained plan.
        let prior = std::fs::read(&project_file).unwrap();
        let scope=Scope{expected_revision:latest.1,..scope};
        let fresh=line::fixture_review(&st,&editor,&scope,&bid,&profile,&retained_id,true,&recognized,words).unwrap();
        let rechecked=call(&app,post("line/recheck"),Body::from(check(&fresh,scope.expected_revision).to_string()),StatusCode::OK).await;
        let mut req=meta(scope.expected_revision);
        req["review"]=rechecked["id"].clone();
        req["language"]=json!(true); req["pronunciation"]=json!(true);
        let mut old = req.clone();
        old["request_id"] = json!(Uuid::new_v4().to_string());
        old["review"] = fresh["id"].clone();
        call(&app,post("line/plan"),Body::from(old.to_string()),StatusCode::CONFLICT).await;
        let plan=call(&app,post("line/plan"),Body::from(req.to_string()),StatusCode::OK).await;
        assert_eq!(plan["canAudition"],true);
        assert_eq!(plan["plan"]["snapshot"]["languagePlan"],json!(kept));
        assert_eq!(plan["plan"]["targets"][focus_key.as_str()],json!(1.0));
        assert_eq!(plan["plan"]["provenance"]["axis:focus"],"manual");
        assert!(plan["plan"]["losses"].as_array().unwrap().contains(&json!("focus:manual_review_required")));
        assert_eq!(std::fs::read(&project_file).unwrap(),prior);
        // Same-duration, same-size substitution in this TEMP fixture must
        // invalidate the whole reviewed recording, including phrase anchors.
        let record=latest.0.performance.as_ref().unwrap().samples.as_ref().unwrap().iter()
            .find(|s|s.id==retained_id).unwrap();
        let asset=storage::asset_path(&st.workspace.join(&pid),record).unwrap();
        let mut pcm=std::fs::read(&asset).unwrap();
        let last=pcm.len()-1;
        pcm[last]^=1;
        std::fs::write(asset,pcm).unwrap();
        req["request_id"]=json!(Uuid::new_v4().to_string());
        call(&app,post("line/plan"),Body::from(req.to_string()),StatusCode::UNPROCESSABLE_ENTITY).await;
        assert_eq!(std::fs::read(&project_file).unwrap(),prior);
    }
}

#[tokio::test]
async fn prosody_guessed_ids_and_frontend_flags_cannot_unlock_a_scoped_receipt() {
    let _isolated = crate::speech::director_review::prosody::PROSODY_TEST_LOCK.lock().await;
    use axum::{body::{Body,to_bytes},http::Request};
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let st = AppState::new(root.path());
    let project = project::from_text("Fixture", "Short synthetic line.", "Narrator");
    let pid = Uuid::new_v4().simple().to_string();
    let bid = project.chapters[0].blocks[0].id.clone();
    storage::save(&st.workspace,&pid,&project).unwrap();
    let app = configured(false).with_state(st.clone());
    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let build = |method, tail: &str| Request::builder().method(method)
        .uri(format!("/projects/{pid}/performance{tail}"))
        .header("Host","localhost:8797").header("Origin","http://localhost:8797")
        .header("Content-Type","application/json");
    let opened = app.clone().oneshot(build("GET","")
        .header("x-speech-window",&window).header("x-acting-editor",&editor)
        .body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(opened.status(),StatusCode::OK);
    let receipt: Value = serde_json::from_slice(&to_bytes(opened.into_body(),65536).await.unwrap()).unwrap();
    let nonce = receipt["nonce"].as_str().unwrap();
    let body = json!({"block":bid,"take":1,"comparison":"a".repeat(64),
        "expected_revision":receipt["revision"],"request_id":Uuid::new_v4().to_string()});
    let post = || build("POST","/prosody/check").header("x-speech-window",&window).header("x-acting-editor",&editor);
    let anonymous = app.clone().oneshot(build("POST","/prosody/check").body(Body::from(body.to_string())).unwrap()).await.unwrap();
    assert_eq!(anonymous.status(),StatusCode::FORBIDDEN);
    let foreign = app.clone().oneshot(post().header("x-acting-nonce",nonce).header("x-speech-agent","1")
        .body(Body::from(body.to_string())).unwrap()).await.unwrap();
    assert_eq!(foreign.status(),StatusCode::FORBIDDEN);
    let missing = app.clone().oneshot(post().header("x-acting-nonce",nonce)
        .body(Body::from(body.to_string())).unwrap()).await.unwrap();
    assert_eq!(missing.status(),StatusCode::CONFLICT);
    let json:Value = serde_json::from_slice(&to_bytes(missing.into_body(),4096).await.unwrap()).unwrap();
    assert_eq!(json,json!({"error":"acting_conflict"}));
    let mut spoof = body;
    spoof["revealed"] = json!(true);
    let invalid = app.oneshot(post().header("x-acting-nonce",nonce)
        .body(Body::from(spoof.to_string())).unwrap()).await.unwrap();
    assert_eq!(invalid.status(),StatusCode::BAD_REQUEST);
    assert!(!st.workspace.join(pid).join("director-review").exists());
}

#[tokio::test]
async fn prosody_http_checks_revealed_take_from_real_comparison_without_publishing_a_result() {
    routed_prosody_trajectory(false, false, false, false).await;
}

#[tokio::test]
async fn prosody_http_observes_the_exact_plain_director_candidate_before_adoption() {
    routed_prosody_trajectory(true, false, false, false).await;
}

#[tokio::test]
async fn prosody_http_accepts_listen_only_observation_but_not_adoption() {
    routed_prosody_trajectory(false, true, false, false).await;
}

#[tokio::test]
async fn prosody_http_preview_is_read_only_native_bound_to_exact_timing_and_current_audio() {
    routed_prosody_trajectory(true, false, true, false).await;
}

#[tokio::test]
async fn prosody_http_preview_preserves_native_decoded_director_flac_frames() {
    routed_prosody_trajectory(true, false, true, true).await;
}

async fn routed_prosody_trajectory(director: bool, listen_only: bool, compound_preview: bool, flac: bool) {
    let temp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(temp.path());
    st.workspace = temp.path().join("prosody-workspace");
    st.voices_dir = temp.path().join("no-voices");
    st.models_root = temp.path().join("no-models");
    st.acting_at_startup = crate::app::acting_settings::Activation {
        acting: true,
        line: false,
    };

    // Two paths on the real router: a saved synth with regular QC timings, or
    // an unadopted Director candidate whose observation producer checks exact
    // staged bytes before receiving synthetic local recognition timings.
    let pid = Uuid::new_v4().simple().to_string();
    let (source, lang, words) = if compound_preview {
        ("Да, в общем-то, что?", "ru", ["Да", "в", "общем"])
    } else if director {
        ("Мама мыла раму.", "ru", ["Мама", "мыла", "раму"])
    } else {
        ("A short line.", "en", ["a", "short", "line"])
    };
    let mut project = project::from_text("Prosody route fixture", source, "Narrator");
    project.settings.lang = lang.into();
    if director {
        project.settings.engine = "qwen3-tts".into();
    }
    project.settings.auto_stress = false;
    project.settings.normalize = false;
    project.chapters[0].blocks[0].match_previous = listen_only;
    let block = &project.chapters[0].blocks[0];
    let bid = block.id.clone();
    let p = api::paths(&st);
    let spoken = crate::speech::text::visible(
        &crate::speech::jobs::acting::author_projection(&p, &project, block, &block.text, lang)
            .unwrap()
            .engine,
    );
    let key = crate::speech::jobs::block_key(&p, &project, block).unwrap();
    let takes = st.workspace.join(&pid).join("takes");
    std::fs::create_dir_all(&takes).unwrap();
    let fixture_pcm = |hz: f32| -> Vec<f32> {
        (0..if compound_preview { 38400 } else { 24000 })
            .map(|i| {
                let ms = i / 24;
                if compound_preview && ((520..830).contains(&ms) || (1050..1350).contains(&ms)) {
                    0.
                } else {
                    // Dyadic PCM control: exactly representable as 16/24-bit
                    // integers and f32. Expected frames do not use our decoder.
                    (0.2 * (std::f32::consts::TAU * (hz * i as f32 / 24_000.)).sin()
                        * 32768.).round() / 32768.
                }
            })
            .collect()
    };
    let sample = |name: &str, hz: f32| {
        let wave = fixture_pcm(hz);
        if flac {
            crate::speech::jobs::write_flac(&wave, &takes.join(name)).unwrap();
        } else {
            crate::audio::wavio::write_mono_f32(&takes.join(name), &wave, 24_000).unwrap();
        }
    };
    let names = if flac { ["one.flac", "two.flac"] } else { ["one.wav", "two.wav"] };
    sample(names[0], 200.);
    sample(names[1], 240.);
    let synthetic_timing = if compound_preview {
        vec![("Да".into(),0.05,0.20),("в".into(),0.21,0.25),("общем".into(),0.25,0.50),
             ("то".into(),0.85,1.05),("что".into(),1.35,1.50)]
    } else { vec![
        (words[0].to_owned(), 0.05, 0.20),
        (words[1].to_owned(), 0.25, 0.45),
        (words[2].to_owned(), 0.52, 0.89),
    ] };
    let mut dubs = Vec::new();
    for (offset, name) in names.into_iter().enumerate() {
        let sha = crate::setup::sha256_file(&takes.join(name), &|| false)
            .unwrap()
            .unwrap();
        dubs.push(project::Take {
            n: (offset + 1) as u32,
            file: name.into(),
            source: (if director && offset == 1 { "director_candidate" } else { "synth" }).into(),
            duration: if compound_preview { 1.6 } else { 1. },
            bytes: std::fs::metadata(takes.join(name)).unwrap().len(),
            fit_stretch: 1.,
            native_speed: 1.,
            text: block.text.clone(),
            spoken: spoken.clone(),
            key: key.clone(),
            qc: (!director).then(|| crate::audio::qc::Check {
                text_checked: true,
                passed: true,
                heard: source.into(),
                timed: synthetic_timing.clone(),
                timing_proof: crate::audio::qc::timing_proof(&sha, lang, &synthetic_timing),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    let block = &mut project.chapters[0].blocks[0];
    block.active = Some(1);
    if !compound_preview {
        block.approved_take = Some(1);
        block.review = "approved".into();
    }
    block.takes = dubs;
    storage::save(&st.workspace, &pid, &project).unwrap();
    let snapshot = || storage::load_with_revision(&st.workspace, &pid).unwrap();
    let (saved, rev) = snapshot();
    let app = crate::build_router(st.clone());
    let window = Uuid::new_v4().to_string();
    let editor = Uuid::new_v4().to_string();
    let request = |method: &str, uri: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("Host", "localhost:8797")
            .header("Origin", "http://localhost:8797")
            .header("Content-Type", "application/json")
            .header("x-speech-window", &window)
            .header("x-acting-editor", &editor)
    };
    let lease = format!("/projects/{pid}/performance");
    let opened = call(&app, request("GET", &lease), Body::empty(), StatusCode::OK).await;
    let nonce = opened["nonce"].as_str().unwrap();
    let selected = if director { 2 } else { 1 };
    assert_eq!(opened["revision"], rev);

    let compare = format!("/projects/{pid}/blocks/{bid}/director-review/compare");
    let compare_pair = || async {
        let admitted = call(
            &app,
            request("POST", &compare),
            Body::from(json!({"candidate_take":2,"mode":"line"}).to_string()),
            StatusCode::OK,
        )
        .await;
        let job = admitted["job_id"].as_str().unwrap();
        let done = call(
            &app,
            request("GET", &format!("/jobs/{job}?wait=20")),
            Body::empty(),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            done["status"], "done",
            "comparison did not complete: {done}"
        );
        done["result"].clone()
    };
    let pair = compare_pair().await;
    assert_eq!(pair["prosody_ready"], true, "{pair}");
    assert_eq!(pair["reference_take"], 1);
    assert_eq!(pair["candidate_take"], 2);
    assert_eq!(pair["text_changed"], false);
    assert!(pair.get("checkedWords").is_none());

    let jobs_path = format!("/jobs?pid={pid}");
    let jobs = call(
        &app,
        request("GET", &jobs_path),
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let comparison = pair["comparison"].as_str().unwrap();
    if listen_only {
        assert_eq!(pair["can_accept"], false);
        let accept = format!("/projects/{pid}/blocks/{bid}/director-review/accept");
        let refused = call(
            &app,
            request("POST", &accept),
            Body::from(json!({
                "candidate_take":2, "approved_take":1, "mode":"line",
                "fingerprint":pair["fingerprint"], "comparison":comparison,
            }).to_string()),
            StatusCode::CONFLICT,
        ).await;
        assert_eq!(refused["error"], "director_review_changed");
        assert_eq!(snapshot(), (saved.clone(), rev));
    }
    let check_path = format!("{lease}/prosody/check");
    let post = |nonce: &str| request("POST", &check_path).header("x-acting-nonce", nonce);
    let payload = |revision: u64, comparison: &str| {
        Body::from(
            json!({
                "request_id":Uuid::new_v4().to_string(), "expected_revision":revision,
                "block":bid, "take":selected, "comparison":comparison,
            })
            .to_string(),
        )
    };

    let _isolated = crate::speech::director_review::prosody::PROSODY_TEST_LOCK
        .lock()
        .await;
    let cancelled_id = Uuid::new_v4().to_string();
    let cancel_path = format!("{lease}/prosody/cancel");
    let cancellation = || Body::from(json!({
        "request_id":Uuid::new_v4().to_string(), "expected_revision":rev,
        "target_request_id":cancelled_id,
    }).to_string());
    let unauthenticated = call(&app, request("POST", &cancel_path), cancellation(), StatusCode::FORBIDDEN).await;
    assert_eq!(unauthenticated["error"], "acting_forbidden");
    assert_eq!(call(&app, request("POST", &cancel_path).header("x-acting-nonce",nonce), cancellation(), StatusCode::OK).await, json!({}));
    let early = Body::from(json!({
        "request_id":cancelled_id, "expected_revision":rev,
        "block":bid, "take":selected, "comparison":comparison,
    }).to_string());
    assert_eq!(call(&app,post(nonce),early,StatusCode::CONFLICT).await["error"],"acting_conflict");

    let unscoped = call(
        &app,
        request("POST", &check_path),
        payload(rev, comparison),
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(unscoped["error"], "acting_forbidden");
    if director {
        let no_timing = call(&app, post(nonce), payload(rev, comparison), StatusCode::OK).await;
        assert_eq!(no_timing["status"], "unavailable", "{no_timing}");
        assert_eq!(no_timing["reason"], "freshTimingRequired");

        let wav = takes.join(names[1]);
        let digest = crate::setup::sha256_file(&wav, &|| false).unwrap().unwrap();
        let admitted_timing = std::cell::Cell::new(false);
        crate::speech::jobs::observe_with(&p, &pid, &bid, selected, names[1], &key, &digest, |staged, actual_lang| {
            assert_eq!(actual_lang, lang);
            assert_ne!(staged, wav.as_path());
            assert_eq!(std::fs::read(staged).unwrap(), std::fs::read(&wav).unwrap());
            admitted_timing.set(true);
            Some(synthetic_timing.clone())
        });
        assert!(admitted_timing.get(), "Director producer must reach recognition on the staged file");
    }
    let response = app
        .clone()
        .oneshot(post(nonce).body(payload(rev, comparison)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let observation: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        observation["snapshot"],
        json!({"projectId":pid,"blockId":bid,"take":selected,"revision":rev})
    );
    assert_eq!(observation["status"], "ready", "{observation}");
    assert_eq!(observation["checkedWords"], if compound_preview { 5 } else { 3 });
    assert_eq!(observation["acoustic"]["time_basis"], "kept_pcm");
    assert_eq!(observation["acoustic"]["sample_rate"], 16_000);
    assert!(!observation.to_string().contains(source));
    for file in names {
        assert!(!observation.to_string().contains(file));
    }
    assert!(observation.get("job_id").is_none());

    if compound_preview {
        let path = format!("{lease}/prosody/preview");
        let seam = &observation["compound"]["seams"][0];
        assert_eq!(seam["status"], "quietBreak", "{observation}");
        let descriptor = &seam["preview"];
        let key = descriptor["key"].as_str().expect("exact gap offers preview");
        assert_eq!(key.len(), 64);
        let preview_post = || request("POST", &path).header("x-acting-nonce",nonce);
        let preview_body = |id: Uuid, proof: &str, side: Option<&str>| {
            let mut payload = json!({
                "request_id":id.to_string(),"expected_revision":rev,"block":bid,"take":selected,
                "comparison":comparison,"seam_after":seam["after"],"preview_key":proof
            });
            if let Some(side) = side {
                payload["side"] = json!(side);
            }
            Body::from(payload.to_string())
        };
        for side in [None, Some("other")] {
            call(&app, preview_post(), preview_body(Uuid::new_v4(), key, side), StatusCode::BAD_REQUEST).await;
        }
        for side in ["original", "shortened"] {
            call(&app, request("POST",&path), preview_body(Uuid::new_v4(), key, Some(side)), StatusCode::FORBIDDEN).await;
            let wrong = "0".repeat(64);
            call(&app, preview_post(), preview_body(Uuid::new_v4(), &wrong, Some(side)), StatusCode::CONFLICT).await;
            let cancelled = Uuid::new_v4();
            call(&app, request("POST",&cancel_path).header("x-acting-nonce",nonce),
                Body::from(json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,
                    "target_request_id":cancelled.to_string()}).to_string()),StatusCode::OK).await;
            call(&app, preview_post(), preview_body(cancelled, key, Some(side)), StatusCode::CONFLICT).await;
        }

        let selected_path = takes.join(names[1]);
        let before = std::fs::read(&selected_path).unwrap();
        let mtime = std::fs::metadata(&selected_path).unwrap().modified().unwrap();
        let listen = |id, side| {
            let rq = app.clone();
            let req = preview_post().body(preview_body(id, key, Some(side))).unwrap();
            async move {
                let response = rq.oneshot(req).await.unwrap();
                assert_eq!(response.status(),StatusCode::OK);
                assert_eq!(response.headers()["cache-control"],"no-store");
                assert_eq!(response.headers()["content-type"],"audio/wav");
                let wav = to_bytes(response.into_body(),8*1024*1024).await.unwrap();
                let mut preview = hound::WavReader::new(std::io::Cursor::new(wav)).unwrap();
                assert_eq!(preview.spec().sample_rate, 24_000);
                assert_eq!(preview.spec().channels, 1);
                preview.samples::<f32>().map(Result::unwrap).collect::<Vec<_>>()
            }
        };
        let original_id = Uuid::new_v4();
        let original = listen(original_id, "original").await;
        assert_eq!(original, fixture_pcm(240.)); // Entire authenticated, untouched native PCM.
        assert_eq!(std::fs::read(&selected_path).unwrap(), before);

        // Change only the file under the same name after the user got the
        // original, keeping the revision, exact size (WAV) and modification
        // time. The old pair must yield neither side, even with a reused ID.
        sample(names[1],265.);
        std::fs::OpenOptions::new().write(true).open(&selected_path).unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(mtime)).unwrap();
        let after = std::fs::metadata(&selected_path).unwrap();
        assert_eq!(after.modified().unwrap(), mtime);
        if !flac {
            assert_eq!(after.len(), before.len() as u64);
        }
        assert_ne!(std::fs::read(&selected_path).unwrap(), before);
        assert_eq!(snapshot(), (saved.clone(), rev));
        call(&app, preview_post(), preview_body(original_id, key, Some("original")), StatusCode::CONFLICT).await;
        call(&app, preview_post(), preview_body(Uuid::new_v4(), key, Some("shortened")), StatusCode::CONFLICT).await;
        std::fs::write(&selected_path, &before).unwrap();

        let shortened = listen(Uuid::new_v4(), "shortened").await;
        let frame = |name: &str| (descriptor[name].as_f64().unwrap() * 24.).round() as usize;
        let cut = frame("fromMs")..frame("toMs");
        assert!(cut.start >= 520*24 && cut.end <= 830*24 && !cut.is_empty());
        assert_eq!(&shortened[..cut.start], &original[..cut.start]);
        assert_eq!(&shortened[cut.start..], &original[cut.end..]); // Includes the entire comma pause.
        assert_eq!(std::fs::read(&selected_path).unwrap(), before);
    } else {
        assert!(observation["compound"]["seams"].as_array().is_none_or(|s| s.iter().all(|row| row.get("preview").is_none())));
    }

    let after = call(
        &app,
        request("GET", &jobs_path),
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        after["jobs"], jobs["jobs"],
        "prosody must not publish a job"
    );
    assert!(!after.to_string().contains("checkedWords"));
    assert_eq!(
        snapshot(),
        (saved.clone(), rev),
        "the check never edits the project"
    );

    // Replacing the other side invalidates the pair even though the observed
    // take and revision are intact. Fixed-width WAV also keeps the byte count;
    // FLAC's lossless compression does not promise equal sizes for two tones.
    let other = names[if director { 0 } else { 1 }];
    let original_other = std::fs::read(takes.join(other)).unwrap();
    sample(other, 260.);
    let replaced_other = std::fs::read(takes.join(other)).unwrap();
    assert_ne!(replaced_other, original_other);
    if !flac {
        assert_eq!(replaced_other.len(), original_other.len());
    }
    assert_eq!(
        call(&app, post(nonce), payload(rev, comparison), StatusCode::CONFLICT).await["error"],
        "acting_conflict"
    );
    assert_eq!(snapshot(), (saved.clone(), rev));
    std::fs::write(takes.join(other), original_other).unwrap();

    let mut edited = saved;
    edited.name = "Fixture edited after comparison".into();
    storage::save(&st.workspace, &pid, &edited).unwrap();
    let newer = snapshot().1;
    assert!(newer > rev);
    for stale in [rev, newer] {
        assert_eq!(
            call(&app, post(nonce), payload(stale, comparison), StatusCode::CONFLICT).await["error"],
            "acting_conflict"
        );
    }
    if director {
        // A brand-new authorized comparison does not refresh the old
        // recognition receipt, even though both WAV files are unchanged.
        let refreshed = call(&app, request("GET", &lease), Body::empty(), StatusCode::OK).await;
        assert_eq!(refreshed["revision"], newer);
        let pair = compare_pair().await;
        assert_eq!(pair["prosody_ready"], true, "{pair}");
        let result = call(
            &app,
            post(refreshed["nonce"].as_str().unwrap()),
            payload(newer, pair["comparison"].as_str().unwrap()),
            StatusCode::OK,
        ).await;
        assert_eq!(result["status"], "unavailable", "{result}");
        assert_eq!(result["reason"], "freshTimingRequired");
        assert_eq!(snapshot(), (edited, newer));
    }
}

#[tokio::test]
async fn retained_line_replay_requires_current_review_ticket_and_frozen_recording() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = AppState::new(tmp.path());
    st.models_root = tmp.path().join("no-models");
    st.voices_dir = tmp.path().join("voices");
    std::fs::create_dir_all(&st.voices_dir).unwrap();
    let global = crate::text::pron_dict::global_path(&st.repo_root);
    assert!(global.starts_with(tmp.path()));
    std::fs::create_dir_all(global.parent().unwrap()).unwrap();
    let dictionary =
        br#"{"version":1,"entries":[{"id":"fixture","find":"unrelated","say":"one"}]}"#;
    let changed_dictionary =
        br#"{"version":1,"entries":[{"id":"fixture","find":"unrelated","say":"two"}]}"#;
    std::fs::write(&global, dictionary).unwrap();
    let text = "Мама мыла раму.";
    let pcm: Vec<_> = (0..24_000).map(|i| (i as f32 * 0.1).sin() * 0.2).collect();
    let voice = st.voices_dir.join("Fixture.wav");
    crate::audio::wavio::write_mono_f32(&voice, &pcm, 24_000).unwrap();
    crate::voices::write_transcript(&st.voices_dir, "Fixture", text).unwrap();
    let mut recorded = pcm;
    // A renderable line plan requires a real, verified quiet target. Keep
    // that in the first word gap and leave the second ASR gap loud.
    recorded[5_280..9_120].fill(0.);
    let wav = crate::audio::wavio::encode_wav(&recorded, 24_000, 1);
    let mut project = project::from_text("Line replay", text, "A");
    project.settings.engine = "qwen3-tts".into();
    project.settings.lang = "ru".into();
    project.settings.voice = Some("Fixture".into());
    project.settings.auto_stress = false;
    project.dictionary.push(crate::text::pron_dict::Entry {
        id: "local-fixture".into(),
        find: "different".into(),
        say: "first".into(),
        ..Default::default()
    });
    let bid = project.blocks().next().unwrap().id.clone();
    let pid = Uuid::new_v4().simple().to_string();
    storage::save(&st.workspace, &pid, &project).unwrap();

    let capture = Capture::new();
    let rt = Arc::new(Runtime {
        sessions: Sessions::new(capture.clone(), true),
        capture,
    });
    let app = configured_runtime(rt.clone()).with_state(st.clone());
    let base = format!("/projects/{pid}/performance");
    let window = Uuid::new_v4().to_string();
    let editor_id = Uuid::new_v4().to_string();
    let req = |method, uri: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "localhost:8797")
            .header("origin", "http://localhost:8797")
            .header("x-speech-window", &window)
            .header("x-acting-editor", &editor_id)
    };
    let open = call(&app, req("GET", &base), Body::empty(), StatusCode::OK).await;
    let editor = rt
        .sessions
        .get(req("GET", &base).headers_ref().unwrap(), &pid, true)
        .unwrap();
    let post = |op: &str| {
        req("POST", &format!("{base}/{op}"))
            .header("content-type", "application/json")
            .header("x-acting-nonce", open["nonce"].as_str().unwrap())
    };
    let send =
        |op, body: &Value, status| call(&app, post(op), Body::from(body.to_string()), status);
    let scope = Scope {
        pid: pid.clone(),
        owner: editor.nonce,
        expected_revision: open["revision"].as_u64().unwrap(),
    };
    let meta =
        |rev| json!({"request_id":Uuid::new_v4().to_string(),"expected_revision":rev,"block":bid});
    let mut reading = meta(scope.expected_revision);
    reading["profile"] = json!("ru@1");
    let reading = send("line/reading", &reading, StatusCode::OK).await;
    let intent = Intent {
        purpose: Purpose::Line,
        sample_lang: "ru".into(),
        reading: Some(serde_json::from_value(reading["reading"]["reading"].clone()).unwrap()),
        storage: Storage::Project,
        consent: true,
    };
    let staged = editor.capture.import(scope.clone(), intent, &wav).unwrap();
    let sample = editor
        .capture
        .confirm(
            &scope,
            &staged.asset_id,
            [0, 24_000],
            true,
            |sample, wav, _| {
                *editor.draft.lock().unwrap() = Some(Draft {
                    target: Some(bid.clone()),
                    revision: scope.expected_revision,
                    sample: sample.clone(),
                    wav: wav.to_vec(),
                    signal: None,
                    style: None,
                });
                Ok(sample.clone())
            },
        )
        .unwrap();
    let timings = vec![
        ("Мама".into(), 0.05, 0.2),
        ("мыла".into(), 0.4, 0.55),
        ("раму".into(), 0.63, 0.9),
    ];
    let raw = line::fixture_review(
        &st,
        &editor,
        &scope,
        &bid,
        "ru@1",
        &sample.id,
        false,
        text,
        timings.clone(),
    )
    .unwrap();
    let confirmation = |revision, review: &Value| {
        let mut body = meta(revision);
        body["review"] = review["id"].clone();
        body["language"] = json!(true);
        body["pronunciation"] = json!(true);
        body
    };
    let mut retain = confirmation(scope.expected_revision, &raw);
    retain["confirmed"] = json!(true);
    let retained = send("line/retain", &retain, StatusCode::OK).await;
    let rev = retained["revision"].as_u64().unwrap();
    let scope = Scope {
        expected_revision: rev,
        ..scope
    };
    let frozen = line::fixture_review(
        &st, &editor, &scope, &bid, "ru@1", &sample.id, true, text, timings,
    )
    .unwrap();
    let check = |review: &Value, anchors| {
        let mut body = meta(rev);
        body["review"] = review["id"].clone();
        body["transcript"] = review["transcript"].clone();
        body["timings"] = json!(
            review["timings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| json!({"id":t["id"],"from":t["from"],"to":t["to"]}))
                .collect::<Vec<_>>()
        );
        body["anchors"] = anchors;
        body
    };
    let pause = |view: &Value, word: usize, frame| json!([{"kind":"pause","selection":view["timings"][word]["expected"],"audioFrame":frame}]);
    let checked = check(&frozen, pause(&frozen, 0, 7_200));
    let review = send("line/recheck", &checked, StatusCode::OK).await;
    assert_eq!(send("line/recheck", &checked, StatusCode::OK).await, review);
    let initial = confirmation(rev, &review);
    assert_eq!(
        send("line/plan", &initial, StatusCode::OK).await["canAudition"],
        true
    );
    let current = confirmation(rev, &review);
    let current_plan = send("line/plan", &current, StatusCode::OK).await;
    assert_eq!(
        send("line/plan", &current, StatusCode::OK).await,
        current_plan
    );
    send("line/plan", &initial, StatusCode::CONFLICT).await;

    let saved = storage::load_with_revision(&st.workspace, &pid).unwrap();
    let original_voice = std::fs::read(&voice).unwrap();
    let mut changed_voice = original_voice.clone();
    *changed_voice.last_mut().unwrap() ^= 1;
    let local = storage::dictionary_file(&st.workspace.join(&pid));
    let original_local = std::fs::read_to_string(&local).unwrap();
    let changed_local = original_local.replace("\"say\":\"first\"", "\"say\":\"other\"");
    assert_ne!(original_local, changed_local);
    let replace_exact_stamp = |path: &std::path::Path, bytes: &[u8]| {
        let before = std::fs::metadata(path).unwrap();
        assert_eq!(bytes.len() as u64, before.len());
        let stamp = before.modified().unwrap();
        std::fs::write(path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let after = std::fs::metadata(path).unwrap();
        assert_eq!(
            (after.len(), after.modified().unwrap()),
            (before.len(), stamp)
        );
    };
    for (path, original, changed) in [
        (&voice, original_voice.as_slice(), changed_voice.as_slice()),
        (
            &global,
            dictionary.as_slice(),
            changed_dictionary.as_slice(),
        ),
        (&local, original_local.as_bytes(), changed_local.as_bytes()),
    ] {
        replace_exact_stamp(path, changed);
        assert_eq!(
            storage::load_with_revision(&st.workspace, &pid).unwrap().1,
            rev
        );
        // The author recording and review remain current; only the synthesis
        // receipt depends on the library voice and each raw dictionary file.
        assert_eq!(send("line/recheck", &checked, StatusCode::OK).await, review);
        send("line/plan", &current, StatusCode::CONFLICT).await;
        replace_exact_stamp(path, original);
        if path == &local {
            // If another test evicted the shared storage cache, it may now
            // contain the temporary sidecar. Refresh the ordinary cache;
            // the replay witness itself only cares about bytes.
            let stamp = std::fs::metadata(path).unwrap().modified().unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(stamp + std::time::Duration::from_secs(2))
                .unwrap();
        }
        assert_eq!(
            send("line/plan", &current, StatusCode::OK).await,
            current_plan
        );
    }

    let record = &saved
        .0
        .performance
        .as_ref()
        .unwrap()
        .samples
        .as_ref()
        .unwrap()[0];
    let asset = storage::asset_path(&st.workspace.join(&pid), record).unwrap();
    let original = std::fs::read(&asset).unwrap();
    let mut changed = original.clone();
    *changed.last_mut().unwrap() ^= 1;
    std::fs::write(&asset, changed).unwrap();
    send("line/plan", &current, StatusCode::CONFLICT).await;
    send("line/recheck", &checked, StatusCode::UNPROCESSABLE_ENTITY).await;
    std::fs::write(&asset, &original).unwrap();
    assert_eq!(
        send("line/plan", &current, StatusCode::OK).await,
        current_plan
    );

    // The next ASR gap is still loud; only the first gap verifies.
    let rejected = check(&review, pause(&review, 1, 14_160));
    assert_eq!(
        send("line/recheck", &rejected, StatusCode::UNPROCESSABLE_ENTITY).await["error"],
        "source_pause_unverified"
    );
    send("line/recheck", &checked, StatusCode::CONFLICT).await;
    send("line/plan", &current, StatusCode::CONFLICT).await;
    send(
        "line/plan",
        &confirmation(rev, &review),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let mut clip = meta(rev);
    clip["review"] = review["id"].clone();
    clip["from"] = json!(1_200);
    clip["to"] = json!(13_200);
    let audio = app
        .clone()
        .oneshot(
            post("line/listen")
                .body(Body::from(clip.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(audio.status(), StatusCode::OK);
    let bytes = to_bytes(audio.into_body(), 64 * 1024).await.unwrap();
    assert_eq!(
        hound::WavReader::new(std::io::Cursor::new(bytes))
            .unwrap()
            .duration(),
        12_000
    );
    clip["to"] = json!(24_001);
    send("line/listen", &clip, StatusCode::BAD_REQUEST).await;

    let again = check(&review, pause(&review, 0, 7_200));
    let recovered = send("line/recheck", &again, StatusCode::OK).await;
    assert_ne!(recovered["id"], review["id"]);
    let new_plan = confirmation(rev, &recovered);
    assert_eq!(
        send("line/plan", &new_plan, StatusCode::OK).await["canAudition"],
        true
    );
    send("line/plan", &current, StatusCode::CONFLICT).await;
    assert_eq!(
        storage::load_with_revision(&st.workspace, &pid).unwrap(),
        saved
    );
    assert_eq!(std::fs::read(&asset).unwrap(), original);
    storage::edit(&st.workspace, &pid, |p| p.name = "A newer snapshot".into()).unwrap();
    send("line/plan", &new_plan, StatusCode::CONFLICT).await;
    send("line/recheck", &again, StatusCode::CONFLICT).await;
    assert!(st.jobs.list(None).await.is_empty());
}
