use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

async fn bind() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).await.unwrap()
}

fn route(server: &TcpListener) -> Route {
    Route {
        url: endpoint(&format!("http://{}/v1/", server.local_addr().unwrap())).unwrap(),
        model: Some("fake".into()),
        key: None,
        cloud: None,
        local_server: None,
    }
}

async fn accept_request(server: &TcpListener) -> (TcpStream, Value) {
    let (mut peer, _) = timeout(Duration::from_secs(3), server.accept())
        .await
        .unwrap()
        .unwrap();
    let mut buf = Vec::new();
    loop {
        let mut part = [0u8; 1024];
        let n = peer.read(&mut part).await.unwrap();
        assert_ne!(n, 0, "request missing");
        buf.extend_from_slice(&part[..n]);
        if let Some(h) = buf.windows(4).position(|s| s == b"\r\n\r\n") {
            let headers = std::str::from_utf8(&buf[..h]).unwrap().to_lowercase();
            assert!(headers.starts_with("post /v1/chat/completions "));
            let len: usize = headers
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            if buf.len() >= h + 4 + len {
                return (
                    peer,
                    serde_json::from_slice(&buf[h + 4..h + 4 + len]).unwrap(),
                );
            }
        }
        assert!(buf.len() < 16 * 1024);
    }
}

async fn assert_no_connection(server: &TcpListener) {
    assert!(timeout(Duration::from_millis(120), server.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn cancels_while_waiting_for_headers_and_partial_body_and_closes_the_connection() {
    for partial_body in [false, true] {
        let server = bind().await;
        let route = route(&server);
        let stop = AtomicBool::new(false);
        let (result, ()) = timeout(Duration::from_secs(4), async {
            tokio::join!(
                route.exchange::<Value>(json!({"text":"fixture"}), Some(&stop)),
                async {
                    let (mut peer, body) = accept_request(&server).await;
                    assert_eq!(body["text"], "fixture");
                    if partial_body {
                        peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\n{")
                            .await
                            .unwrap();
                        peer.flush().await.unwrap();
                        // Yield to the client's body reader; it can never finish the promised 4096 bytes.
                        tokio::time::sleep(Duration::from_millis(70)).await;
                    }
                    stop.store(true, Ordering::Release);
                    let mut byte = [0u8; 1];
                    let read = timeout(Duration::from_secs(2), peer.read(&mut byte))
                        .await
                        .expect("request socket stayed open");
                    assert!(read.is_err() || read.unwrap() == 0);
                }
            )
        })
        .await
        .expect("a cancelled HTTP wait blocked");
        assert_eq!(result.unwrap_err(), crate::jobs::CANCELLED);
        assert_no_connection(&server).await;
    }
}

#[tokio::test]
async fn no_request_after_preexisting_cancel() {
    let server = bind().await;
    let route = route(&server);
    let stop = AtomicBool::new(true);
    assert_eq!(
        route
            .exchange::<Value>(Value::Null, Some(&stop))
            .await
            .unwrap_err(),
        crate::jobs::CANCELLED
    );
    assert_no_connection(&server).await;
}

#[tokio::test]
async fn any_retry_or_redirect_requires_a_new_author_action() {
    let alternate = bind().await;
    for (status, body) in [
        ("307 Temporary Redirect", ""),
        ("429 Too Many Requests", "private transient detail"),
        ("503 Service Unavailable", "private transient detail"),
        (
            "200 OK",
            r#"{"choices":[{"finish_reason":"length","message":{"content":"{}"}}]}"#,
        ),
    ] {
        let server = bind().await;
        let route = route(&server);
        let (result, ()) = timeout(Duration::from_secs(4), async { tokio::join!(
            route.exchange::<Value>(json!({"text":"fixture"}), None),
            async {
                let (mut peer, _) = accept_request(&server).await;
                let response = format!("HTTP/1.1 {status}\r\nLocation: http://{}/other\r\nRetry-After: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",alternate.local_addr().unwrap(),body.len());
                peer.write_all(response.as_bytes()).await.unwrap();
            }
        ) }).await.expect("retried or followed a redirect");
        let reason = result.unwrap_err();
        assert!(!reason.contains("private transient detail"));
        assert_no_connection(&server).await;
    }
    assert_no_connection(&alternate).await;
}

#[tokio::test]
async fn normal_draft_and_strict_source_checks_use_the_same_provider_path() {
    let server = bind().await;
    let route = route(&server);
    let input = json!({"input":"test transcript","target_language":"pt"});
    let payload = route.payload("one draft", &input, &json!({"type":"object"}));
    let (result, ()) = tokio::join!(route.exchange::<Value>(payload, None), async {
        let (mut peer, req) = accept_request(&server).await;
        assert_eq!(req["model"], "fake");
        assert_eq!(req["messages"][1]["content"], input.to_string());
        assert_eq!(req["response_format"]["json_schema"]["strict"], true);
        let content = json!({"text":"Olá!"}).to_string();
        let body =
            json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}).to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        peer.write_all(response.as_bytes()).await.unwrap();
    });
    assert_eq!(result.unwrap(), json!({"text":"Olá!"}));
    assert_no_connection(&server).await;
}

#[test]
fn shared_agent_is_unavailable_and_confirming_does_not_create_a_route() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(dir.join("active.json"), br#"{"llm_provider":"agent"}"#).unwrap();
    let assistant = super::super::resolve(dir);
    assert!(!assistant.ready);
    assert!(assistant.unavailable_reason.is_some());
    assert!(super::super::check(dir, &assistant.revision, true).is_err());
    let open = LlmOpen {
        llama_bin: dir,
        mt_model: dir,
        mmproj: dir,
        repo_root: dir,
        models_root: dir,
    };
    assert!(Route::open(&assistant.target, &open).is_err());
    for bad in [
        "ftp://example.org",
        "http://user:secret-fixture@localhost",
        "https://localhost/api?dest=foo",
        "https://localhost/#foo",
        "http://localhost:8765/mcp/agent-llm/v1",
    ] {
        assert!(endpoint(bad).is_err());
    }
}
#[tokio::test]
async fn cancelling_a_running_draft_releases_the_real_serial_job_queue() {
    use crate::jobs::{JobKind, JobMeta, JobQueue};
    let server = bind().await;
    let route = route(&server);
    let queue = JobQueue::new();
    let (id, first) = queue
        .enqueue_awaitable(
            JobMeta::new(JobKind::VoiceTransfer, None),
            Box::new(move |_| {
                let ctl = crate::jobs::current().unwrap();
                let stop = ctl.cancellation_flag();
                route.complete::<Value>(
                    "fixture",
                    &json!({"input":"test draft"}),
                    &json!({}),
                    Some(stop),
                )
            }),
        )
        .await
        .unwrap();
    let (_paused_request, _) = accept_request(&server).await;
    let (_, next) = queue
        .enqueue_awaitable(
            JobMeta::new(JobKind::VoiceTransfer, None),
            Box::new(|_| Ok(json!("next"))),
        )
        .await
        .unwrap();
    queue.cancel(&id).await.unwrap();
    let first = timeout(Duration::from_secs(3), first)
        .await
        .expect("cancel hung")
        .unwrap();
    assert!(first.is_err(), "cancelled job published a draft");
    assert_eq!(queue.snapshot(&id).await.unwrap()["status"], "cancelled");
    assert_eq!(
        timeout(Duration::from_secs(3), next)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        "next"
    );
    assert_no_connection(&server).await;
}
