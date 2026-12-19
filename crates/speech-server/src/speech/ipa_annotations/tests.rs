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
        let (status, bytes) = self.send_bytes(method, suffix, body, window, agent).await;
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn send_bytes(
        &self,
        method: &str,
        suffix: &str,
        body: Value,
        window: Uuid,
        agent: bool,
    ) -> (StatusCode, axum::body::Bytes) {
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
        (status, bytes)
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

    async fn import(&self, archive: &[u8], mcp: bool) -> (StatusCode, Value) {
        let token = "local-ipanote-archive";
        let mut body = format!("--{token}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.speechproj\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        body.extend_from_slice(archive);
        body.extend_from_slice(format!("\r\n--{token}--\r\n").as_bytes());
        let mut req = Request::builder()
            .method("POST")
            .uri("/speechproj/import")
            .header(header::HOST, "127.0.0.1")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={token}"),
            )
            .header("x-speech-window", self.window.to_string())
            .body(Body::from(body))
            .unwrap();
        if mcp {
            req.extensions_mut().insert(McpCall);
        }
        let response = self.app.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let value = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&value).unwrap())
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
async fn an_unverified_engine_does_not_advertise_manual_annotation() {
    let text = "Я увидел новый замок.";
    let f = Fixture::new(text, crate::engines::models::DRAMA_TTS);
    let (status, info) = f.ipa("GET", "", json!(null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["capability"]["manual_annotation"], false);
    assert_eq!(info["capability"]["status"], "unsupported");
    assert!(info["capability"]["profile"].is_null());
    assert_eq!(info["proposal"]["available"], true);
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires a separately verified local experimental Drama IPC DLL; never loads the DLL"]
async fn actual_verified_drama_profile_allows_authoring_before_a_saved_take() {
    let text = "Я увидел новый замок.";
    let f = Fixture::new(text, crate::engines::models::DRAMA_TTS);
    let (mut project, _) = f.load();
    let block = &mut project.chapters[0].blocks[0];
    block.active = None;
    block.approved_take = None;
    block.takes.clear();
    block.review.clear();
    storage::save(&f.p.workspace, &f.pid, &project).unwrap();
    let installed = crate::engines::models::drama_dll(&f.p.models_root);
    std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
    let verified = std::env::var_os("SPEECH_TEST_VERIFIED_DRAMA_DLL")
        .expect("provide the exact locally verified experimental DLL");
    std::fs::copy(verified, installed).unwrap();
    let revision = f.load().1;
    let (status, info) = f.ipa("GET", "", json!(null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["capability"]["manual_annotation"], true);
    assert_eq!(info["capability"]["status"], "unsupported");
    assert_eq!(info["capability"]["profile"], PROFILE);

    let mut draft = set(text, "замок", "zɐˈmok");
    draft.as_object_mut().unwrap().remove("op");
    draft["revision"] = json!(revision);
    let (status, preview) = f.ipa("POST", "/preview", draft).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["status"], "linguistic_only");
    assert!(preview.get("wire").is_none() && preview.get("token").is_none());
    let (status, note) = f.change(revision, set(text, "замок", "zɐˈmok")).await;
    assert_eq!(status, StatusCode::OK, "{note}");
    let id = &note["annotations"][0]["id"];
    let revision = note["revision"].as_u64().unwrap();
    let (mut saved, saved_revision) = f.load();
    assert_eq!(revision, saved_revision);
    let block = only_block(&saved, &f.bid).unwrap();
    assert_eq!(block.text, text);
    assert!(block.active.is_none() && block.approved_take.is_none() && block.takes.is_empty());
    let (status, unavailable) = f
        .ipa(
            "POST",
            "/trial",
            json!({"revision": revision,"take":1,"id":id}),
        )
        .await;
    assert!(!status.is_success());
    assert!(unavailable.get("wire").is_none() && unavailable.get("token").is_none());
    saved.settings.engine = "supertonic".into();
    storage::save(&f.p.workspace, &f.pid, &saved).unwrap();
    let (status, info) = f.ipa("GET", "", json!(null)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["capability"]["manual_annotation"], false);
    assert_eq!(&info["annotations"][0]["id"], id);
    assert_eq!(info["source"], text);
}

#[tokio::test]
async fn saved_layer_survives_editor_copy_without_changing_script_take_or_ordinary_prose() {
    let source = "Свежая мука, [pause 400 ms] а потом настоящую муку.";
    let f = Fixture::new(source, "supertonic");
    let (before, revision) = f.load();
    let fingerprint =
        super::super::director_review::fingerprint(&f.p, &f.pid, &before, &[]).unwrap();
    let old = only_block(&before, &f.bid).unwrap();
    assert_eq!(old.text, source);
    let dir = f.p.workspace.join(&f.pid).join("exports");
    let (public_name, _) = super::super::package::pack(&f.p, &f.pid, false).unwrap();
    let public_path = dir.join(&public_name);
    let public_bytes = std::fs::read(&public_path).unwrap();
    assert!(super::super::package::mcp_export_visible(&public_path));
    let (status, saved) = f.change(revision, set(source, "муку", "ˈmukʊ")).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["source"], source);
    assert!(
        saved.get("capability").is_none(),
        "manual save cannot calculate engine capability"
    );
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
    assert_eq!(
        super::super::director_review::fingerprint(&f.p, &f.pid, &current, &[]).unwrap(),
        fingerprint
    );
    assert_eq!(
        f.ipa("GET", "", json!(null)).await.1["capability"]["status"],
        "unsupported"
    );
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

    let (name, _) = super::super::package::pack(&f.p, &f.pid, false).unwrap();
    assert_ne!(name, public_name);
    assert!(name.starts_with("private-pronunciation-"));
    assert_eq!(std::fs::read(&public_path).unwrap(), public_bytes);
    assert!(super::super::package::mcp_export_visible(&public_path));
    let reserved = dir.join("private-pronunciation-clean-bytes.speechproj");
    std::fs::write(&reserved, &public_bytes).unwrap();
    assert!(!super::super::package::mcp_export_visible(&reserved));
    let bytes = std::fs::read(dir.join(&name)).unwrap();
    let renamed = dir.join("renamed.speechproj");
    std::fs::write(&renamed, &bytes).unwrap();
    assert!(!super::super::package::mcp_export_visible(&renamed));
    let private_download = format!("/exports/{name}");
    let (status, owner_zip) = f
        .send_bytes("GET", &private_download, json!(null), f.window, false)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(owner_zip.as_ref(), bytes);
    assert_eq!(
        f.send("GET", &private_download, json!(null), f.window, true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert!(f
        .send("GET", "/exports", json!(null), f.window, false)
        .await
        .1["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["file"] == name));
    assert!(!f
        .send("GET", "/exports", json!(null), f.window, true)
        .await
        .1["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["file"] == name));
    let dest = f._temp.path().join("requested-copy.speechproj");
    let copy_req = json!({"file":name,"path":dest});
    assert_eq!(
        f.send("POST", "/save-export", copy_req.clone(), f.window, true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert!(!dest.exists());
    assert_eq!(
        f.send("POST", "/save-export", copy_req, f.window, false)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    assert_eq!(f.import(&bytes, true).await.0, StatusCode::BAD_REQUEST);
    let (status, copied) = f.import(&bytes, false).await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let copy = storage::load(&f.p.workspace, copied["project_id"].as_str().unwrap()).unwrap();
    assert_eq!(notes(&copy, &f.bid), notes(&current, &f.bid));
    let taken = only_block(&copy, &f.bid).unwrap();
    assert_eq!(taken.text, source);
    assert_eq!(
        crate::text::markup::visible(&taken.text),
        crate::text::markup::visible(source)
    );
    assert!(!taken.text.contains("mukʊ"));
    let (name, _) = super::super::package::pack_mcp(&f.p, &f.pid, false).unwrap();
    assert!(f
        .send("GET", "/exports", json!(null), f.window, true)
        .await
        .1["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["file"] == name));
    let bytes = std::fs::read(dir.join(&name)).unwrap();
    let (status, download) = f
        .send_bytes(
            "GET",
            &format!("/exports/{name}"),
            json!(null),
            f.window,
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(download.as_ref(), bytes);
    let (status, copied) = f.import(&bytes, true).await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    assert!(
        storage::load(&f.p.workspace, copied["project_id"].as_str().unwrap())
            .unwrap()
            .pronunciation_annotations
            .is_empty()
    );
}

#[tokio::test]
async fn structural_remove_and_undo_keep_the_same_anchor_but_exports_omit_orphans() {
    let text = "Скажи орган.";
    let f = Fixture::new(text, "drama3");
    let (_, r) = f.load();
    let (status, saved) = f.change(r, set(text, "орган", "ɐrˈɡan")).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, before) = f.send("GET", "", json!(null), f.window, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        before["ipa_annotations"][&f.bid]["annotations"][0]["id"],
        saved["annotations"][0]["id"]
    );
    let mut removed = before.clone();
    let block = &removed["chapters"][0]["blocks"][0];
    let mut unrelated = block.clone();
    unrelated["id"] = json!("not-the-same-id");
    removed["chapters"][0]["blocks"] = json!([unrelated]);
    let (status, after) = f.send("PUT", "", removed, f.window, false).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert!(after.get("ipa_annotations").is_none());
    assert_eq!(f.load().0.pronunciation_annotations[&f.bid].len(), 1);
    assert_eq!(f.ipa("GET", "", json!(null)).await.0, StatusCode::NOT_FOUND);
    let (file, _) = super::super::package::pack(&f.p, &f.pid, false).unwrap();
    let bytes = std::fs::read(f.p.workspace.join(&f.pid).join("exports").join(file)).unwrap();
    let (copy, _) = super::super::package::unpack(&f.p, &bytes).unwrap();
    assert!(storage::load(&f.p.workspace, &copy)
        .unwrap()
        .pronunciation_annotations
        .is_empty());
    let (status, restored) = f.send("PUT", "", before, f.window, false).await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    let mark = &restored["ipa_annotations"][&f.bid]["annotations"][0];
    assert_eq!(mark["id"], saved["annotations"][0]["id"]);
    assert_eq!(mark["state"], "current");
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

#[tokio::test]
async fn combining_stress_in_the_selected_word_requires_explicit_reanchor_to_the_new_spelling() {
    let f = Fixture::new("Хлопок рос на поле.", "drama3");
    let (initial, revision) = f.load();
    let (status, saved) = f
        .change(revision, set("Хлопок рос на поле.", "Хлопок", "ˈxlopək"))
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let id = &saved["annotations"][0]["id"];
    let edited = "Хло́пок рос на поле.";
    let (_, mut whole) = f.send("GET", "", json!(null), f.window, false).await;
    whole["chapters"][0]["blocks"][0]["text"] = json!(edited);
    let (status, project) = f.send("PUT", "", whole, f.window, false).await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let stale = &project["ipa_annotations"][&f.bid]["annotations"][0];
    assert_eq!(&stale["id"], id);
    assert_eq!(stale["state"], "needs_reanchor");
    assert_eq!(stale["trial_eligible"], false);
    let rev = f.load().1;
    let mut mark = set(edited, "Хло́пок", "ˈxlopək");
    mark["id"] = id.clone();
    let (status, anchored) = f.change(rev, mark).await;
    assert_eq!(status, StatusCode::OK, "{anchored}");
    let notes = anchored["annotations"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(&notes[0]["id"], id);
    assert_eq!(notes[0]["state"], "current");
    assert_eq!(notes[0]["end"], "Хло́пок".chars().count());
    assert_eq!(notes[0]["vowel"], 0);
    let (reopened, _) = f.load();
    let original = only_block(&initial, &f.bid).unwrap();
    let block = only_block(&reopened, &f.bid).unwrap();
    assert_eq!(block.text, edited);
    assert_eq!(block.active, original.active);
    assert_eq!(block.approved_take, original.approved_take);
    assert_eq!(
        serde_json::to_value(&block.takes).unwrap(),
        serde_json::to_value(&original.takes).unwrap()
    );
}

fn selection(text: &str, needle: &str) -> Value {
    let (a, b) = at(text, needle);
    json!({"start":a,"end":b,"source":needle})
}

fn whole_selection(text: &str) -> Value {
    json!({"start":0,"end":text.chars().count(),"source":text})
}

#[tokio::test]
async fn ipa_annotations_proposal_preserves_markup_foreign_spans_and_the_authored_occurrence() {
    let text = "Ма́ма, [мама] [[ма́ма]] <слово> [pause 300 ms] Hello, потом ма́ма.";
    let f = Fixture::new(text, "supertonic");
    let (_, r) = f.load();
    let (_, manual) = f.change(r, set(text, "ма́ма", "ˈmamə")).await;
    let r = manual["revision"].as_u64().unwrap();
    let saved = f.load();
    let (status, result) = f
        .ipa(
            "POST",
            "/suggest",
            json!({"revision":r,"selection":whole_selection(text)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["status"], "linguistic_only");
    assert!(result.get("wire").is_none() && result.get("token").is_none());
    let parts = result["pieces"].as_array().unwrap();
    let reconstructed: String = parts
        .iter()
        .map(|p| p["source"].as_str().unwrap())
        .collect();
    assert_eq!(reconstructed, text);
    let recognized = parts.iter().find(|p| p["source"] == "Ма́ма").unwrap();
    assert_eq!(recognized["status"], "candidate");
    for word in ["мама", "слово", "ма́ма"] {
        for held in parts.iter().filter(|piece| piece["source"] == word) {
            assert_eq!(held["status"], "preserved", "{held}");
            assert!(held.get("ipa").is_none());
        }
    }
    assert!(parts
        .iter()
        .filter(|p| p["source"] == "Hello")
        .all(|p| p.get("ipa").is_none()));
    let selected = selection("[мама]", "мама");
    let a = text[..text.find("[мама]").unwrap()].chars().count()
        + selected["start"].as_u64().unwrap() as usize;
    let inside = json!({"start":a,"end":a+4,"source":"мама"});
    let (status, held) = f
        .ipa("POST", "/suggest", json!({"revision":r,"selection":inside}))
        .await;
    assert_eq!(status, StatusCode::OK, "{held}");
    assert_eq!(held["pieces"][0]["status"], "preserved");
    assert!(held["pieces"][0].get("ipa").is_none());
    assert_eq!(f.load(), saved);
    assert_eq!(
        f.ipa(
            "POST",
            "/suggest",
            json!({"revision":r+1,"selection":whole_selection(text)})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // Client input cannot masquerade as a trusted parser receipt.
    assert_eq!(
        f.send_bytes(
            "POST",
            &format!("/blocks/{}/ipa-annotations/suggest", f.bid),
            json!({"revision":r,"selection":whole_selection(text),"parsed_plus":[]}),
            f.window,
            false
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    for text in [
        "Скажи <|phoneme_start|>ˈmamə<|phoneme_end|> ещё раз.",
        "Скажи [lang:uk] Ма́ма поруч була.",
    ] {
        let f = Fixture::new(text, "supertonic");
        let r = f.load().1;
        let scoped = if text.contains("[lang:uk]") {
            selection(text, "Ма́ма")
        } else {
            whole_selection(text)
        };
        let (status, held) = f
            .ipa("POST", "/suggest", json!({"revision":r,"selection":scoped}))
            .await;
        assert_eq!(status, StatusCode::OK, "{held}");
        assert!(held["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p.get("ipa").is_none()));
    }
    let (_, mut editor) = f.send("GET", "", json!(null), f.window, false).await;
    for lang in ["auto", "zh"] {
        editor["settings"]["lang"] = json!(lang);
        editor["chapters"][0]["blocks"][0]["lang"] = json!("");
        let (status, changed) = f.send("PUT", "", editor.clone(), f.window, false).await;
        assert_eq!(status, StatusCode::OK, "{changed}");
        let r = f.load().1;
        assert_eq!(
            f.ipa(
                "POST",
                "/suggest",
                json!({"revision":r,"selection":whole_selection(text)})
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}

#[tokio::test]
async fn ipa_word_stress_hints_are_anchored_never_persisted_and_never_override_author_choices() {
    let text = "На холме замок, на двери замок; мука́ и муку. стёкла, стекла, м+ука, чёрно-бёлый, свётло-зелёный.";
    let f = Fixture::new(text, "supertonic");
    let original = f.load();
    let r = original.1;
    let (_, plain) = f
        .ipa(
            "POST",
            "/suggest",
            json!({"revision":r,"selection":whole_selection(text)}),
        )
        .await;
    assert!(plain["stress_sources"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["status"] == "not_requested"));
    let (status, result) = f.ipa("POST", "/suggest",
        json!({"revision":r,"selection":whole_selection(text),"include_local_stress_hints":true})).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["stress_sources"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["status"] == "unavailable"));
    assert_eq!(plain["pieces"], result["pieces"]);
    let pieces = result["pieces"].as_array().unwrap();
    let reconstructed: String = pieces
        .iter()
        .map(|p| p["source"].as_str().unwrap())
        .collect();
    assert_eq!(reconstructed, text);
    let castles: Vec<_> = pieces.iter().filter(|p| p["source"] == "замок").collect();
    assert_eq!(castles.len(), 2);
    assert_ne!(castles[0]["start"], castles[1]["start"]);
    for castle in castles {
        let hint = &castle["stress_hint"];
        assert_eq!(hint["status"], "alternatives", "{castle}");
        assert_eq!(hint["candidates"][0]["display"], "за́мок");
        assert_eq!(hint["candidates"][1]["display"], "замо́к");
        assert!(castle.get("ipa").is_none());
    }
    let named = |word| pieces.iter().find(|p| p["source"] == word).unwrap();
    assert_eq!(named("мука́")["stress_hint"]["written_vowels"], json!([1]));
    assert_eq!(named("м+ука")["stress_hint"]["written_vowels"], json!([0]));
    assert_eq!(
        named("муку")["stress_hint"]["candidates"][1]["display"],
        "муку́"
    );
    assert_eq!(named("стекла")["stress_hint"]["status"], "unknown");
    for word in ["стёкла", "чёрно-бёлый", "свётло-зелёный"] {
        let hint = &named(word)["stress_hint"];
        assert_eq!(hint["status"], "manual", "{hint}");
        assert!(hint.get("candidates").is_none());
        assert!(!hint["yo_vowels"].as_array().unwrap().is_empty());
    }
    let current = f.ipa("GET", "", json!(null)).await.1;
    assert_eq!(current["source"], text);
    assert_eq!(current["annotations"], json!([]));
    assert_eq!(f.load(), original);
    let (status, changed)=f.ipa("POST","/suggest",json!({"revision":r+1,"selection":whole_selection(text),"include_local_stress_hints":true})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(changed.get("stress_sources").is_none());
    // The exact target, not any content outside it, is included in an answer.
    let one = selection(text, "муку");
    let (_, projected) = f
        .ipa("POST", "/suggest", json!({"revision":r,"selection":one}))
        .await;
    assert_eq!(projected["pieces"].as_array().unwrap().len(), 1);
    assert_eq!(projected["pieces"][0]["source"], "муку");
    assert!(!projected.to_string().contains("на двери"));
}

#[tokio::test]
async fn ipa_annotations_explicit_batch_is_atomic_and_undo_does_not_remove_an_existing_note() {
    let text = "Ма́ма, потом ма́ма.";
    let f = Fixture::new(text, "supertonic");
    let mut first = whole_selection("Ма́ма");
    first["ipa"] = json!("ˈmamə");
    let mut last = selection(text, "ма́ма");
    last["ipa"] = json!("ˈmamə");
    let r = f.load().1;
    let (status, saved) = f.change(r, json!({"op":"set_batch","marks":[first]})).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let original = saved["annotations"].clone();
    let r = f.load().1;
    let (status, _) = f
        .change(r, json!({"op":"set_batch","marks":[last,first]}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(f.load().1, r);
    let (status, saved) = f.change(r, json!({"op":"set_batch","marks":[last]})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["annotations"].as_array().unwrap().len(), 2);
    let (_, undone) = f
        .change(
            saved["revision"].as_u64().unwrap(),
            json!({"op":"undo","token":saved["undo_token"]}),
        )
        .await;
    assert_eq!(undone["annotations"], original);
}

#[tokio::test]
async fn ipa_annotations_roundtrip_every_audited_candidate_including_hard_l_without_admitting_it_to_drama(
) {
    let forms: Vec<_> = speech_ipa_proposal::audited_readings().collect();
    assert!(forms.len() >= 24);
    let mut held = Vec::new();
    for group in forms.chunks(8) {
        let words: Vec<String> = group
            .iter()
            .map(|(word, expected)| {
                let mut index = 0;
                let mut out = String::new();
                for c in word.chars() {
                    out.push(c);
                    if "аеёиоуыэюя".contains(c) {
                        if index == *expected {
                            out.push('\u{0301}');
                        }
                        index += 1;
                    }
                }
                out
            })
            .collect();
        let line = words.join(", ") + ".";
        let f = Fixture::new(&line, "drama3");
        let r = f.load().1;
        let (status, proposal) = f
            .ipa(
                "POST",
                "/suggest",
                json!({"revision":r,"selection":whole_selection(&line)}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{proposal}");
        let candidates: Vec<_> = proposal["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|piece| piece.get("ipa").is_some())
            .collect();
        assert_eq!(candidates.len(), words.len(), "{proposal}");
        let marks=candidates.iter().map(|piece|json!({
            "start":piece["start"],"end":piece["end"],"source":piece["source"],"ipa":piece["ipa"]
        })).collect::<Vec<_>>();
        let (status, result) = f.change(r, json!({"op":"set_batch","marks":marks})).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let (status, reopened) = f.ipa("GET", "", json!(null)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reopened["source"], line);
        let notes = reopened["annotations"].as_array().unwrap();
        assert_eq!(notes.len(), words.len());
        for (note, candidate) in notes.iter().zip(candidates) {
            assert_eq!(note["ipa"], candidate["ipa"]);
            assert_eq!(note["source"], candidate["source"]);
            assert_eq!(note["state"], "current");
            if note["ipa"].as_str().unwrap().contains('ɫ') {
                held.push(note["source"].as_str().unwrap().to_owned());
                assert_eq!(note["trial_eligible"], false);
                let (status, trial) = f
                    .ipa(
                        "POST",
                        "/trial",
                        json!({"id":note["id"],"revision":reopened["revision"],"take":1}),
                    )
                    .await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
                assert_eq!(trial["error"], "ipa_annotations_unsupported");
                assert!(trial.get("wire").is_none());
            }
        }
    }
    for word in ["ё́лка", "сто́л", "сло́во", "хло́пок", "хлопо́к"] {
        assert!(held.contains(&word.to_owned()), "{held:?}");
    }
    // The linguistic allowlist did not widen the local Drama experiment.
    assert!(ipa_annotation_trial_shape("слово", "ˈslovə"));
    assert!(!ipa_annotation_trial_shape("слово", "ˈsɫovə"));
}

#[tokio::test]
async fn ipa_annotations_manual_and_batch_share_whole_word_boundaries() {
    for word in ["ма́ма_дом", "ма́ма'дом", "ма́ма’дом", "ма́ма\u{00ad}дом"]
    {
        let line = format!("Скажи {word}.");
        let f = Fixture::new(&line, "supertonic");
        let r = f.load().1;
        let op = set(&line, "ма́ма", "ˈmamə");
        assert_eq!(
            f.change(r, op.clone()).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{word}"
        );
        let mut mark = op;
        mark.as_object_mut().unwrap().remove("op");
        assert_eq!(
            f.change(r, json!({"op":"set_batch","marks":[mark]}))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{word}"
        );
        assert_eq!(f.load().1, r);
    }
}

#[tokio::test]
async fn drama3_profile_drafts_only_supplement_exact_unlisted_russian_words() {
    let text = "Сначала луна, потом луна́ и мука́.";
    for engine in ["drama3", "supertonic"] {
        let f = Fixture::new(text, engine);
        let original = f.load();
        let r = original.1;
        let (_, answer) = f
            .ipa(
                "POST",
                "/suggest",
                json!({
                    "revision":r,"selection":whole_selection(text)
                }),
            )
            .await;
        let pieces = answer["pieces"].as_array().unwrap();
        let word = |spelling: &str| pieces.iter().find(|p| p["source"] == spelling).unwrap();
        assert_eq!(word("мука́")["status"], "candidate"); // ordinary audited reading wins
        if engine == "drama3" {
            assert_eq!(word("луна")["status"], "needs_stress");
            assert_eq!(word("луна")["choices"], json!([0, 1]));
            assert_eq!(word("луна́")["status"], "profile_draft");
            assert_eq!(
                word("луна́")["origin"],
                speech_ipa_proposal::drama3::PROVIDER
            );
            assert_eq!(word("луна́")["vowel"], 1);
            assert!(!word("луна́")["ipa"].as_str().unwrap().is_empty());
            assert!(word("луна́").get("wire").is_none());
            // The later accented occurrence begins with the same four scalars.
            // Reuse the exact earlier range returned by the editor, not a substring search.
            let first = word("луна");
            let exact =
                json!({"start":first["start"], "end":first["end"], "source":first["source"]});
            let mut choice = exact.clone();
            choice["vowel"] = json!(0);
            let (status, picked) = f
                .ipa(
                    "POST",
                    "/suggest",
                    json!({
                        "revision":r, "selection":exact, "choices":[choice]
                    }),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{picked}");
            assert_eq!(picked["pieces"][0]["status"], "profile_draft", "{picked}");
            assert_eq!(picked["pieces"][0]["vowel"], 0);
            assert_ne!(picked["pieces"][0]["ipa"], word("луна́")["ipa"]);
            assert!(!picked.to_string().contains("<|phoneme"));
            assert_eq!(
                f.ipa(
                    "POST",
                    "/suggest",
                    json!({
                        "revision":r+1, "selection":exact
                    })
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
        } else {
            assert_eq!(word("луна")["status"], "unsupported");
            assert_eq!(word("луна́")["status"], "unsupported");
        }
        assert_eq!(f.load(), original); // unchanged source, approved take, notes and revision
    }
    let text = "Тут луна́, потом лун+а и ООН.";
    let f = Fixture::new(text, "drama3");
    let r = f.load().1;
    let (_, note) = f.change(r, set(text, "луна́", "luˈna")).await;
    let saved = f.load();
    let (_, held) = f
        .ipa(
            "POST",
            "/suggest",
            json!({
                "revision":note["revision"],"selection":whole_selection(text)
            }),
        )
        .await;
    for (word, status) in [
        ("луна́", "preserved"),
        ("лун+а", "unsupported"),
        ("ООН", "unsupported"),
    ] {
        let piece = held["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["source"] == word)
            .unwrap();
        assert_eq!(piece["status"], status, "{piece}");
        assert!(piece.get("ipa").is_none());
    }
    assert_eq!(f.load(), saved);
}

#[tokio::test]
async fn ipa_annotations_agent_proposal_is_scoped_and_private_over_real_streamable_http() {
    const CHILD: &str = "SPEECH_TEST_PROPOSAL_MCP_NESTED";
    if std::env::var_os(CHILD).is_none() {
        let result=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","speech::ipa_annotations::tests::ipa_annotations_agent_proposal_is_scoped_and_private_over_real_streamable_http","--nocapture"])
            .env(CHILD,"1").output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let text = "Ма́ма, потом ма́ма луна́.";
    let f = Fixture::new(text, "drama3");
    let original = f.load();
    let r = original.1;
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    let app = f.app.clone();
    let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let rpc = |method: &str, params: Value| {
        client
            .post(format!("http://{address}/mcp"))
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
    };
    let call = |name: &str, arguments: Value| {
        rpc("tools/call", json!({"name":name,"arguments":arguments}))
    };
    let tool = |name: &str, args: Value| {
        let sent = call(name, args);
        async move {
            let response = sent.await.unwrap();
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            response.json::<Value>().await.unwrap()
        }
    };
    let tools: Value = rpc("tools/list", json!({}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for name in [
        "block_ipa_suggest_request",
        "block_ipa_suggest_generate",
        "block_ipa_suggest_status",
    ] {
        assert!(tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == name));
    }
    let (tx, mut steps) = tokio::sync::mpsc::channel(16);
    let _visible = crate::app::agent::follow_agent_steps(tx);
    let selected = selection(text, "ма́ма луна́");
    let proposed = tool(
        "block_ipa_suggest_request",
        json!({"pid":f.pid,"bid":f.bid,"revision":r,"selection":selected}),
    )
    .await;
    let pending = &proposed["result"]["structuredContent"];
    assert_eq!(pending["status"], "awaiting_author");
    assert!(!proposed.to_string().contains("ма́ма"));
    let request_id = pending["request_id"].clone();
    let args = json!({"pid":f.pid,"bid":f.bid,"revision":r,"request_id":request_id});
    assert_eq!(
        tool("block_ipa_suggest_generate", args.clone()).await["result"]["isError"],
        true
    );
    let before = tool("block_ipa_suggest_status", args.clone()).await;
    assert_eq!(
        before["result"]["structuredContent"]["status"],
        "awaiting_author"
    );
    let other = json!({"revision":r,"selection":whole_selection(text)});
    assert_eq!(
        f.ipa("POST", "/agent/pending", other).await.1["requests"],
        json!([])
    );
    let local = json!({"revision":r,"selection":selected});
    let (_, permit) = f.ipa("POST", "/agent/pending", local.clone()).await;
    assert_eq!(
        permit["requests"][0]["display_code"],
        pending["display_code"]
    );
    assert!(!permit.to_string().contains(request_id.as_str().unwrap()));
    let mut approve = local;
    approve["public_id"] = permit["requests"][0]["public_id"].clone();
    // The server commits authorization even if the HTTP acknowledgement is lost.
    let _lost_ack = f.ipa("POST", "/agent/allow", approve.clone()).await;
    let recovered = f
        .ipa(
            "POST",
            "/agent/pending",
            json!({"revision":r,"selection":selected}),
        )
        .await
        .1;
    assert_eq!(recovered["requests"][0]["state"], "approved");
    assert_eq!(recovered["requests"][0]["public_id"], approve["public_id"]);
    let author_path = format!("/blocks/{}/ipa-annotations/agent", f.bid);
    let other_window = Uuid::new_v4();
    assert_eq!(
        f.send(
            "POST",
            &format!("{author_path}/pending"),
            json!({"revision":r,"selection":selected}),
            other_window,
            false
        )
        .await
        .1["requests"],
        json!([])
    );
    assert_eq!(
        f.send(
            "POST",
            &format!("{author_path}/allow"),
            approve.clone(),
            other_window,
            false
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        f.ipa("POST", "/agent/allow", approve.clone()).await.1,
        json!({"approved":true})
    );
    let mut try_upgrade = approve.clone();
    try_upgrade["include_local_stress_hints"] = json!(true);
    assert_eq!(
        f.ipa("POST", "/agent/allow", try_upgrade).await.0,
        StatusCode::NOT_FOUND
    );
    let mut forged = args.clone();
    forged["include_local_stress_hints"] = json!(true);
    assert_eq!(
        tool("block_ipa_suggest_generate", forged).await["result"]["isError"],
        true
    );
    assert_eq!(
        tool("block_ipa_suggest_generate", args.clone()).await["result"]["structuredContent"]
            ["status"],
        "ready"
    );
    assert_eq!(
        tool("block_ipa_suggest_generate", args.clone()).await["result"]["isError"],
        true
    );
    let read = tool("block_ipa_suggest_status", args.clone()).await;
    let proposal = &read["result"]["structuredContent"]["proposal"];
    assert_eq!(proposal["status"], "linguistic_only");
    assert_eq!(proposal["pieces"][0]["source"], "ма́ма");
    assert_eq!(proposal["pieces"][0]["status"], "candidate");
    let broader = proposal["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["source"] == "луна́")
        .unwrap();
    assert_eq!(broader["status"], "profile_draft");
    assert_eq!(broader["origin"], speech_ipa_proposal::drama3::PROVIDER);
    assert!(!proposal.to_string().contains("<|phoneme"));
    assert_eq!(proposal["pieces"][0]["stress_hint"]["status"], "manual");
    assert_eq!(proposal["stress_sources"][0]["status"], "not_requested");
    assert!(proposal.get("wire").is_none());
    assert!(!read.to_string().contains("потом"));
    // Each protected call, including a batch wrapping one, stays out of the
    // shared Assistant activity stream.
    let tx: Value = rpc(
        "tools/call",
        json!({"name":"studio_batch","arguments":{"calls":[
            {"name":"block_ipa_suggest_status","arguments":args}
        ]}}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        tx["result"]["structuredContent"]["calls"][0]["result"]["status"],
        "ready"
    );
    assert!(matches!(
        steps.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    assert_eq!(
        f.ipa("POST", "/agent/revoke", approve).await.1,
        json!({"revoked":true})
    );
    assert_eq!(
        tool("block_ipa_suggest_status", args).await["result"]["isError"],
        true
    );
    assert_eq!(f.load(), original);
    // A new request can also be withdrawn after an unknown allow response,
    // without generating a result or receiving any owner acknowledgement.
    let proposed = tool(
        "block_ipa_suggest_request",
        json!({"pid":f.pid,"bid":f.bid,"revision":r,"selection":selected}),
    )
    .await;
    let cap = proposed["result"]["structuredContent"]["request_id"].clone();
    let notes = f
        .ipa(
            "POST",
            "/agent/pending",
            json!({"revision":r,"selection":selected}),
        )
        .await
        .1;
    let withdrawal =
        json!({"revision":r,"selection":selected,"public_id":notes["requests"][0]["public_id"]});
    let _lost_ack = f.ipa("POST", "/agent/allow", withdrawal.clone()).await;
    assert_eq!(
        f.ipa("POST", "/agent/revoke", withdrawal).await.1,
        json!({"revoked":true})
    );
    assert_eq!(
        tool(
            "block_ipa_suggest_status",
            json!({"pid":f.pid,"bid":f.bid,"revision":r,"request_id":cap})
        )
        .await["result"]["isError"],
        true
    );
    let requested = tool(
        "block_ipa_suggest_request",
        json!({"pid":f.pid,"bid":f.bid,"revision":r,"selection":selected}),
    )
    .await;
    let id = requested["result"]["structuredContent"]["request_id"].clone();
    let opts = f
        .ipa(
            "POST",
            "/agent/pending",
            json!({"revision":r,"selection":selected}),
        )
        .await
        .1;
    let requested_scope = json!({"revision":r,"selection":selected,"public_id":opts["requests"][0]["public_id"],
        "include_local_stress_hints":true});
    assert_eq!(
        f.ipa("POST", "/agent/allow", requested_scope).await.1,
        json!({"approved":true})
    );
    let params = json!({"pid":f.pid,"bid":f.bid,"revision":r,"request_id":id});
    assert_eq!(
        tool("block_ipa_suggest_generate", params.clone()).await["result"]["structuredContent"]
            ["status"],
        "ready"
    );
    let with_opt_in = tool("block_ipa_suggest_status", params).await;
    let actual = &with_opt_in["result"]["structuredContent"]["proposal"];
    let gui_scope = f
        .ipa(
            "POST",
            "/suggest",
            json!({"revision":r,"selection":selected,"include_local_stress_hints":true}),
        )
        .await
        .1;
    assert_eq!(actual, &gui_scope);
    assert_eq!(actual["stress_sources"][0]["status"], "no_unmarked_words");
    assert!(!with_opt_in.to_string().contains("потом"));
    assert_eq!(f.load(), original);
    let legal = client
        .get(format!("http://{address}/about/ipa-notices"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for expected in ["Apache License", "Copyright 2026", "DATA_LICENSES.md"] {
        assert!(legal.contains(expected));
    }
    server.abort();
}
