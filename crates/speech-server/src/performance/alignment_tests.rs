use super::super::types::scalar_slice;
use super::*;
use serde_json::Value;
use speech_text::pron_dict::Entry;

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
