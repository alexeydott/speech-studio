//! The deterministic part of take QC. Recognition, availability and publish
//! policy deliberately remain with the caller.
use super::*;
use crate::{
    app::recognition::Heard,
    audio::{
        flags::{self, Features, Role},
        qc::{self, Check},
    },
};

pub(super) fn heard_check(
    take: &Take,
    spoken: &str,
    written: &str,
    language: &str,
    normalization_language: &str,
    strictness: &str,
    heard: Heard,
    sound: Option<&Features>,
) -> Result<Check, String> {
    heard_check_with_reviewed_gaps(
        take,
        spoken,
        written,
        language,
        normalization_language,
        strictness,
        heard,
        sound,
        |_| Ok(Vec::new()),
    )
}

pub(super) fn heard_check_with_reviewed_gaps(
    take: &Take,
    spoken: &str,
    written: &str,
    language: &str,
    normalization_language: &str,
    strictness: &str,
    mut heard: Heard,
    sound: Option<&Features>,
    check_gaps: impl FnOnce(&[crate::voices::ref_pick::Word]) -> Result<Vec<f64>, String>,
) -> Result<Check, String> {
    place_checked_words(take, &mut heard.words);
    let (expected, said) = qc::said_alike(spoken, &heard.text, normalization_language)?;
    let mut check = qc::check(&expected, &said, strictness, language);
    check.heard = heard.text;
    let pauses = timing_pauses(take, written, &expected, language, &heard.words);
    let reviewed = check_gaps(&heard.words)?;
    let end = used_sound_end(take, sound);
    check.issues = if reviewed.is_empty() {
        qc::timing_issues(&heard.words, end, &pauses)
    } else {
        qc::timing_issues_with_reviewed_gaps(&heard.words, end, &pauses, &reviewed)
    };
    if qc::repeated(
        &qc::normalize_in(&expected, language),
        &qc::normalize_in(&said, language),
    ) {
        check.issues.push("repeat".into());
    }
    check.timed = checked_timings(take, &heard.words);
    Ok(check)
}

pub(super) fn sound_check(
    check: &mut Check,
    spoken: &str,
    features: &Features,
    raised: Vec<String>,
) -> Vec<String> {
    check.speech_secs = Some(features.trimmed_s);
    check.syllables = Some(flags::syllables(spoken));
    check.lufs = features.lufs;
    let mut suspects = Vec::new();
    for flag in raised {
        match flags::role(&flag) {
            Role::Defect => check.issues.push(flag),
            Role::Note => check.notes.push(flag),
            Role::Suspect => suspects.push(flag),
        }
    }
    suspects
}

fn said(spoken: &str, heard: &str, lang: &str) -> Result<(String, String), String> {
    let written: String = stx::visible(spoken)
        .chars()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect();
    qc::said_alike(&written, heard, lang)
}

/// Acting uses the existing repeat/garble verdict, but an acoustic suspect
/// is not cleared without agreement from two distinct installed recognizers.
/// This only clears that suspect. It never changes WER or grants authority.
pub(super) fn acting_suspects(
    check: &mut Check,
    spoken: &str,
    lang: &str,
    suspects: Vec<String>,
    second: Option<&str>,
) -> Result<(), String> {
    if suspects.is_empty() {
        return Ok(());
    }
    let (expected, first) = said(spoken, &check.heard, lang)?;
    let second = second
        .map(|text| said(spoken, text, lang).map(|(_, text)| text))
        .transpose()?;
    let heard = if let Some(second) = &second {
        vec![first.as_str(), second.as_str()]
    } else {
        vec![first.as_str()]
    };
    match flags::verdict(&expected, &heard) {
        Some(defect @ ("repeat" | "garbled")) => {
            if !check.issues.iter().any(|x| x == defect) {
                check.issues.push(defect.into());
            }
        }
        None if check.text_checked
            && check.passed
            && !expected.is_empty()
            && qc::normalize_in(&expected, lang) == qc::normalize_in(&first, lang)
            && second.as_ref().is_some_and(|x| {
                qc::normalize_in(&expected, lang) == qc::normalize_in(x, lang)
            }) =>
        {
            check.notes.extend(suspects);
        }
        _ => {
            check.issues.extend(suspects);
            if !check.notes.iter().any(|x| x == "listen") {
                check.notes.push("listen".into())
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_serialization_keeps_cuts_pauses_and_flag_order() {
        let take = Take {
            cut: Some([1., 3.]),
            duration: 4.,
            ..Default::default()
        };
        let spoken = "первый второй третий";
        let written = "первый [pause 1s] второй третий";
        let heard = || Heard {
            text: "первый второй третий".into(),
            words: vec![
                crate::voices::ref_pick::Word {
                    word: "первый".into(),
                    start: 0.,
                    end: 0.4,
                },
                crate::voices::ref_pick::Word {
                    word: "второй".into(),
                    start: 0.8,
                    end: 1.2,
                },
                crate::voices::ref_pick::Word {
                    word: "третий".into(),
                    start: 1.6,
                    end: 2.1,
                },
            ],
        };
        let features = Features {
            trimmed_s: 1.8,
            lufs: Some(-18.),
            speech_end_s: 1.9,
            ..Default::default()
        };
        let flags = || vec!["quiet".into(), "silence".into(), "stretched".into()];
        // Pre-refactor fold; compare actual serialized public JSON.
        let mut old_heard = heard();
        place_checked_words(&take, &mut old_heard.words);
        let (expected, said) = qc::said_alike(spoken, &old_heard.text, "ru").unwrap();
        let mut old = qc::check(&expected, &said, "strict", "ru");
        old.heard = old_heard.text;
        old.issues = qc::timing_issues(
            &old_heard.words,
            used_sound_end(&take, Some(&features)),
            &timing_pauses(&take, written, &expected, "ru", &old_heard.words),
        );
        if qc::repeated(
            &qc::normalize_in(&expected, "ru"),
            &qc::normalize_in(&said, "ru"),
        ) {
            old.issues.push("repeat".into());
        }
        old.timed = checked_timings(&take, &old_heard.words);
        old.speech_secs = Some(features.trimmed_s);
        old.syllables = Some(flags::syllables(spoken));
        old.lufs = features.lufs;
        old.notes.push("quiet".into());
        old.issues.push("silence".into());
        let mut fresh = heard_check(
            &take,
            spoken,
            written,
            "ru",
            "ru",
            "strict",
            heard(),
            Some(&features),
        )
        .unwrap();
        assert_eq!(
            sound_check(&mut fresh, spoken, &features, flags()),
            vec!["stretched"]
        );
        assert_eq!(
            serde_json::to_value(old).unwrap(),
            serde_json::to_value(&fresh).unwrap()
        );
        assert_eq!(fresh.timed[0].1, 1.);
        assert_eq!(fresh.timed[2].2, 3.);
    }

    #[test]
    fn suspect_requires_two_matching_installed_judgments_and_never_changes_wer() {
        let target = "Она положила письмо на стол";
        let initial = || Check {
            heard: target.into(),
            text_checked: true,
            passed: true,
            wer: 0.,
            ..Default::default()
        };
        for (second, allowed) in [
            (None, false),
            (Some(""), false),
            (Some("Она положила письмо на пол"), false),
            (Some(target), true),
        ] {
            let mut c = initial();
            acting_suspects(&mut c, target, "ru", vec!["stretched".into()], second).unwrap();
            assert_eq!(c.ok(), allowed);
            assert_eq!(c.wer, 0.);
            assert_eq!(c.heard, target);
        }
        let mut c = initial();
        let repeated = "Она положила письмо на стол Она положила письмо на стол";
        acting_suspects(
            &mut c,
            target,
            "ru",
            vec!["stretched".into()],
            Some(repeated),
        )
        .unwrap();
        assert!(!c.ok());
        assert!(c.issues.iter().any(|x| x == "repeat" || x == "stretched"));
    }
}
