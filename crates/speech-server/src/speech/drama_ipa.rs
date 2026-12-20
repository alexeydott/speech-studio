//! Fixed, inspectable pronunciation trials. They are not a Russian phonemizer.
//! The clean words stay in the project and in word-level QC. Only this fixture's
//! exact immutable, authored word spans can become a native render payload.

pub(crate) mod runtime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) const CORPUS: &str = "ru_drama_ipa";
#[cfg(test)]
pub(crate) const DLL_EXPERIMENT: &str = speech_setup::drama_windows::AUDITED_LOCAL.sha256;
#[cfg(test)]
pub(crate) const DLL_STABLE: &str = speech_setup::drama_windows::DOT_1.sha256;
pub(crate) const WIRE_VERSION: &str = "drama-ru-fixture/2";
pub(crate) fn sha256(data: impl AsRef<[u8]>) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}
pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
const START: &str = "<|phoneme_start|>";
const END: &str = "<|phoneme_end|>";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Plain,
    Ipa,
    Compat,
    // An audition-only native transport, not a serializable Russian corpus setting.
    #[serde(skip)]
    MandarinPinyin,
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
        match self {
            Self::Plain => None,
            Self::Ipa | Self::MandarinPinyin => Some(false),
            Self::Compat => Some(true),
        }
    }

    pub(crate) fn allows(self, sha: &str) -> bool {
        speech_setup::drama_windows::AUDITED
            .iter()
            .any(|b| b.sha256 == sha && self.allows_build(*b))
    }

    fn allows_build(self, build: speech_setup::drama_windows::Build) -> bool {
        match self {
            // Pinyin is a separate capability, not inherited from RU compatibility.
            Self::MandarinPinyin => {
                build == speech_setup::drama_windows::AUDITED_LOCAL
                    || build == speech_setup::drama_windows::DOT_032_1
            }
            Self::Plain => true,
            Self::Ipa | Self::Compat => build.phoneme_trials,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Ipa => "ipa",
            Self::Compat => "compat",
            Self::MandarinPinyin => "zh-pinyin",
        }
    }
}

pub(crate) fn create_mode(body: &Value) -> Result<Option<Mode>, String> {
    if body.get("corpus").and_then(Value::as_str) != Some(CORPUS) {
        return if body.get("drama_ipa_mode").is_some() {
            Err(t!("drama-ipa-mode"))
        } else {
            Ok(None)
        };
    }
    if !cfg!(windows) {
        return Err(t!("drama-ipa-runtime"));
    }
    for (k, expected) in [("engine", "drama3"), ("lang", "ru")] {
        if body
            .get(k)
            .is_some_and(|val| val.as_str() != Some(expected))
        {
            return Err(t!("drama-ipa-scope"));
        }
    }
    if body
        .get("direction")
        .is_some_and(|s| s.as_str() != Some(""))
    {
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
    #[serde(default)]
    pub(crate) dll_sha256: String,
    #[serde(default)]
    pub(crate) ref_audio_sha256: String,
    #[serde(default)]
    pub(crate) ref_text_sha256: String,
    #[serde(default)]
    pub(crate) wire_sha256: String,
    #[serde(default)]
    pub(crate) wire_version: String,
    #[serde(default)]
    pub(crate) seed: u64,
}

impl Transport {
    pub(crate) fn matches_fixture(&self, source: &str) -> bool {
        let digest = |s: &str| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        };
        self.mode.allows(&self.dll_sha256)
            && digest(&self.ref_audio_sha256)
            && digest(&self.ref_text_sha256)
            && self.wire_version == WIRE_VERSION
            && self.seed < crate::engines::tts_host::SEED_RANGE
            && self.wire_sha256 == sha256(&self.engine_text)
            && CASES.iter().any(|f| {
                f.id == self.case_id
                    && f.text(Mode::Plain, false) == source
                    && f.text(self.mode, false) == self.engine_text
            })
    }
}

pub(crate) struct Fixture {
    pub(crate) id: &'static str,
    parts: &'static [(&'static str, Option<&'static str>)],
}

impl Fixture {
    pub(crate) fn receipt(
        &self,
        mode: Mode,
        dll: &str,
        ref_audio: &str,
        ref_text: &str,
        seed: u64,
    ) -> Transport {
        let engine_text = self.text(mode, false);
        Transport {
            mode,
            case_id: self.id.into(),
            wire_sha256: sha256(&engine_text),
            engine_text,
            wire_version: WIRE_VERSION.into(),
            dll_sha256: dll.into(),
            ref_audio_sha256: ref_audio.into(),
            ref_text_sha256: ref_text.into(),
            seed,
        }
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
            } else {
                result.push_str(word);
            }
        }
        result
    }
}

pub(crate) const CASES: &[Fixture] = &[
    Fixture {
        id: "wind-control",
        parts: &[
            ("В этот тёплый весенний день поднялся лёгкий ", None),
            ("ветер", Some("ˈvʲetʲɪr")),
            (".", None),
        ],
    },
    Fixture {
        id: "stove",
        parts: &[
            ("В углу стояла старая ", None),
            ("печка", Some("ˈpʲet͡ɕkə")),
            (", а на столе остывал чай.", None),
        ],
    },
    Fixture {
        id: "meeting",
        parts: &[
            ("Наша первая ", None),
            ("встреча", Some("ˈfstrʲet͡ɕə")),
            (" состоялась весной в небольшом кафе.", None),
        ],
    },
    Fixture {
        id: "evening-pair",
        parts: &[
            ("В этот тёплый весенний ", None),
            ("вечер", Some("ˈvʲet͡ɕɪr")),
            (" мы решили отправиться на творческий ", None),
            ("вечер", Some("ˈvʲet͡ɕɪr")),
            (".", None),
        ],
    },
];

pub(crate) fn preview(mode: Mode) -> Value {
    let cases: Vec<_> = CASES.iter().map(|c| json!({"id":c.id, "source":c.text(Mode::Plain, false),
         "engine_text":c.text(mode, false), "wire_sha256":sha256(c.text(mode,false)), "expected_effective_text":c.text(mode, true)})).collect();
    json!({"mode":mode, "supported_platform":cfg!(windows), "requires_optional_export": mode.option().is_some(), "cases":cases})
}

/// Only the full, unchanged supported case may use the special transport.
/// Unexpected edited text, another language/engine or prepared fragments are
/// never silently reinterpreted as phonemes (or sent to a cloud engine).
pub(super) fn authored(
    mode: Option<Mode>,
    source: &str,
    engine: &str,
    lang: &str,
    modified: bool,
) -> Result<Option<&'static Fixture>, String> {
    if mode.is_none() {
        return Ok(None);
    }
    if engine != "drama3" || lang != "ru" || modified {
        return Err(t!("drama-ipa-scope"));
    }
    let fixture = CASES
        .iter()
        .find(|c| c.text(Mode::Plain, false) == source)
        .ok_or_else(|| t!("drama-ipa-scope"))?;
    Ok(Some(fixture))
}

/// A dictionary may insert a timing tag which vanishes from the visible projection.
pub(super) fn verify_prepared(source: &str, synthesis: &str, lexical: &str) -> Result<(), String> {
    if source != synthesis || source != lexical {
        return Err(t!("drama-ipa-prepared-changed"));
    }
    let limit = crate::engines::get("drama3")
        .ok_or_else(|| t!("drama-ipa-scope"))?
        .max_chars
        .max(1);
    let parts = super::text::phrases(lexical, limit);
    if parts.len() == 1 && parts[0].0 == source {
        Ok(())
    } else {
        Err(t!("drama-ipa-scope"))
    }
}

/// The fixed trial and project read-only preview must agree even when a global
/// or voice-scoped dictionary rule changed after project creation.
pub(super) fn prepare_block(
    paths: &super::jobs::SpeechPaths,
    project: &super::project::SpeechProject,
    block: &super::project::Block,
    compiled: &crate::text::pron_dict::Compiled,
) -> Result<crate::text::prep::Prepared, String> {
    let voice = project.voice_of(block);
    let options =
        super::preparation::opts(paths, project, "ru", "drama3", voice.as_deref(), &[], false);
    let prepared = super::preparation::prepare_compiled(&block.text, &options, compiled)?;
    verify_prepared(
        &block.text,
        &prepared.text,
        &super::text::visible(&prepared.engine_text),
    )?;
    Ok(prepared)
}

/// Common contract for saved preview, preflight and each reloaded project block.
pub(super) fn validate_render(
    p: &super::project::SpeechProject,
    b: &super::project::Block,
    changed_input: bool,
) -> Result<Option<&'static Fixture>, String> {
    if p.settings.drama_ipa_trial.is_none() {
        return Ok(None);
    }
    let invalid = changed_input
        || p.settings.engine != "drama3"
        || p.settings.lang != "ru"
        || b.match_previous
        || !b.direction.trim().is_empty()
        || b.own_ref.is_some()
        || b.start.is_some()
        || b.end.is_some()
        || p.settings.timeline
        || p.settings.continuation
        || p.settings.auto_stress
        || p.settings.normalize
        || p.settings.params.seed_mode != "fixed"
        || p.settings.qc.takes != 1
        || p.params_of(b) != &p.settings.params
        || matches!(b.seed_override, super::project::BlockSeed::Number(_))
        || super::project::acting::binding(p, b).is_some();
    authored(
        p.settings.drama_ipa_trial,
        &b.text,
        p.engine_of(b),
        p.lang_of(b),
        invalid,
    )
}

pub(super) fn validate(p: &super::project::SpeechProject) -> Result<(), String> {
    if p.settings.drama_ipa_trial.is_some() {
        if p.settings.engine != "drama3" || p.settings.lang != "ru" {
            return Err(t!("drama-ipa-scope"));
        }
        for b in p.blocks() {
            validate_render(p, b, false)?;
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
            let [a, b, c] = [&p, &off, &on].map(|r| &r["cases"][idx]);
            assert_eq!(a["source"], a["engine_text"]);
            assert_eq!(a["source"], b["source"]);
            assert_eq!(b["engine_text"], c["engine_text"]);
            assert_eq!(b["engine_text"], b["expected_effective_text"]);
            assert_eq!(
                c["engine_text"] == c["expected_effective_text"],
                case.id == "wind-control"
            );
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
    fn receipt_proves_exact_wire_version_for_one_actual_mode_and_binary() {
        let fixture = &CASES[1];
        let source = fixture.text(Mode::Plain, false);
        let raw = fixture.receipt(
            Mode::Ipa,
            DLL_EXPERIMENT,
            &sha256(b"wav"),
            &sha256("transcript"),
            74017,
        );
        assert!(raw.matches_fixture(&source));
        assert!(!raw.matches_fixture(&CASES[2].text(Mode::Plain, false)));
        for change in ["wire", "hash", "old", "version", "ref", "seed"] {
            let mut r = raw.clone();
            match change {
                "wire" => r.engine_text.push(' '),
                "hash" => r.wire_sha256 = sha256("different"),
                "old" => r.dll_sha256 = DLL_STABLE.into(),
                "version" => r.wire_version.clear(),
                "ref" => r.ref_text_sha256.clear(),
                _ => r.seed = u64::MAX,
            }
            assert!(!r.matches_fixture(&source), "{change}");
        }
    }

    #[test]
    fn fixed_trial_does_not_accept_timing_retries_or_seed_or_voice_source_overrides() {
        let base = super::super::corpus::optional_project(CORPUS, "Test", "Narrator").unwrap();
        assert!(validate(&base).is_ok());
        for field in [
            "timeline", "start", "end", "stress", "takes", "random", "follow", "instruct", "own",
            "params",
        ] {
            let mut p = base.clone();
            match field {
                "timeline" => p.settings.timeline = true,
                "stress" => p.settings.auto_stress = true,
                "takes" => p.settings.qc.takes = 2,
                "random" => p.settings.params.seed_mode = "random".into(),
                "start" => p.chapters[0].blocks[0].start = Some(0.),
                "end" => p.chapters[0].blocks[0].end = Some(2.),
                "follow" => p.chapters[0].blocks[0].match_previous = true,
                "instruct" => p.chapters[0].blocks[0].direction = "different instruction".into(),
                "own" => p.chapters[0].blocks[0].own_ref = Some(Default::default()),
                _ => {
                    let mut params = p.settings.params.clone();
                    params.temperature += 0.1;
                    p.chapters[0].blocks[0].params = Some(params);
                }
            }
            assert!(validate(&p).is_err(), "{field}");
        }
    }

    #[test]
    fn diagnostic_stress_matrix_changes_exactly_the_named_factor() {
        let v: Value =
            serde_json::from_str(include_str!("drama_ipa/stress_controls.json")).unwrap();
        for case in v.as_array().unwrap() {
            let variants = case["forms"].as_array().unwrap();
            let a = variants[0].as_str().unwrap();
            let b = variants[1].as_str().unwrap();
            assert_ne!(sha256(a), sha256(b));
            if case["factor"] == "stress_only" {
                assert_eq!(a.replace('ˈ', ""), b.replace('ˈ', ""));
                assert_eq!((a.matches('ˈ').count(), b.matches('ˈ').count()), (1, 1));
            }
        }
    }

    #[test]
    fn distinct_trials_do_not_adopt_another_modes_take() {
        let mut p = super::super::corpus::optional_project(CORPUS, "Test", "Narrator").unwrap();
        let key = |p: &super::super::project::SpeechProject| {
            super::super::project::synth_key(
                p,
                p.blocks().next().unwrap(),
                "voice",
                "drama3",
                12.0,
                "prepared",
            )
        };
        let plain = key(&p);
        p.settings.drama_ipa_trial = None;
        assert_ne!(key(&p), plain);
        p.settings.drama_ipa_trial = Some(Mode::Ipa);
        let original = key(&p);
        p.settings.drama_ipa_trial = Some(Mode::Compat);
        let compat = key(&p);
        assert_ne!(plain, original);
        assert_ne!(original, compat);
        assert_ne!(plain, compat);
    }

    #[test]
    fn unsupported_input_and_stress_signs_are_not_transcribed() {
        let text = CASES[1].text(Mode::Plain, false);
        for (source, lang, engine, dirty) in [
            (text.as_str(), "zh", "drama3", false),
            (text.as_str(), "ru", "openrouter", false),
            ("старая п+ечка", "ru", "drama3", false),
            ("Печка and stove", "ru", "drama3", false),
            (text.as_str(), "ru", "drama3", true),
        ] {
            assert!(authored(Some(Mode::Compat), source, engine, lang, dirty).is_err());
            assert!(authored(None, source, engine, lang, dirty)
                .unwrap()
                .is_none());
        }
        assert!(Mode::parse(Some(&json!(true))).is_err());
        assert!(create_mode(&json!({"corpus":"ru_hard","drama_ipa_mode":"compat"})).is_err());
    }
}
