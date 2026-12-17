use crate::{platform::workspace::project_file, speech};
use serde_json::{Value, json};

fn fixture() -> Value {
    json!({
        "kind": "speech",
        "chapters": [
            {"id": "c1", "blocks": [
                {"id": "b1", "text": "Yes.", "speaker": "A"},
                {"id": "b2", "text": "Certainly.", "speaker": "A"}
            ]},
            {"id": "c2", "blocks": [{"id": "b3", "text": "No.", "speaker": "B"}]}
        ],
        "performance": {
            "schema": 1,
            "characters": [
                {"id": "a", "speaker": "A", "traits": [], "moods": {}, "locks": [], "overrides": {}, "calibrations": []},
                {"id": "b", "speaker": "B", "traits": [], "moods": {}, "locks": [], "overrides": {}, "calibrations": []}
            ],
            "scenes": [{
                "id": "s1", "chapter": "c1", "firstBlock": "b1", "lastBlock": "b2",
                "participants": ["a"], "addressees": [], "intent": "Ask",
                "changes": [{"blockId": "b1", "characterId": "a", "reset": false, "origin": "user"}],
                "tempoMarks": [], "transitions": ["t1"],
                "transitionDetails": [{
                    "id": "t1", "blockId": "b1", "untilBlock": "b2",
                    "steps": 2, "action": "ask", "strength": 0.5, "addressee": "a"
                }],
                "reset": false, "origin": "user"
            }]
        }
    })
}

fn store(workspace: &std::path::Path, wire: &Value) {
    let path = project_file(workspace, "transition");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(wire).unwrap()).unwrap();
}

#[test]
fn storage_roundtrips_typed_transition_and_preserves_plain_legacy_ids() {
    let temp = tempfile::tempdir().unwrap();
    let mut wire = fixture();
    store(temp.path(), &wire);
    let loaded = speech::load(temp.path(), "transition").unwrap();
    speech::validate(&loaded).unwrap();
    let roundtrip = serde_json::to_value(&loaded).unwrap();
    assert_eq!(roundtrip["performance"], wire["performance"]);

    let scene = wire["performance"]["scenes"][0].as_object_mut().unwrap();
    scene.remove("transitionDetails");
    scene.insert("transitions".into(), json!(["old-id"]));
    store(temp.path(), &wire);
    let legacy = speech::load(temp.path(), "transition").unwrap();
    speech::validate(&legacy).unwrap();
    assert_eq!(
        serde_json::to_value(&legacy).unwrap()["performance"],
        wire["performance"]
    );
}

#[test]
fn storage_and_package_validation_reject_foreign_transition_edges() {
    let temp = tempfile::tempdir().unwrap();
    for (field, foreign, status) in [
        ("blockId", "b3", 409),
        ("untilBlock", "b3", 409),
        ("addressee", "b", 422),
    ] {
        let mut wire = fixture();
        wire["performance"]["scenes"][0]["transitionDetails"][0][field] = json!(foreign);
        store(temp.path(), &wire);
        let expected = format!("performance: invalid scene transition metadata ({status})");
        assert_eq!(
            speech::load(temp.path(), "transition").unwrap_err(),
            expected
        );
        let decoded = serde_json::from_value(wire).unwrap();
        assert_eq!(speech::validate(&decoded).unwrap_err(), expected);
    }
}
