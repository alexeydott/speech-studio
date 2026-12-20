use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Method as Http, Request},
};
use tower::ServiceExt;

pub(super) fn render(
    p: &SpeechPaths,
    scope: &Scope,
    token: Uuid,
    make: impl FnOnce(&SpeechPaths, &Plan) -> std::result::Result<tts_host::Synth, String>,
) -> Result<Value> {
    render_reserved(p, reserve(scope.clone(), token, None)?, None, make)
}

fn tone(hz: f32) -> Vec<f32> {
    (0..SR)
        .map(|i| 0.1 * (i as f32 * hz * std::f32::consts::TAU / SR as f32).sin())
        .collect()
}

pub(super) struct Fixture {
    _slot: FixtureSlot,
    _root: tempfile::TempDir,
    pub(super) state: AppState,
    pub(super) paths: SpeechPaths,
    pub(super) scope: Scope,
    pub(super) source: PathBuf,
    pub(super) snapshot: Snapshot,
}

// Each active fixture owns at most one real cache slot. Leave room for tests
// of unrelated callers instead of making the result depend on the test runner's thread count.
struct FixtureSlot;
static FIXTURES: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());
impl FixtureSlot {
    fn enter() -> Self {
        let mut live = FIXTURES.1.wait_while(FIXTURES.0.lock().unwrap(), |n| *n >= MAX_SLOTS - 2).unwrap();
        *live += 1;
        Self
    }
}
impl Drop for FixtureSlot {
    fn drop(&mut self) {
        *FIXTURES.0.lock().unwrap() -= 1;
        FIXTURES.1.notify_one();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(mut slots) = CACHE.lock() {
            slots.retain(|e| e.scope.pid != self.scope.pid);
        }
    }
}

impl Fixture {
    pub(super) fn make() -> Self {
        let slot = FixtureSlot::enter();
        let root = tempfile::tempdir().unwrap();
        let state = AppState::isolated(root.path());
        let paths = super::super::api::paths(&state);
        assert_eq!(paths.models_root, root.path().join("models"));
        assert_eq!(paths.voices_dir, root.path().join("voices"));
        let scope = Scope {
            workspace: state.workspace.clone(),
            window: Uuid::new_v4(),
            pid: Uuid::new_v4().simple().to_string(),
            bid: "line".into(),
        };
        let mut project = SpeechProject {
            name: "Audition".into(),
            ..Default::default()
        };
        project.settings.engine = supertonic::ENGINE.into();
        project.settings.lang = "ru".into();
        project.settings.voice = Some("F1".into());
        project.settings.auto_stress = false;
        project.chapters.push(super::super::project::Chapter {
            id: "c".into(),
            title: "Scene".into(),
            blocks: vec![Block {
                id: scope.bid.clone(),
                speaker: "Reader".into(),
                text: "Скажи слово замок, а потом слово замок.".into(),
                active: Some(1),
                approved_take: Some(1),
                pinned: Some(1),
                review: "approved".into(),
                ..Default::default()
            }],
        });
        let input = project.blocks().next().unwrap();
        let key = speech::block_key(&paths, &project, input).unwrap();
        let engine = speech::engine_tag(&paths, &project, supertonic::ENGINE);
        let source = speech::takes_dir(&paths, &scope.pid).join("line-1.flac");
        speech::write_flac(&tone(180.0), &source).unwrap();
        let take = Take {
            n: 1,
            file: "line-1.flac".into(),
            source: "synth".into(),
            text: input.text.clone(),
            spoken: input.text.clone(),
            voice: "F1".into(),
            engine,
            key,
            seed: 89,
            temperature: 0.85,
            top_k: 30,
            top_p: 0.9,
            max_tokens: 231,
            duration: 1.0,
            fit_stretch: 1.0,
            bytes: source.metadata().unwrap().len(),
            ..Default::default()
        };
        project.block_mut(&scope.bid).unwrap().takes.push(take);
        storage::save(&paths.workspace, &scope.pid, &project).unwrap();
        let (_, revision) = storage::load_with_revision(&paths.workspace, &scope.pid).unwrap();
        Self {
            _slot: slot,
            _root: root,
            state,
            paths,
            scope,
            source,
            snapshot: Snapshot { revision, take: 1 },
        }
    }

    pub(super) fn call(&self, method: Http, suffix: &str, val: Value, window: Uuid) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(format!(
                "/projects/{}/blocks/{}/stress-audition/{suffix}",
                self.scope.pid, self.scope.bid
            ))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-speech-window", window.to_string())
            .body(Body::from(val.to_string()))
            .unwrap()
    }

    pub(super) fn project(&self) -> SpeechProject {
        storage::load(&self.paths.workspace, &self.scope.pid).unwrap()
    }

    pub(super) fn select(&self, vowel: usize) -> Value {
        let project = self.project();
        let words = words::words(&project.blocks().next().unwrap().text).unwrap();
        let last = words.last().unwrap();
        json!({"snapshot":{"revision":self.snapshot.revision,"take":1},"selection":{"start":last.start,"end":last.end,"vowel":vowel}})
    }
}

pub(super) async fn json_response(r: Response) -> Value {
    let bytes = to_bytes(r.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

pub(super) fn test_audio(_: &SpeechPaths, plan: &Plan) -> std::result::Result<tts_host::Synth, String> {
    assert_eq!(plan.exact, "Скажи слово замок, а потом слово замо́к.");
    Ok(tts_host::Synth {
        samples: tone(240.0),
        sr: SR as i32,
        seed: plan.identity.params.seed,
        temperature: plan.identity.params.temperature,
        defects: Vec::new(),
        seconds: 0.0,
        flawed: None,
    })
}

#[tokio::test]
async fn default_preset_keeps_normal_dictionary_scope_and_auto_language() {
    let f = Fixture::make();
    let fallback = engines::get(supertonic::ENGINE).unwrap().presets[0]
        .id
        .to_owned();
    for (lang, wire_lang) in [("auto", ""), ("ru", "ru"), ("", "")] {
        let mut project = f.project();
        project.settings.lang = lang.into();
        project.settings.voice = None;
        project.dictionary = vec![pron_dict::Entry {
            id: "scoped".into(),
            find: "слово".into(),
            say: "подмена".into(),
            voice: fallback.clone(),
            lang: "ru".into(),
            ..Default::default()
        }];
        let block = project.blocks().next().unwrap();
        let key = speech::block_key(&f.paths, &project, block).unwrap();
        let dst = &mut project.block_mut(&f.scope.bid).unwrap().takes[0];
        dst.voice = fallback.clone();
        dst.key = key;
        storage::save(&f.paths.workspace, &f.scope.pid, &project).unwrap();
        let (_, rev) = storage::load_with_revision(&f.paths.workspace, &f.scope.pid).unwrap();
        let block = project.blocks().next().unwrap();
        let id = identity(&f.paths, &project, block, &block.takes[0]).unwrap();
        assert_eq!(id.preparation_voice, None);
        assert_eq!(id.voice, fallback);
        assert_eq!(id.render_language(), wire_lang);
        let compiled =
            pron_dict::compiled_with_global(&f.paths.repo_root, &project.dictionary).unwrap();
        let incorrect = preparation::opts(
            &f.paths,
            &project,
            lang,
            supertonic::ENGINE,
            Some(&fallback),
            &[],
            false,
        );
        assert!(
            preparation::prepare_compiled(&block.text, &incorrect, &compiled)
                .unwrap()
                .text
                .contains("подмена")
        );
        let mut body = f.select(1);
        body["snapshot"]["revision"] = json!(rev);
        let response = preview(
            &f.paths,
            f.scope.clone(),
            serde_json::from_value(body).unwrap(),
        )
        .unwrap();
        assert_eq!(response["original_audio_origin"], "saved_take");
        assert_eq!(response["current_preparation"], block.text.as_str());
        assert_eq!(response["wire"], "Скажи слово замок, а потом слово замо́к.");
    }
}

#[tokio::test]
async fn authored_probe_http_playback_and_adoption_keep_original_and_export() {
    const CHILD: &str = "SPEECH_TEST_STRESS_AUDITION_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "speech::stress_audition::tests::authored_probe_http_playback_and_adoption_keep_original_and_export", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(
            ran.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        return;
    }
    let f = Fixture::make();
    let app = crate::app::build_router(f.state.clone());
    let call = |method, suffix: &str, body| f.call(method, suffix, body, f.scope.window);
    let original = std::fs::read(&f.source).unwrap();
    let original_project = f.project();

    let r = app
        .clone()
        .oneshot(call(
            Http::POST,
            "words",
            json!({"revision":f.snapshot.revision, "take":1}),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    let options = json_response(r).await;
    assert_eq!(options["mode"], "stress");
    let mut agent_read = call(Http::POST, "words", json!({}));
    agent_read.extensions_mut().insert(McpCall);
    let response = app.clone().oneshot(agent_read).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_response(response).await, options);
    assert_eq!(
        options["words"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["text"] == "замок")
            .count(),
        2
    );

    let mut spoof = f.select(1);
    spoof["selection"]["ipa"] = json!("ˈzamək");
    let r = app
        .clone()
        .oneshot(call(Http::POST, "preview", spoof))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let r = app
        .clone()
        .oneshot(call(Http::POST, "preview", f.select(1)))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let preview = json_response(r).await;
    assert_eq!(preview["wire"], "Скажи слово замок, а потом слово замо́к.");
    assert_eq!(preview["seed"], 89);
    let token = preview["token"].as_str().unwrap();
    let uid = Uuid::parse_str(token).unwrap();
    assert_eq!(f.project(), original_project);

    let data = json!({"token":token});
    let mut agent_adopt = call(Http::POST, "adopt", data.clone());
    agent_adopt.extensions_mut().insert(McpCall);
    let response = app.clone().oneshot(agent_adopt).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let r = app
        .clone()
        .oneshot(call(Http::POST, "adopt", data.clone()))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let r = app
        .clone()
        .oneshot(f.call(Http::POST, "render", data.clone(), Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let r = app
        .clone()
        .oneshot(call(Http::POST, "render", data.clone()))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let id = json_response(r).await["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // No Supertonic weights in the fixture: the real queue must report a refusal.
    let mut failed = false;
    for _ in 0..200 {
        if let Some(state) = f.state.jobs.snapshot(&id).await {
            if state["status"] == "error" {
                failed = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(failed, "the missing model did not fail explicitly");
    assert!(ready(&f.scope, uid).is_err());

    let r = app
        .clone()
        .oneshot(call(Http::POST, "preview", f.select(1)))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let ready_preview = json_response(r).await;
    let token = ready_preview["token"].as_str().unwrap();
    let uid = Uuid::parse_str(token).unwrap();
    render(&f.paths, &f.scope, uid, test_audio).unwrap();
    assert_eq!(f.project(), original_project);
    let resource = |side| format!("{token}/audio/{side}");
    let r = app
        .clone()
        .oneshot(call(Http::GET, &resource("original"), Value::Null))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(r.into_body(), original.len() + 1)
            .await
            .unwrap()
            .as_ref(),
        original
    );
    let r = app
        .clone()
        .oneshot(call(Http::GET, &resource("candidate"), Value::Null))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let audition = to_bytes(r.into_body(), 1024 * 1024).await.unwrap();
    assert_ne!(audition.as_ref(), original);
    let r = app
        .clone()
        .oneshot(f.call(
            Http::GET,
            &resource("candidate"),
            Value::Null,
            Uuid::new_v4(),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let r = app
        .clone()
        .oneshot(call(Http::POST, "adopt", json!({"token": token})))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let reopened = f.project();
    let block = reopened.blocks().next().unwrap();
    assert_eq!(block.active, Some(2));
    assert_eq!(block.pinned, Some(2));
    assert_eq!(block.approved_take, Some(2));
    assert_eq!(
        block.takes[0],
        original_project.blocks().next().unwrap().takes[0]
    );
    assert_eq!(block.text, "Скажи слово замок, а потом слово замок.");
    assert_eq!(std::fs::read(&f.source).unwrap(), original);
    assert_eq!(
        std::fs::read(f.source.with_file_name("line-2.flac")).unwrap(),
        audition.as_ref()
    );
    let r = app
        .oneshot(call(Http::POST, "adopt", json!({"token": token})))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);

    let exported = speech::export(
        &f.paths,
        &f.scope.pid,
        &speech::ExportOpts {
            format: "wav".into(),
            chapter: None,
            per_block: false,
            per_chapter: false,
            part_minutes: None,
            stems: false,
            allow_duration: false,
            allow_unvoiced: false,
            quality: Default::default(),
        },
        &|_| {},
    )
    .unwrap();
    let wav = std::path::Path::new(exported["path"].as_str().unwrap());
    let (pcm, rate) = crate::audio::wavio::read_mono_f32(wav).unwrap();
    let energy = |hz: f32| {
        let (cos, sin) = pcm.iter().enumerate().fold((0.0, 0.0), |(c, s), (i, x)| {
            let phase = i as f32 * hz * std::f32::consts::TAU / rate as f32;
            (c + x * phase.cos(), s + x * phase.sin())
        });
        cos * cos + sin * sin
    };
    assert!(
        energy(240.0) > 50.0 * energy(180.0) && energy(240.0) > 1.0,
        "export must contain candidate B's 240 Hz signal, not the original's 180 Hz"
    );
    assert_eq!(f.project(), reopened);
}

#[tokio::test]
async fn cancellation_stale_revision_or_modified_audio_cannot_publish() {
    let f = Fixture::make();
    let req = |vowel| serde_json::from_value::<Preview>(f.select(vowel)).unwrap();
    let canceled_token = token(
        preview(&f.paths, f.scope.clone(), req(1)).unwrap()["token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(
        render(&f.paths, &f.scope, canceled_token, |_paths, _plan| Err(
            jobs::CANCELLED.into()
        ))
        .is_err()
    );
    assert!(ready(&f.scope, canceled_token).is_err());
    assert!(render(&f.paths, &f.scope, canceled_token, test_audio).is_err());
    assert!(adopt(&f.paths, &f.scope, canceled_token).is_err());

    let candidate = token(
        preview(&f.paths, f.scope.clone(), req(1)).unwrap()["token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let same_size = std::fs::read(&f.source).unwrap();
    let mut modified = same_size.clone();
    modified[12] ^= 0x01;
    std::fs::write(&f.source, &modified).unwrap();
    assert!(render(&f.paths, &f.scope, candidate, |_, _| panic!(
        "modified source cannot reach the renderer"
    ))
    .is_err());
    assert!(ready(&f.scope, candidate).is_err());

    std::fs::write(&f.source, &same_size).unwrap();
    let newer = token(
        preview(&f.paths, f.scope.clone(), req(1)).unwrap()["token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    render(&f.paths, &f.scope, newer, test_audio).unwrap();
    let mut project = f.project();
    project.name = "Edited in a second window".into();
    storage::save(&f.paths.workspace, &f.scope.pid, &project).unwrap();
    assert!(adopt(&f.paths, &f.scope, newer).is_err());
    assert!(!f.source.with_file_name("line-2.flac").exists());
    assert_eq!(f.project(), project);
}

#[tokio::test]
async fn refuses_a_legacy_dll_and_unrelated_engine_before_voicing() {
    let f = Fixture::make();
    assert!(provisional_method(&f.paths, "higgs", "ru").is_err());
    assert!(provisional_method(&f.paths, "openrouter", "ru").is_err());
    assert!(provisional_method(&f.paths, crate::engines::qwen_tts::ENGINE_STRESS, "ru").is_err());
    let dll = crate::engines::models::drama_dll(&f.paths.models_root);
    std::fs::create_dir_all(dll.parent().unwrap()).unwrap();
    std::fs::File::create(&dll)
        .unwrap()
        .set_len(32_099_328)
        .unwrap();
    assert!(provisional_method(&f.paths, "drama3", "ru").is_err());
    std::fs::File::create(&dll)
        .unwrap()
        .set_len(41_653_760)
        .unwrap();
    assert!(
        provisional_method(&f.paths, "drama3", "ru").is_ok(),
        "inventory is not byte proof"
    );
    assert!(
        runtime::Dll::verify(&f.paths.models_root, Mode::Ipa).is_err(),
        "same size cannot grant the native capability"
    );
}

#[tokio::test]
async fn queued_trial_keeps_its_reservation_and_ready_ttl_starts_after_render() {
    let f = Fixture::make();
    let id = token(
        preview(
            &f.paths,
            f.scope.clone(),
            serde_json::from_value(f.select(1)).unwrap(),
        )
        .unwrap()["token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let reserved = reserve(f.scope.clone(), id, None).unwrap();
    let plan = {
        let mut entries = cache().unwrap();
        let e = entry(&mut entries, &f.scope, id).unwrap();
        assert!(e.expires.is_none());
        e.plan.clone()
    };
    let make = |id, scope, expires| Entry {
        scope,
        token: id,
        expires,
        plan: plan.clone(),
        started: false,
        sound: None,
        result: None,
        advisory: None,
        grant: None,
    };
    let now = Instant::now();
    let mut local: Vec<_> = (0..MAX_SLOTS)
        .map(|_| {
            let mut scope = f.scope.clone();
            scope.window = Uuid::new_v4();
            make(Uuid::new_v4(), scope, None)
        })
        .collect();
    assert!(store_preview(
        &mut local,
        make(Uuid::new_v4(), f.scope.clone(), Some(now + PREVIEW_TTL))
    )
    .is_err());
    prune(&mut local, now + READY_TTL + PREVIEW_TTL);
    assert_eq!(local.len(), MAX_SLOTS);
    assert!(preview(
        &f.paths,
        f.scope.clone(),
        serde_json::from_value(f.select(1)).unwrap()
    )
    .is_err());
    render_reserved(&f.paths, reserved, None, test_audio).unwrap();
    let mut entries = cache().unwrap();
    let e = entry(&mut entries, &f.scope, id).unwrap();
    assert!(e.expires.unwrap() >= now + READY_TTL);
}

#[test]
fn finds_a_live_matching_successor_through_hidden_blocks_but_not_across_chapters() {
    let mut project = SpeechProject::default();
    project.settings.engine = engines::models::DRAMA_TTS.into();
    project.chapters.push(super::super::project::Chapter {
        blocks: vec![
            Block {
                id: "left".into(),
                ..Default::default()
            },
            Block {
                id: "hidden".into(),
                hidden: true,
                ..Default::default()
            },
            Block {
                id: "right".into(),
                match_previous: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    assert!(linked_successor(&project, "left"));
    project.chapters[0].blocks[2].match_previous = false;
    assert!(!linked_successor(&project, "left"));
    project.chapters.push(super::super::project::Chapter {
        blocks: vec![Block {
            id: "next_scene".into(),
            match_previous: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(!linked_successor(&project, "right"));
}

// These checks test cancellation semantics, not scheduler or disk latency under CI load.
const AUDITION_JOB_WAIT_SECS: u64 = 30;

async fn wait_for_fixture_start(running: tokio::sync::oneshot::Receiver<()>) {
    tokio::time::timeout(Duration::from_secs(AUDITION_JOB_WAIT_SECS), running)
        .await
        .expect("audition fixture did not start within its watchdog")
        .expect("audition fixture closed before it started");
}

#[tokio::test]
async fn cancelled_queued_trial_releases_the_window_before_a_foreign_job_finishes() {
    let f = Fixture::make();
    let (entered, running) = tokio::sync::oneshot::channel();
    let (finish, release) = tokio::sync::oneshot::channel();
    let foreign = f
        .state
        .jobs
        .enqueue(
            jobs::JobMeta::new(jobs::JobKind::Synth, Some("foreign")),
            Box::new(move |_| {
                let _ = entered.send(());
                release.blocking_recv().map_err(|e| e.to_string())?;
                Ok(json!({}))
            }),
        )
        .await
        .unwrap();
    wait_for_fixture_start(running).await;

    let request = || serde_json::from_value::<Preview>(f.select(1)).unwrap();
    let old = preview(&f.paths, f.scope.clone(), request()).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-speech-window",
        f.scope.window.to_string().parse().unwrap(),
    );
    let response = render_route(
        State(f.state.clone()),
        Path((f.scope.pid.clone(), f.scope.bid.clone())),
        headers,
        None,
        Json(Token { token: old.clone() }),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = json_response(response).await["job_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        f.state.jobs.snapshot(&id).await.unwrap()["status"],
        "queued"
    );
    assert_eq!(
        f.state.jobs.cancel(&id).await.unwrap()["status"],
        "cancelled"
    );
    assert_eq!(
        f.state.jobs.snapshot(&foreign).await.unwrap()["status"],
        "running"
    );

    let new = preview(&f.paths, f.scope.clone(), request()).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(new, old);
    assert!(reserve(f.scope.clone(), token(&old).unwrap(), None).is_err());
    finish.send(()).unwrap();
    let reached = f
        .state
        .jobs
        .enqueue(
            jobs::JobMeta::new(jobs::JobKind::Analyze, None),
            Box::new(|_| Ok(json!({}))),
        )
        .await
        .unwrap();
    assert_eq!(
        f.state.jobs.wait(&reached, 2).await.unwrap()["status"],
        "done"
    );
    assert!(reserve(f.scope.clone(), token(&new).unwrap(), None).is_ok());
    assert_eq!(
        f.state.jobs.snapshot(&id).await.unwrap()["status"],
        "cancelled"
    );
    assert_eq!(f.project().blocks().next().unwrap().active, Some(1));
}

#[tokio::test]
async fn cancellation_after_voice_call_begins_cannot_publish_audition() {
    let f = Fixture::make();
    let id = token(
        preview(
            &f.paths,
            f.scope.clone(),
            serde_json::from_value(f.select(1)).unwrap(),
        )
        .unwrap()["token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let p = f.paths.clone();
    let scope = f.scope.clone();
    let (entered, running) = tokio::sync::oneshot::channel();
    let (finish, release) = tokio::sync::oneshot::channel();
    let job = f
        .state
        .jobs
        .enqueue(
            jobs::JobMeta::new(jobs::JobKind::Synth, Some(&f.scope.pid)),
            Box::new(move |_| {
                render(&p, &scope, id, |paths, plan| {
                    let _ = entered.send(());
                    release.blocking_recv().map_err(|err| err.to_string())?;
                    test_audio(paths, plan)
                })
                .map_err(|e| e.2)
            }),
        )
        .await
        .unwrap();
    wait_for_fixture_start(running).await;
    assert_eq!(f.state.jobs.cancel(&job).await.unwrap()["status"], "cancelling");
    finish.send(()).unwrap();
    let terminal = f.state.jobs.wait(&job, AUDITION_JOB_WAIT_SECS).await.unwrap();
    assert_eq!(terminal["status"], "cancelled");
    assert!(ready(&f.scope, id).is_err());
    assert_eq!(f.project().blocks().next().unwrap().active, Some(1));
    assert!(!f.source.with_file_name("line-2.flac").exists());
}
