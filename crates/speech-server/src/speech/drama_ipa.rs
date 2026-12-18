//! Fixed, inspectable pronunciation trials. They are not a Russian phonemizer.
//! The clean words stay in the project and in word-level QC. Only this fixture's
//! exact immutable, authored word spans can become a native render payload.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) const CORPUS: &str = "ru_drama_ipa";
const START: &str = "<|phoneme_start|>";
const END: &str = "<|phoneme_end|>";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Plain,
    Ipa,
    Compat,
}

impl Mode {
    pub(crate) fn parse(input: Option<&Value>) -> Result<Self, String> {
        match input {
            None => Ok(Self::Plain),
            Some(v) => match v.as_str() {
                Some("plain") => Ok(Self::Plain),
                Some("ipa") => Ok(Self::Ipa),
                Some("compat") => Ok(Self::Compat),
                _ => Err(t!("drama-ipa-mode")),
            },
        }
    }

    pub(crate) fn option(self) -> Option<bool> {
        match self { Self::Plain => None, Self::Ipa => Some(false), Self::Compat => Some(true) }
    }

    pub(crate) fn id(self) -> &'static str {
        match self { Self::Plain => "plain", Self::Ipa => "ipa", Self::Compat => "compat" }
    }
}

pub(crate) fn create_mode(body: &Value) -> Result<Option<Mode>, String> {
    if body.get("corpus").and_then(Value::as_str) != Some(CORPUS) {
        return if body.get("drama_ipa_mode").is_some() { Err(t!("drama-ipa-mode")) } else { Ok(None) };
    }
    for (k, expected) in [("engine", "drama3"), ("lang", "ru")] {
        if body.get(k).is_some_and(|val| val.as_str() != Some(expected)) {
            return Err(t!("drama-ipa-scope"));
        }
    }
    if body.get("direction").is_some_and(|s| s.as_str() != Some("")) {
        return Err(t!("drama-ipa-scope"));
    }
    Mode::parse(body.get("drama_ipa_mode")).map(Some)
}

/// Exact transport input for a successful fixed test. This is a record of the request,
/// not a phonetic score or an assertion about the native model's internal tokens.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Transport {
    pub(crate) mode: Mode,
    pub(crate) case_id: String,
    pub(crate) engine_text: String,
}

pub(crate) struct Fixture {
    pub(crate) id: &'static str,
    parts: &'static [(&'static str, Option<&'static str>)],
}

impl Fixture {
    pub(crate) fn receipt(&self, mode: Mode) -> Transport {
        Transport { mode, case_id: self.id.into(), engine_text: self.text(mode, false) }
    }

    pub(crate) fn text(&self, mode: Mode, expected: bool) -> String {
        let mut result = String::new();
        for &(word, phones) in self.parts {
            if let Some(phones) = phones.filter(|_| mode != Mode::Plain) {
                result.push_str(START);
                if mode == Mode::Compat && expected {
                    // Preview of the opt-in patch at 7b5e8de9. Never applied to the
                    // actual request here: the native engine owns this transformation.
                    result.push_str(&phones.replace("et͡ɕ", "etʃʲ"));
                } else {
                    result.push_str(phones);
                }
                result.push_str(END);
            } else { result.push_str(word); }
        }
        result
    }
}

pub(crate) const CASES: &[Fixture] = &[
    Fixture { id: "wind-control", parts: &[("В этот тёплый весенний день поднялся лёгкий ", None), ("ветер", Some("ˈvʲetʲɪr")), (".", None)] },
    Fixture { id: "stove", parts: &[("В углу стояла старая ", None), ("печка", Some("ˈpʲet͡ɕkə")), (", а на столе остывал чай.", None)] },
    Fixture { id: "meeting", parts: &[("Наша первая ", None), ("встреча", Some("ˈfstrʲet͡ɕə")), (" состоялась весной в небольшом кафе.", None)] },
    Fixture { id: "evening-pair", parts: &[("В этот тёплый весенний ", None), ("вечер", Some("ˈvʲet͡ɕɪr")), (" мы решили отправиться на творческий ", None), ("вечер", Some("ˈvʲet͡ɕɪr")), (".", None)] },
];

pub(crate) fn preview(mode: Mode) -> Value {
    let cases: Vec<_> = CASES.iter().map(|c| json!({"id":c.id, "source":c.text(Mode::Plain, false),
         "engine_text":c.text(mode, false), "expected_effective_text":c.text(mode, true)})).collect();
    json!({"mode":mode, "requires_optional_export": mode.option().is_some(), "cases":cases})
}

/// Only the full, unchanged supported case may use the special transport.
/// Unexpected edited text, another language/engine or prepared fragments are
/// never silently reinterpreted as phonemes (or sent to a cloud engine).
pub(super) fn authored(mode: Option<Mode>, source: &str, engine: &str, lang: &str, modified: bool)
    -> Result<Option<&'static Fixture>, String> {
    if mode.is_none() { return Ok(None); }
    if engine != "drama3" || lang != "ru" || modified {
        return Err(t!("drama-ipa-scope"));
    }
    let fixture = CASES.iter().find(|c| c.text(Mode::Plain, false) == source)
        .ok_or_else(|| t!("drama-ipa-scope"))?;
    Ok(Some(fixture))
}

/// A dictionary may insert a timing tag which vanishes from the visible projection.
pub(super) fn verify_prepared(source: &str, synthesis: &str, lexical: &str) -> Result<(), String> {
    if source == synthesis && source == lexical { Ok(()) } else { Err(t!("drama-ipa-scope")) }
}

pub(super) fn validate(p: &super::project::SpeechProject) -> Result<(), String> {
    if p.settings.drama_ipa_trial.is_some() {
        if p.settings.engine != "drama3" || p.settings.lang != "ru" { return Err(t!("drama-ipa-scope")); }
        for b in p.blocks() {
            authored(p.settings.drama_ipa_trial, &b.text, p.engine_of(b), p.lang_of(b),
                b.match_previous || !b.direction.trim().is_empty())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_wire_and_expected_patch_are_separate() {
        let p = preview(Mode::Plain);
        let off = preview(Mode::Ipa);
        let on = preview(Mode::Compat);
        for (idx, case) in CASES.iter().enumerate() {
            let [a,b,c] = [&p,&off,&on].map(|r| &r["cases"][idx]);
            assert_eq!(a["source"],a["engine_text"]);
            assert_eq!(a["source"],b["source"]);
            assert_eq!(b["engine_text"],c["engine_text"]);
            assert_eq!(b["engine_text"],b["expected_effective_text"]);
            assert_eq!(c["engine_text"] == c["expected_effective_text"],case.id == "wind-control");
            assert!(!a["source"].as_str().unwrap().contains(START));
        }
    }
    #[test]
    fn trial_cannot_smuggle_a_pause_or_rate_through_an_unchanged_transcript() {
        let source = CASES[2].text(Mode::Plain, false);
        assert!(verify_prepared(&source, &source, &source).is_ok());
        assert!(verify_prepared(&source, &format!("[pause 300ms] {source}"), &source).is_err());
        assert!(verify_prepared(&source, &format!("[rate:1.2] {source}"), &source).is_err());
        assert!(verify_prepared(&source, &source, "Иное чтение.").is_err());
    }

    #[test]
    fn distinct_trials_do_not_adopt_another_modes_take() {
        let mut p = super::super::corpus::optional_project(CORPUS, "Test", "Narrator").unwrap();
        let key = |p: &super::super::project::SpeechProject| super::super::project::synth_key(
            p, p.blocks().next().unwrap(), "voice", "drama3", 12.0, "prepared");
        let plain=key(&p);
        p.settings.drama_ipa_trial=None;
        assert_eq!(key(&p),plain);
        p.settings.drama_ipa_trial=Some(Mode::Ipa);
        let original=key(&p);
        p.settings.drama_ipa_trial=Some(Mode::Compat);
        let compat=key(&p);
        assert_ne!(plain,original); assert_ne!(original,compat); assert_ne!(plain,compat);
    }

    #[test]
    fn unsupported_input_and_stress_signs_are_not_transcribed() {
        let text = CASES[1].text(Mode::Plain, false);
        for (source, lang, engine, dirty) in [(text.as_str(), "zh", "drama3", false),
            (text.as_str(), "ru", "openrouter", false), ("старая п+ечка", "ru", "drama3", false),
            ("Печка and stove", "ru", "drama3", false), (text.as_str(), "ru", "drama3", true)] {
            assert!(authored(Some(Mode::Compat),source,engine,lang,dirty).is_err());
            assert!(authored(None,source,engine,lang,dirty).unwrap().is_none());
        }
        assert!(Mode::parse(Some(&json!(true))).is_err());
        assert!(create_mode(&json!({"corpus":"ru_hard","drama_ipa_mode":"compat"})).is_err());
    }
}
