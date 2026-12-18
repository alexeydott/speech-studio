use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, Method, Request},
    Router,
};
use tower::ServiceExt;
use uuid::Uuid;

use crate::speech::project::{from_lines, Take};

const WINDOW: &str = "a4be9936-ef7f-468b-93bd-fe7ad5de0b6c";
const FIRST: &str = "муку муку.";
const STALE: &str = "муку?";

fn mark(line: &str, from: usize, ipa: &str) -> ipa_annotations::Annotation {
    serde_json::from_value(json!({
        "id": Uuid::new_v4().to_string(), "start":from, "end":from+4,
        "source":"муку","ipa":ipa,"language":"ru","notation":"ipa",
        "line_hash":blake3::hash(line.as_bytes()).to_hex().to_string(),
    })).unwrap()
}

struct Fixture {
    _temp: tempfile::TempDir,
    workspace: std::path::PathBuf,
    app: Router,
    pid: String,
    first: String,
    stale: String,
    plain: String,
    file: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let st = AppState::new(temp.path());
        let workspace = st.workspace.clone();
        let pid = new_id();
        let mut project = from_lines("Copies", "муку муку.\nмуку?\nОбычная строка.", "Narrator");
        project.settings.lang = "ru".into();
        let b = &mut project.chapters[0].blocks[0];
        let first = b.id.clone();
        let filename = format!("{}-1.flac", b.id);
        b.takes.push(Take { n: 1, file: filename.clone(), bytes: 9, seed: 53, key: "saved".into(), ..Default::default() });
        b.active = Some(1);
        b.pinned = Some(1);
        b.approved_take = Some(1);
        b.review = "approved".into();
        b.match_previous = true;
        b.direction = "quietly".into();
        b.params = Some(Default::default());
        b.seed_override = BlockSeed::Number(714);
        let stale = project.chapters[0].blocks[1].id.clone();
        let plain = project.chapters[0].blocks[2].id.clone();
        project.pronunciation_annotations.insert(first.clone(), vec![mark(FIRST, 0, "ˈmukʊ"), mark(FIRST, 5, "muˈku")]);
        project.pronunciation_annotations.insert(stale.clone(), vec![mark("муку.", 0, "ˈmukʊ")]);
        storage::save(&workspace, &pid, &project).unwrap();
        let file = workspace.join(&pid).join("takes").join(filename);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"fLaC file").unwrap();
        let app = crate::build_router(st);
        Self { _temp: temp, workspace, app, pid, first, stale, plain, file }
    }

    async fn send(&self, method: Method, suffix: &str, rev: Option<u64>, body: Value, owner: bool, agent: bool)
        -> (StatusCode, HeaderMap, Value)
    {
        let mut req = Request::builder().method(method).uri(format!("/projects/{}{}",self.pid,suffix))
            .header(header::HOST,"127.0.0.1").header(header::CONTENT_TYPE,"application/json");
        if owner {
            req = req.header("x-speech-window",WINDOW);
        }
        if let Some(rev) = rev {
            req = req.header("x-project-rev",rev.to_string());
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        if agent { req.extensions_mut().insert(McpCall); }
        let reply = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (reply.status(),reply.headers().clone());
        let bytes = to_bytes(reply.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
        (status,headers,body)
    }

    async fn show(&self) -> (u64, Value) {
        let (s,h,b) = self.send(Method::GET,"",None,Value::Null,true,false).await;
        assert_eq!(s,StatusCode::OK,"{b}");
        (h["x-project-rev"].to_str().unwrap().parse().unwrap(), b)
    }
}

#[tokio::test]
async fn duplicate_saves_fresh_independent_notes_and_keeps_stale_anchors_across_undo_redo() {
    let f = Fixture::new();
    let (rev, before) = f.show().await;
    let archive = before["chapters"][0]["blocks"][0].clone();
    let (status, headers, copied) = f.send(Method::POST,"/duplicate-blocks",None,
        json!({"revision":rev,"ids":[f.plain,f.stale,f.first]}),true,false).await;
    assert_eq!(status,StatusCode::OK,"{copied}");
    assert_eq!(headers["cache-control"],"no-store");
    let clone_rev: u64 = headers["x-project-rev"].to_str().unwrap().parse().unwrap();
    assert_eq!(clone_rev,rev+1);
    let copied_ids: Vec<String> = serde_json::from_value(copied["ids"].clone()).unwrap();
    let (first_copy, stale_copy, plain_copy) = (&copied_ids[0],&copied_ids[1],&copied_ids[2]);
    let p = &copied["project"];
    let blocks = p["chapters"][0]["blocks"].as_array().unwrap();
    let ids: Vec<&str> = blocks.iter().map(|b| b["id"].as_str().unwrap()).collect();
    assert_eq!(ids,[f.first.as_str(),first_copy,&f.stale,stale_copy,&f.plain,plain_copy]);
    assert_eq!(blocks[0],archive);
    let b = &blocks[1];
    assert_eq!(b["text"],archive["text"]);
    assert_eq!(b["params"],archive["params"]);
    assert_eq!(b["seed_override"],714);
    assert_eq!(b["direction"],"quietly");
    assert!(b["takes"].as_array().unwrap().is_empty());
    for key in ["active","pinned","approved_take","review","match_previous"] {
        assert!(b.get(key).is_none_or(Value::is_null),"{key}");
    }
    let source_notes = &p["ipa_annotations"][&f.first]["annotations"];
    let notes = p["ipa_annotations"][first_copy]["annotations"].as_array().unwrap();
    assert_eq!(notes.len(),2);
    for (i,note) in notes.iter().enumerate() {
        assert_ne!(note["id"],source_notes[i]["id"]);
        assert_eq!(note["start"].as_u64().unwrap(),(i*5) as u64);
        assert_eq!(note["source"],"муку");
        assert_eq!(note["ipa"],source_notes[i]["ipa"]);
        assert_eq!(note["state"],"current");
    }
    assert_eq!(p["ipa_annotations"][stale_copy]["annotations"][0]["state"],"needs_reanchor");
    assert!(p["ipa_annotations"].get(plain_copy).is_none());

    let (status, _, changed) = f.send(Method::POST, &format!("/blocks/{first_copy}/ipa-annotations/change"),None,
        json!({"revision":clone_rev,"change":{"op":"set","id":notes[0]["id"],
            "start":0,"end":4,"source":"муку","ipa":"muˈku"}}),true,false).await;
    assert_eq!(status,StatusCode::OK,"{changed}");
    let (r, reopened) = f.show().await;
    assert_eq!(reopened["ipa_annotations"][&f.first]["annotations"][0]["ipa"],"ˈmukʊ");
    let revised_note = &reopened["ipa_annotations"][first_copy]["annotations"][0];
    assert_eq!(revised_note["ipa"],"muˈku");

    assert_eq!(f.send(Method::PUT,"",Some(r),before,true,false).await.0, StatusCode::OK);
    let (r, undone) = f.show().await;
    assert_eq!(undone["chapters"][0]["blocks"].as_array().unwrap().len(),3);
    assert!(undone["ipa_annotations"].get(first_copy).is_none());
    assert_eq!(f.send(Method::PUT,"",Some(r),p.clone(),true,false).await.0, StatusCode::OK);
    let (_, rest) = f.show().await;
    assert_eq!(rest["ipa_annotations"][first_copy]["annotations"][0],*revised_note);
    assert_eq!(rest["ipa_annotations"][stale_copy]["annotations"][0]["state"],"needs_reanchor");
    assert_eq!(rest["chapters"][0]["blocks"][0],archive);
    assert_eq!(std::fs::read(&f.file).unwrap(),b"fLaC file");
    assert_eq!(std::fs::read_dir(f.file.parent().unwrap()).unwrap().count(),1);
    let committed=storage::load(&f.workspace,&f.pid).unwrap();
    assert_eq!(committed.pronunciation_annotations.get(first_copy).unwrap().len(),2);
}

#[tokio::test]
async fn duplicate_is_explicit_author_only_and_refuses_changed_or_missing_sources_atomically() {
    let f=Fixture::new();
    let (r,before)=f.show().await;
    let payload=json!({"revision":r,"ids":[f.first,f.stale]});
    for (owner,agent) in [(false,false),(true,true)] {
        let (s,h,result)=f.send(Method::POST,"/duplicate-blocks",None,payload.clone(),owner,agent).await;
        assert_eq!(s,StatusCode::FORBIDDEN);
        assert_eq!(h["cache-control"],"no-store");
        assert!(result.get("project").is_none());
    }
    let (s,_,_) = f.send(Method::POST,"/duplicate-blocks",None,json!({"revision":r,"ids":[f.first,f.first]}),true,false).await;
    assert_eq!(s,StatusCode::UNPROCESSABLE_ENTITY);
    let (s,_,_) = f.send(Method::POST,"/duplicate-blocks",None,json!({"revision":r,"ids":[f.first,"missing-id"]}),true,false).await;
    assert_eq!(s,StatusCode::CONFLICT);
    let (s,_,_) = f.send(Method::POST,"/duplicate-blocks",None,json!({"revision":r,"ids":[f.first],"text":"other"}),true,false).await;
    assert_eq!(s,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(f.show().await,(r,before.clone()));

    let mut manipulated=before;
    manipulated["chapters"][0]["blocks"][0]["text"]=json!(STALE);
    assert_eq!(f.send(Method::PUT,"",Some(r),manipulated,true,false).await.0,StatusCode::OK);
    let (next,after)=f.show().await;
    assert_ne!(next,r);
    assert_eq!(f.send(Method::POST,"/duplicate-blocks",None,payload,true,false).await.0,StatusCode::CONFLICT);
    assert_eq!(f.show().await,(next,after.clone()));

    // Generic MCP may add normal block data, but certainly not reconstruct
    // private notes by restating an identical word or sending a layer alias.
    let (_,_,mut ordinary)=f.send(Method::GET,"",None,Value::Null,false,true).await;
    assert!(ordinary.get("ipa_annotations").is_none());
    ordinary["chapters"][0]["blocks"].as_array_mut().unwrap().push(json!({
        "id":"not-a-copy", "speaker":"Narrator", "text":STALE
    }));
    ordinary["ipaAnnotations"]=after["ipa_annotations"].clone();
    let (status,_,agent)=f.send(Method::PUT,"",None,ordinary,false,true).await;
    assert_eq!(status,StatusCode::OK,"{agent}");
    assert!(agent.get("ipa_annotations").is_none());
    let (_, after)=f.show().await;
    assert!(after["ipa_annotations"].get("not-a-copy").is_none());
    assert_eq!(after["ipa_annotations"][&f.first]["annotations"][0]["state"],"needs_reanchor");
}

#[tokio::test]
async fn a_failed_duplicate_publication_keeps_the_original_blocks_and_note_layer() {
    let f=Fixture::new();
    let (rev,before)=f.show().await;
    // Reserve the actual staging filename as a directory in this fixture.
    // The project transaction must fail after building the clone in memory.
    let obstruction=f.workspace.join(&f.pid).join("project.json.tmp");
    std::fs::create_dir(&obstruction).unwrap();
    let (status,_,error)=f.send(Method::POST,"/duplicate-blocks",None,
        json!({"revision":rev,"ids":[f.first,f.stale]}),true,false).await;
    assert_eq!(status,StatusCode::INTERNAL_SERVER_ERROR,"{error}");
    assert_eq!(error["error"],"block_clone_error");
    assert_eq!(f.show().await,(rev,before));
    let p=storage::load(&f.workspace,&f.pid).unwrap();
    assert_eq!(p.pronunciation_annotations.len(),2);
    assert_eq!(std::fs::read(&f.file).unwrap(),b"fLaC file");
}

#[tokio::test]
async fn duplicate_checks_owner_before_body_and_limits_the_whole_selection() {
    let f=Fixture::new();
    let (r,before)=f.show().await;
    let over_bytes=json!({"revision":r,"ids":["a".repeat(MAX_BODY_BYTES)]});
    assert_eq!(f.send(Method::POST,"/duplicate-blocks",None,over_bytes.clone(),false,false).await.0,StatusCode::FORBIDDEN);
    assert_eq!(f.send(Method::POST,"/duplicate-blocks",None,over_bytes,true,false).await.0,StatusCode::PAYLOAD_TOO_LARGE);
    let many: Vec<_> = (0..=MAX_SELECTION).map(|n| format!("block-{n}")).collect();
    assert_eq!(f.send(Method::POST,"/duplicate-blocks",None,json!({"revision":r,"ids":many}),true,false).await.0,StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(f.send(Method::POST,"/duplicate-blocks",None,json!({"revision":r,"ids":[f.first,""]}),true,false).await.0,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(f.show().await,(r,before));
}

#[tokio::test]
async fn duplicate_accepts_opaque_existing_ids_without_reusing_them() {
    let f=Fixture::new();
    let mut project=storage::load(&f.workspace,&f.pid).unwrap();
    let unicode = "строка-1";
    let long = "文".repeat(100);
    project.chapters[0].blocks[2].id=unicode.into();
    let mut extra=project.chapters[0].blocks[2].clone();
    extra.id=long.clone();
    project.chapters[0].blocks.push(extra);
    storage::save(&f.workspace,&f.pid,&project).unwrap();

    let (rev,_)=f.show().await;
    let (status,_,result)=f.send(Method::POST,"/duplicate-blocks",None,
        json!({"revision":rev,"ids":[unicode,long]}),true,false).await;
    assert_eq!(status,StatusCode::OK,"{result}");
    let copies = result["ids"].as_array().unwrap();
    assert_eq!(copies.len(),2);
    assert_ne!(copies[0],copies[1]);
    for (at,id) in copies.iter().enumerate() {
        let id=id.as_str().unwrap();
        // Speech Studio block IDs use the common UUID-derived 10-hex form.
        assert_eq!(id.len(),10);
        assert!(id.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),"{id}");
        assert_ne!(id,unicode);
        assert_ne!(id,long.as_str());
        assert_eq!(result["project"]["chapters"][0]["blocks"][3+2*at]["id"],id);
        assert!(result["project"]["ipa_annotations"].get(id).is_none());
    }
}
