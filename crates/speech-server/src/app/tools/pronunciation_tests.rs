use super::*;
use crate::app::{self, AppState};
use crate::speech;
use crate::text::pron_dict;

fn tool(name: &str) -> &'static Tool {
    tools().iter().find(|tool| tool.name == name).unwrap()
}

fn text_routes(state: AppState) -> Router {
    app::text_api::router()
        .layer(axum::middleware::from_fn(window::track))
        .with_state(state)
}

// Use the actual tool dispatch (including the in-process MCP marker) and the
// production route/middleware, without a global router or any real project.
async fn dispatch(api: &Router, name: &str, args: Value) -> (Reply, Value) {
    let call = (tool(name).call)(&args).unwrap();
    let response = dispatch_to(api.clone(), call).await.unwrap();
    let reply = reply_of(response, REPLY_LIMIT).await.unwrap();
    let body = serde_json::from_slice(&reply.bytes).unwrap();
    (reply, body)
}

fn rule(id: &str, find: &str, say: &str, lang: &str) -> pron_dict::Entry {
    pron_dict::Entry { id: id.into(), find: find.into(), say: say.into(), lang: lang.into(), ..Default::default() }
}

#[test]
fn dictionary_revisions_are_required_in_discovery_and_before_dispatch() {
    let project = tool("project_dictionary_set");
    let global = tool("dictionary_set");
    for setter in [global, project] {
        assert!((setter.schema)()["required"].as_array().unwrap().contains(&json!("rev")));
        assert!((setter.call)(&json!({"pid":"p1","entries":[]})).is_err());
    }
    let p = (project.schema)();
    assert_eq!(p["properties"]["rev"]["type"], "integer");
    assert_eq!(p["properties"]["rev"]["minimum"], 0);
    assert_eq!(p["properties"]["rev"]["maximum"], app::revisions::MAX_SAFE_REVISION);
    let g = (global.schema)();
    assert_eq!(g["properties"]["rev"]["type"], "string");
    assert_eq!(g["properties"]["rev"]["minLength"], 1);
    assert_eq!(g["properties"]["rev"]["pattern"], "\\S");

    for value in [json!(null), json!(-1), json!(1.5), json!("7"), json!(true),
        json!([]), json!({}), json!(app::revisions::MAX_SAFE_REVISION + 1)] {
        assert!((project.call)(&json!({"pid":"p1","entries":[],"rev":value})).is_err());
    }
    for value in [json!(null), json!(0), json!(true), json!([]), json!({}), json!(""), json!(" \t\n ")] {
        assert!((global.call)(&json!({"entries":[],"rev":value})).is_err());
    }
    // Revision 0 is meaningful for a project that has not been saved yet.
    assert_eq!((project.call)(&json!({"pid":"p1","entries":[],"rev":0})).unwrap().path, "/projects/p1/dictionary?rev=0");
}

#[tokio::test]
async fn dictionary_project_writes_use_the_exact_read_revision_even_for_the_same_mcp_author() {
    let root = tempfile::tempdir().unwrap();
    let state = AppState::new(root.path());
    let pid = crate::platform::ids::new_id();
    let mut project = speech::from_text("trial", "amber.", "Narrator");
    project.dictionary = vec![rule("old", "amber", "red", "")];
    speech::save(&state.workspace, &pid, &project).unwrap();
    let api = text_routes(state.clone());
    let (initial, baseline) = dispatch(&api, "project_dictionary_get", json!({"pid":pid})).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(baseline["entries"][0]["id"], "old");
    let rev = initial.project_rev.unwrap();

    let (save, updated) = dispatch(&api, "project_dictionary_set", json!({
        "pid":pid, "rev":rev, "entries":[rule("new","amber","blue","")]
    })).await;
    assert_eq!(save.status, StatusCode::OK, "{updated}");
    let saved_rev = save.project_rev.unwrap();
    assert!(saved_rev > rev);
    assert_eq!(updated["entries"][0]["id"], "new");

    // The first write was also the MCP author; it is still not safe to repeat
    // a whole dictionary replacement with stale data.
    let (denied, problem) = dispatch(&api, "project_dictionary_set", json!({
        "pid":pid, "rev":rev, "entries":[rule("bad","amber","green","")]
    })).await;
    assert_eq!(denied.status, StatusCode::CONFLICT);
    assert_eq!(problem["error"], "project_changed");
    let (fresh, actual) = dispatch(&api, "project_dictionary_get", json!({"pid":pid})).await;
    assert_eq!(fresh.project_rev, Some(saved_rev));
    assert_eq!(actual["entries"][0]["id"], "new");
    assert_eq!(speech::load(&state.workspace, &pid).unwrap().dictionary[0].id, "new");
}

#[tokio::test]
async fn dictionary_global_writes_use_the_current_content_token() {
    let root = tempfile::tempdir().unwrap();
    let state = AppState::new(root.path());
    let api = text_routes(state.clone());
    let (initial, empty) = dispatch(&api, "dictionary_get", json!({})).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(empty["entries"], json!([]));
    let rev = initial.dictionary_rev.unwrap();
    assert!(!rev.is_empty());
    let (saved, current) = dispatch(&api, "dictionary_set", json!({
        "rev":rev,"entries":[rule("new","amber","blue","")]
    })).await;
    assert_eq!(saved.status, StatusCode::OK, "{current}");
    let saved_rev = saved.dictionary_rev.unwrap();
    assert_ne!(saved_rev, rev);

    let (denied, problem) = dispatch(&api, "dictionary_set", json!({"rev":rev,"entries":[]})).await;
    assert_eq!(denied.status, StatusCode::CONFLICT);
    assert_eq!(problem["error"], "project_changed");
    let (fresh, actual) = dispatch(&api, "dictionary_get", json!({})).await;
    assert_eq!(fresh.dictionary_rev.as_deref(), Some(saved_rev.as_str()));
    assert_eq!(actual["entries"][0]["id"], "new");
    assert_eq!(pron_dict::load_global(&state.repo_root)[0].id, "new");
}

#[tokio::test]
async fn text_prepare_mcp_rejects_an_explicit_missing_block_but_keeps_hypothetical_and_window_previews() {
    let root = tempfile::tempdir().unwrap();
    let state = AppState::new(root.path());
    let pid = crate::platform::ids::new_id();
    let mut project = speech::from_text("trial", "amber.", "Narrator");
    project.settings.lang = "en".into();
    project.settings.auto_stress = false;
    project.settings.normalize = false;
    project.chapters[0].blocks[0].lang = "fr".into();
    let bid = project.chapters[0].blocks[0].id.clone();
    project.dictionary = vec![rule("en", "amber", "blue", "en"), rule("fr", "amber", "rose", "fr")];
    speech::save(&state.workspace, &pid, &project).unwrap();
    let api = text_routes(state);
    let rev = app::revision(&pid);

    let description = tool("text_prepare").description;
    assert!(description.contains("prepared text for the chosen engine, not its raw synthesis request"));
    assert!(description.contains("Only in that test"));
    assert!(description.contains("Omit block for a hypothetical preview"));
    for b in [json!("absent"), json!("")] {
        let (result, body) = dispatch(&api, "text_prepare", json!({
            "pid":pid, "block":b, "text":"amber.", "expected_revision":rev
        })).await;
        assert_eq!((result.status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("block_missing")));
        assert!(body.get("prepared").is_none());
    }
    let (scoped, exact) = dispatch(&api, "text_prepare", json!({
        "pid":pid, "block":bid, "text":"amber.", "expected_revision":rev
    })).await;
    assert_eq!(scoped.status, StatusCode::OK, "{exact}");
    assert_eq!(exact["prepared"]["engine_text"], "rose.");
    let (hypothetical, preview) = dispatch(&api, "text_prepare", json!({"pid":pid,"text":"amber."})).await;
    assert_eq!(hypothetical.status, StatusCode::OK);
    assert_eq!(preview["prepared"]["engine_text"], "blue.");
    let (standalone, preview) = dispatch(&api, "text_prepare", json!({"text":"amber."})).await;
    assert_eq!(standalone.status, StatusCode::OK);
    assert_eq!(preview["prepared"]["engine_text"], "amber.");
    let (stale, problem) = dispatch(&api, "text_prepare", json!({
        "pid":pid,"block":bid,"text":"amber.","expected_revision":rev-1
    })).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(problem["error"], "project_changed");

    // A legacy UI request does not have the in-process MCP marker.
    let window = Request::builder().method(Method::POST).uri("/text/prepare")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"pid":pid,"block":"new-unsaved","text":"amber."}).to_string())).unwrap();
    let response = api.oneshot(window).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let content: Value = serde_json::from_slice(&axum::body::to_bytes(response.into_body(), REPLY_LIMIT).await.unwrap()).unwrap();
    assert_eq!(content["prepared"]["engine_text"], "blue.");
}

#[tokio::test]
async fn dictionary_counts_are_potential_matches_not_block_application_counts() {
    let root = tempfile::tempdir().unwrap();
    let state = AppState::new(root.path());
    let pid = crate::platform::ids::new_id();
    let mut project = speech::from_text("trial", "amber.", "Narrator");
    project.settings.lang = "en".into();
    project.settings.auto_stress = false;
    project.settings.normalize = false;
    let block = &project.chapters[0].blocks[0];
    let bid = block.id.clone();
    let mut hidden = block.clone();
    hidden.id = crate::platform::ids::new_id();
    hidden.hidden = true;
    project.chapters[0].blocks.push(hidden);
    project.dictionary = vec![
        rule("chinese_scope", "amber", "green", "zh"),
        rule("replace", "amber", "blue", ""),
        rule("displaced", "amber", "red", ""),
        rule("after", "blue", "violet", ""),
    ];
    speech::save(&state.workspace, &pid, &project).unwrap();
    let api = text_routes(state);

    let description = tool("project_dictionary_counts").description;
    for phrase in ["potential matches", "hidden blocks", "ignores rule scope", "does not apply earlier replacements", "text_prepare"] {
        assert!(description.contains(phrase), "{description}");
    }
    let (reply, result) = dispatch(&api, "project_dictionary_counts", json!({"pid":pid})).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(result["counts"], json!({"replace":2,"displaced":2,"chinese_scope":2,"after":0}));

    let (reply, result) = dispatch(&api, "text_prepare", json!({"pid":pid,"block":bid,"text":"amber."})).await;
    assert_eq!(reply.status, StatusCode::OK, "{result}");
    // The scoped rule and the displaced rule matched the original text, yet neither applies.
    assert_eq!(result["prepared"]["engine_text"], "blue.");
}
