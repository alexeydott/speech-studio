use super::*;
use axum::{
    body::{to_bytes, Body as HttpBody},
    http::Request as HttpRequest,
};
use std::{
    fs,
    io::Cursor,
    sync::atomic::{AtomicUsize, Ordering},
};
use tower::ServiceExt;

const FIXED_BYTES: &[u8] = b"abc";
const FIXED: Asset = Asset {
    size: 3,
    sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    id: "ipa-stress-ru",
    name: "stress-ru",
    relative: stress_ru::MODELS_REL,
    source: "fixture",
    url: "https://example.invalid/never-network",
    license: stress_ru::LICENSE,
    license_url: "https://example.invalid/notice",
    shared_component: None,
};
#[cfg(windows)]
const HOMO_FIXTURE: Asset = Asset {
    id: "ipa-ruaccent-homographs",
    relative: RUACCENT_HOMO.relative,
    shared_component: Some("ruaccent"),
    ..FIXED
};
#[cfg(windows)]
const YO_FIXTURE: Asset = Asset {
    id: "ipa-ruaccent-yo-homographs",
    relative: RUACCENT_YO.relative,
    shared_component: Some("ruaccent"),
    ..FIXED
};

#[test]
fn verified_source_limits_size_hash_and_refuses_redirect_response() {
    let mut output = Vec::new();
    assert_eq!(
        verify_bytes(FIXED_BYTES, &mut output, &FIXED, &|| true, &|_| {}),
        Ok(())
    );
    assert_eq!(output, FIXED_BYTES);
    for (bytes, expected) in [
        (b"ab".as_slice(), Failure::Size),
        (b"abd", Failure::Hash),
        (b"abcd", Failure::Size),
    ] {
        assert_eq!(
            verify_bytes(bytes, std::io::sink(), &FIXED, &|| true, &|_| {}),
            Err(expected)
        );
    }
    assert_eq!(
        check_response(reqwest::StatusCode::FOUND, Some(3), 3),
        Err(Failure::Redirect)
    );
    assert_eq!(
        check_response(reqwest::StatusCode::PERMANENT_REDIRECT, None, 3),
        Err(Failure::Redirect)
    );
    assert_eq!(
        check_response(reqwest::StatusCode::PARTIAL_CONTENT, Some(3), 3),
        Err(Failure::Http)
    );
    assert_eq!(
        check_response(reqwest::StatusCode::OK, Some(4), 3),
        Err(Failure::Size)
    );
    assert_eq!(
        verify_bytes(
            FIXED_BYTES,
            std::io::sink(),
            &FIXED,
            &|| false,
            &|_| panic!("no writes")
        ),
        Err(Failure::Cancelled)
    );
    let [stress, homo, yo] = ASSETS else {
        panic!("expected exactly three fork assets");
    };
    for (asset, revision, relative, size, sha256) in [
        (
            stress,
            "115092916e32e6c039ed80592dc710311d0654f0",
            stress_ru::MODELS_REL,
            stress_ru::BYTES as u64,
            stress_ru::SHA256,
        ),
        (
            homo,
            "ef1bd1f75824c6073b7e65e200464e51a1fb8e65",
            RUACCENT_HOMO.relative,
            RUACCENT_HOMO.bytes,
            RUACCENT_HOMO.sha256,
        ),
        (
            yo,
            "ef1bd1f75824c6073b7e65e200464e51a1fb8e65",
            RUACCENT_YO.relative,
            RUACCENT_YO.bytes,
            RUACCENT_YO.sha256,
        ),
    ] {
        assert_eq!(asset.source, "alexeydott/uccharan");
        assert!(asset.url.starts_with(&format!(
            "https://raw.githubusercontent.com/{}/{revision}/",
            asset.source
        )));
        assert!(asset.license_url.starts_with(&format!(
            "https://github.com/{}/blob/{revision}/",
            asset.source
        )));
        assert_eq!(
            (asset.relative, asset.size, asset.sha256),
            (relative, size, sha256)
        );
        assert!(!crate::setup::manifest().iter().any(|c| c.id == asset.id));
    }
}

#[test]
fn exact_http_client_does_not_follow_a_redirect_even_to_a_second_loopback_origin() {
    // Only the test transport disables HTTPS for its isolated loopback origins.
    // No remote address or fallback asset is contacted.
    let from = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let to = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    to.set_nonblocking(true).unwrap();
    let origin = from.local_addr().unwrap();
    let redirect = to.local_addr().unwrap();
    let serving = std::thread::spawn(move || {
        let (mut stream, _) = from.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut req = [0u8; 1024];
        assert!(stream.read(&mut req).unwrap() > 0);
        stream.write_all(format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{redirect}/must-not-fetch\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ).as_bytes()).unwrap();
    });
    // The short test timeout also bounds this test if someone accidentally
    // enables a redirect to the listening but unserviced second origin.
    let result = fork_client(false)
        .unwrap()
        .get(format!("http://{origin}/pinned"))
        .timeout(Duration::from_secs(3))
        .send()
        .unwrap();
    assert_eq!(
        check_response(result.status(), result.content_length(), 3),
        Err(Failure::Redirect)
    );
    assert!(matches!(to.accept(),Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    serving.join().unwrap();
}

#[cfg(windows)]
struct Fixture {
    _dir: tempfile::TempDir,
    app: axum::Router,
    token: String,
    models: PathBuf,
    requests: Arc<AtomicUsize>,
    downloads: DictionaryDownloads,
}

#[cfg(windows)]
impl Fixture {
    fn new(fetch: impl Fn(&Path) -> Result<Body, Failure> + Send + Sync + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(dir.path());
        let models = dir.path().join("models");
        st.models_root = models.clone();
        let captured = models.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let desktop = crate::app::DesktopActingSettings::new(8775);
        let init = desktop.initialization_script();
        let token: String =
            serde_json::Deserializer::from_str(init.split_once("value: ").unwrap().1)
                .into_iter()
                .next()
                .unwrap()
                .unwrap();
        st.desktop_acting_settings = Some(desktop);
        st.ipa_dictionary_downloads.testing = Some(Arc::new(TestScope {
            assets: &[FIXED, HOMO_FIXTURE, YO_FIXTURE],
            fetch: Box::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                fetch(&captured)
            }),
        }));
        let downloads = st.ipa_dictionary_downloads.clone();
        Self {
            _dir: dir,
            app: crate::app::build_router(st),
            token,
            models,
            requests,
            downloads,
        }
    }

    fn target(&self) -> PathBuf {
        self.models.join(FIXED.relative)
    }

    async fn call(
        &self,
        method: &str,
        suffix: &str,
        args: serde_json::Value,
        proof: bool,
        agent: bool,
    ) -> (StatusCode, serde_json::Value) {
        self.send(
            method,
            &format!("/setup/ipa-dictionaries{suffix}"),
            args,
            proof,
            agent,
        )
        .await
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        args: serde_json::Value,
        proof: bool,
        agent: bool,
    ) -> (StatusCode, serde_json::Value) {
        let req = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "127.0.0.1:8775")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        let req = if proof {
            req.header(header::ORIGIN, "http://127.0.0.1:8775")
                .header("x-speech-settings-token", &self.token)
        } else {
            req
        };
        let mut req = req.body(HttpBody::from(args.to_string())).unwrap();
        if agent {
            req.extensions_mut().insert(McpCall);
        }
        let response = self.app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let val = to_bytes(response.into_body(), 1_048_576).await.unwrap();
        (
            status,
            serde_json::from_slice(&val).unwrap_or(serde_json::Value::Null),
        )
    }

    async fn settled(&self) -> DownloadJob {
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                {
                    let state = self.downloads.state();
                    if !state.worker_running {
                        return state.active.clone().unwrap();
                    }
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .unwrap()
    }

    async fn start(&self) -> String {
        self.start_asset(FIXED.id).await
    }

    async fn start_asset(&self, asset: &str) -> String {
        let (status, val) = self
            .call("POST", "/download", json!({"id":asset}), true, false)
            .await;
        assert_eq!(status, StatusCode::OK, "{val}");
        val["download"]["id"].as_str().unwrap().to_owned()
    }

    fn staged(&self) -> usize {
        fs::read_dir(self.target().parent().unwrap())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|file| {
                file.file_name()
                    .to_string_lossy()
                    .starts_with(".ipa-dictionary-")
            })
            .count()
    }
}

#[cfg(windows)]
#[tokio::test]
async fn owner_only_download_exact_file_and_verified_reuse_without_startup_or_mcp_mutation() {
    // The in-process MCP router is installed once for the desktop service.
    // Make this fixture the only service in a fresh unit-test process.
    const CHILD: &str = "SPEECH_TEST_IPA_DICTIONARY_MCP_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let test = format!(
            "{}::owner_only_download_exact_file_and_verified_reuse_without_startup_or_mcp_mutation",
            module_path!().split_once("::").unwrap().1
        );
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
        return;
    }
    let f = Fixture::new(|_| Ok(Box::new(Cursor::new(FIXED_BYTES))));
    assert!(!f.target().exists());
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
    let (status, view) = f.call("GET", "", json!(null), false, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["components"][0]["status"], "missing");
    assert!(!f.target().parent().unwrap().exists());
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
    for (proof, agent) in [(false, false), (true, true)] {
        assert_eq!(
            f.call("POST", "/download", json!({"id":FIXED.id}), proof, agent)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            f.call("POST", "/cancel", json!({"id":"irrelevant"}), proof, agent)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_ne!(
        f.send(
            "POST",
            "/setup/download",
            json!({"ids":[FIXED.id]}),
            true,
            false
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(!f.target().parent().unwrap().exists());
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
    let listing = f
        .send(
            "POST",
            "/mcp",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
            false,
            false,
        )
        .await
        .1;
    let tools = listing["result"]["tools"].as_array().unwrap();
    let tool = tools
        .iter()
        .find(|entry| entry["name"] == "ipa_dictionary_status")
        .unwrap();
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert!(!tools.iter().any(|entry| matches!(
        entry["name"].as_str(),
        Some("ipa_dictionary_download" | "ipa_dictionary_cancel")
    )));
    let read = f
        .send(
            "POST",
            "/mcp",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"ipa_dictionary_status","arguments":{}}}),
            false,
            false,
        )
        .await
        .1;
    assert_eq!(read["result"]["structuredContent"]["canDownload"], false);
    assert_eq!(
        read["result"]["structuredContent"]["components"][0]["status"],
        "missing"
    );
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
    let action = f.start().await;
    let complete = f.settled().await;
    assert_eq!(complete.id, action);
    assert_eq!(
        complete.status,
        DownloadStatus::Completed,
        "{:?}",
        complete.error_code
    );
    assert_eq!(fs::read(f.target()).unwrap(), FIXED_BYTES);
    assert_eq!(f.staged(), 0);
    assert_eq!(f.requests.load(Ordering::SeqCst), 1);
    let update = f.call("GET", "", json!(null), false, true).await.1;
    assert_eq!(update["canDownload"], false);
    assert_eq!(update["components"][0]["status"], "installed");
    assert!(!update
        .to_string()
        .contains(&f.models.to_string_lossy().replace('\\', "\\\\")));
    f.start().await;
    assert_eq!(f.settled().await.status, DownloadStatus::Completed);
    assert_eq!(f.requests.load(Ordering::SeqCst), 1);
}

#[cfg(windows)]
#[tokio::test]
async fn ruaccent_packs_install_individually_in_the_existing_layout_without_model_download() {
    let f = Fixture::new(|_| Ok(Box::new(Cursor::new(FIXED_BYTES))));
    let generic = crate::setup::try_claim(&["ruaccent".to_owned()]).unwrap();
    assert_eq!(
        f.call(
            "POST",
            "/download",
            json!({"id":HOMO_FIXTURE.id}),
            true,
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert!(!f.models.exists());
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
    // The uccharan dictionary does not need or wait on the RUAccent model.
    f.start().await;
    assert_eq!(f.settled().await.status, DownloadStatus::Completed);
    assert!(!f.models.join("ruaccent").exists());
    drop(generic);
    assert_eq!(f.requests.load(Ordering::SeqCst), 1);
    for (asset, expected_requests) in [(HOMO_FIXTURE, 2), (YO_FIXTURE, 3)] {
        f.start_asset(asset.id).await;
        let job = f.settled().await;
        assert_eq!(
            job.status,
            DownloadStatus::Completed,
            "{:?}",
            job.error_code
        );
        assert_eq!(
            fs::read(f.models.join(asset.relative)).unwrap(),
            FIXED_BYTES
        );
        assert_eq!(f.requests.load(Ordering::SeqCst), expected_requests);
        f.start_asset(asset.id).await;
        assert_eq!(f.settled().await.status, DownloadStatus::Completed);
        assert_eq!(f.requests.load(Ordering::SeqCst), expected_requests);
    }
    let entries = fs::read_dir(f.models.join("ruaccent"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, [std::ffi::OsString::from("dictionary")]);
    assert_eq!(
        fs::read_dir(f.models.join("ruaccent/dictionary"))
            .unwrap()
            .count(),
        2
    );
}

#[cfg(windows)]
#[tokio::test]
async fn corruption_foreign_destination_and_late_writer_never_replace_or_publish() {
    let corrupt = Fixture::new(|_| Ok(Box::new(Cursor::new(b"abd"))));
    corrupt.start().await;
    assert_eq!(
        corrupt.settled().await.error_code.as_deref(),
        Some("hash_mismatch")
    );
    assert!(!corrupt.target().exists());
    assert_eq!(corrupt.staged(), 0);

    let existing = Fixture::new(|_| panic!("wrong existing file: no network"));
    fs::create_dir_all(existing.target().parent().unwrap()).unwrap();
    fs::write(existing.target(), b"original").unwrap();
    existing.start().await;
    assert_eq!(
        existing.settled().await.error_code.as_deref(),
        Some("conflict")
    );
    assert_eq!(fs::read(existing.target()).unwrap(), b"original");
    assert_eq!(existing.requests.load(Ordering::SeqCst), 0);

    let collision = Fixture::new(|models| {
        fs::write(models.join(FIXED.relative), b"another writer").unwrap();
        Ok(Box::new(Cursor::new(FIXED_BYTES)))
    });
    collision.start().await;
    let job = collision.settled().await;
    assert_eq!(job.status, DownloadStatus::Failed);
    assert_eq!(job.error_code.as_deref(), Some("conflict"));
    assert_eq!(fs::read(collision.target()).unwrap(), b"another writer");
    assert_eq!(collision.staged(), 0);
}

#[cfg(windows)]
#[tokio::test]
async fn refused_junction_never_reaches_transport_and_cancel_releases_stage_without_publish() {
    let unsafe_root = Fixture::new(|_| panic!("junction: no network"));
    fs::create_dir_all(&unsafe_root.models).unwrap();
    let real = unsafe_root._dir.path().join("actual");
    fs::create_dir(&real).unwrap();
    let link = unsafe_root.models.join("uccharan");
    crate::model_storage::test_make_junction(&real, &link).unwrap();
    unsafe_root.start().await;
    assert_eq!(
        unsafe_root.settled().await.error_code.as_deref(),
        Some("unsafe_destination")
    );
    assert_eq!(unsafe_root.requests.load(Ordering::SeqCst), 0);
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
    fs::remove_dir(link).unwrap();

    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
    let resume = Mutex::new(resume_rx);
    let pause_once = AtomicUsize::new(0);
    let stopped = Fixture::new(move |_| {
        if pause_once.fetch_add(1, Ordering::SeqCst) == 0 {
            entered_tx.send(()).unwrap();
            resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        }
        Ok(Box::new(Cursor::new(FIXED_BYTES)))
    });
    let id = stopped.start().await;
    entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(
        stopped
            .call("POST", "/cancel", json!({"id":"other"}), true, false)
            .await
            .1["paused"],
        false
    );
    assert_eq!(
        stopped
            .call("POST", "/cancel", json!({"id":id}), true, false)
            .await
            .1["paused"],
        true
    );
    assert_eq!(stopped.staged(), 1);
    assert!(!stopped.target().exists());
    // Simulate a last progress callback racing a stop in the gap between
    // bytes being copied and the UI's next poll.
    stopped.downloads.progress("download", 1, Instant::now());
    let running = stopped.call("GET", "", json!(null), true, false).await.1;
    assert_eq!(running["active"]["id"], id);
    assert_eq!(running["active"]["status"], "downloading");
    assert_eq!(running["active"]["phase"], "stopping");
    assert_eq!(running["active"]["speedBps"], 0);
    assert_eq!(running["active"]["downloaded"], 0);
    assert_eq!(
        stopped
            .call("POST", "/cancel", json!({"id":id}), true, false)
            .await
            .1["paused"],
        false
    );
    assert_eq!(
        stopped
            .call("POST", "/download", json!({"id":FIXED.id}), true, false)
            .await
            .0,
        StatusCode::CONFLICT
    );
    resume_tx.send(()).unwrap();
    let paused = stopped.settled().await;
    assert_eq!(paused.id, id);
    assert_eq!(paused.status, DownloadStatus::Paused);
    assert!(paused.phase.is_empty());
    assert!(!stopped.target().exists());
    assert_eq!(stopped.staged(), 0);
    let receipt = stopped.call("GET", "", json!(null), true, false).await.1;
    assert_eq!(receipt["active"]["id"], id);
    assert_eq!(receipt["active"]["status"], "paused");
    assert_eq!(receipt["components"][0]["status"], "missing");
    let retry = stopped.start().await;
    assert_ne!(retry, id);
    assert_eq!(stopped.settled().await.status, DownloadStatus::Completed);
    assert_eq!(fs::read(stopped.target()).unwrap(), FIXED_BYTES);
    assert_eq!(stopped.staged(), 0);
    assert_eq!(stopped.requests.load(Ordering::SeqCst), 2);
}

#[cfg(windows)]
#[tokio::test]
async fn cleanup_failure_never_reports_clean_pause_even_after_stop_request() {
    let f = Fixture::new(|_| panic!("synthetic failure has no transport"));
    let mut state = f.downloads.state();
    state.worker_running = true;
    state.active = Some(DownloadJob {
        id: "cleanup-error-fixture".into(),
        ids: vec![FIXED.id.into()],
        status: DownloadStatus::Downloading,
        phase: "download".into(),
        downloaded: 0,
        total: FIXED.size,
        speed_bps: 0,
        waiting_s: 0,
        parts: Vec::new(),
        error_code: None,
        error: None,
        started_at: now(),
        updated_at: now(),
    });
    drop(state);
    assert!(f.downloads.pause("cleanup-error-fixture"));
    let create_validation_cleanup = Failure::from(Fault::Cleanup);
    assert_eq!(create_validation_cleanup, Failure::Cleanup);
    f.downloads.finish(Err(create_validation_cleanup));
    let failed = f.settled().await;
    assert_eq!(failed.status, DownloadStatus::Failed);
    assert_eq!(failed.error_code.as_deref(), Some("io"));
    assert_eq!(f.requests.load(Ordering::SeqCst), 0);
}
