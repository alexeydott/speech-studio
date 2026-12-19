use super::*;

#[test]
fn models_status_keeps_optional_engine_update_and_download_result_in_compact_mode() {
    let status = json!({
        "ready": true,
        "components": [
            { "id": "drama3", "installed": false, "engineUpdateAvailable": true, "missing": ["models/drama-engine/drama_engine.dll"] },
            { "id": "ffmpeg", "installed": true },
        ],
        "active": {
            "id": "down-1", "ids": ["drama3"], "status": "failed", "phase": "verify",
            "downloaded": 4, "total": 4, "errorCode": "hash_mismatch", "error": "SHA-256 mismatch", "parts": [],
        },
    });
    let compact = summaries::shape("models_status", &json!({}), status.clone(), None, None);
    let detailed = summaries::shape("models_status", &json!({"response_format": "detailed"}), status.clone(), None, None);
    assert_eq!(detailed, status);
    assert_eq!(compact["components"][0]["engineUpdateAvailable"], true);
    assert!(compact["components"][0].get("missing").is_none());
    assert!(compact["components"][1].get("engineUpdateAvailable").is_none());
    assert_eq!(compact["active"]["ids"], json!(["drama3"]));
    assert_eq!(compact["active"]["status"], "failed");
    assert_eq!(compact["active"]["errorCode"], "hash_mismatch");
    assert!(compact["active"].get("parts").is_none());
}

#[test]
fn drama_ipa_preview_is_read_only_and_does_not_interpolate_unknown_input() {
    let t=tools().iter().find(|t| t.name=="drama_ipa_preview").unwrap();
    assert_eq!(annotations(t.name)["readOnlyHint"],true);
    assert_eq!(annotations(t.name)["openWorldHint"],false);
    assert_eq!((t.call)(&json!({})).unwrap().path,"/tools/drama-ipa/preview?mode=plain");
    assert_eq!((t.call)(&json!({"mode":"compat"})).unwrap().method,Method::GET);
    for v in [json!(true),json!("bad&query"),json!(null)] { assert!((t.call)(&json!({"mode":v})).is_err()); }
}

#[test]
fn text_prepare_forwards_the_saved_block_snapshot_without_mutating_it() {
    let tool = tools().iter().find(|t| t.name == "text_prepare").unwrap();
    assert_eq!(annotations(tool.name)["readOnlyHint"], true);
    assert_eq!((tool.schema)()["properties"]["expected_revision"]["type"], "integer");
    let args = json!({"pid":"test","block":"example","text":"Проверка.","expected_revision":427});
    let call = (tool.call)(&args).unwrap();
    assert_eq!(call.path, "/text/prepare");
    assert_eq!(call.method, Method::POST);
    assert!(matches!(call.payload, Payload::Json(body) if body == args));
}

#[test]
fn scoped_stress_status_does_not_claim_request_creation_is_read_only() {
    assert_eq!(annotations("block_stress_agent_preview")["readOnlyHint"], false);
    assert_eq!(annotations("block_stress_agent_status")["readOnlyHint"], true);
}

#[test]
fn engine_check_corpora_are_exposed_by_mcp_and_use_the_project_route() {
    let tool = tools().iter().find(|tool| tool.name == "project_create").unwrap();
    let schema = (tool.schema)();
    let choices = ["ru_hard", "ru_acting", "zh_acting", "ru_prosody", "ru_drama_ipa", "zh_acting_holdout"];
    assert_eq!(schema["properties"]["corpus"]["enum"], json!(choices));
    for corpus in choices {
        let args = json!({"corpus": corpus, "engine": "qwen3-tts", "voice": "vivian"});
        let call = (tool.call)(&args).unwrap();
        assert_eq!(call.method, Method::POST);
        assert_eq!(call.path, "/projects");
        assert!(matches!(call.payload, Payload::Json(body) if body == args));
    }
}

#[tokio::test]
async fn chat_batches_keep_the_same_tool_restrictions_and_stop_policy() {
    for keep_going in [false, true] {
        let answer = chat_call(
            "studio_batch",
            &json!({"keep_going":keep_going,"calls":[
                {"name":"assistant_request_answer","arguments":{"request_id":"absent","answer":"x"}},
                {"name":"studio_guide","arguments":{"topic":"tags"}}
            ]}),
        )
        .await
        .unwrap();
        let result: Value = serde_json::from_str(&answer.text).unwrap();
        assert_eq!(result["calls"][0]["error"], "Unknown tool: assistant_request_answer");
        assert_eq!(result["calls"].as_array().unwrap().len(), if keep_going { 2 } else { 1 });
        if keep_going {
            assert!(result["calls"][1]["result"].as_str().unwrap().contains("Expression tags"));
        }
    }
}

// ---------------------------------------------------------------- every route is a tool (as in Dub Studio)

/// The routes of build_router: (METHOD, path pattern).
fn router_routes() -> Vec<(String, String)> {
    let source = include_str!("../router.rs").replace("\r\n", "\n");
    let body = source
        .split("pub fn build_router(")
        .nth(1)
        .expect("build_router")
        .split("\n}\n")
        .next()
        .unwrap();
    let text_source = include_str!("../text_api.rs").replace("\r\n", "\n");
    let text_routes = text_source
        .split("pub(crate) fn router(")
        .nth(1)
        .expect("text router")
        .split("\n}\n")
        .next()
        .unwrap();
    let dictionary_source = include_str!("../../speech/ipa_annotations/dictionary_download.rs").replace("\r\n", "\n");
    let dictionary_routes = dictionary_source
        .split("pub(crate) fn routes(")
        .nth(1)
        .expect("optional dictionary router")
        .split("\n}\n")
        .next()
        .unwrap();
    let body = body
        .replace(".merge(dict_api::router())", text_routes)
        .replace(
            ".merge(crate::speech::ipa_annotations::dictionary_download::routes())",
            dictionary_routes,
        );
    let code: String = body
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    let mut routes = Vec::new();
    for chunk in code.split(".route(").skip(1) {
        let path = chunk
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .expect("a route's path")
            .to_string();
        let handlers = chunk
            .split(".fallback(")
            .next()
            .unwrap()
            .split(".layer(")
            .next()
            .unwrap()
            .split(".with_state(")
            .next()
            .unwrap();
        for method in ["get", "post", "patch", "put", "delete"] {
            let call = format!("{method}(");
            let called = handlers
                .match_indices(&call)
                .any(|(at, _)| !handlers[..at].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_'));
            if called {
                routes.push((method.to_uppercase(), path.clone()));
            }
        }
    }
    routes
}

fn route_of(pattern: &str, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or_default();
    let (wanted, given): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    wanted.len() == given.len()
        && wanted
            .iter()
            .zip(&given)
            .all(|(part, value)| part.starts_with('{') && !value.is_empty() || part == value)
}

/// Routes an agent is not given, and why.
const NOT_TOOLS: &[(&str, &str, &str)] = &[
    ("POST", "/books/imports/{id}/cancel", "the window owns the operation ID for its book transfer"),
    ("GET", "/projects/{pid}/director-review/audio/{token}", "audio/WAV response for the playback URLs returned by the director-review tools"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/pinyin-receipt", "only an author window can inspect a private saved pronunciation receipt"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/pinyin-heard", "only the author records explicit native listening observations; an agent must not certify tones"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/preview", "an editor-window audition token is scoped to an author's chosen occurrence"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/render", "only the editor window that requested the preview can render its audition"),
    ("GET", "/projects/{pid}/blocks/{bid}/stress-audition/{token}/audio/{side}", "the audition's two audio clips are private to its author window"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/jev", "only the author starts private listening advice on both complete clips"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/jev/result", "listening advice is scoped to its current author window, take, revision and run"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/agent/allow", "the author explicitly grants access to one exact stress audition, never an agent"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/agent/pending", "only the editor sees requests matching its exact stress preview; MCP handles are not returned"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/agent/revoke", "the author revokes an agent's access to the exact audition"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/agent/owner-state", "the author checks when their delegated A/B is ready to play"),
    ("POST", "/projects/{pid}/blocks/{bid}/stress-audition/adopt", "only the author explicitly selects an audition for the project in the editor"),
    ("GET", "/projects/{pid}/blocks/{bid}/ipa-annotations", "only the editor reads the author's saved IPA layer"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/preview", "only the editor previews an author-entered IPA draft and its exact verified engine input"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/change", "only the author adds, removes or undoes a manual IPA mark"),
    ("POST", "/projects/{pid}/duplicate-blocks", "only the author explicitly copies blocks with private pronunciation notes"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/trial", "only the author sends a saved IPA mark to the existing scoped stress trial"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/suggest", "the editor asks for local linguistic proposals and supplies any manual choice"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/agent/pending", "only the editor sees proposals matching its exact selection"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/agent/allow", "only the author can authorize this exact linguistic proposal"),
    ("POST", "/projects/{pid}/blocks/{bid}/ipa-annotations/agent/revoke", "the editor may withdraw the exact request or permission"),
    ("GET", "/about/ipa-notices", "the desktop links to the embedded third-party pronunciation notices"),
    ("POST", "/setup/ipa-dictionaries/download", "the desktop author explicitly confirms the named optional dictionary download"),
    ("POST", "/setup/ipa-dictionaries/cancel", "only the desktop author can stop their exact optional dictionary download"),
    ("POST", "/audio-tools/fish/batch", "the audio tool streams WAV payloads directly to the window for playback and saving"),
    ("POST", "/audio-tools/jev", "the audio tool accepts an audio upload and streams decisions to the window"),
    (
        "GET",
        "/setup/catalogue",
        "the component catalogue is maintained by the studio's signed update channel, not chosen by an agent",
    ),
    (
        "POST",
        "/setup/catalogue/refresh",
        "refreshing the signed component catalogue changes the studio's pinned engine and model downloads, so it is not an agent action",
    ),
    (
        "POST",
        "/setup/catalogue/rollback",
        "rolling back the signed component catalogue changes the studio's pinned engine and model downloads, so it is not an agent action",
    ),
    (
        "PUT",
        "/settings/hf-mirror",
        "choosing the Hugging Face download mirror is a network setting changed by the user in Settings",
    ),
    (
        "GET",
        "/setup/storage",
        "inspecting the models folder relocation state is a Settings -> Storage UI view",
    ),
    (
        "POST",
        "/setup/storage/move",
        "moving the models folder across disks changes local storage layout and is only started by the user in Settings",
    ),
    (
        "POST",
        "/record/start",
        "the microphone is turned on only by the person, with their button in the window",
    ),
    (
        "POST",
        "/record/test",
        "the microphone is turned on only by the person, with their button in the window",
    ),
    (
        "POST",
        "/listen/record/start",
        "the microphone is turned on only by the person, with their button in the window",
    ),
    (
        "POST",
        "/voices/transfer",
        "a voice transfer is an interactive window flow: the person picks the voices and listens before keeping anything",
    ),
    (
        "GET",
        "/voices/transfer/sample",
        "the transfer sample is audio for the person's ears in the window, not a result an agent can judge",
    ),
    (
        "POST",
        "/voices/transfer/keep",
        "keeping a transferred voice is the person's decision in the window after they have listened",
    ),
];

/// Arguments for every property of a tool, and one set more for each other choice of an enum.
fn samples(tool: &Tool, file: &std::path::Path) -> Vec<Value> {
    let schema = (tool.schema)();
    let properties = schema["properties"].as_object().cloned().unwrap_or_default();
    let sample = |name: &str, property: &Value| -> Value {
        if let Some(first) = property["enum"].as_array().and_then(|choices| choices.first()) {
            return first.clone();
        }
        let kind = match &property["type"] {
            Value::Array(kinds) => kinds[0].as_str().unwrap_or("string").to_string(),
            other => other.as_str().unwrap_or("string").to_string(),
        };
        match (kind.as_str(), name) {
            ("integer", _) => json!(1),
            ("number", _) => json!(1.5),
            ("boolean", _) => json!(true),
            ("array", _) if property["items"]["type"] == "integer" => json!([1]),
            ("array", n) if n.ends_with("paths") => json!([file.to_string_lossy()]),
            ("array", _) => json!(["x1"]),
            ("object", _) => json!({}),
            (_, n) if n.ends_with("path") || n == "file" => json!(file.to_string_lossy()),
            _ => json!("x1"),
        }
    };
    let base: serde_json::Map<String, Value> = properties
        .iter()
        .map(|(name, property)| (name.clone(), sample(name, property)))
        .collect();
    let mut all = vec![Value::Object(base.clone())];
    for (name, property) in &properties {
        for choice in property["enum"].as_array().into_iter().flatten().skip(1) {
            let mut other = base.clone();
            other.insert(name.clone(), choice.clone());
            all.push(Value::Object(other));
        }
    }
    all
}

/// The routes a composite tool serves by running the studio's code itself.
const COMPOSITE_ROUTES: &[(&str, &[(&str, &str)])] = &[
    ("composite:atomic:separate_file", &[("POST", "/separate"), ("GET", "/jobs/x1")]),
    ("composite:agent", &[("GET", "/mcp/status")]),
    ("composite:questions", &[("POST", "/mcp/agent-llm/v1/chat/completions")]),
    ("composite:windows", &[("GET", "/mcp/window")]),
    ("composite:window_focus", &[("POST", "/mcp/window/focus")]),
    ("composite:window_drop", &[("POST", "/mcp/window/result")]),
    ("composite:batch", &[("POST", "/mcp")]),
];

/// The routes a tool reaches: (METHOD, path).
fn reached_by(tool: &Tool, file: &std::path::Path) -> Vec<(String, String)> {
    let mut reached = Vec::new();
    for args in samples(tool, file) {
        let Ok(call) = (tool.call)(&args) else { continue };
        if matches!(call.payload, Payload::Window { .. }) {
            continue;
        }
        if call.path.starts_with("composite:") {
            let served = COMPOSITE_ROUTES
                .iter()
                .find(|(kind, _)| *kind == call.path)
                .map(|(_, routes)| *routes)
                .unwrap_or_default();
            reached.extend(served.iter().map(|(method, path)| (method.to_string(), path.to_string())));
            continue;
        }
        reached.push((call.method.to_string(), call.path.clone()));
    }
    reached
}

#[test]
fn every_route_is_a_tool() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("clip.wav");
    std::fs::write(&file, b"x").unwrap();
    let routes = router_routes();
    assert!(routes.len() > 100, "build_router read: {routes:?}");
    let mut covered = vec![false; routes.len()];
    for tool in tools() {
        for (method, path) in reached_by(tool, &file) {
            let found: Vec<usize> = routes
                .iter()
                .enumerate()
                .filter(|(_, (m, p))| *m == method && route_of(p, &path))
                .map(|(at, _)| at)
                .collect();
            assert!(
                !found.is_empty(),
                "{} calls {method} {path}, a route the studio does not have",
                tool.name
            );
            for at in found {
                covered[at] = true;
            }
        }
    }
    let by_tool = covered.clone();
    let mut stale = Vec::new();
    for (method, path) in NOT_TOOLS.iter().map(|(method, path, _)| (method, path)) {
        let at = routes
            .iter()
            .position(|(m, p)| m == method && p == path)
            .unwrap_or_else(|| panic!("{method} {path} of NOT_TOOLS is not a route of build_router"));
        if by_tool[at] {
            stale.push(format!("{method} {path}"));
        }
        covered[at] = true;
    }
    assert!(
        stale.is_empty(),
        "these routes of NOT_TOOLS are reached by a tool: drop them from NOT_TOOLS: {stale:?}"
    );
    let missing: Vec<String> = routes
        .iter()
        .zip(&covered)
        .filter(|(_, done)| !**done)
        .map(|((method, path), _)| format!("{method} {path}"))
        .collect();
    assert!(
        missing.is_empty(),
        "these routes have no tool: give each one, or put it into NOT_TOOLS with why: {missing:#?}"
    );
}

#[test]
fn every_journaled_tool_exists_and_changes_something() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    for (tool, verb, kind) in JOURNAL {
        assert!(names.contains(tool), "{tool} is journaled but is not a tool");
        assert_eq!(annotations(tool)["readOnlyHint"], false, "{tool} is journaled but reads only");
        assert!(!verb.is_empty() && !kind.is_empty());
    }
}

#[test]
fn the_window_has_words_for_every_journaled_change() {
    let en: Value = serde_json::from_str(include_str!("../../../../../frontend/src/locales/en.json")).unwrap();
    for (tool, verb, kind) in JOURNAL {
        assert!(en["journal"]["verb"][verb].is_string(), "{tool}: no words for the verb {verb}");
        assert!(en["journal"]["kind"][kind].is_string(), "{tool}: no words for the kind {kind}");
    }
}

#[test]
fn every_tool_is_in_the_skill() {
    let missing: Vec<&str> = tools()
        .iter()
        .map(|tool| tool.name)
        .filter(|name| !SKILL.contains(&format!("`{name}`")))
        .collect();
    assert!(missing.is_empty(), "docs/mcp-skill.md does not name {missing:?}");
}

#[test]
fn every_guide_reads_and_every_prompt_takes_its_arguments() {
    for (topic, _) in guides::TOPICS {
        let (mime, text) = resource(&format!("{}{topic}", guides::GUIDE_URI)).unwrap_or_else(|| panic!("no guide {topic}"));
        assert_eq!(mime, "text/plain");
        assert!(text.len() > 300, "{topic}: {text}");
    }
    let tags = guides::guide("tags").unwrap();
    assert!(
        tags.starts_with("- **Expression tags differ per engine**"),
        "the skill's tags part leads the guide"
    );
    for engine in crate::engines::all() {
        assert!(
            tags.contains(&format!("({})", engine.id)),
            "{} is missing from the tags guide",
            engine.id
        );
    }
    assert!(guides::guide("podcast").unwrap().contains("podcast scriptwriter"));
    assert!(guides::guide("audiobook").unwrap().contains("VERBATIM"));
    let examples = json!({ "topic":"кофе по утрам", "path":"C:/books/war.epub", "pid":"example-project", "bid":"example-block" });
    for prompt in guides::prompts() {
        let name = prompt["name"].as_str().unwrap();
        let text = guides::prompt(name, &examples).unwrap_or_else(|| panic!("{name}"));
        for argument in prompt["arguments"].as_array().unwrap().iter().filter(|argument| argument["required"] == true) {
            let key = argument["name"].as_str().unwrap();
            let sample = examples[key].as_str().unwrap_or_else(|| panic!("no test value for {name}.{key}"));
            assert!(text.contains(sample), "{name} drops {key}");
        }
    }
    assert!(resource("studio://guide/nothing").is_none());
}

#[test]
fn a_journal_line_names_what_the_agent_named() {
    assert_eq!(journal_target(&json!({ "pid": "abc", "name": " Глава 1 " })), "Глава 1");
    assert_eq!(journal_target(&json!({ "pid": "abc" })), "abc");
    assert_eq!(journal_target(&json!({})), "");
}

#[test]
fn a_dictionary_read_comes_in_pages_and_names_where_the_next_starts() {
    let entries: Vec<Value> = (0..500)
        .map(|n| json!({ "id": format!("e{n}"), "find": format!("слово{n}"), "say": "x", "kind": "word" }))
        .collect();
    let value = json!({ "entries": entries });
    let mut seen = Vec::new();
    let mut from = 0u64;
    loop {
        let page = super::summaries::paged(&json!({ "from": from }), &value, "entries", None);
        let shown = page["entries"].as_array().unwrap();
        assert!(!shown.is_empty() && shown.len() < 500, "a page stops before the whole dictionary");
        assert!(
            serde_json::to_string_pretty(&page).unwrap().len() < LIMIT,
            "a page is below the cut that would drop its structured part"
        );
        assert_eq!((page["total"].as_u64(), page["from"].as_u64()), (Some(500), Some(from)));
        seen.extend(shown.iter().map(|entry| entry["id"].as_str().unwrap().to_string()));
        let next = page["next"].as_u64().unwrap();
        assert_eq!(next, from + shown.len() as u64);
        if page["more"].as_bool() != Some(true) {
            break;
        }
        from = next;
    }
    assert_eq!(seen.len(), 500, "every entry is read once over the pages");
    assert_eq!((seen[0].as_str(), seen[499].as_str()), ("e0", "e499"));

    let some = super::summaries::paged(&json!({ "from": 5, "limit": 2 }), &value, "entries", None);
    let ids: Vec<&str> = some["entries"].as_array().unwrap().iter().map(|entry| entry["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["e5", "e6"]);
    assert_eq!((some["next"].as_u64(), some["more"].as_bool()), (Some(7), Some(true)));
    assert!(super::summaries::paged(&json!({ "limit": 0 }), &value, "entries", None)["error"].as_str().unwrap().contains("limit"));

    let shaped = super::summaries::shape("project_dictionary_get", &json!({}), value.clone(), Some(7), None);
    assert_eq!((shaped["total"].as_u64(), shaped["more"].as_bool()), (Some(500), Some(true)));
    assert_eq!(shaped["entries"].as_array().unwrap().len(), shaped["next"].as_u64().unwrap() as usize);
}


#[test]
fn a_dictionary_page_names_its_revision_and_the_save_carries_it_back() {
    // a page names the revision it was read at; reading on and saving name it back to the route, where a mismatch is refused
    let page = super::summaries::shape("project_dictionary_get", &json!({ "pid": "p1" }), json!({ "entries": [] }), Some(7), None);
    assert_eq!(page["rev"].as_u64(), Some(7));
    let global = super::summaries::shape("dictionary_get", &json!({}), json!({ "entries": [] }), None, Some("abc".into()));
    assert_eq!(global["rev"].as_str(), Some("abc"));
    let tool = |name: &str| super::tools().iter().find(|tool| tool.name == name).unwrap();
    let read = (tool("project_dictionary_get").call)(&json!({ "pid": "p1", "rev": 7 })).unwrap();
    assert_eq!(read.path, "/projects/p1/dictionary?from=0&limit=200&rev=7");
    let chunk = (tool("project_dictionary_get").call)(&json!({ "pid": "p1", "entry_id": "large", "offset": 16384, "chunk_bytes": 4096, "rev": 7 })).unwrap();
    assert_eq!(chunk.path, "/projects/p1/dictionary?entry_id=large&offset=16384&chunk_bytes=4096&rev=7");
    let save = (tool("project_dictionary_set").call)(&json!({ "pid": "p1", "entries": [], "rev": 7 })).unwrap();
    assert_eq!((save.method, save.path.as_str()), (Method::PUT, "/projects/p1/dictionary?rev=7"));
    let global_read = (tool("dictionary_get").call)(&json!({ "rev": "abc" })).unwrap();
    assert_eq!(global_read.path, "/dictionary?from=0&limit=200&rev=abc");
    let global_chunk = (tool("dictionary_get").call)(&json!({ "entry_id": "large", "offset": 0, "rev": "abc" })).unwrap();
    assert_eq!(global_chunk.path, "/dictionary?entry_id=large&offset=0&rev=abc");
    let global_save = (tool("dictionary_set").call)(&json!({ "entries": [], "rev": "abc" })).unwrap();
    assert_eq!(global_save.path, "/dictionary?rev=abc");
}


#[test]
fn a_server_paged_dictionary_answer_is_not_sliced_a_second_time() {
    let page = json!({ "entries": [{ "id": "e5" }, { "id": "e6" }], "total": 500, "from": 5, "next": 7, "more": true });
    let shaped = super::summaries::shape("project_dictionary_get", &json!({ "from": 5, "limit": 2 }), page, Some(7), None);
    let ids: Vec<_> = shaped["entries"].as_array().unwrap().iter().map(|entry| entry["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["e5", "e6"]);
    assert_eq!((shaped["from"].as_u64(), shaped["next"].as_u64(), shaped["total"].as_u64()), (Some(5), Some(7), Some(500)));
    assert_eq!(shaped["rev"].as_u64(), Some(7));
}

#[test]
fn a_dictionary_chunk_passes_through_with_its_revision() {
    let value = json!({ "entry_id": "large", "offset": 0, "next_offset": 10, "total_bytes": 20, "data_base64": "e30=", "complete": false });
    let shaped = super::summaries::shape("dictionary_get", &json!({ "entry_id": "large" }), value, None, Some("token".into()));
    assert_eq!(shaped["entry_id"], "large");
    assert_eq!(shaped["next_offset"], 10);
    assert_eq!(shaped["rev"], "token");
}

#[test]
fn every_tool_route_uses_the_same_bounded_body_cap() {
    for path in ["/dictionary", "/dictionary?rev=abc", "/projects/p1/dictionary", "/projects/p1/dictionary?rev=7"] {
        assert_eq!(super::routing::reply_limit(path), super::routing::REPLY_LIMIT, "{path}");
    }
    for path in ["/projects/p1", "/dictionary/import", "/dictionary-counts", "/projects/p1/dictionary-counts", "/projects/p1/dictionary/try"] {
        assert_eq!(super::routing::reply_limit(path), super::routing::REPLY_LIMIT, "{path}");
    }
}


#[tokio::test]
async fn block_seed_via_mcp_is_revision_bound_and_preserves_archived_audio() {
    let dir = tempfile::tempdir().unwrap();
    let st = crate::AppState::new(dir.path());
    let workspace = st.workspace.clone();
    let pid = uuid::Uuid::new_v4().simple().to_string();
    let fresh = crate::speech::from_text("Comparison", "First line.\n\nSecond line.", "Narrator");
    let mut raw = serde_json::to_value(fresh).unwrap();
    raw["chapters"][0]["blocks"][0].as_object_mut().unwrap().remove("seed_override");
    let mut p: crate::speech::SpeechProject = serde_json::from_value(raw).unwrap();
    p.settings.engine = "drama3".into();
    p.settings.params.seed_mode = "fixed".into();
    p.settings.params.seed = 77;
    let archived_sampling = crate::engines::tts_host::Params { seed: 21, ..p.settings.params.clone() };
    let b = &mut p.chapters[0].blocks[0];
    b.params = Some(archived_sampling);
    let archived = b"fLaC fixture; never synthesized by a metadata edit";
    let file = format!("{}-1.flac", b.id);
    b.takes.push(serde_json::from_value(json!({
        "n":1,"seed":21,"file":file,"key":"archived","bytes":archived.len()
    })).unwrap());
    b.active = Some(1);
    b.review = "approved".into();
    b.approved_take = Some(1);
    let keep = b.clone();
    let other = p.chapters[0].blocks[1].clone();
    crate::speech::save(&workspace, &pid, &p).unwrap();
    let path = workspace.join(&pid).join("takes").join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, archived).unwrap();

    let app = crate::build_router(st);
    let call = |name: &'static str, args: Value| {
        let app = app.clone();
        let plan = (speech_tools::tools().into_iter().find(|t| t.name == name).unwrap().call)(&args).unwrap();
        async move {
            let reply = reply_of(dispatch_to(app, plan).await.unwrap(), 256_000).await.unwrap();
            let body = serde_json::from_slice(&reply.bytes).unwrap();
            (reply.status, summaries::shape(name, &args, body, reply.project_rev, reply.dictionary_rev))
        }
    };

    let get = || call("project_get", json!({"pid":pid}));
    let (status, mut shown) = get().await;
    assert_eq!(status, StatusCode::OK);
    assert!(shown["chapters"][0]["blocks"][0].get("seed_override").is_none());
    let before = shown["rev"].as_u64().unwrap();
    let mut undo = shown.clone();
    undo["chapters"][0]["blocks"][0]["seed_override"] = json!("legacy");
    shown["chapters"][0]["blocks"][0]["seed_override"] = json!(0);
    let (status, missing) = call("project_update", json!({"pid":pid,"project":shown})).await;
    assert_eq!((status, &missing["error"]), (StatusCode::CONFLICT, &json!("project_changed")));
    let (status, updated) = call("project_update", json!({"pid":pid,"project":shown,"rev":before})).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["chapters"][0]["blocks"][0]["seed_override"], 0);
    let change = updated["rev"].as_u64().unwrap();
    assert_ne!(change, before);

    let mut reset = updated;
    reset["chapters"][0]["blocks"][0]["seed_override"] = Value::Null;
    let (status, _) = call("project_update", json!({"pid":pid,"project":reset,"rev":before})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut invalid = reset.clone();
    invalid["chapters"][0]["blocks"][0]["seed_override"] = json!(2147483648u64);
    assert_eq!(call("project_update", json!({"pid":pid,"project":invalid,"rev":change})).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(get().await.1["rev"], change);
    reset["settings"]["params"]["seed_mode"] = json!("inc");
    let (status, reset) = call("project_update", json!({"pid":pid,"project":reset,"rev":change})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["status"][&keep.id]["next_seed"], json!({"base":77,"mode":"inc","take":2,"seed":78}));
    assert_eq!(get().await.1["status"][&other.id]["next_seed"], json!({"base":77,"mode":"inc","take":1,"seed":77}));

    let p = crate::speech::load(&workspace, &pid).unwrap();
    let b = &p.chapters[0].blocks[0];
    assert!(serde_json::to_value(b).unwrap()["seed_override"].is_null());
    assert_eq!(b.params, keep.params);
    assert_eq!((&b.takes, &b.review, b.approved_take, b.active),
        (&keep.takes, &keep.review, keep.approved_take, keep.active));
    assert_eq!(p.chapters[0].blocks[1], other);
    assert_eq!(std::fs::read(&path).unwrap(), archived);

    let revision = reset["rev"].as_u64().unwrap();
    let refused = call("project_update", json!({"pid":pid, "project":undo, "rev":revision})).await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    let response = app.clone().oneshot(Request::builder().method(Method::PUT)
        .uri(format!("/projects/{pid}"))
        .header(header::HOST, "127.0.0.1").header(header::CONTENT_TYPE, "application/json")
        .header("x-project-rev", revision.to_string()).body(Body::from(undo.to_string())).unwrap()).await.unwrap();
    assert_eq!(reply_of(response, 256_000).await.unwrap().status, StatusCode::OK);
    let reopened = get().await.1;
    let restored = &reopened["chapters"][0]["blocks"][0];
    assert!(restored.get("seed_override").is_none());
    assert_eq!(restored["params"]["seed"], 21);
    assert_eq!(restored["params"]["seed_mode"], "fixed");
    assert_eq!(restored["takes"][0]["seed"], 21);
    assert_eq!(crate::speech::load(&workspace, &pid).unwrap().chapters[0].blocks[0], keep);
    assert_eq!(std::fs::read(path).unwrap(), archived);
}

#[tokio::test]
async fn actual_mcp_project_and_archive_hide_acting_recording_metadata_but_preserve_legacy_update() {
    use crate::speech::http as speech;
    use std::io::{Read, Write};
    let dir=tempfile::tempdir().unwrap();
    let st=crate::AppState::new(dir.path());
    let pid=uuid::Uuid::new_v4().simple().to_string();
    let mut original=crate::speech::from_text("Fixture","Ordinary manuscript.","A");
    let read="Private selected line marker";
    use sha2::{Digest,Sha256};
    let wav=crate::audio::wavio::encode_wav(&vec![0.;24000],24000,1);
    let mut digest=Sha256::new();
    digest.update(b"pcm_s16le_mono\0");
    digest.update(24000_u32.to_le_bytes());
    digest.update(vec![0_u8;48000]);
    let hash=digest.finalize().iter().map(|x|format!("{x:02x}")).collect::<String>();
    let sample=serde_json::json!({"id":"private-line-id","rev":1,"purpose":"line","assetId":"private-asset-id",
        "audio":{"hash":hash,"format":"pcm_s16le_mono","from":0,"to":24000,"sampleRate":24000},
        "sampleLang":"ru","segments":[],"quality":[],"storage":"project","consent":true,"availability":"available",
        "transcript":{"text":"Private spoken transcript marker","confirmed":true,"rev":1},
        "reading":{"id":"private-reading","rev":1,"digest":crate::performance::types::digest(read)}});
    original.performance=Some(serde_json::from_value(json!({"schema":1,"samples":[sample]})).unwrap());
    original.reading_revisions.insert("private-reading@1".into(),read.into());
    let sample=&original.performance.as_ref().unwrap().samples.as_ref().unwrap()[0];
    crate::speech::storage::save_samples(&st.workspace,&pid,&original,&[(sample,&wav)]).unwrap();
    let before=crate::speech::load(&st.workspace,&pid).unwrap();
    let app=Router::new()
        .route("/projects/{pid}",axum::routing::get(speech::get).put(speech::put))
        .route("/projects/{pid}/package",axum::routing::post(speech::package))
        .route("/projects/{pid}/exports/{file}",axum::routing::get(speech::export_file))
        .route("/projects/{pid}/exports",axum::routing::get(speech::exports_list))
        .with_state(st.clone());
    let call = |name:&str,args:Value| {
        let app=app.clone();
        let plan=(speech_tools::tools().into_iter().chain(studio_tools::tools()).find(|t|t.name==name).unwrap().call)(&args).unwrap();
        async move {dispatch_to(app,plan).await.unwrap()}
    };
    let expected=serde_json::to_value(&before).unwrap();
    let nested=Router::new().route("/synthetic",axum::routing::get(move || {
        let p=expected.clone();
        async move {Json(json!({"project":p,"unrelated":{"performance":"legacy unrelated value"}}))}
    }));
    let nested=dispatch_to(nested,get("/synthetic".into()).unwrap()).await.unwrap();
    let nested:Value=serde_json::from_slice(&reply_of(nested,128000).await.unwrap().bytes).unwrap();
    assert!(nested["project"].get("performance").is_none());
    assert_eq!(nested["unrelated"]["performance"],"legacy unrelated value");
    let shown=reply_of(call("project_get",json!({"pid":pid})).await,128000).await.unwrap();
    assert_eq!(shown.status,StatusCode::OK);
    let text=reply_text(&shown);
    for private in ["Private selected line marker","Private spoken transcript marker","private-line-id","private-asset-id","private-reading"] {
        assert!(!text.contains(private),"{private}");
    }
    let raw=app.clone().oneshot(Request::builder().uri(format!("/projects/{pid}")).body(Body::empty()).unwrap()).await.unwrap();
    let text_http=reply_text(&reply_of(raw,128000).await.unwrap());
    assert!(text_http.contains("Private spoken transcript marker"));
    let mut parsed:Value=serde_json::from_str(&text).unwrap();
    assert_eq!(parsed["chapters"][0]["blocks"][0]["text"],"Ordinary manuscript.");
    parsed["name"]=json!("Renamed normally");
    let updated=call("project_update",json!({"pid":pid,"project":parsed})).await;
    assert_eq!(updated.status(),StatusCode::OK);
    let after=crate::speech::load(&st.workspace,&pid).unwrap();
    assert_eq!(after.name,"Renamed normally");
    assert_eq!(after.performance,before.performance);
    assert_eq!(after.reading_revisions,before.reading_revisions);
    let packed=call("project_package",json!({"pid":pid,"audio":false})).await;
    assert_eq!(packed.status(),StatusCode::OK);
    let result:Value=serde_json::from_slice(&reply_of(packed,8192).await.unwrap().bytes).unwrap();
    let exports=st.workspace.join(&pid).join("exports");
    let mut zip=zip::ZipArchive::new(std::fs::File::open(exports.join(result["file"].as_str().unwrap())).unwrap()).unwrap();
    let mut view=String::new();
    zip.by_name("project.json").unwrap().read_to_string(&mut view).unwrap();
    assert!(view.contains("Ordinary manuscript."));
    assert!(!view.contains("private-")&&!view.contains("Private spoken transcript marker"));
    // A renamed private archive must not show in listings or be downloaded by
    // the file tool; the ordinary desktop GET remains unchanged.
    let name="renamed.speechproj";
    let mut private=zip::ZipWriter::new(std::fs::File::create(exports.join(name)).unwrap());
    private.start_file("performance/sample-private-asset-id.wav",zip::write::SimpleFileOptions::default()).unwrap();
    private.write_all(b"synthetic fixture only").unwrap();
    private.finish().unwrap();
    let list=call("project_exports",json!({"pid":pid})).await;
    assert!(!reply_text(&reply_of(list,8192).await.unwrap()).contains(name));
    let got=call("project_export_file",json!({"pid":pid,"file":name})).await;
    assert_eq!(got.status(),StatusCode::FORBIDDEN);
    let ordinary=app.oneshot(Request::builder().uri(format!("/projects/{pid}/exports/{name}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(ordinary.status(),StatusCode::OK);
}
