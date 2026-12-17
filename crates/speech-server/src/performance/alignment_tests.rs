use super::super::types::scalar_slice;
use super::*;
use serde_json::Value;
use speech_text::pron_dict::Entry;

#[test]
fn recorded_pause_matches_standalone_clause_mark_in_both_readings_only() {
    for (lang, text, words, mark) in [
        ("ru", "Слушай, Андрей.", ["Слушай", "Андрей"], ","),
        ("zh", "一样，如果。", ["一样", "如果"], "，"),
        ("zh", "一样,如果。", ["一样", "如果"], ","),
    ] {
        let p = Projection::from_prepared(text, &opts(lang, &[]), text, text).unwrap();
        let after = words[0].chars().count() as u32;
        for probe in [",", "，", ";", "；", "、", "!", "…", "-", "，，"] {
            let asr = vec![
                (words[0].into(), 0.03, 0.2),
                (probe.into(), 0.22, 0.28),
                (words[1].into(), 0.4, 0.6),
            ];
            let c = line::compare(&p, &asr, Some([0., 0.7]), Some([0., 0.7])).unwrap();
            assert_eq!(
                c.pause_word_frames(&p, &asr, after, 16000).is_some(),
                probe == mark || (lang == "zh" && matches!(probe, "," | "，")),
                "{lang} expected {mark:?}; recognized {probe:?}"
            );
            assert!(
                c.observe_punctuation_words(after).is_none(),
                "compound observations stay strict"
            );
        }
    }
}

#[test]
fn chinese_recognizer_comma_width_does_not_override_a_different_prepared_surface() {
    let text = "一样，如果。";
    let entries = [entry("，", ",")];
    let p = prepare(text, &opts("zh", &entries), PLAIN, |s| Ok(s.into())).unwrap();
    assert_eq!(p.pronounced, "一样,如果。");
    for mark in [",", "，"] {
        let rows = [
            ("一样".into(), 0.03, 0.2),
            (mark.into(), 0.22, 0.28),
            ("如果".into(), 0.4, 0.6),
        ];
        let c = line::compare(&p, &rows, Some([0., 0.7]), Some([0., 0.7])).unwrap();
        assert!(c.exact());
        assert!(c.pause_word_frames(&p, &rows, 2, 16000).is_none());
    }
}

#[test]
fn pause_cannot_split_a_compound_that_a_dictionary_creates() {
    let original = "где то дальше";
    let entries = [entry(" то", "-то")];
    let p = prepare(original, &opts("ru", &entries), PLAIN, |s| Ok(s.into())).unwrap();
    assert_eq!(p.pronounced, "где-то дальше");
    assert!(p.protected_compounds.is_empty());
    assert_eq!(p.pause(3), Err(Inapplicable));
    assert_eq!(p.pause(6), Ok(6));
    let rows = [
        ("где".into(), 0., 0.2),
        ("то".into(), 0.4, 0.6),
        ("дальше".into(), 0.8, 1.),
    ];
    let c = line::compare(&p, &rows, Some([0., 1.]), Some([0., 1.])).unwrap();
    assert!(c.exact());
    assert!(c.pause_word_frames(&p, &rows, 3, 16000).is_none());
    assert!(c.pause_word_frames(&p, &rows, 6, 16000).is_some());
}

fn opts<'a>(lang: &'a str, entries: &'a [Entry]) -> Opts<'a> {
    Opts {
        lang,
        voice: None,
        engine: "qwen3-tts",
        entries,
        normalize: true,
        normalize_off: &[],
    }
}
const PLAIN: Adapter = Adapter::Plain {
    acute: true,
    own: &[],
};

#[test]
fn phrase_focus_requires_whole_exact_groups_and_a_lexical_audio_frame() {
    let check = |lang: &str, text: &str, words: &[(&str, f64, f64)],
                 range: Span, clicked: u32| {
        let p = prepare(text, &opts(lang, &[]), PLAIN, |s| Ok(s.into())).unwrap();
        let expected = scalar_slice(text, range).unwrap().into();
        let f = Focus { from: range[0], to: range[1], expected };
        let heard = words.iter().map(|&(s,a,b)| (s.into(),a,b)).collect::<Vec<_>>();
        let cut = Some([0., 4.]);
        let cmp = line::compare(&p, &heard, cut, cut).unwrap();
        p.checked_line_focus(&f).is_ok() && cmp.contains_focus(&f, 1000, clicked)
    };
    let ru = [("да",0.,0.2),("какая",0.2,0.6),("разница",0.8,1.2)];
    assert!(check("ru", "Да какая разница?", &ru, [3,16], 800));
    assert!(check("ru", "Да какая разница?", &ru, [3,16], 200));
    for f in [199,600,799,1200] {
        assert!(!check("ru", "Да какая разница?", &ru, [3,16], f));
    }
    let repeated = [("не",0.,0.2),("надо",0.2,0.6),("не",0.8,1.),("надо",1.,1.2)];
    assert!(check("ru","Не надо, не надо.",&repeated,[9,16],850));
    assert!(!check("ru","Не надо, не надо.",&repeated,[9,16],50));
    assert!(!check("ru","Не надо, не надо.",&repeated,[0,16],850));
    assert!(!check("ru","Не надо, не надо.",&repeated[1..],[9,16],850));
    assert!(!check("ru","Да, какая разница?",&ru,[0,9],300));
    let punct = [("да",0.,0.15),(",",0.15,0.2),("какая",0.2,0.6),("разница",0.8,1.2)];
    assert!(!check("ru","Да какая разница?",&punct,[0,8],300));
    // Exact wording, two joined Han words and one separate word.
    let zh = [("把信",0.,0.3),("放在",0.4,0.7),("桌上",0.75,1.)];
    assert!(check("zh","把信放在桌上。",&zh,[0,4],450));
    assert!(!check("zh","把信放在桌上。",&zh,[1,4],450));
    assert!(!check("zh","把信放在桌上。",&zh,[0,3],450));
    assert!(!check("zh","把信放在桌上。",&zh,[0,4],300));
    assert!(!check("zh","把心放在桌上。",&zh,[0,4],450));
    let compound=[("в",0.,0.1),("общем",0.1,0.4),("то",0.5,0.7)];
    assert!(check("ru","В общем-то.",&compound,[0,10],550));
    assert!(check("ru","В общем-то.",&compound,[2,10],200));
    assert!(!check("ru","В общем-то.",&compound,[8,10],550));
    assert!(!check("ru","В общем-то.",&compound,[0,10],460));
    let p=prepare("Ник",&opts("ru",&[entry("Ник","стой, Андрей")]),PLAIN,|s| Ok(s.into())).unwrap();
    assert!(p.pronounced.contains(','),"dictionary fixture must really contain clause mark");
    let f=Focus{from:0,to:3,expected:"Ник".into()};
    assert!(p.focus(&f).is_ok());
    assert!(p.checked_line_focus(&f).is_err(),"expanded clauses do not form one focus");
}

fn entry(from: &str, to: &str) -> Entry {
    Entry {
        id: from.into(),
        find: from.into(),
        say: to.into(),
        whole_word: false,
        ..Default::default()
    }
}

#[test]
fn a02_alignment_checks() {
    let mut n = 0;
    for json in [
        include_str!("../../data/acting/speech-studio-ru-acting.json"),
        include_str!("../../data/acting/speech-studio-zh-acting.json"),
    ] {
        let data: Value = serde_json::from_str(json).unwrap();
        for case in data["alignment_checks"].as_array().unwrap() {
            let id = case["case_id"].as_str().unwrap();
            let row = data["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap();
            let text = row["text"].as_str().unwrap();
            let [from, to]: Span = serde_json::from_value(row["range"].clone()).unwrap();
            let f = Focus {
                from,
                to,
                expected: row["focus"].as_str().unwrap().into(),
            };
            // Fixtures prescribe an explicit reading. Legacy Russian 15:00
            // is hyphenated and the Chinese engine has no numeral expander.
            let entries = match id {
                "RU07" => vec![entry("15:00", "пятнадцать ноль ноль")],
                "RU20" => vec![entry("все", "всё")],
                "ZH07" | "ZH15" | "ZH16" => {
                    vec![entry("15:30", "十五点三十分"), entry("15:00", "十五点整")]
                }
                _ => vec![],
            };
            let p = prepare(
                text,
                &opts(data["lang"].as_str().unwrap(), &entries),
                PLAIN,
                |s| {
                    assert_eq!(s, case["normalized"].as_str().unwrap(), "{id}");
                    Ok(case["stressed"].as_str().unwrap().into())
                },
            )
            .unwrap_or_else(|err| panic!("{id}: {err}"));
            assert_eq!(p.normalized, case["normalized"], "{id}");
            assert_eq!(p.pronounced, case["stressed"], "{id}");
            if case["expected"] == "project" {
                let [norm, stress, engine] = p.focus(&f).unwrap();
                assert_eq!(serde_json::json!(norm), case["normalized_range"], "{id}");
                assert_eq!(serde_json::json!(stress), case["stressed_range"], "{id}");
                assert_eq!(p.pause(to), Ok(engine[1]), "{id}");
                assert_eq!(
                    scalar_slice(&p.engine, engine).unwrap(),
                    PLAIN
                        .apply(
                            scalar_slice(&p.pronounced, stress).unwrap(),
                            data["lang"].as_str().unwrap()
                        )
                        .0,
                    "{id}"
                );
            } else {
                assert_eq!(p.focus(&f), Err(Inapplicable), "{id}");
                let atomic: Span = serde_json::from_value(case["atomic_source"].clone()).unwrap();
                assert!(p
                    .map
                    .sn
                    .steps
                    .iter()
                    .any(|s| s.src == atomic && s.group.is_some()));
                assert_eq!(p.pause(atomic[0] + 1), Err(Inapplicable));
            }
            n += 1;
        }
    }
    assert_eq!(n, 12);
}


#[test]
fn compounds_include_only_a_licensed_leading_russian_stress_marker() {
    for (text, expected, seam) in [
        ("в +общем-то", [2, 11], 8),
        ("«+общем-то»", [1, 10], 7),
        ("x+общем-то", [2, 10], 7),
        ("2+общем-то", [2, 10], 7),
        ("++общем-то", [2, 10], 7),
        ("+кто-нибудь", [1, 11], 4),
    ] {
        let compound = protected_compounds(text, true);
        assert_eq!(compound.len(), 1, "{text}");
        assert_eq!(compound[0].source, expected, "{text}");
        assert_eq!(compound[0].seams, [seam], "{text}");
        assert!(protected_compounds(text, false).is_empty(), "{text}");
    }
}

#[test]
fn insertion_belongs_to_one_unit_on_both_edges() {
    let p = prepare("А я", &opts("ru", &[]), PLAIN, |_| Ok("+А +я".into())).unwrap();
    assert_eq!(p.engine, "А\u{301} я\u{301}");
    assert_eq!(
        p.focus(&Focus {
            from: 0,
            to: 1,
            expected: "А".into()
        }),
        Ok([[0, 1], [0, 2], [0, 2]])
    );
    assert_eq!(
        p.focus(&Focus {
            from: 2,
            to: 3,
            expected: "я".into()
        }),
        Ok([[2, 3], [3, 5], [3, 5]])
    );
    assert_eq!(p.pause(1), Ok(2));
    assert_eq!(p.pause(2), Ok(3));
    assert_eq!(p.pause(3), Ok(5));
    assert_eq!(
        p.focus(&Focus {
            from: 0,
            to: 1,
            expected: "я".into()
        }),
        Err(Stale)
    );
}

#[test]
fn graphemes_numbers_markup_and_scalar_not_utf16() {
    let text = "👩‍💻е\u{301}\r\n15:30<slow>行";
    let p = Projection::from_prepared(text, &opts("zh-Hans", &[]), text, text).unwrap();
    for i in [1, 2, 4, 6, 8, 9, 10, 11, 13, 14, 15, 16, 17] {
        assert!(!p.permitted(i), "{i}");
    }
    for i in [0, 3, 5, 7, 12, 18, 19] {
        assert!(p.permitted(i), "{i}");
    }
    assert_eq!(text.encode_utf16().count(), 21);
    assert_eq!(
        p.focus(&Focus {
            from: 18,
            to: 19,
            expected: "行".into()
        }),
        Ok([[18, 19]; 3])
    );
}

#[test]
fn no_lexical_substitution_or_global_stress() {
    assert_eq!(pronunciation("зам+ок", "з+амок", true), Err(Inapplicable));
    assert_eq!(pronunciation("всё", "все", true), Err(Inapplicable));
    assert_eq!(adaptation("не говори", "говори", true), Err(Inapplicable));
    assert_eq!(adaptation("C+A", "CA", false), Err(Inapplicable));
    for lang in ["zh-Hant", "ja", "auto", "und"] {
        let s = "銀行 15:30 7";
        let p = prepare(s, &opts(lang, &[]), PLAIN, |_| unreachable!()).unwrap();
        assert_eq!(p.pronounced, s);
    }
}

#[test]
fn repeated_dictionary_expansions_have_distinct_sources() {
    let p = prepare(
        "тест тест",
        &opts("ru", &[entry("тест", "один два")]),
        PLAIN,
        |s| Ok(s.into()),
    )
    .unwrap();
    assert_eq!(
        p.focus(&Focus {
            from: 5,
            to: 9,
            expected: "тест".into()
        }),
        Ok([[9, 17]; 3])
    );
    assert_eq!(
        normalization(
            "аа",
            "а",
            &[Step {
                from: "а".into(),
                to: "".into(),
                layer: "dictionary",
                rule: "drop".into()
            }]
        ),
        Err(Inapplicable)
    );
}

fn revision(p: &Projection) -> (LanguagePlan, Reading) {
    let root: Value = serde_json::from_str(include_str!(
        "../../../../contracts/performance-v1/example.json"
    ))
    .unwrap();
    let snapshot = &root["plans"][0]["snapshot"];
    let plan = serde_json::from_value(snapshot["languagePlan"].clone()).unwrap();
    let mut reading: Reading = serde_json::from_value(snapshot["reading"].clone()).unwrap();
    reading.selected.digest = digest(&p.source);
    reading.original = reading.selected.clone();
    reading.prepared_digest = digest(&p.pronounced);
    (plan, reading)
}

#[test]
fn chained_markup_dictionary_and_normalizer_preserve_occurrences() {
    let entries = [entry("X", "2")];
    let o = opts("ru", &entries);
    let alias = r#"<sub alias="X">тест</sub>"#;
    let source = format!("X {alias} X");
    let p = prepare(&source, &o, PLAIN, |s| Ok(s.into())).unwrap();
    assert_eq!(p.normalized, "Два два два");
    let f = Focus {
        from: 2,
        to: 2 + len(alias),
        expected: alias.into(),
    };
    assert_eq!(p.focus(&f), Ok([[4, 7]; 3]));
    assert!(p.map.sn.steps.iter().any(|s| s.rule.contains("ssml:sub")
        && s.rule.contains("dictionary:X")
        && s.rule.contains("normalizer:")));
    assert_eq!(p.pause(4), Err(Inapplicable));
    assert_eq!(
        p.focus(&Focus {
            from: len(&source) - 1,
            to: len(&source),
            expected: "X".into()
        }),
        Ok([[8, 11]; 3])
    );
}

#[test]
fn opaque_group_can_only_be_used_unanchored() {
    use super::super::types::Segment;
    // Both occurrences make the same edit path viable. A matching final
    // string is not evidence that the first or the second was deleted.
    let mut deletion = entry("а(?=а)", "");
    deletion.kind = "regex".into();
    let p = prepare("аа", &opts("ru", &[deletion]), PLAIN, |s| Ok(s.into())).unwrap();
    assert_eq!(p.normalized, "а");
    assert_eq!(p.map.sn.steps[0].rule, OPAQUE);
    assert_eq!(
        p.focus(&Focus {
            from: 0,
            to: 2,
            expected: "аа".into()
        }),
        Err(Inapplicable)
    );
    assert_eq!(p.pause(2), Err(Inapplicable));
    let (mut plan, reading) = revision(&p);
    assert_eq!(p.check(&plan, &reading), Ok(()));
    plan.segments.push(Segment {
        from: 0,
        to: 2,
        expected: "аа".into(),
        speech_lang: plan.speech_lang.clone(),
        text_lang: plan.text_lang.clone(),
        profile: plan.profile.clone(),
    });
    assert_eq!(p.check(&plan, &reading), Err(Inapplicable));
}

#[test]
fn confirmed_revision_and_pronunciation_changes_invalidate_old_checks() {
    let p = prepare("замок", &opts("ru", &[]), PLAIN, |_| {
        Ok("з+амок".into())
    })
    .unwrap();
    let q = prepare("замок", &opts("ru", &[]), PLAIN, |_| {
        Ok("зам+ок".into())
    })
    .unwrap();
    let (plan, mut reading) = revision(&p);
    assert_eq!(q.check(&plan, &reading), Err(Stale));
    reading.prepared_digest = digest(&q.pronounced);
    reading.original.digest = digest("城堡");
    reading.requires_translation = true;
    reading.approved = false;
    assert_eq!(q.check(&plan, &reading), Err(Inapplicable));
    reading.approved = true;
    assert_eq!(q.check(&plan, &reading), Ok(()));
    reading.selected.digest = digest("замки");
    assert_eq!(q.check(&plan, &reading), Err(Stale));
}

#[test]
fn u03_negation_repetition_and_numbers() {
    use line::{compare, Edit};
    for (lang, s, asr) in [
        ("ru", "Я не пойду", "Я пойду"),
        ("zh", "我没说", "我说"),
        ("zh", "銀行", "银行"),
        ("ru", "один два", "два один"),
        ("ru", "всё", "все"),
    ] {
        let p = Projection::from_prepared(s, &opts(lang, &[]), s, s).unwrap();
        let c = compare(&p, &[(asr.into(), 0., 1.)], None, None).unwrap();
        assert!(!c.exact());
        assert!(c.changes.iter().any(|x| x.edit != Edit::Match));
        assert_eq!(c.boundary(1, Some(0.4), None), Err(Inapplicable));
    }
    let p = Projection::from_prepared("等", &opts("zh", &[]), "等", "等").unwrap();
    let c = compare(&p, &[("等等".into(), 0., 1.)], None, None).unwrap();
    assert!(c.ambiguous);
    assert!(c.changes.iter().any(|x| x.edit == Edit::Repeat));
    assert_eq!(c.boundary(1, None, None), Err(Inapplicable));
}

#[test]
fn russian_hyphenated_clitic_is_exact_but_never_an_internal_pause_anchor() {
    use line::compare;
    for hyphen in ['-', '\u{2010}', '\u{2011}', '\u{00ad}'] {
        let text = format!("Да какая разница, в общем{hyphen}то, что я надену?");
        let p = Projection::from_prepared(&text, &opts("ru", &[]), &text, &text).unwrap();
        let words = |tokens: &[(&str, f64, f64)]| {
            tokens.iter().map(|&(w, a, b)| (w.to_owned(), a, b)).collect::<Vec<_>>()
        };
        let mut prefix = words(&[("Да", 0., 0.1), ("какая", 0.11, 0.45),
            ("разница", 0.46, 0.8), ("в", 0.9, 1.)]);
        let suffix = words(&[("что", 1.8, 1.9), ("я", 1.91, 2.), ("надену", 2.01, 2.4)]);
        let mut split = prefix.clone();
        split.extend(words(&[("общем", 1., 1.15), ("то", 1.4, 1.5)]));
        split.extend(suffix.clone());
        // One ASR word can cover both lexical components, and may spell the
        // hyphen differently than the source, without inventing timestamps.
        prefix.push(("общем-то".into(), 1., 1.5));
        prefix.extend(suffix);
        for timed in [split, prefix] {
            let c = compare(&p, &timed, None, None).unwrap();
            assert!(c.exact());
            for offset in [25, 26] {
                assert_eq!(p.pause(offset), Err(Inapplicable));
                assert_eq!(c.gap(offset), Err(Inapplicable));
                assert_eq!(c.adjacent_gap_index(offset), Err(Inapplicable));
                assert_eq!(c.boundary(offset, None, None), Err(Inapplicable));
                assert_eq!(c.boundary(offset, Some(1.3), None), Err(Inapplicable));
            }
            assert_eq!(p.pause(28), Ok(28));
            assert_eq!(c.gap(28), Ok([1.5, 1.8]));
            assert!(c.adjacent_gap_index(28).is_ok());
            assert_eq!(c.boundary(28, Some(1.65), None), Ok(1.65));
        }
    }
}

#[test]
fn russian_pause_seam_policy_does_not_reclassify_spaced_dashes_or_other_scripts() {
    use line::compare;
    for (lang, text, left, right, seam) in [
        ("ru", "общем - то", "общем", "то", 5),
        ("ru", "общем — то", "общем", "то", 5),
        ("en", "общем\u{2011}то", "общем", "то", 5),
        ("ru", "well\u{2011}known", "well", "known", 4),
    ] {
        let p = Projection::from_prepared(text, &opts(lang, &[]), text, text).unwrap();
        let timed = [(left.into(), 0., 0.3), (right.into(), 0.55, 0.8)];
        assert!(p.pause(seam).is_ok(), "{lang}: {text}");
        let c = compare(&p, &timed, None, None).unwrap();
        assert!(c.exact(), "{lang}: {text}");
        assert_eq!(c.gap(seam), Ok([0.3, 0.55]), "{lang}: {text}");
    }

    // U+2010 was already a general atomic text boundary for Latin. The
    // Russian pause mask neither claims that seam nor opens the old guard.
    let text = "well\u{2010}known";
    let p = Projection::from_prepared(text, &opts("ru", &[]), text, text).unwrap();
    assert!(p.protected_pause_seams.is_empty());
    assert_eq!(p.pause(4), Err(Inapplicable));
    let timed = [("well".into(), 0., 0.3), ("known".into(), 0.55, 0.8)];
    let c = compare(&p, &timed, None, None).unwrap();
    assert!(c.exact());
    assert_eq!(c.gap(4), Err(Inapplicable));

}

#[test]
fn line_cut_checked_times_manual_boundaries_never_interpolated() {
    use line::compare;
    let s = "银行行走";
    let p = Projection::from_prepared(s, &opts("zh", &[]), s, s).unwrap();
    let cut = Some([0.5004, 1.9996]);
    let words = [("银行".into(), 0.5004, 0.75), ("行走".into(), 1.2, 1.9996)];
    let c = compare(&p, &words, cut, cut).unwrap();
    assert!(c.exact());
    assert_eq!(c.boundary(1, None, cut), Err(Inapplicable));
    assert_eq!(c.boundary(1, Some(0.63), cut), Ok(0.63));
    assert_eq!(c.boundary(2, None, cut), Ok(0.75));
    assert_eq!(c.boundary(4, None, cut), Ok(1.9996));
    assert_eq!(c.boundary(1, Some(0.4), cut), Err(Invalid));
    assert_eq!(c.boundary(1, Some(0.63), None), Err(Stale));
    assert_eq!(compare(&p, &words, None, cut).unwrap_err(), Stale);
    assert_eq!(
        compare(&p, &[("银行".into(), 0., 0.3)], cut, cut).unwrap_err(),
        Invalid
    );
}

#[test]
fn line_remembers_original_atomic_expression_and_review_is_separate() {
    use line::compare;
    let p = prepare("В 15:30", &opts("ru", &[]), PLAIN, |_| {
        Ok("В пятн+адцать тр+идцать".into())
    })
    .unwrap();
    let c = compare(
        &p,
        &[
            ("В".into(), 0., 0.1),
            ("пятнадцать".into(), 0.1, 0.6),
            ("тридцать".into(), 0.7, 1.),
        ],
        None,
        None,
    )
    .unwrap();
    assert!(c.exact());
    assert_eq!(c.changes[1].source, Some([2, 7]));
    assert_eq!(c.changes[2].source, Some([2, 7]));
    assert_eq!(c.boundary(4, Some(0.56), None), Err(Inapplicable));
    assert_eq!(c.boundary(7, None, None), Ok(1.));
}

#[test]
fn confirmed_mixed_line_requires_exact_language_order_and_review() {
    use super::super::types::{LanguageSource, Segment};
    use line::{compare, Review};
    let s = "Он ответил：明天回来。";
    let p = Projection::from_prepared(s, &opts("ru", &[]), s, s).unwrap();
    let (mut plan, reading) = revision(&p);
    let mut lang = plan.speech_lang.clone();
    lang.effective = "zh-Hans".into();
    lang.selected = "zh-Hans".into();
    lang.source = LanguageSource::Segment;
    let mut profile = plan.profile.clone();
    profile.id = "zh".into();
    profile.alignment_unit = "character".into();
    plan.segments.push(Segment {
        from: 11,
        to: 15,
        expected: "明天回来".into(),
        text_lang: lang.clone(),
        speech_lang: lang,
        profile,
    });
    let c = compare(
        &p,
        &[("Он ответил".into(), 0., 1.), ("明天回来".into(), 1.1, 2.)],
        None,
        None,
    )
    .unwrap();
    let langs = ["ru", "zh-Hans"];
    let verify = |languages: &[&str], pronunciation_confirmed, anchors: &[(u32, Option<f64>)]| {
        c.confirm(
            &p,
            &plan,
            &reading,
            Review {
                languages,
                pronunciation_confirmed,
                anchors,
                current_cut: None,
            },
        )
    };
    assert_eq!(verify(&langs, true, &[(13, Some(1.5))]), Ok(vec![1.5]));
    assert_eq!(verify(&langs, true, &[(13, None)]), Err(Inapplicable));
    assert_eq!(verify(&langs, false, &[]), Err(Inapplicable));
    assert_eq!(verify(&["zh-Hans", "ru"], true, &[]), Err(Inapplicable));
    assert_eq!(
        verify(&langs, true, &[(12, Some(1.6)), (13, Some(1.5))]),
        Err(Invalid)
    );
}

#[test]
fn m2_line_preflight_checks_selected_translation_live_review_and_original_slice() {
    use super::super::types::{AudioSegment, PerformanceSample, Transcript};
    use line::{preflight, CheckedLine, Review};
    let s = "Он ответил：明天回来。";
    let p = Projection::from_prepared(s, &opts("ru", &[]), s, s).unwrap();
    let (mut plan, mut reading) = revision(&p);
    reading.selected.rev += 1;
    reading.original.digest = digest("他说：明天回来。");
    reading.requires_translation = true;
    reading.approved = true;
    let mut zh = plan.speech_lang.clone();
    zh.effective = "zh-Hans".into();
    zh.selected = "zh-Hans".into();
    let mut profile = plan.profile.clone();
    profile.id = "zh".into();
    plan.segments.push(super::super::types::Segment {
        from: 11,
        to: 15,
        expected: "明天回来".into(),
        speech_lang: zh.clone(),
        text_lang: zh,
        profile,
    });
    let data: Value = serde_json::from_str(include_str!(
        "../../../../contracts/performance-v1/example.json"
    ))
    .unwrap();
    let mut sample: PerformanceSample = serde_json::from_value(data["samples"][0].clone()).unwrap();
    sample.audio.sample_rate = 1000;
    sample.audio.from = 500;
    sample.audio.to = 2400;
    sample.consent = true;
    sample.reading = Some(reading.selected.clone());
    sample.transcript = Some(Transcript {
        text: s.into(),
        rev: 7,
        confirmed: true,
    });
    sample.segments = vec![
        AudioSegment {
            from: 500,
            to: 1300,
            sample_lang: "ru".into(),
            confirmed: true,
        },
        AudioSegment {
            from: 1400,
            to: 2400,
            sample_lang: "zh-Hans".into(),
            confirmed: true,
        },
    ];
    let cut = Some([0.5, 2.4]);
    let words = [
        ("Он ответил".into(), 0.5, 1.2),
        ("明天回来".into(), 1.4, 2.4),
    ];
    let check = |live: &PerformanceSample,
                 observed: &PerformanceSample,
                 checked_reading: &Reading,
                 words: &[(String, f64, f64)],
                 manual: Option<f64>,
                 current_cut,
                 pronounced| {
        preflight(
            &p,
            &plan,
            &reading,
            live,
            CheckedLine {
                sample: observed,
                reading: checked_reading,
                words,
                cut,
            },
            Review {
                languages: &["ru", "zh-Hans"],
                pronunciation_confirmed: pronounced,
                anchors: &[(13, manual)],
                current_cut,
            },
        )
    };
    assert_eq!(
        check(&sample, &sample, &reading, &words, Some(1.95), cut, true),
        Ok(vec![1.95])
    );
    assert_eq!(
        check(&sample, &sample, &reading, &words, None, cut, true),
        Err(Inapplicable)
    );
    assert_eq!(
        check(&sample, &sample, &reading, &words, Some(1.95), None, true),
        Err(Stale)
    );
    assert_eq!(
        check(&sample, &sample, &reading, &words, Some(1.95), cut, false),
        Err(Inapplicable)
    );
    assert_eq!(
        check(&sample, &sample, &reading, &[], Some(1.95), cut, true),
        Err(Inapplicable)
    );
    let mut other = reading.clone();
    other.selected.rev += 1;
    assert_eq!(
        check(&sample, &sample, &other, &words, Some(1.95), cut, true),
        Err(Stale)
    );

    for variant in 0..6 {
        let mut changed = sample.clone();
        match variant {
            0 => changed.transcript.as_mut().unwrap().confirmed = false,
            1 => changed.transcript.as_mut().unwrap().text = "Он не ответил：明天回来。".into(),
            2 => changed.transcript = None,
            3 => changed.segments[1].confirmed = false,
            4 => changed.segments[1].from = 1401,
            _ => changed.segments.clear(),
        }
        assert_eq!(
            check(&changed, &sample, &reading, &words, Some(1.95), cut, true),
            Err(Stale)
        );
        assert_eq!(
            check(&changed, &changed, &reading, &words, Some(1.95), cut, true),
            Err(Inapplicable),
            "{variant}"
        );
    }
    let unaligned = [("Он ответил 明天回来".into(), 0.5, 2.4)];
    assert_eq!(
        check(
            &sample,
            &sample,
            &reading,
            &unaligned,
            Some(1.95),
            cut,
            true
        ),
        Err(Inapplicable)
    );

    use super::super::types::{line_language_plan_digest, LineReviewContext, LineReviewStatus};
    use line::{witness_checked, WitnessInput};
    let transcript = sample.transcript.as_ref().unwrap();
    let context = LineReviewContext {
        project_id: "test".into(),
        block_id: "b1".into(),
        sample_id: sample.id.clone(),
        sample_rev: sample.rev,
        audio: sample.audio.clone(),
        transcript_rev: transcript.rev,
        transcript_digest: digest(&transcript.text),
        original: reading.original.clone(),
        selected: reading.selected.clone(),
        prepared_digest: reading.prepared_digest.clone(),
        language_plan_digest: line_language_plan_digest(&plan).unwrap(),
        language_plan_rev: 4,
    };
    let witness = |now: &LineReviewContext,
                   observed: &LineReviewContext,
                   words: &[(String, f64, f64)],
                   pronunciation_confirmed,
                   manual,
                   audio_ok| {
        witness_checked(
            WitnessInput {
                projection: &p,
                plan: &plan,
                reading: &reading,
                sample: &sample,
                context: now,
                checked_context: observed,
                checked: CheckedLine {
                    sample: &sample,
                    reading: &reading,
                    words,
                    cut,
                },
                review: Review {
                    languages: &["ru", "zh-Hans"],
                    pronunciation_confirmed,
                    anchors: &[(13, manual)],
                    current_cut: cut,
                },
                wav: &[42],
            },
            |bound, bytes| audio_ok && bound == &sample && bytes == [42],
        )
    };
    let (sealed, receipt) = witness(&context, &context, &words, true, Some(1.95), true).unwrap();
    assert_eq!(sealed.revalidate(&context), Ok(&receipt));
    assert_eq!(receipt.units.len(), 6);
    assert_eq!(receipt.units[2].source, [11, 12]);
    assert_eq!(receipt.units[2].transcript, [11, 12]);
    assert_eq!(receipt.units[2].frames, [1400, 2400]);
    assert_eq!(receipt.anchors[0].frame, 1950);
    let bad = |check: Result<_, line::WitnessFailure>| {
        let e = check.unwrap_err();
        (e.status, e.outcome.status)
    };
    let mut new = context.clone();
    new.language_plan_rev += 1;
    assert_eq!(
        bad(witness(&new, &context, &words, true, Some(1.95), true)),
        (Stale, LineReviewStatus::Stale)
    );
    assert_eq!(
        bad(witness(&context, &context, &words, true, Some(1.95), false)),
        (Stale, LineReviewStatus::Stale)
    );
    assert_eq!(
        bad(witness(&context, &context, &words, false, Some(1.95), true)),
        (Inapplicable, LineReviewStatus::PronunciationRequired)
    );
    assert_eq!(
        bad(witness(&context, &context, &words, true, None, true)),
        (Inapplicable, LineReviewStatus::AmbiguousAlignment)
    );
    let wrong = [
        ("Он не ответил".into(), 0.5, 1.2),
        ("明天回来".into(), 1.4, 2.4),
    ];
    assert_eq!(
        bad(witness(&context, &context, &wrong, true, Some(1.95), true)),
        (Inapplicable, LineReviewStatus::LexicalMismatch)
    );

    use sha2::{Digest, Sha256};
    let mut wav = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: sample.audio.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut wav, spec).unwrap();
    let mut hash = Sha256::new();
    hash.update(b"pcm_s16le_mono\0");
    hash.update(spec.sample_rate.to_le_bytes());
    for i in 0..sample.audio.to {
        writer.write_sample(i as i16).unwrap();
        hash.update((i as i16).to_le_bytes());
    }
    writer.finalize().unwrap();
    let mut sample = sample.clone();
    sample.audio.hash = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let mut context = context.clone();
    context.audio = sample.audio.clone();
    let real = |bytes: &[u8]| {
        line::witness(WitnessInput {
            projection: &p,
            plan: &plan,
            reading: &reading,
            sample: &sample,
            context: &context,
            checked_context: &context,
            checked: CheckedLine {
                sample: &sample,
                reading: &reading,
                words: &words,
                cut,
            },
            review: Review {
                languages: &["ru", "zh-Hans"],
                pronunciation_confirmed: true,
                anchors: &[(13, Some(1.95))],
                current_cut: cut,
            },
            wav: bytes,
        })
    };
    let mut bytes = wav.into_inner();
    assert_eq!(real(&bytes).unwrap().1.anchors[0].frame, 1950);
    *bytes.last_mut().unwrap() ^= 1;
    assert_eq!(bad(real(&bytes)), (Stale, LineReviewStatus::Stale));
}
