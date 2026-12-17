use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use tower::ServiceExt;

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
        let off = routes()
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
    assert!(after
        .performance
        .as_ref()
        .is_none_or(|v| v.bindings.as_ref().is_none_or(Vec::is_empty)));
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
    let editor = Arc::new(Editor::new(Capture::new()));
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
        let off = routes().with_state(st.clone());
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
