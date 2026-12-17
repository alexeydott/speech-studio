//! Conservative M1 bootstrap for assignments made against the existing editor.
use crate::{
    engines,
    performance::types::{
        BlockBinding, Language, LanguagePlan, LanguageSource, Mode, ReadingProfile, digest,
    },
    speech::project::{Block, SpeechProject},
};

pub(in crate::speech) fn primary(tag: &str) -> Option<&str> {
    let mut parts = tag.split('-');
    let root = parts.next()?;
    ((2..=8).contains(&root.len())
        && root.bytes().all(|b| b.is_ascii_alphabetic())
        && !["auto", "und", "mul", "zxx"]
            .iter()
            .any(|code| root.eq_ignore_ascii_case(code))
        && parts
            .all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric())))
    .then_some(root)
}

pub(in crate::speech) fn language(tag: &str, source: LanguageSource) -> Language {
    Language {
        selected: tag.into(),
        effective: tag.into(),
        source,
        engine_code: None,
        pronunciation: None,
    }
}

/// A saved plan is evidence for its checked source, not permission to ignore
/// a newer explicit language on the block. Do not rewrite the recipe or any
/// accepted take. A verified translation may legitimately speak another
/// language; checked segment maps retain their independently bound languages.
pub(in crate::speech) fn check_block_override(
    block: &Block,
    binding: &BlockBinding,
    plan: &LanguagePlan,
) -> Result<(), &'static str> {
    if block.lang.is_empty() {
        return Ok(());
    }
    let tag = block.lang.as_str();
    let root = primary(tag).ok_or("ambiguous_language")?;
    let agrees = |v: &Language| {
        v.source != LanguageSource::Unknown
            && (v.effective.eq_ignore_ascii_case(tag)
                || (!tag.contains('-')
                    && primary(&v.effective).is_some_and(|p| p.eq_ignore_ascii_case(root))))
    };
    let translated = binding.reading.as_ref().is_some_and(|r| {
        r.approved && r.requires_translation && r.original != r.selected
    });
    if !agrees(&plan.source_lang)
        || (!translated && plan.segments.is_empty()
            && (!agrees(&plan.text_lang) || !agrees(&plan.speech_lang)))
    {
        return Err("stale_source");
    }
    Ok(())
}

/// Returns stable refusal IDs. Capability evidence and explicit plan validation
/// remain the compiler's responsibility; an existing plan is never rewritten.
pub(crate) fn resolve(
    project: &SpeechProject,
    block: &Block,
    binding: &BlockBinding,
    sample_lang: Option<&str>,
) -> Result<LanguagePlan, String> {
    if block.id != binding.block_id {
        return Err("stale_source".into());
    }
    if let Some(plan) = &binding.language_plan {
        check_block_override(block, binding, plan)?;
        return Ok(plan.clone());
    }

    if let Some(reading) = &binding.reading {
        let original = project
            .reading_text(&reading.original)
            .map_err(|_| "stale_source")?;
        let selected = project
            .reading_text(&reading.selected)
            .map_err(|_| "stale_source")?;
        if original != block.text || reading.original.digest != digest(&block.text) {
            return Err("stale_source".into());
        }
        // A different pinned reading may be a translation or contain language-specific edits.
        // Its language must be declared by an explicit plan, never guessed from the original.
        if reading.requires_translation || original != selected {
            return Err("missing_translation".into());
        }
        if reading.original != reading.selected && !reading.approved {
            return Err("missing_translation".into());
        }
    }

    let (text_tag, text_source) = if block.lang.is_empty() {
        (project.lang_of(block), LanguageSource::Project)
    } else {
        (project.lang_of(block), LanguageSource::Block)
    };
    let text_primary = primary(text_tag).ok_or("ambiguous_language")?;
    let character = project
        .performance
        .as_ref()
        .and_then(|p| {
            p.characters
                .iter()
                .flatten()
                .find(|c| c.speaker == block.speaker)
        })
        .and_then(|c| c.speech_lang.as_deref());
    let (speech_tag, speech_source) = match (text_source, character) {
        (LanguageSource::Project, Some(tag)) => (tag, LanguageSource::Character),
        _ => (text_tag, text_source),
    };
    let speech_primary = primary(speech_tag).ok_or("ambiguous_language")?;
    if !text_primary.eq_ignore_ascii_case(speech_primary)
        || (text_tag.contains('-') && !text_tag.eq_ignore_ascii_case(speech_tag))
    {
        return Err("missing_translation".into());
    }

    let id = project.engine_of(block);
    let engine = engines::get(id).ok_or("missing_model")?;
    if engines::is_cloud(id) {
        return Err("unsupported_mode".into());
    }
    let code = engine
        .languages
        .iter()
        .copied()
        .find(|s| s.eq_ignore_ascii_case(speech_tag))
        .or_else(|| {
            engine
                .languages
                .iter()
                .copied()
                .find(|s| s.eq_ignore_ascii_case(speech_primary))
        });
    let code = match code {
        Some(code) => code.to_owned(),
        None if engine.languages.is_empty() => speech_primary.to_ascii_lowercase(),
        None => return Err("wrong_language".into()),
    };

    let mut speech_lang = language(speech_tag, speech_source);
    speech_lang.engine_code = Some(code);
    let source = language(text_tag, text_source);
    let sample_lang = sample_lang
        .map(|tag| {
            primary(tag)
                .map(|_| language(tag, LanguageSource::Legacy))
                .ok_or("ambiguous_language")
        })
        .transpose()?;

    Ok(LanguagePlan {
        source_lang: source.clone(),
        text_lang: source,
        speech_lang,
        voice_ref_lang: Some(language("und", LanguageSource::Unknown)),
        sample_lang,
        direction_lang: None,
        profile: ReadingProfile {
            id: "legacy-reading".into(),
            version: "1".into(),
            rules: vec![],
            segmenter: "none".into(),
            alignment_unit: "none".into(),
            metric_unit: "none".into(),
            pronunciation: vec![],
        },
        segments: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    fn binding() -> BlockBinding {
        from_value(json!({"schema":1,"blockId":"b1","mode":"inherit"})).unwrap()
    }

    fn block() -> Block {
        Block {
            id: "b1".into(),
            speaker: "A".into(),
            text: "你好".into(),
            ..Default::default()
        }
    }

    #[test]
    fn no_language_is_inferred_from_text_or_sample() {
        let p = SpeechProject::default();
        let b = block();
        assert_eq!(
            resolve(&p, &b, &binding(), Some("zh-Hans")).unwrap_err(),
            "ambiguous_language"
        );
    }

    #[test]
    fn uses_speaker_engine_and_independent_sample_and_ref_languages() {
        let mut p = SpeechProject::default();
        p.settings.lang = "en".into();
        p.settings.engine = "qwen3-tts-ru".into();
        p.cast_engines.insert("A".into(), "qwen3-tts".into());
        p.performance = Some(from_value(json!({
            "schema": 1, "characters": [
                {"id":"a", "speaker":"A", "traits":[], "moods":{}, "locks":[], "speechLang":"en-US",
                 "overrides":{}, "calibrations":[]}
            ]
        })).unwrap());
        let mut b = block();
        b.text = "Hello.".into();
        let plan = resolve(&p, &b, &binding(), Some("zh-Hans")).unwrap();
        assert_eq!(plan.source_lang.effective, "en");
        assert_eq!(plan.speech_lang.effective, "en-US");
        assert_eq!(plan.speech_lang.source, LanguageSource::Character);
        assert_eq!(plan.speech_lang.engine_code.as_deref(), Some("en"));
        assert_eq!(plan.voice_ref_lang.unwrap().effective, "und");
        assert_eq!(plan.sample_lang.unwrap().effective, "zh-Hans");
        assert!(plan.segments.is_empty());
        b.lang = "ru".into();
        let plan = resolve(&p, &b, &binding(), None).unwrap();
        assert_eq!(plan.speech_lang.source, LanguageSource::Block);
        assert_eq!(plan.speech_lang.engine_code.as_deref(), Some("ru"));
        b.lang.clear();
        p.settings.one_voice = true;
        assert_eq!(
            resolve(&p, &b, &binding(), None).unwrap_err(),
            "wrong_language"
        );
    }

    #[test]
    fn explicit_segments_and_independent_reference_survive_without_bootstrap() {
        let example: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../contracts/performance-v1/example.json"
        ))
        .unwrap();
        let mut plan: LanguagePlan =
            from_value(example["plans"][0]["snapshot"]["languagePlan"].clone()).unwrap();
        plan.segments.push(crate::performance::types::Segment {
            from: 0,
            to: 1,
            expected: "你".into(),
            text_lang: plan.text_lang.clone(),
            speech_lang: plan.speech_lang.clone(),
            profile: plan.profile.clone(),
        });
        let mut binding = binding();
        binding.language_plan = Some(plan.clone());
        assert_eq!(
            resolve(&SpeechProject::default(), &block(), &binding, None).unwrap(),
            plan
        );
    }


    #[test]
    fn frozen_project_language_never_overrides_a_new_explicit_block_locale() {
        let mut p = SpeechProject::default();
        p.settings.lang = "ru".into();
        p.settings.engine = "drama3".into();
        let mut b = block();
        let mut bound = binding();
        let prior = resolve(&p, &b, &bound, None).unwrap();
        assert_eq!(prior.speech_lang.source, LanguageSource::Project);
        bound.language_plan = Some(prior.clone());

        b.lang = "zh".into();
        assert_eq!(resolve(&p, &b, &bound, None).unwrap_err(), "stale_source");
        assert_eq!(bound.language_plan, Some(prior));
        let fresh = resolve(&p, &b, &binding(), None).unwrap();
        assert_eq!(fresh.speech_lang.source, LanguageSource::Block);
        assert_eq!(fresh.speech_lang.engine_code.as_deref(), Some("zh"));

        b.lang = "ru-RU".into();
        assert_eq!(resolve(&p, &b, &bound, None).unwrap_err(), "stale_source");
        bound.language_plan = Some(resolve(&p, &b, &binding(), None).unwrap());
        assert_eq!(resolve(&p, &b, &bound, None).unwrap().speech_lang.effective,"ru-RU");
    }

    #[test]
    fn matching_source_keeps_verified_translation_and_segment_overrides() {
        let mut p = SpeechProject::default();
        p.settings.lang = "ru".into();
        p.settings.engine = "drama3".into();
        let mut b = block();
        b.lang = "ru-RU".into();
        let mut bound = binding();
        let mut old = resolve(&p, &b, &bound, None).unwrap();
        old.text_lang = language("zh", LanguageSource::Block);
        old.speech_lang = old.text_lang.clone();
        old.speech_lang.engine_code = Some("zh".into());
        let rev = |id: &str, text: &str| crate::performance::types::TextRevision {
            id: id.into(), rev: 1, digest: digest(text),
        };
        bound.reading = Some(crate::performance::types::Reading {
            original: rev("original","Текст."), selected: rev("selected","你好"),
            approved: true, requires_translation:true, prepared_digest:digest("你好"),
        });
        bound.language_plan = Some(old.clone());
        assert_eq!(resolve(&p,&b,&bound,None).unwrap(),old);
        b.lang = "zh-Hans".into();
        assert_eq!(resolve(&p,&b,&bound,None).unwrap_err(),"stale_source");
        b.lang = "ru-RU".into();
        bound.reading.as_mut().unwrap().approved=false;
        assert_eq!(resolve(&p,&b,&bound,None).unwrap_err(),"stale_source");
        old.segments.push(crate::performance::types::Segment {
            from:0,to:1,expected:"你".into(),text_lang:old.text_lang.clone(),speech_lang:old.speech_lang.clone(),profile:old.profile.clone(),
        });
        bound.reading=None;
        bound.language_plan=Some(old.clone());
        assert_eq!(resolve(&p,&b,&bound,None).unwrap(),old);
    }

    #[test]
    fn no_guessed_language_for_different_pinned_reading() {
        let mut p = SpeechProject::default();
        p.settings.lang = "zh".into();
        let b = block();
        let mut binding = binding();
        let selected = "Hello.";
        p.reading_revisions.insert("b1@1".into(), b.text.clone());
        p.reading_revisions
            .insert("translation@1".into(), selected.into());
        binding.reading = Some(
            from_value(json!({
                "original": {"id":"b1", "rev":1, "digest":digest(&b.text)},
                "selected": {"id":"translation", "rev":1, "digest":digest(selected)},
                "approved":true, "requiresTranslation":true, "preparedDigest":digest(selected)
            }))
            .unwrap(),
        );
        assert_eq!(
            resolve(&p, &b, &binding, None).unwrap_err(),
            "missing_translation"
        );
        p.reading_revisions.remove("translation@1");
        assert_eq!(resolve(&p, &b, &binding, None).unwrap_err(), "stale_source");
    }
}

pub(in crate::speech) fn line_profile(id: &str) -> Option<ReadingProfile> {
    let (id, corpus_rule, alignment_unit, metric_unit, pronunciation) = match id {
        "ru@1" => ("ru", "ru-pilot-1", "word", "word", ["stress", "yo"]),
        "zh@1" => (
            "zh",
            "zh-mandarin-pilot-1",
            "han_scalar",
            "normalized_scalar",
            ["lexical_tone", "polyphone"],
        ),
        _ => return None,
    };
    Some(ReadingProfile {
        id: id.into(),
        version: "1".into(),
        rules: vec![corpus_rule.into()],
        segmenter: "line-lexical-v1".into(),
        alignment_unit: alignment_unit.into(),
        metric_unit: metric_unit.into(),
        pronunciation: pronunciation.map(str::to_owned).to_vec(),
    })
}

pub(in crate::speech) fn declared_line_language(id: &str, tag: &str) -> bool {
    match id {
        "ru" => ["ru", "ru-RU"]
            .iter()
            .any(|expected| tag.eq_ignore_ascii_case(expected)),
        // The speaker selected the Mandarin profile explicitly; a script tag alone is not evidence.
        "zh" => ["zh", "zh-Hans", "zh-Hant", "zh-CN", "zh-TW"]
            .iter()
            .any(|expected| tag.eq_ignore_ascii_case(expected)),
        _ => false,
    }
}

pub(in crate::speech) fn checked_line_script(id: &str, text: &str) -> bool {
    use regex::Regex;
    use std::sync::LazyLock;
    static NON_HAN_LETTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{L}&&[^\p{Han}]]").expect("Han script guard"));
    let visible = crate::speech::text::visible(text);
    visible.chars().any(char::is_alphanumeric)
        && match id {
            "ru" => visible
                .chars()
                .filter(|c| c.is_alphabetic())
                .all(|c| matches!(c, 'А'..='Я' | 'а'..='я' | 'Ё' | 'ё')),
            "zh" => !NON_HAN_LETTER.is_match(&visible),
            _ => false,
        }
}

pub(in crate::speech) fn review_only(plan: &LanguagePlan) -> bool {
    plan.speech_lang.source == LanguageSource::Block
        && plan.speech_lang.engine_code.is_none()
        && matches!(plan.profile.id.as_str(), "ru" | "zh")
        && plan.profile.version == "1"
}

// A managed Inherit Apply may store the default reading and the same ordinary
// language resolution as a new block. Reconstruct rather than trusting a
// "legacy-reading" label to authorize replacing a previously checked plan.
pub(super) fn line_bootstrap_allowed(
    project: &SpeechProject,
    block: &Block,
    binding: &BlockBinding,
) -> bool {
    let (Some(prior), Some(reading)) = (&binding.language_plan, &binding.reading) else {
        return false;
    };
    if binding.mode != Mode::Inherit
        || binding.sample.is_some()
        || binding.intent.is_some()
        || binding.reference_mode.is_some()
        || block.match_previous
        || !block.direction.trim().is_empty()
        || !reading.approved
        || reading.requires_translation
        || reading.original != reading.selected
        || project.reading_text(&reading.original).ok() != Some(block.text.as_str())
    {
        return false;
    }
    let mut plain = binding.clone();
    plain.language_plan = None;
    resolve(project, block, &plain, None).ok().as_ref() == Some(prior)
}

/// An explicit, checked Reading & language assignment has an executable S
/// and U but has not yet recorded a demonstration. It can complete only the
/// separate sample language; the existing reading, profile and engine stay frozen.
pub(in crate::speech) fn line_authored_completion(binding: &BlockBinding) -> bool {
    let (Some(plan), Some(reading)) = (&binding.language_plan, &binding.reading) else {
        return false;
    };
    binding.mode != Mode::Off
        && binding.sample.is_none()
        && reading.approved
        && !review_only(plan)
        && plan.sample_lang.is_none()
        && plan.text_lang.source == LanguageSource::Block
        && plan.speech_lang.source == LanguageSource::Block
        && line_profile(&format!("{}@{}", plan.profile.id, plan.profile.version)).as_ref()
            == Some(&plan.profile)
}

/// Bootstrap only after explicit user selection of a registered pilot profile.
/// This neither confirms pronunciation nor admits a model to line rendering.
pub(crate) fn resolve_line(
    project: &SpeechProject,
    block: &Block,
    binding: &BlockBinding,
    sample_lang: Option<&str>,
    profile_id: &str,
) -> Result<LanguagePlan, String> {
    if binding.language_plan.as_ref().is_some_and(review_only) {
        return Err("reading_annotation_only".into());
    }
    let profile = line_profile(profile_id).ok_or("missing_profile")?;
    let bootstrap = line_bootstrap_allowed(project, block, binding);
    let mut plan = if bootstrap {
        let mut plain = binding.clone();
        plain.language_plan = None;
        resolve(project, block, &plain, sample_lang)?
    } else {
        resolve(project, block, binding, sample_lang)?
    };
    let selected = match &binding.reading {
        Some(reading) => {
            let original = project
                .reading_text(&reading.original)
                .map_err(|_| "stale_source")?;
            let selected = project
                .reading_text(&reading.selected)
                .map_err(|_| "stale_source")?;
            if original != block.text {
                return Err("stale_source".into());
            }
            if reading.original != reading.selected && !reading.approved
                || reading.requires_translation && reading.original == reading.selected
            {
                return Err("missing_translation".into());
            }
            selected
        }
        None => block.text.as_str(),
    };
    if binding.language_plan.is_some() && !bootstrap
        && (plan.profile.id != profile.id
            || plan.profile.version != profile.version
            || plan.profile.alignment_unit != profile.alignment_unit
            || plan.profile.metric_unit != profile.metric_unit)
    {
        return Err("missing_profile".into());
    }
    if !declared_line_language(&profile.id, &plan.text_lang.effective)
        || !declared_line_language(&profile.id, &plan.speech_lang.effective)
        || sample_lang.is_some_and(|tag| !declared_line_language(&profile.id, tag))
    {
        return Err("wrong_language".into());
    }
    // The line renderer consumes one engine language per call. Explicit segments can
    // refine this profile but cannot silently split a mixed-language request.
    if plan.segments.iter().any(|seg| {
        !declared_line_language(&profile.id, &seg.text_lang.effective)
            || !declared_line_language(&profile.id, &seg.speech_lang.effective)
            || seg.speech_lang.engine_code != plan.speech_lang.engine_code
            || seg.profile.id != profile.id
            || seg.profile.version != profile.version
    }) {
        return Err("wrong_language".into());
    }
    if !checked_line_script(&profile.id, selected) {
        return Err("ambiguous_language".into());
    }
    let id = project.engine_of(block);
    let engine = engines::get(id).ok_or("missing_model")?;
    if engines::is_cloud(id) {
        return Err("unsupported_mode".into());
    }
    let code = plan
        .speech_lang
        .engine_code
        .as_deref()
        .ok_or("ambiguous_language")?;
    if code != profile.id || (!engine.languages.is_empty() && !engine.languages.contains(&code)) {
        return Err("wrong_language".into());
    }
    if binding.language_plan.is_none() || bootstrap {
        plan.profile = profile;
    } else if line_authored_completion(binding) {
        if let Some(tag) = sample_lang {
            if tag != plan.speech_lang.effective {
                return Err("wrong_language".into());
            }
            plan.sample_lang = Some(language(tag, LanguageSource::Legacy));
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod line_tests {
    use super::*;
    use serde_json::{Value, from_value, json};

    fn fixture(language: &str, text: &str) -> (SpeechProject, Block, BlockBinding) {
        let mut project = SpeechProject::default();
        project.settings.engine = "qwen3-tts".into();
        project.settings.lang = language.into();
        let block = Block {
            id: "b1".into(),
            speaker: "A".into(),
            text: text.into(),
            ..Default::default()
        };
        let binding = from_value(json!({"schema":1,"blockId":"b1","mode":"inherit"})).unwrap();
        (project, block, binding)
    }

    #[test]
    fn line_profile_matches_registry_but_never_changes_legacy_style_resolution() {
        let registry: Value = serde_json::from_str(include_str!(
            "../../../data/acting/speech-studio-acting-corpora.json"
        ))
        .unwrap();
        for (lang, text) in [("ru", "М+ама мыла раму."), ("zh", "明天十五点见。")]
        {
            let (project, block, binding) = fixture(lang, text);
            let plan =
                resolve_line(&project, &block, &binding, None, &format!("{lang}@1")).unwrap();
            let row = registry["corpora"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["lang"] == lang)
                .unwrap();
            assert_eq!(plan.profile.rules[0], row["profile"]);
            assert_eq!(plan.profile.metric_unit, row["unit"]);
            assert!(plan.speech_lang.pronunciation.is_none());
            assert_eq!(plan.speech_lang.engine_code.as_deref(), Some(lang));
            assert_eq!(plan.voice_ref_lang.unwrap().effective, "und");
            assert_eq!(
                resolve(&project, &block, &binding, None)
                    .unwrap()
                    .profile
                    .id,
                "legacy-reading"
            );
        }
    }

    #[test]
    fn line_profile_rejects_guesses_mixed_or_other_languages_and_engines() {
        for (lang, text, selected, expected) in [
            ("auto", "你好", "zh@1", "ambiguous_language"),
            ("yue", "你好", "zh@1", "wrong_language"),
            ("ru", "Мама и 北京", "ru@1", "ambiguous_language"),
            ("zh", "今天かな", "zh@1", "ambiguous_language"),
            ("ru", "Привет", "zh@1", "wrong_language"),
            ("ru", "Привет", "ru@2", "missing_profile"),
        ] {
            let (project, block, binding) = fixture(lang, text);
            assert_eq!(
                resolve_line(&project, &block, &binding, None, selected).unwrap_err(),
                expected
            );
        }
        let (mut project, block, binding) = fixture("zh", "明天见。");
        assert_eq!(
            resolve_line(&project, &block, &binding, Some("ru"), "zh@1").unwrap_err(),
            "wrong_language"
        );
        project.settings.engine = "qwen3-tts-ru".into();
        assert_eq!(
            resolve_line(&project, &block, &binding, None, "zh@1").unwrap_err(),
            "wrong_language"
        );
    }

    #[test]
    fn only_a_current_unmodified_ordinary_seed_can_bootstrap_line() {
        let (mut project, mut block, mut binding) = fixture("ru", "Мама мыла раму.");
        let hash = digest(&block.text);
        project.reading_revisions.insert("b1@1".into(), block.text.clone());
        binding.reading = Some(from_value(json!({
            "original":{"id":"b1","rev":1,"digest":hash},
            "selected":{"id":"b1","rev":1,"digest":hash},
            "preparedDigest":hash, "requiresTranslation":false,"approved":true
        })).unwrap());
        let ordinary = resolve(&project,&block,&binding,None).unwrap();
        binding.language_plan = Some(ordinary.clone());
        assert!(line_bootstrap_allowed(&project,&block,&binding));
        assert_eq!(resolve_line(&project,&block,&binding,Some("ru"),"ru@1").unwrap()
            .sample_lang.unwrap().effective,"ru");
        assert_eq!(binding.language_plan.as_ref(),Some(&ordinary));
        assert!(resolve_line(&project,&block,&binding,Some("zh"),"ru@1").is_err());

        let mut bad = binding.clone();
        bad.language_plan.as_mut().unwrap().profile.rules.push("custom".into());
        assert!(!line_bootstrap_allowed(&project,&block,&bad));
        assert_eq!(resolve_line(&project,&block,&bad,None,"ru@1").unwrap_err(),"missing_profile");
        bad = binding.clone();
        let prior = bad.language_plan.as_mut().unwrap();
        prior.segments.push(crate::performance::types::Segment {
            from:0,to:4,expected:"Мама".into(),
            text_lang:prior.text_lang.clone(), speech_lang:prior.speech_lang.clone(),profile:prior.profile.clone(),
        });
        assert!(!line_bootstrap_allowed(&project,&block,&bad));
        assert!(resolve_line(&project,&block,&bad,None,"ru@1").is_err());
        project.settings.lang = "zh".into();
        assert!(!line_bootstrap_allowed(&project,&block,&binding));
        assert!(resolve_line(&project,&block,&binding,None,"ru@1").is_err());
        project.settings.lang = "ru".into();
        block.text.push('!');
        assert_eq!(resolve_line(&project,&block,&binding,None,"ru@1").unwrap_err(),"stale_source");
    }

    #[test]
    fn frozen_plan_and_selected_reading_are_not_replaced() {
        let (mut project, block, mut binding) = fixture("zh", "明天见。");
        let (other_project, other_block, other_binding) = fixture("ru", "До завтра.");
        let mut plan =
            resolve_line(&other_project, &other_block, &other_binding, None, "ru@1").unwrap();
        plan.source_lang = language("zh", LanguageSource::Project);
        binding.language_plan = Some(plan.clone());
        project
            .reading_revisions
            .insert("b1@1".into(), block.text.clone());
        project
            .reading_revisions
            .insert("translation@1".into(), other_block.text.clone());
        binding.reading = Some(
            from_value(json!({
                "original":{"id":"b1","rev":1,"digest":digest(&block.text)},
                "selected":{"id":"translation","rev":1,"digest":digest(&other_block.text)},
                "approved":true,"requiresTranslation":true,"preparedDigest":digest("До з+автра.")
            }))
            .unwrap(),
        );
        assert_eq!(
            resolve_line(&project, &block, &binding, None, "ru@1").unwrap(),
            plan
        );
        assert_eq!(
            resolve_line(&project, &block, &binding, None, "zh@1").unwrap_err(),
            "missing_profile"
        );
        project
            .reading_revisions
            .insert("translation@1".into(), "changed".into());
        assert_eq!(
            resolve_line(&project, &block, &binding, None, "ru@1").unwrap_err(),
            "stale_source"
        );
    }
}
