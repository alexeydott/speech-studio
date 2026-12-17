//! MCP-specific typed operations. Never construct a browser request or editor lease.
use super::*;
pub(super) const PREFIX: &str = "composite:acting/";
static STATE: OnceLock<crate::AppState> = OnceLock::new();
pub(crate) fn install(st: crate::AppState) {
    let _ = STATE.set(st);
}
pub(super) async fn run(op: &str, args: Value) -> Result<Value, String> {
    let st = STATE.get().ok_or("acting_unavailable")?.clone();
    let op = op.to_owned();
    tokio::task::spawn_blocking(move || crate::speech::acting_api::agent_tool(&st, &op, args))
        .await
        .map_err(|_| "acting_unavailable".to_owned())?
}
fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn target() -> Value {
    object(
        json!({
            "mode":{"type":"string","enum":["style","role","scenes","cue","line","line_private","reading","batch","blind","paired_style","restored_history","evidence","prosody"]},
            "bid":{"type":"string","maxLength":96},"chapter":{"type":"string","maxLength":96},
            "take":{"type":"integer","minimum":1},
            "selected_ids":{"type":"array","minItems":1,"maxItems":32,"uniqueItems":true,"items":{"type":"string","maxLength":96}},
            "profile":{"type":"string","enum":["ru@1","zh@1"]}
        }),
        &["mode"],
    )
}
pub(super) fn tools() -> Vec<Tool> {
    catalog(crate::speech::acting_api::available())
}
fn catalog(enabled: bool) -> Vec<Tool> {
    if !enabled {
        return Vec::new();
    }
    vec![
        Tool{name:"project_performance_capabilities",description:"Read acting modes at a saved project revision. Supply bid to discover block-scoped private audition. No samples, transcripts or editor authority. Open the project first with project_get.",
             schema:||object(json!({"pid":pid(),"expected_revision":{"type":"integer","minimum":0},"bid":{"type":"string","maxLength":96}}),&["pid","expected_revision"]),
             call:|_|composite("acting/caps")},
        Tool{name:"project_performance_preview",description:"Validate a saved project selection without a write or model run. Mode style/role/paired_style needs bid; scenes needs chapter; cue needs chapter and bid; batch needs chapter and selected_ids; blind/restored_history/evidence need bid and take; line/line_private need bid and explicit profile; reading needs bid alone and can only open Reading and language; prosody needs bid alone and only opens an unselected comparison for the person, without audio, results, or a selected take. This is a dry run, not render or approval.",
             schema:||object(json!({"pid":pid(),"expected_revision":{"type":"integer","minimum":0},"target":target()}),&["pid","expected_revision","target"]),
             call:|_|composite("acting/preview")},
        Tool{name:"project_performance_request",description:"Propose a validated acting selection to the user in the matching project editor. It does not run a model, record, play private audio, collect consent, apply changes or choose a take. Use a new UUID v4 per intent. Keep proposal_id for status/cancel.",
             schema:||object(json!({"pid":pid(),"expected_revision":{"type":"integer","minimum":0},"target":target(),"request_id":{"type":"string","format":"uuid"}}),&["pid","expected_revision","target","request_id"]),
             call:|_|composite("acting/submit")},
        Tool{name:"project_performance_request_status",description:"Poll a proposal you submitted. Opened means the person opened the editor, not that any acting action ran. Never returns recording, reading or editor token.",
             schema:status_schema,call:|_|composite("acting/status")},
        Tool{name:"project_performance_request_cancel",description:"Withdraw a pending acting proposal. Cannot cancel jobs or undo changes made by the person in their editor.",
             schema:status_schema,call:|_|composite("acting/cancel")},
    ]
}
fn status_schema() -> Value {
    object(
        json!({"pid":pid(),"proposal_id":{"type":"string","format":"uuid"}}),
        &["pid", "proposal_id"],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tools_are_gated_typed_and_never_dispatch_through_browser_routes() {
        assert!(catalog(false).is_empty());
        let tools = catalog(true);
        let names: Vec<_> = tools.iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "project_performance_capabilities",
                "project_performance_preview",
                "project_performance_request",
                "project_performance_request_status",
                "project_performance_request_cancel"
            ]
        );
        for tool in tools {
            let schema = (tool.schema)();
            assert_eq!(schema["type"], "object");
            assert_eq!(schema["additionalProperties"], false);
            let c = (tool.call)(&Value::Null).unwrap();
            assert!(c.path.starts_with(PREFIX));
            assert!(matches!(c.payload, Payload::None));
            let text = schema.to_string();
            assert!(
                !text.contains("transcript")
                    && !text.contains("nonce")
                    && !text.contains("consent")
            );
        }
    }
}
