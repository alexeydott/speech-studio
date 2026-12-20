use super::super::tests::{json_response, test_audio, Fixture};
use super::*;

#[tokio::test]
async fn mandarin_offer_uses_prepared_text_and_the_same_selection_errors_as_the_editor() {
    let f = Fixture::make();
    let mut project = f.project();
    let (block, take) = find(&project, &f.scope, f.snapshot).unwrap();
    let mut id = identity(&f.paths, &project, block, take).unwrap();
    id.method = Method::DramaPinyin;
    id.language = "zh".into();
    id.engine = engines::models::DRAMA_TTS.into();
    project.block_mut(&f.scope.bid).unwrap().text = " 银行。 ".into();
    let offer = |project: &SpeechProject, reading: &str| {
        let block = project.blocks().next().unwrap();
        let choice = Selection::Mandarin(mandarin::Selection {
            start: 2, end: 3, literal: "行".into(), pinyin: reading.into(),
        });
        validate_offer(&f.paths, project, block, &id, &choice)
    };
    assert!(offer(&project, "hang2").is_ok());
    assert_eq!(private_error(offer(&project, "bogus0").unwrap_err()).1, "mandarin_pinyin_selection");
    project.dictionary.push(crate::text::pron_dict::Entry {
        id: "rewrite".into(), find: "银行".into(), say: "商店".into(), ..Default::default()
    });
    assert_eq!(offer(&project, "hang2").unwrap_err().1, "mandarin_pinyin_selection");
}

async fn terminal(queue: &jobs::JobQueue, id: &str) -> Value {
    let mut sub = queue.subscribe(id).await.unwrap();
    tokio::time::timeout(Duration::from_secs(6), async {
        if sub.terminal {
            return sub.first.unwrap();
        }
        while let Ok(ev) = sub.rx.recv().await {
            if matches!(ev["type"].as_str(), Some("done" | "cancelled" | "error")) {
                return ev;
            }
        }
        panic!("private trial did not reach its terminal event");
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn one_author_grant_controls_the_exact_pair_over_streamable_http_mcp() {
    const CHILD: &str = "SPEECH_TEST_AUTHORIZED_STRESS_MCP_HTTP";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "speech::stress_audition::agent::tests::one_author_grant_controls_the_exact_pair_over_streamable_http_mcp", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let f = Fixture::make();
    let app = crate::app::build_router(f.state.clone());
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let base = format!("http://{address}");
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let rest = |suffix: &str, body: Value| {
        client
            .post(format!(
                "{base}/projects/{}/blocks/{}/stress-audition/{suffix}",
                f.scope.pid, f.scope.bid
            ))
            .header("x-speech-window", f.scope.window.to_string())
            .json(&body)
            .send()
    };
    let rpc = |method: &str, params: Value| {
        client
            .post(format!("{base}/mcp"))
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
    };
    let call = |name: &str, arguments: Value| {
        rpc("tools/call", json!({"name":name,"arguments":arguments}))
    };
    let handshake: Value = rpc("initialize", json!({"protocolVersion":"2025-03-26","clientInfo":{"name":"native stress MCP test","version":"1"},"capabilities":{}})).await.unwrap().json().await.unwrap();
    assert!(handshake["result"]["protocolVersion"].is_string());
    let catalog: Value = rpc("tools/list", json!({}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<_> = catalog["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .filter(|name| name.starts_with("block_stress_agent_"))
        .collect();
    assert_eq!(
        names,
        [
            "block_stress_agent_preview",
            "block_stress_agent_render",
            "block_stress_agent_jev",
            "block_stress_agent_status"
        ]
    );
    let before = f.project();
    let original = std::fs::read(&f.source).unwrap();
    let (steps_tx, mut steps) = tokio::sync::mpsc::channel(16);
    let _visible_assistant = crate::app::agent::follow_agent_steps(steps_tx);
    let guide: Value = call("studio_guide", json!({"topic":"stress-audition"}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(guide["result"]["isError"], false);
    assert_eq!(steps.try_recv().unwrap()["type"], "tool");
    assert_eq!(steps.try_recv().unwrap()["type"], "tool_done");
    let new_preview = || async {
        let preview: Value = rest("preview", f.select(1))
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let gui = preview["token"].as_str().unwrap().to_owned();
        let proposed: Value = call(
            "block_stress_agent_preview",
            json!({"pid":f.scope.pid,"bid":f.scope.bid,
            "revision":f.snapshot.revision,"take":1,"selection":f.select(1)["selection"]}),
        )
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
        let proposed = &proposed["result"]["structuredContent"];
        assert_eq!(proposed["status"], "awaiting_author");
        assert!(proposed.get("wire").is_none() && proposed.get("current_preparation").is_none());
        let request = proposed["request_id"].as_str().unwrap();
        assert_ne!(request, gui);
        let args = json!({"pid":f.scope.pid,"bid":f.scope.bid,"revision":f.snapshot.revision,"take":1,"request_id":request});
        let denied: Value = call("block_stress_agent_render", args.clone())
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(denied["result"]["isError"], true);
        let still_pending: Value = call("block_stress_agent_status", args.clone())
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            still_pending["result"]["structuredContent"]["status"],
            "awaiting_author"
        );
        assert!(!still_pending.to_string().contains(request));
        let pending: Value = rest("agent/pending", json!({"token":gui}))
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!pending.to_string().contains(request));
        let item = &pending["requests"][0];
        assert_eq!(item["display_code"], proposed["display_code"]);
        let approved: Value = rest(
            "agent/allow",
            json!({"token":gui,"public_id":item["public_id"]}),
        )
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
        assert_eq!(approved, json!({"approved":true}));
        (gui, args)
    };
    let (gui, args) = new_preview().await;
    let good = call("block_stress_agent_preview", args.clone())
        .await
        .unwrap();
    assert_eq!(good.headers()[header::CACHE_CONTROL], "no-store");
    let good: Value = good.json().await.unwrap();
    assert_eq!(good["result"]["isError"], false);
    let preview = &good["result"]["structuredContent"];
    assert_eq!(preview["wire"], "Скажи слово замок, а потом слово замо́к.");
    assert_eq!(preview["selection"]["vowel"], 1);
    assert_eq!(preview["seed"], 89);
    assert!(!good.to_string().contains(&gui));
    assert!(!good
        .to_string()
        .contains(args["request_id"].as_str().unwrap()));
    let batched: Value = call(
        "studio_batch",
        json!({"calls":[{"name":"block_stress_agent_preview","arguments":args}]}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        batched["result"]["structuredContent"]["calls"][0]["result"]["wire"],
        preview["wire"]
    );
    assert!(matches!(
        steps.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    for (key, value) in [
        ("pid", json!(Uuid::new_v4().simple().to_string())),
        ("bid", json!("other")),
        ("revision", json!(f.snapshot.revision + 1)),
        ("take", json!(2)),
        ("request_id", json!(gui)),
    ] {
        let mut wrong = args.clone();
        wrong[key] = value;
        let failed: Value = call("block_stress_agent_status", wrong)
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            failed["result"]["isError"], true,
            "accepted mismatched {key}"
        );
    }
    let mut raw = args.clone();
    raw.as_object_mut().unwrap().remove("pid");
    raw.as_object_mut().unwrap().remove("bid");
    raw["operation"] = json!("preview");
    assert_eq!(
        rest("agent", raw).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let failed: Value = call("block_stress_agent_adopt", args.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(failed["error"].is_object());

    // Exercise the real queued MCP render and cancel it before any local model could start.
    let (started_tx, started) = tokio::sync::oneshot::channel();
    let (release_tx, release) = tokio::sync::oneshot::channel();
    let (_, blocker) = f
        .state
        .jobs
        .enqueue_awaitable(
            jobs::JobMeta::new(jobs::JobKind::Synth, Some("hold-render")),
            Box::new(move |_| {
                started_tx.send(()).unwrap();
                release.blocking_recv().map_err(|e| e.to_string())?;
                Ok(json!({}))
            }),
        )
        .await
        .unwrap();
    started.await.unwrap();
    let job: Value = call("block_stress_agent_render", args.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = job["result"]["structuredContent"]["job_id"]
        .as_str()
        .unwrap();
    assert!(!job.to_string().contains(&gui));
    let repeated: Value = call("block_stress_agent_render", args.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(repeated["result"]["isError"], true);
    assert!(rest("agent/revoke", json!({"token":gui}))
        .await
        .unwrap()
        .status()
        .is_success());
    assert_eq!(terminal(&f.state.jobs, id).await["type"], "cancelled");
    release_tx.send(()).unwrap();
    blocker.await.unwrap().unwrap();
    let denied: Value = call("block_stress_agent_status", args)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(denied["result"]["isError"], true);

    // A synthetic CPU renderer and reviewer exercise the actual private result routes, not a model quality claim.
    let (gui, args) = new_preview().await;
    let private: AgentQuery = serde_json::from_value(json!({"request_id":args["request_id"],"revision":f.snapshot.revision,"take":1,"operation":"render"})).unwrap();
    let lease = resolve(
        &f.state,
        &(f.scope.pid.clone(), f.scope.bid.clone()),
        &private,
    )
    .unwrap();
    let token = token(&gui).unwrap();
    let lock = reserve(f.scope.clone(), token, Some(&lease)).unwrap();
    render_reserved(&f.paths, lock, Some(&lease), test_audio).unwrap();
    let owner: Value = rest("agent/owner-state", json!({"token":gui}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(owner["ready"], true);
    let missing: Value = call("block_stress_agent_jev", args.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        missing["result"]["structuredContent"]["status"],
        "unavailable"
    );
    let simulated =
        jev::enqueue_agent_fixture(&f.state, f.paths.clone(), f.scope.clone(), token, lease)
            .await
            .unwrap();
    let simulated = json_response(simulated).await;
    let ev = terminal(&f.state.jobs, simulated["job_id"].as_str().unwrap()).await;
    assert_eq!(ev["result"], json!({"ready":true}));
    let status: Value = call("block_stress_agent_status", args.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let result = &status["result"]["structuredContent"];
    assert_eq!(result["trial"], "ready");
    assert_eq!(result["jev"]["report"]["original"]["stress"], "different");
    assert_eq!(result["jev"]["report"]["candidate"]["stress"], "matches");
    assert!(!status.to_string().contains(&gui));
    assert!(!status.to_string().contains(".flac"));
    let mut altered = f.project();
    altered.name = "new revision".into();
    storage::save(&f.paths.workspace, &f.scope.pid, &altered).unwrap();
    let denied: Value = call("block_stress_agent_status", args)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(denied["result"]["isError"], true);
    assert_eq!(
        f.project().blocks().next().unwrap().active,
        before.blocks().next().unwrap().active
    );
    assert_eq!(std::fs::read(&f.source).unwrap(), original);
    assert!(!f.source.with_file_name("line-2.flac").exists());

    let (_, fresh_revision) =
        storage::load_with_revision(&f.paths.workspace, &f.scope.pid).unwrap();
    let mut selection = f.select(1);
    selection["snapshot"]["revision"] = json!(fresh_revision);
    let fresh: Value = rest("preview", selection.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gui = fresh["token"].as_str().unwrap();
    let proposal = json!({"pid":f.scope.pid,"bid":f.scope.bid,"revision":fresh_revision,
        "take":1,"selection":selection["selection"]});
    let propose = || call("block_stress_agent_preview", proposal.clone());
    let status = |request: &str| {
        call(
            "block_stress_agent_status",
            json!({"pid":f.scope.pid,"bid":f.scope.bid,
            "revision":fresh_revision,"take":1,"request_id":request}),
        )
    };
    let offer = |reply: Value| {
        reply["result"]["structuredContent"]["request_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let revoked = offer(propose().await.unwrap().json().await.unwrap());
    let waiting: Value = rest("agent/pending", json!({"token":gui}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let public = waiting["requests"][0]["public_id"].as_str().unwrap();
    let exact = json!({"token":gui,"public_id":public});
    // A revoke may arrive before the allow worker starts. The later allow must not resurrect it.
    assert!(rest("agent/revoke", exact.clone())
        .await
        .unwrap()
        .status()
        .is_success());
    assert_eq!(
        rest("agent/allow", exact).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let pending_id = offer(propose().await.unwrap().json().await.unwrap());
    let expired_id = offer(propose().await.unwrap().json().await.unwrap());
    for entry in pending().unwrap().iter_mut() {
        if entry.request.to_string() == expired_id {
            entry.until = Instant::now();
        }
    }
    let project_file = crate::platform::workspace::project_file(&f.paths.workspace, &f.scope.pid);
    let previous = std::fs::read(&project_file).unwrap();
    std::fs::write(&project_file, b"{ private malformed synthetic project }").unwrap();
    let forbidden = t!("stress-audition-window");
    let failed = t!("stress-audition-failed");
    let wrong = Uuid::new_v4().to_string();
    for (request, expected) in [
        (&wrong, &forbidden),
        (&expired_id, &forbidden),
        (&revoked, &forbidden),
        (&pending_id, &failed),
    ] {
        let value: Value = status(request).await.unwrap().json().await.unwrap();
        assert_eq!(value["result"]["isError"], true);
        let response = value.to_string();
        assert!(response.contains(expected.as_str()), "{response}");
        assert!(!response.contains("project.json") && !response.contains("private malformed"));
        assert!(!response.contains(&f.scope.pid));
    }
    let refused: Value = propose().await.unwrap().json().await.unwrap();
    assert_eq!(refused["result"]["isError"], true);
    assert!(!refused.to_string().contains("project.json"));
    assert!(refused.to_string().contains(&failed));
    let words: Value = call(
        "block_stress_words",
        json!({"pid":f.scope.pid,"bid":f.scope.bid}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(words["result"]["isError"], true);
    assert!(!words.to_string().contains("project.json"));
    assert!(words.to_string().contains(&failed));
    // The ordinary words tool is intentionally visible in the Assistant stream,
    // but it must never publish an internal error from the project or voice library.
    assert!(!steps
        .try_recv()
        .unwrap()
        .to_string()
        .contains("project.json"));
    assert!(!steps
        .try_recv()
        .unwrap()
        .to_string()
        .contains("project.json"));
    // The author still gets the normal editor-side diagnostic for their own preview.
    let editor: Value = rest("agent/pending", json!({"token":gui}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(editor["detail"].as_str().unwrap().contains("project.json"));
    std::fs::write(project_file, previous).unwrap();
    let voice_error = private_error(Error::detail(
        "private voice card C:/test/voices/example.json".into(),
    ));
    assert_eq!(voice_error.2, failed);
    assert!(matches!(
        steps.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    server.abort();
}
