//! Guides an agent reads before writing for the studio: the rules its own director model is prompted with and the tags
//! each engine reads, as resources (`studio://guide/<topic>`), the `studio_guide` tool and the task prompts.

use serde_json::{json, Value};

use super::{composite, object, Tool, SKILL};

pub(crate) const GUIDE_URI: &str = "studio://guide/";

const TRANSFER: &[(&str, &str)] = &[
    ("en", include_str!("../../../../../docs/VOICE-TRANSFER.md")),
    ("ru", include_str!("../../../../../docs/VOICE-TRANSFER-RU.md")),
    ("es", include_str!("../../../../../docs/VOICE-TRANSFER-ES.md")),
    ("fr", include_str!("../../../../../docs/VOICE-TRANSFER-FR.md")),
    ("pt", include_str!("../../../../../docs/VOICE-TRANSFER-PT.md")),
    ("zh", include_str!("../../../../../docs/VOICE-TRANSFER-ZH.md")),
];

#[derive(serde::Deserialize)]
pub(crate) struct GuideLanguage { lang: Option<String> }

pub(crate) async fn transfer_help(axum::extract::Query(query): axum::extract::Query<GuideLanguage>) -> axum::Json<Value> {
    let primary = query.lang.as_deref().unwrap_or("en").split(['-', '_']).next().unwrap_or("en");
    let (lang, text) = TRANSFER.iter().copied().find(|(code, _)| code.eq_ignore_ascii_case(primary)).unwrap_or(TRANSFER[0]);
    axum::Json(json!({"lang":lang,"text":text}))
}

pub(crate) const TOPICS: &[(&str, &str)] = &[
    ("voice-transfer", "review a reference, compare cross-language clones and save a selected variant"),
    ("higgs-lora", "merge a Higgs voice LoRA offline, select the folder and restore the download"),
    ("tags", "the expression tags each engine reads, where they go in a sentence, and whether it reads a block's direction"),
    ("podcast", "a podcast script written the way the studio's director model writes one, and how it becomes a project"),
    ("audiobook", "a book split into the narrator and characters the way the studio's director model splits it, from the file to the export"),
    ("jev-clone-selection", "compare cloned takes with Jev for accent or clarity and apply a clear winner when delegated"),
];

/// The tags part of the skill, as it stands there.
fn skill_tags() -> String {
    let start = SKILL.find("- **Expression tags differ per engine**").unwrap_or(0);
    let end = SKILL[start..].find("- **Engines**").map_or(SKILL.len(), |at| start + at);
    SKILL[start..end].trim_end().to_string()
}

fn engine_tags() -> String {
    let mut out = String::new();
    for engine in crate::engines::all() {
        out.push_str(&format!("\n\n{} ({})\n{}", engine.name, engine.id, crate::engines::tag_rules(&engine)));
        out.push_str(match (engine.direction, engine.direction_presets_only) {
            (true, true) => "\nA block's direction reaches the engine only with its own voices.",
            (true, false) => "\nA block's direction reaches the engine.",
            (false, _) => "\nA block's direction is not read.",
        });
    }
    out
}

/// A guide by its topic.
pub(crate) fn guide(topic: &str) -> Option<String> {
    if let Some(lang) = topic.strip_prefix("voice-transfer/") {
        return TRANSFER.iter().find(|(code, _)| *code == lang).map(|(_, text)| (*text).to_owned());
    }
    Some(match topic {
        "voice-transfer" => TRANSFER[0].1.to_owned(),
        "higgs-lora" => include_str!("../../../../../docs/CUSTOM-VOICE-LORA.md").to_owned(),
        "tags" => format!("{}\n\nEach engine, as the studio has it (engine_tags gives one as data):{}", skill_tags(), engine_tags()),
        "podcast" => format!(
            "The rules the studio's director model writes a podcast by (podcast_write runs it):\n\n{}\n\nAs a project: voices_list for the voices; project_create with the script as lines 'Name: text' and split lines makes a block per line with its speaker; project_get, then project_update puts each line's direction into its block and each speaker's voice into the project's cast; project_synth, studio_wait, project_export. Expression tags: the guide tags.",
            crate::speech::podcast_rules("<the speakers, each as 'name - manner'>", "<language code>", "<about 140 per minute>")
        ),
        "audiobook" => format!(
            "The rules the studio's director model splits a book by (project_cast_characters runs it on one chapter):\n\n{}\n\nFrom the file: book_preview reads the book and lists its chapters (skip names one to leave out: empty, toc, front matter or cover); book_chapter gives one whole; project_create_from_book makes the project of the chapters chosen with the narrator's voice. Then per chapter project_cast_characters, or split it yourself by the rules above and save the blocks (speaker, text, direction) with project_update. Give every character a voice in the project's cast, project_synth, studio_wait, then project_export with format m4b (chapters) and part_minutes for a long book.",
            crate::speech::casting_rules("<the narrator's name>", "<the characters met so far, or none yet>", "<language code>")
        ),
        "jev-clone-selection" => {
            let (_, guide) = SKILL.split_once("#### Let Jev select a cloned take")?;
            let (guide, _) = guide.split_once("- **One call**")?;
            guide.trim().to_owned()
        }
        _ => return None,
    })
}

pub(crate) fn resources() -> Vec<Value> {
    TOPICS.iter().map(|(topic, about)| json!({ "uri": format!("{GUIDE_URI}{topic}"), "name": format!("guide: {topic}"), "title": format!("Guide: {topic}"), "description": about, "mimeType": "text/plain" })).chain(TRANSFER.iter().map(|(lang, _)| json!({"uri":format!("{GUIDE_URI}voice-transfer/{lang}"), "name":format!("guide: voice-transfer/{lang}"), "mimeType":"text/plain"}))).collect()
}

pub(crate) fn prompts() -> Vec<Value> {
    vec![
        json!({ "name": "write_podcast", "title": "Write a podcast", "description": "Write a podcast script for the studio and voice it.", "arguments": [{ "name": "topic", "description": "what the podcast is about", "required": true }, { "name": "speakers", "description": "who speaks and how, e.g. 'Anna - calm host; Oleg - excited guest'", "required": false }] }),
        json!({ "name": "make_audiobook", "title": "Make an audiobook", "description": "Turn a book file into a voiced audiobook with a narrator and characters.", "arguments": [{ "name": "path", "description": "the book file on this computer", "required": true }, { "name": "voice", "description": "the narrator's voice from voices_list", "required": false }] }),
        json!({
            "name": "select_cloned_take_with_jev", "title": "Select a cloned take with Jev",
            "description": "Compare saved takes by accent or clarity. Recommend by default. Apply a clear winner when the user delegates activation.",
            "arguments": [
                { "name": "pid", "description": "Speech project ID", "required": true },
                { "name": "bid", "description": "Speech block ID", "required": true },
                { "name": "takes", "description": "comma-separated candidate take numbers; omit to use saved director candidates", "required": false },
                { "name": "goal", "description": "accent (default) or clarity", "required": false },
                { "name": "apply", "description": "true to apply the winner when explicitly delegated; defaults to false", "required": false }
            ]
        }),
    ]
}

/// A task prompt with its arguments.
pub(crate) fn prompt(name: &str, arguments: &Value) -> Option<String> {
    let given = |key: &str| arguments.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    match name {
        "write_podcast" => {
            let speakers = given("speakers").map(|speakers| format!(" The speakers: {speakers}.")).unwrap_or_default();
            Some(format!("{}\n\n{}\n\nWrite a podcast about: {}.{speakers}", guide("podcast")?, guide("tags")?, given("topic").unwrap_or_default()))
        }
        "make_audiobook" => {
            let voice = given("voice").map(|voice| format!(" The narrator's voice: {voice}.")).unwrap_or_default();
            Some(format!("{}\n\n{}\n\nMake an audiobook of the book {}.{voice}", guide("audiobook")?, guide("tags")?, given("path").unwrap_or_default()))
        }
        "select_cloned_take_with_jev" => {
            let goal = given("goal").unwrap_or("accent");
            if !matches!(goal, "accent" | "clarity") {
                return None;
            }
            let takes = match given("takes") {
                Some(takes) => Some(takes.split(',').map(|take| {
                    take.trim().parse::<u32>().ok().filter(|number| *number > 0)
                }).collect::<Option<Vec<_>>>()?),
                None => None,
            };
            let request = json!({
                "pid": given("pid")?, "bid": given("bid")?, "takes": takes, "goal": goal,
                "apply": given("apply") == Some("true"),
            });
            Some(format!("{}\n\nRun this workflow with the following parameters: {request}", guide("jev-clone-selection")?))
        }
        _ => None,
    }
}

pub(crate) fn tools() -> Vec<Tool> {
    vec![Tool {
        name: "studio_guide",
        description: "Guides for the studio: voice-transfer (cross-language comparison, also voice-transfer/en, ru, es, fr, pt, zh), higgs-lora (offline merge and custom voice settings), tags (expression tags by engine), podcast (write and voice a podcast), audiobook (from the book to the export), and jev-clone-selection (compare cloned takes for accent or clarity). The same texts are the resources studio://guide/<topic>.",
        schema: || object(json!({ "topic": { "type": "string", "enum": TOPICS.iter().map(|(topic, _)| (*topic).to_owned()).chain(TRANSFER.iter().map(|(lang, _)| format!("voice-transfer/{lang}"))).collect::<Vec<_>>() } }), &["topic"]),
        call: |_| composite("guide"),
    }]
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    #[tokio::test]
    async fn transfer_guides_are_identical_in_mcp_and_local_ui() {
        for (code, text) in TRANSFER {
            let topic = format!("voice-transfer/{code}");
            assert_eq!(guide(&topic).as_deref(), Some(*text));
            assert!(resources().iter().any(|r| r["uri"] == format!("{GUIDE_URI}{topic}")));
            let ui = transfer_help(axum::extract::Query(GuideLanguage {lang:Some(code.to_string())})).await;
            assert_eq!(ui.0, json!({"lang":code,"text":text}));
        }
        assert!(guide("voice-transfer/invalid").is_none());
    }
}
