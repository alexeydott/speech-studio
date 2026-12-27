use super::{get, id_only, object, post, query, text, Tool};
use serde_json::{json, Value};

fn request_schema(helper: bool) -> Value {
    let mut properties = json!({
        "source":{"type":"string","description":"Exact library name, including a variant if selected"},
        "reference_id":{"type":"string","description":"The reviewed clip from voice_transfer_reference"},
        "engine":{"type":"string","description":"An engine id from that clip"},
        "lang":{"type":"string","description":"Target language code, never auto. For ru prefer qwen3-tts-ru if installed."},
        "text":{"type":"string","description":"Target sample text"},
        "reference_text":{"type":"string","description":"Exact source clip transcript in its own language"}
    });
    let mut required = vec!["source", "reference_id", "engine", "lang"];
    if helper {
        properties["assistant_revision"] =
            json!({"type":"string","description":"The revision of the ready assistant recipient shown to the person for this request"});
        properties["action"] = json!({"type":"string","enum":["draft","phrase"]});
        properties["confirm_send"] = json!({"type":"boolean","description":"True only after the author approved sending this exact text to this external recipient for this operation"});
        required.extend(["assistant_revision", "action"]);
    } else {
        properties["reference_mode"] =
            json!({"type":"string","enum":["with_transcript","audio_only"]});
        properties["seed"] =
            json!({"type":"integer","minimum":0,"maximum":crate::engines::tts_host::SEED_RANGE-1});
        required.extend(["reference_mode", "text"]);
    }
    object(properties, &required)
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name:"voice_transfer_reference",
            description:"Prepare a temporary clip from a library voice or variant. Returns id, base, transcript, available engines, limits and assistant destination. Listen with voice_transfer_sample and correct the transcript for this clip only. See studio_guide topic voice-transfer.",
            schema: || object(json!({"source":{"type":"string"},"engine":{"type":"string","description":"Optional engine for reference duration. Use qwen3-tts-ru for the 10 s Russian stress adapter."},"audio_revision":{"type":"string"},"start":{"type":"number","minimum":0,"description":"Optional start in source seconds, with end"},"end":{"type":"number","description":"Optional end in source seconds, at most 12 seconds after start"}}), &["source"]),
            call: |args| post("/voices/transfer/reference".into(),args.clone()),
        },
        Tool {
            name:"voice_transfer_suggest",
            description:"Optional text-only helper. Use draft with reference_text to translate or phrase with text for punctuation. Check assistant.ready from the reviewed reference. A shared MCP Agent cannot be a helper recipient; the author can still enter text manually. For an external recipient show the exact text and named recipient to the author and obtain approval for this operation before setting confirm_send. Do not reuse approval or resend automatically. Wait for the job, then show the draft for review. Never applies it or synthesizes speech.",
            schema: || request_schema(true),
            call: |args| {
                let mut body = args.clone();
                let mode = match text(args,"action")?.as_str() {
                    "draft" => { text(args,"reference_text")?; "with_transcript" }
                    "phrase" => { text(args,"text")?; "audio_only" }
                    _ => return Err("Choose draft or phrase".into()),
                };
                body["reference_mode"] = json!(mode);
                post("/voices/transfer".into(),body)
            }
        },
        Tool {
            name:"voice_transfer",
            description:"Generate one temporary cross-language sample. Use the reviewed reference_id. Supply reference_text only for with_transcript. Follow the job with studio_wait, then voice_transfer_sample. Keep the same text, clip and seed when comparing modes. Prefer qwen3-tts-ru for Russian with stress. Check engine_text and auto_stress. Never chooses a winner.",
            schema: || request_schema(false),
            call: |args| {
                for key in ["reference_id","source","engine","lang","text","reference_mode"] {text(args,key)?;}
                if args.get("action").is_some() {return Err("Use voice_transfer_suggest for assistant calls".into());}
                post("/voices/transfer".into(),args.clone())
            },
        },
        Tool {
            name:"voice_transfer_sample",
            description:"Get a temporary reference or generated sample by id as a local audio file for listening.",
            schema: || id_only("id","clip or generated preview id"),
            call: |args| get(format!("/voices/transfer/sample{}",query(&[("id",Some(text(args,"id")?))]))),
        },
        Tool {
            name:"voice_transfer_keep",
            description:"Only after the person explicitly selects this generated sample by listening. Save under a fresh name. Set variant to the label to group under the original base. Omit variant for a separate voice. Never use an automatic score as approval.",
            schema: || object(json!({"id":{"type":"string"},"name":{"type":"string"},"variant":{"type":"string","minLength":1,"maxLength":32},"selected_by_user":{"type":"boolean","const":true}}), &["id","name","selected_by_user"]),
            call: |args| {
                if args["selected_by_user"] != true {return Err("The person must select this take before saving".into());}
                let mut body = json!({"id":text(args,"id")?,"name":text(args,"name")?});
                if let Some(label) = args.get("variant"){body["variant"]=label.clone();}
                post("/voices/transfer/keep".into(),body)
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tools::{annotations, Payload};

    #[test]
    fn isolate_assistant_calls_and_require_selection_for_keep() {
        let all = tools();
        let tool = |name: &str| all.iter().find(|t| t.name == name).unwrap();
        let helper = tool("voice_transfer_suggest");
        assert!(helper.description.contains("shared MCP Agent"));
        assert!((helper.schema)()["properties"]["confirm_send"]["description"].as_str().unwrap().contains("this exact text"));
        let payload = json!({"source":"A","reference_id":"clip","reference_mode":"with_transcript","engine":"fish-audio","lang":"es","text":"Hola.","reference_text":"Hello.","action":"draft","assistant_revision":"r"});
        assert!((tool("voice_transfer").call)(&payload).is_err());
        let draft = (tool("voice_transfer_suggest").call)(&payload).unwrap();
        let Payload::Json(body) = draft.payload else {
            panic!()
        };
        assert_eq!(body["reference_mode"], "with_transcript");
        for choice in [Value::Null, json!(false), json!("true"), json!(true)] {
            let save = (tool("voice_transfer_keep").call)(
                &json!({"id":"x","name":"B","selected_by_user":choice}),
            );
            assert_eq!(save.is_ok(), choice == true);
        }
        assert_eq!(annotations("voice_transfer_suggest")["openWorldHint"], true);
        assert_eq!(annotations("voice_transfer")["openWorldHint"], false);
        assert_eq!(annotations("voice_transfer_keep")["readOnlyHint"], false);
    }
}
