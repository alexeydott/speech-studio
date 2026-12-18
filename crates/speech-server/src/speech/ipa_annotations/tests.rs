use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
    Router,
};
use tower::ServiceExt;

struct Fixture {
    _temp: tempfile::TempDir,
    app: Router,
    p: SpeechPaths,
    pid: String,
    bid: String,
    window: Uuid,
}

impl Fixture {
    fn new(source: &str, engine: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let st = AppState::new(temp.path());
        let p = api::paths(&st);
        let pid = super::super::project::new_id();
        let mut project = super::super::project::from_text("Title", source, "Narrator");
        project.settings.lang = "ru".into();
        project.settings.engine = engine.into();
        let block = &mut project.chapters[0].blocks[0];
        let bid = block.id.clone();
        block.active = Some(1);
        block.approved_take = Some(1);
        block.review = "approved".into();
        block.takes.push(super::super::project::Take {
            n: 1,
            file: "original.flac".into(),
            text: block.text.clone(),
            spoken: block.text.clone(),
            ..Default::default()
        });
        storage::save(&p.workspace, &pid, &project).unwrap();
        Self {
            _temp: temp,
            app: crate::app::build_router(st),
            p,
            pid,
            bid,
            window: Uuid::new_v4(),
        }
    }

    fn load(&self) -> (SpeechProject, u64) {
        storage::load_with_revision(&self.p.workspace, &self.pid).unwrap()
    }

    async fn send(
        &self,
        method: &str,
        suffix: &str,
        body: Value,
        window: Uuid,
        agent: bool,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("/projects/{}{}", self.pid, suffix))
            .header(header::HOST, "127.0.0.1")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-speech-window", window.to_string())
            .body(Body::from(body.to_string()))
            .unwrap();
        if agent {
            req.extensions_mut().insert(McpCall);
        }
        let response = self.app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn ipa(&self, method: &str, suffix: &str, body: Value) -> (StatusCode, Value) {
        self.send(
            method,
            &format!("/blocks/{}/ipa-annotations{suffix}", self.bid),
            body,
            self.window,
            false,
        )
        .await
    }

    async fn change(&self, revision: u64, op: Value) -> (StatusCode, Value) {
        self.ipa("POST", "/change", json!({"revision":revision,"change":op}))
            .await
    }
}

fn at(text: &str, word: &str) -> (usize, usize) {
    let start = text[..text.rfind(word).unwrap()].chars().count();
    (start, start + word.chars().count())
}

fn set(text: &str, word: &str, ipa: &str) -> Value {
    let (start, end) = at(text, word);
    json!({"op":"set","start":start,"end":end,"source":word,"ipa":ipa,"language":"ru","notation":"ipa"})
}

#[tokio::test]
async fn saved_layer_survives_editor_copy_without_changing_script_take_or_ordinary_prose() {
    let source = "Свежая мука, [pause 400 ms] а потом настоящую муку.";
    let f = Fixture::new(source, "supertonic");
    let (before, revision) = f.load();
    let old = only_block(&before, &f.bid).unwrap();
    assert_eq!(old.text, source);
    let (status, saved) = f.change(revision, set(source, "муку", "ˈmukʊ")).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["source"], source);
    assert_eq!(saved["capability"]["status"], "unsupported");
    let record = &saved["annotations"][0];
    let id = record["id"].clone();
    assert_eq!(record["source"], "муку");
    assert_eq!(record["state"], "current");
    assert_eq!(record["notation"], "ipa");
    assert_eq!(record["start"], at(source, "муку").0);
    let (current, rev2) = f.load();
    assert_eq!(saved["revision"], rev2);
    assert_eq!(only_block(&current, &f.bid).unwrap(), old);
    assert_eq!(notes(&current, &f.bid).len(), 1);
    let (ok, editor) = f.send("GET", "", json!(null), f.window, false).await;
    assert_eq!(ok, StatusCode::OK);
    assert!(editor.get("pronunciation_annotations").is_none());
    assert_eq!(editor["ipa_annotations"][&f.bid]["source"], source);
    assert_eq!(
        editor["ipa_annotations"][&f.bid]["annotations"][0]["ipa"],
        "ˈmukʊ"
    );
    let (ok, mcp) = f.send("GET", "", json!(null), f.window, true).await;
    assert_eq!(ok, StatusCode::OK);
    assert!(!mcp.to_string().contains("mukʊ"));
    for route in ["", "/preview", "/change", "/trial"] {
        let path = format!("/blocks/{}/ipa-annotations{route}", f.bid);
        let body = match route {
            "/preview" => {
                let mut draft = set(source, "муку", "ˈmukʊ");
                draft.as_object_mut().unwrap().remove("op");
                draft["revision"] = json!(rev2);
                draft
            }
            "/change" => json!({"revision":rev2,"change":{"op":"remove","id":id}}),
            "/trial" => json!({"revision":rev2,"id":id,"take":1}),
            _ => json!(null),
        };
        assert_eq!(
            f.send(
                if route.is_empty() { "GET" } else { "POST" },
                &path,
                body,
                f.window,
                true
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, trial) = f
        .ipa("POST", "/trial", json!({"revision":rev2,"id":id,"take":1}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(trial.get("wire").is_none() && trial.get("token").is_none());
    let mut draft = set(source, "муку", "ˈmukʊ");
    draft.as_object_mut().unwrap().remove("op");
    draft["revision"] = json!(rev2);
    let (status, dry) = f.ipa("POST", "/preview", draft).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dry["status"], "linguistic_only");
    assert!(dry.get("token").is_none() && dry.get("wire").is_none());
    assert_eq!(f.load(), (current.clone(), rev2));

    let dir = f.p.workspace.join(&f.pid).join("exports");
    let (name, _) = super::super::package::pack(&f.p, &f.pid, false).unwrap();
    let bytes = std::fs::read(dir.join(name)).unwrap();
    let (copied, _) = super::super::package::unpack(&f.p, &bytes).unwrap();
    let copy = storage::load(&f.p.workspace, &copied).unwrap();
    assert_eq!(notes(&copy, &f.bid), notes(&current, &f.bid));
    let taken = only_block(&copy, &f.bid).unwrap();
    assert_eq!(taken.text, source);
    assert_eq!(
        crate::text::markup::visible(&taken.text),
        crate::text::markup::visible(source)
    );
    assert!(!taken.text.contains("mukʊ"));
    let (name, _) = super::super::package::pack_mcp(&f.p, &f.pid, false).unwrap();
    let bytes = std::fs::read(dir.join(name)).unwrap();
    let (agent_copy, _) = super::super::package::unpack(&f.p, &bytes).unwrap();
    assert!(storage::load(&f.p.workspace, &agent_copy)
        .unwrap()
        .pronunciation_annotations
        .is_empty());
}

#[tokio::test]
async fn same_words_and_exact_revisions_never_retarget_the_note_and_only_the_owner_can_undo() {
    let source = "Замок, потом замок.";
    let f = Fixture::new(source, "drama3");
    let (_, revision) = f.load();
    let (status, first) = f.change(revision, set(source, "замок", "zɐˈmok")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let r = first["revision"].as_u64().unwrap();
    let undo = first["undo_token"].clone();
    let id = first["annotations"][0]["id"].clone();
    let change = json!({"revision":r,"change":{"op":"undo","token":undo}});
    assert_eq!(
        f.send(
            "POST",
            &format!("/blocks/{}/ipa-annotations/change", f.bid),
            change.clone(),
            Uuid::new_v4(),
            false
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, undone) = f.ipa("POST", "/change", change.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(undone["annotations"], json!([]));
    assert_eq!(
        f.ipa("POST", "/change", change).await.0,
        StatusCode::CONFLICT
    );
    let redo = undone["redo_token"].clone();
    let (status, redone) = f
        .change(
            undone["revision"].as_u64().unwrap(),
            json!({"op":"redo","token":redo}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(redone["annotations"][0]["id"], id);
    assert_eq!(redone["annotations"][0]["start"], at(source, "замок").0);

    let (_, mut whole) = f.send("GET", "", json!(null), f.window, false).await;
    // The first word changes by one combining scalar, not the selected text itself.
    whole["chapters"][0]["blocks"][0]["text"] = json!("За́мок, потом замок.");
    whole["pronunciation_annotations"] = json!({(f.bid.clone()):{"forged":"not the typed layer"}});
    whole["ipa_annotations"] = json!({(f.bid.clone()):[]});
    let (status, updated) = f.send("PUT", "", whole, f.window, true).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert!(updated.get("ipa_annotations").is_none());
    let (status, edited) = f.ipa("GET", "", json!(null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(edited["annotations"][0]["id"], id);
    assert_eq!(edited["annotations"][0]["state"], "needs_reanchor");
    assert_eq!(edited["annotations"][0]["ipa"], "zɐˈmok");
    assert_eq!(
        f.ipa(
            "POST",
            "/trial",
            json!({"revision":edited["revision"],"id":id,"take":1})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let (_, mut whole) = f.send("GET", "", json!(null), f.window, false).await;
    whole["chapters"][0]["blocks"][0]["text"] = json!(source);
    whole["settings"]["engine"] = json!("supertonic");
    let (status, reopened) = f.send("PUT", "", whole, f.window, false).await;
    assert_eq!(status, StatusCode::OK, "{reopened}");
    assert_eq!(
        reopened["ipa_annotations"][&f.bid]["annotations"][0]["state"],
        "current"
    );
    let r = f.load().1;
    assert_eq!(
        f.change(r, set(source, "замок", "ˈzamək")).await.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a new mark cannot overwrite the existing one"
    );
    assert_eq!(f.load().1, r);
    let mut replaced = set(source, "замок", "ˈzamək");
    replaced["id"] = id;
    assert_eq!(
        f.change(r, replaced).await.1["annotations"][0]["ipa"],
        "ˈzamək"
    );
}

#[test]
fn anchors_must_be_complete_speech_words_and_keep_unicode_scalars() {
    let line = "🙂 [pause 400 ms] «майка» и всё: м+уку";
    let (a, b) = at(line, "майка");
    assert!(occurrence(line, a, b, "майка"));
    assert!(!occurrence(line, a, b - 1, "майк"));
    assert!(!occurrence(line, a, b, "майка"));
    let (a, b) = at(line, "м+уку");
    assert!(occurrence(line, a, b, "м+уку"));
    assert!(!occurrence(line, a + 2, b, "уку"));
    assert!(!occurrence("[голос] слово", 1, 6, "голос"));
    assert!(!occurrence("пол-слова", 4, 9, "слова"));
    assert_eq!(ipa_annotation_vowel("замок", "zɐˈmok"), Some(1));
    assert_eq!(ipa_annotation_vowel("замок", "ˈzamək"), Some(0));
    assert!(ipa_annotation_vowel("замок слово", "ˈzaməkslovə").is_none());
    assert!(ipa_annotation_vowel("замок", "<|phoneme_start|>ˈzamək").is_none());
}
