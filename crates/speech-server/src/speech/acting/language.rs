//! Conservative M1 bootstrap for assignments made against the existing editor.
use crate::{
    engines,
    performance::types::{
        BlockBinding, Language, LanguagePlan, LanguageSource, ReadingProfile, digest,
    },
    speech::project::{Block, SpeechProject},
};

fn primary(tag: &str) -> Option<&str> {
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

fn language(tag: &str, source: LanguageSource) -> Language {
    Language {
        selected: tag.into(),
        effective: tag.into(),
        source,
        engine_code: None,
        pronunciation: None,
    }
}

/// Returns stable refusal IDs. Capability evidence and explicit plan validation remain the
/// compiler's responsibility; this function only fills a missing language plan.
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
