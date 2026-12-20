//! Hard Russian phrases kept as a regression: homographs read by their context, «ё» the text leaves out, the stress
//! people get wrong, numbers, dates, centuries and abbreviations. Each line pins how the studio's normalisation and
//! stress marking read the phrase; a project made of them, voiced with the check by recognition on, shows in the
//! quality report how an engine says them.

/// kind, phrase, how it is read (normalised and stress-marked).
const CORPUS: &str = include_str!("../../data/ru_hard_corpus.tsv");

#[cfg(test)]
pub const KINDS: [&str; 6] = ["homograph", "yo", "stress", "number", "abbr", "mixed"];

pub struct Phrase {
    #[cfg_attr(not(test), allow(dead_code))]
    pub kind: &'static str,
    pub text: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub read: &'static str,
}

pub fn phrases() -> Vec<Phrase> {
    CORPUS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut it = l.split('\t');
            Phrase { kind: it.next().unwrap_or_default(), text: it.next().unwrap_or_default(), read: it.next().unwrap_or_default() }
        })
        .collect()
}

/// A Speech project of the phrases, a block each, in Russian with stress marking, normalisation and the check by
/// recognition on: voiced by an engine, its quality report shows which phrases the engine says wrong.
pub fn project(name: &str, narrator: &str) -> crate::speech::project::SpeechProject {
    let mut p = crate::speech::project::from_text(name, "", narrator);
    p.chapters[0].blocks = phrases()
        .iter()
        .map(|ph| crate::speech::project::Block { id: crate::speech::project::new_id(), speaker: narrator.to_string(), text: ph.text.to_string(), ..Default::default() })
        .collect();
    p.settings.lang = "ru".into();
    p.settings.auto_stress = true;
    p.settings.normalize = true;
    p.settings.qc.asr_check = true;
    p
}

// The registry is the public catalogue, but its filenames are logical keys, not filesystem paths.
const ACTING_REGISTRY: &str = include_str!("../../data/acting/speech-studio-acting-corpora.json");
const ACTING_RU: &str = include_str!("../../data/acting/speech-studio-ru-acting.json");
pub(crate) const ZH_HOLDOUT: &str = "zh_acting_holdout";
const ACTING_ZH: &str = include_str!("../../data/acting/speech-studio-zh-acting.json");

/// Fixed listening prompts, in review order. Their IDs identify the fixture
/// cases, not a project's editable blocks or any ASR score.
pub(super) const RU_PROSODY: [(&str, &str); 5] = [
    ("parenthetical", "Да какая разница, в общем-то, что я надену?"),
    ("concession", "Мы всё-таки дошли до станции, хотя дождь не стихал."),
    ("indefinite", "Если кто-нибудь спросит, скажи, что я скоро вернусь."),
    ("speaker-contrast", "Это я оставила письмо, а не ты."),
    ("object-contrast", "Я оставила письмо, а не ключи."),
];

#[derive(serde::Deserialize)]
struct Registry {
    schema: u32,
    spec_revision: String,
    corpora: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    id: String,
    lang: String,
    profile: String,
    file: String,
}

/// Only spoken text from the requested split enters a project. Prompts, answers, scenes and annotations
/// are intentionally not mapped into projects (nor any path, reference or voice fields).
#[derive(serde::Deserialize)]
struct Case {
    id: String,
    text: String,
    #[serde(default)]
    holdout: bool,
}

#[derive(serde::Deserialize)]
struct Pilot {
    schema: u32,
    spec_revision: String,
    corpus: String,
    lang: String,
    profile: String,
    cases: Vec<Case>,
}

fn load_acting(json: &str) -> Option<Vec<Pilot>> {
    let registry: Registry = serde_json::from_str(json).ok()?;
    if registry.schema != 1 || registry.spec_revision != "1.4" || registry.corpora.is_empty() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut pilots = Vec::new();
    for entry in registry.corpora {
        let fixture = match (entry.id.as_str(), entry.lang.as_str(), entry.file.as_str()) {
            ("ru_acting", "ru", "speech-studio-ru-acting.json") => ACTING_RU,
            ("zh_acting", "zh", "speech-studio-zh-acting.json") => ACTING_ZH,
            _ => return None,
        };
        if !seen.insert(entry.id.clone()) {
            return None;
        }
        let pilot: Pilot = serde_json::from_str(fixture).ok()?;
        if pilot.schema != registry.schema
            || pilot.spec_revision != registry.spec_revision
            || pilot.corpus != entry.id
            || pilot.lang != entry.lang
            || pilot.profile != entry.profile
            || pilot.profile.trim().is_empty()
            || pilot.cases.is_empty()
        {
            return None;
        }
        if (pilot.corpus == "zh_acting") != pilot.cases.iter().any(|r| r.holdout)
            || pilot.cases.iter().all(|r| r.holdout) {
            return None;
        }
        let mut cases = std::collections::HashSet::new();
        if pilot.cases.iter().any(|r| r.id.trim().is_empty() || r.text.trim().is_empty() || !cases.insert(&r.id)) {
            return None;
        }
        pilots.push(pilot);
    }
    Some(pilots)
}

fn acting() -> &'static [Pilot] {
    static PILOTS: std::sync::OnceLock<Vec<Pilot>> = std::sync::OnceLock::new();
    PILOTS.get_or_init(|| load_acting(ACTING_REGISTRY).unwrap_or_else(|| {
        eprintln!("invalid embedded acting corpus registry; acting corpora disabled");
        Vec::new()
    }))
}

pub(crate) fn ids() -> Vec<&'static str> {
    let pilots = acting();
    std::iter::once("ru_hard").chain(pilots.iter().map(|p| p.corpus.as_str())).chain(["ru_prosody", super::drama_ipa::CORPUS])
        .chain(pilots.iter().any(|p| p.corpus == "zh_acting").then_some(ZH_HOLDOUT)).collect()
}

pub(super) fn optional_project(id: &str, name: &str, narrator: &str) -> Option<crate::speech::project::SpeechProject> {
    let fixture_texts: Vec<String>;
    let (lang, texts): (&str, Vec<&str>) = if id == super::drama_ipa::CORPUS {
        fixture_texts = super::drama_ipa::CASES.iter().map(|c| c.text(super::drama_ipa::Mode::Plain, false)).collect();
        ("ru", fixture_texts.iter().map(String::as_str).collect())
    } else if id == "ru_prosody" {
        ("ru", RU_PROSODY.iter().map(|(_, text)| *text).collect())
    } else {
        let holdout = id == ZH_HOLDOUT;
        let corpus = if holdout { "zh_acting" } else { id };
        let pilot = acting().iter().find(|p| p.corpus == corpus)?;
        (&pilot.lang, pilot.cases.iter().filter(|case| case.holdout == holdout).map(|case| case.text.as_str()).collect())
    };
    let mut p = crate::speech::project::from_text(name, "", narrator);
    p.chapters[0].blocks = texts.into_iter().map(|text| crate::speech::project::Block {
        id: crate::speech::project::new_id(),
        speaker: narrator.to_string(),
        text: text.to_owned(),
        ..Default::default()
    }).collect();
    p.settings.lang = lang.to_owned();
    p.settings.normalize = true;
    p.settings.auto_stress = lang == "ru";
    if id == super::drama_ipa::CORPUS {
        p.settings.auto_stress = false;
        p.settings.normalize = false;
        p.settings.engine = crate::engines::models::DRAMA_TTS.into();
        p.settings.params.seed_mode = "fixed".into();
        p.settings.params.seed = 74017;
        p.settings.qc.takes = 1;
        p.settings.drama_ipa_trial = Some(super::drama_ipa::Mode::Plain);
    }
    p.settings.qc.asr_check = true;
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_project_has_a_block_a_phrase_and_checks_by_recognition() {
        let p = project("Corpus", "Narrator");
        assert_eq!(p.chapters[0].blocks.len(), phrases().len());
        assert!(p.chapters[0].blocks.iter().all(|b| b.speaker == "Narrator"));
        assert!(p.settings.qc.asr_check && p.settings.auto_stress && p.settings.normalize && p.settings.lang == "ru");
    }

    #[test]
    fn every_phrase_has_a_known_kind_and_its_reading() {
        let all = phrases();
        assert!(all.len() >= 25);
        for p in &all {
            assert!(KINDS.contains(&p.kind), "{}: kind {}", p.text, p.kind);
            assert!(!p.text.trim().is_empty() && !p.read.trim().is_empty(), "{}: no reading", p.text);
        }
    }

    #[test]
    fn acting_catalog_checks_the_embedded_registry_before_publishing_entries() {
        assert_eq!(ids(), ["ru_hard", "ru_acting", "zh_acting", "ru_prosody", "ru_drama_ipa", "zh_acting_holdout"]);
        let mut raw: serde_json::Value = serde_json::from_str(ACTING_REGISTRY).unwrap();
        let original = raw.clone();
        raw["corpora"][0]["file"] = serde_json::json!("../speech-studio-ru-acting.json");
        assert!(load_acting(&raw.to_string()).is_none());
        raw = original.clone();
        raw["corpora"][0]["profile"] = serde_json::json!("unknown");
        assert!(load_acting(&raw.to_string()).is_none());
        raw = original.clone();
        raw["corpora"][1] = original["corpora"][0].clone();
        assert!(load_acting(&raw.to_string()).is_none());
        raw = original;
        raw["schema"] = serde_json::json!(2);
        assert!(load_acting(&raw.to_string()).is_none());
    }

    /// SPEECH_STUDIO_ROOT: a studio root with RUAccent and onnxruntime.
    #[test]
    #[ignore]
    fn the_hard_phrases_read_as_pinned() {
        let root = PathBuf::from(std::env::var("SPEECH_STUDIO_ROOT").expect("SPEECH_STUDIO_ROOT"));
        crate::set_ort_dylib_env(&root);
        let s = crate::engines::stress::Stresser::load(&crate::engines::stress::dir(Path::new(&root.join("models"))), &crate::app::ort_session).expect("RUAccent");
        let mut wrong = Vec::new();
        for p in phrases() {
            let got = s.annotate(&crate::text::normalize_ru::normalize(p.text).text).expect("annotate").text;
            eprintln!("{}\t{}\t{}", p.kind, p.text, got);
            if got != p.read {
                wrong.push(format!("{}\n  want: {}\n  got:  {}", p.text, p.read, got));
            }
        }
        assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), phrases().len(), wrong.join("\n"));
    }
}
