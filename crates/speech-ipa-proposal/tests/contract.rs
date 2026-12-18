use speech_ipa_proposal::{
    propose, suggest_block, suggest_block_with_parsed_plus, suggest_with, KindOfPiece, Origin,
    ParsedPlus, ProposalInputs, ProtectedSpan, RequestError, Review, ScalarStressChoice,
    StressChoice,
};

fn unit(s: &str) -> KindOfPiece {
    let out = propose(s, 0..s.len(), &[]).unwrap();
    assert_eq!(out.pieces.len(), 1);
    out.pieces.into_iter().next().unwrap().kind
}

fn ipa(s: &str) -> String {
    let KindOfPiece::Proposal(out) = unit(s) else {
        panic!("no IPA for {s}: {:?}", unit(s));
    };
    assert_eq!(out.origin, Origin::WrittenAcute);
    out.ipa
}

#[test]
fn primary_stress_precedes_the_syllable_not_its_vowel() {
    for (spelling, contained) in [
        ("за́мок", "ˈza"),
        ("замо́к", "ˈmo"),
        ("мука́", "ˈka"),
        ("му́ка", "ˈmu"),
        ("муку́", "ˈku"),
        ("му́ку", "ˈmu"),
        ("ири́с", "ˈrʲi"),
        ("хлопо́к", "ˈpo"),
    ] {
        let out = ipa(spelling);
        assert!(out.contains(contained), "{spelling}: {out}");
        assert_eq!(out.matches('ˈ').count(), 1);
    }
    assert_eq!(ipa("за́мок"), "ˈzamək");
    assert_eq!(ipa("замо́к"), "zɐˈmok");
}

#[test]
fn lexical_sh_and_soft_t_are_not_global_letter_replacements() {
    assert_eq!(ipa("что́"), "ˈʂto");
    assert_eq!(ipa("что́бы"), "ˈʂtobɨ");
    assert_eq!(ipa("ве́чер"), "ˈvʲet͡ɕɪr");
    assert_eq!(ipa("ве́тер"), "ˈvʲetʲɪr");
    assert_ne!(ipa("ма́т"), ipa("ма́ть"));
    assert!(ipa("ма́ть").ends_with("tʲ"));
    assert_eq!(
        unit("коне́чно"),
        KindOfPiece::ReadManually(Review::ContextDependentReading)
    );
}

#[test]
fn unmarked_homographs_never_choose_a_reading_from_prose() {
    assert_eq!(
        unit("замок"),
        KindOfPiece::NeedsStress {
            vowel_choices: vec![0, 1]
        }
    );
    assert_eq!(
        unit("муку"),
        KindOfPiece::NeedsStress {
            vowel_choices: vec![0, 1]
        }
    );
    let text = "Мы подошли к замок. Му́ку.";
    let p = propose(text, 0..text.len(), &[]).unwrap();
    let lock = p.pieces.iter().find(|t| t.original == "замок").unwrap();
    assert!(matches!(lock.kind, KindOfPiece::NeedsStress { .. }));
    assert_eq!(
        unit("солнце"),
        KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary)
    );
    assert_eq!(
        unit("веще́ство"),
        KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary)
    );
}

#[test]
fn original_paragraphs_and_unicode_scalar_anchors_are_lossless() {
    let text = "🎙️ «ЗА́МОК».\r\n\r\nЕщё: за́мок и é.";
    let p = suggest_block(text, 0..text.chars().count(), &[]).unwrap();
    let stitched = p.pieces.iter().map(|p| p.original).collect::<String>();
    assert_eq!(stitched, text);
    for p in &p.pieces {
        assert_eq!(&text[p.range.clone()], p.original);
        assert_eq!(
            text.chars()
                .skip(p.scalar_range.start)
                .take(p.scalar_range.len())
                .collect::<String>(),
            p.original
        );
    }
    assert!(p.pieces.iter().any(|p| p.original.contains("\r\n\r\n")));
    assert!(p
        .pieces
        .iter()
        .any(|p| p.original == "ЗА́МОК" && matches!(p.kind, KindOfPiece::Proposal(_))));
}

#[test]
fn combining_marks_and_emoji_cannot_be_cut() {
    let accented = "а́";
    assert_eq!(
        suggest_block(accented, 0..1, &[]),
        Err(RequestError::InvalidSelection)
    );
    let emoji = "👩‍🔬за́мок";
    assert_eq!(
        suggest_block(emoji, 0..1, &[]),
        Err(RequestError::InvalidSelection)
    );
    let p = suggest_block(emoji, 3..emoji.chars().count(), &[]).unwrap();
    assert_eq!(p.pieces[0].original, "за́мок");
    assert!(matches!(p.pieces[0].kind, KindOfPiece::Proposal(_)));
}

#[test]
fn case_and_canonical_yo_do_not_rewrite_the_selected_text() {
    let surface = "е\u{308}лка";
    assert!(
        matches!(unit(surface), KindOfPiece::LexicalOption(ref c) if c.origin == Origin::AuditedWord && c.canonical_spelling == "ёлка")
    );
    let choice = StressChoice {
        range: 0..surface.len(),
        exact: surface,
        vowel: 0,
        origin: Origin::AcceptedDictionary,
    };
    let preview = propose(surface, 0..surface.len(), &[choice]).unwrap();
    assert_eq!(preview.pieces[0].original, surface);
    let KindOfPiece::Proposal(c) = &preview.pieces[0].kind else {
        panic!("{preview:?}");
    };
    assert_eq!(c.canonical_spelling, "ёлка");
    assert_eq!(c.origin, Origin::AcceptedDictionary);
    assert!(c.ipa.starts_with("ˈj"));
    let more = "ещё\u{301}";
    assert!(ipa(more).contains("ˈɕːo"));
}

#[test]
fn untrusted_or_conflicting_stress_cannot_override_a_written_accent() {
    let written = "за́мок";
    let mixed = StressChoice {
        range: 0..written.len(),
        exact: written,
        vowel: 1,
        origin: Origin::AuthorChoice,
    };
    let result = propose(written, 0..written.len(), &[mixed]).unwrap();
    assert!(
        matches!(&result.pieces[0].kind, KindOfPiece::ConflictingReadings { written, alternative }
        if written.canonical_spelling == "за́мок" && alternative.canonical_spelling == "замо́к")
    );
    assert_eq!(unit("ё́лка́"), KindOfPiece::ReadManually(Review::InvalidMark));
    let yo = "ёлка";
    let conflict = StressChoice {
        range: 0..yo.len(),
        exact: yo,
        vowel: 1,
        origin: Origin::AuthorChoice,
    };
    assert_eq!(
        propose(yo, 0..yo.len(), &[conflict]).unwrap().pieces[0].kind,
        KindOfPiece::ReadManually(Review::ConflictingStress)
    );
}

#[test]
fn choices_only_affect_the_exact_occurrence_and_reject_stale_source() {
    let s = "замок замок";
    let choice = ScalarStressChoice {
        range: 6..11,
        exact: "замок",
        vowel: 1,
        origin: Origin::AuthorChoice,
    };
    let result = suggest_block(s, 0..s.chars().count(), std::slice::from_ref(&choice)).unwrap();
    assert!(matches!(
        result.pieces[0].kind,
        KindOfPiece::NeedsStress { .. }
    ));
    assert!(matches!(&result.pieces[2].kind, KindOfPiece::Proposal(c) if c.ipa == "zɐˈmok"));
    assert_eq!(
        suggest_block(
            "замок замки",
            0..s.chars().count(),
            std::slice::from_ref(&choice)
        ),
        Err(RequestError::InvalidChoiceAnchor)
    );
    assert_eq!(
        suggest_block(s, 0..s.chars().count(), &[choice.clone(), choice]),
        Err(RequestError::DuplicateChoice)
    );
}

#[test]
fn plus_hyphen_crlf_and_mixed_text_are_never_silently_normalized() {
    for s in ["з+амок", "C++", "3+2"] {
        assert_eq!(unit(s), KindOfPiece::ReadManually(Review::LiteralPlus));
    }
    assert_eq!(
        unit("замок‑замок"),
        KindOfPiece::ReadManually(Review::CompoundOrLineHyphen)
    );
    let split = "ве-\r\nчера";
    let preview = propose(split, 0..split.len(), &[]).unwrap();
    assert!(matches!(
        preview.pieces[0].kind,
        KindOfPiece::ReadManually(Review::CompoundOrLineHyphen)
    ));
    assert_eq!(preview.pieces[1].original, "\r\n");
    assert!(matches!(
        preview.pieces[2].kind,
        KindOfPiece::ReadManually(Review::CompoundOrLineHyphen)
    ));
    assert_eq!(
        unit("BASS"),
        KindOfPiece::ReadManually(Review::DifferentOrMixedLanguage)
    );
    assert_eq!(
        unit("你好"),
        KindOfPiece::ReadManually(Review::DifferentOrMixedLanguage)
    );
    assert_eq!(
        unit("замоk"),
        KindOfPiece::ReadManually(Review::DifferentOrMixedLanguage)
    );
}

#[test]
fn stop_before_handling_partial_words_and_raw_engine_markup() {
    let token = "вечер";
    assert_eq!(
        suggest_block(token, 1..5, &[]),
        Err(RequestError::SplitWord)
    );
    let tagged = "<|phoneme_start|>за́мок<|phoneme_end|>";
    assert_eq!(
        propose(tagged, 0..tagged.len(), &[]),
        Err(RequestError::UnsafeMarkup)
    );
}

#[test]
fn preview_has_bounded_input_and_no_implicit_chunked_application() {
    let text = "а".repeat(speech_ipa_proposal::MAX_SOURCE_BYTES);
    assert_eq!(suggest_block(&text, 0..1, &[]), Err(RequestError::TooLarge));
    let many = "а ".repeat(speech_ipa_proposal::MAX_WORDS + 1);
    assert_eq!(
        propose(&many, 0..many.len(), &[]),
        Err(RequestError::TooLarge)
    );
}

fn scalar_word(s: &str, surface: &str) -> std::ops::Range<usize> {
    let b = s.find(surface).expect("fixture spelling");
    let i = s[..b].chars().count();
    i..i + surface.chars().count()
}

fn parsed<'a>(s: &str, surface: &'a str) -> ParsedPlus<'a> {
    let word = scalar_word(s, surface);
    let offset = surface[..surface.find('+').unwrap()].chars().count();
    ParsedPlus {
        plus_scalar: word.start + offset,
        word,
        exact: surface,
    }
}

#[test]
fn wrong_author_plus_survives_and_independent_context_only_raises_conflict() {
    let text =
        "Св+ежая б+елая м+ука рассып+алась по стол+у, и уб+орка преврат+илась в насто+ящую мук+у.";
    let marks = [parsed(text, "м+ука"), parsed(text, "мук+у")];
    let independent = [
        ScalarStressChoice {
            range: marks[0].word.clone(),
            exact: "м+ука",
            vowel: 1,
            origin: Origin::ContextReview,
        },
        ScalarStressChoice {
            range: marks[1].word.clone(),
            exact: "мук+у",
            vowel: 0,
            origin: Origin::ContextReview,
        },
    ];
    let all = 0..text.chars().count();
    let raw = suggest_block(text, all.clone(), &[]).unwrap();
    assert!(raw
        .pieces
        .iter()
        .filter(|p| p.original.contains('+'))
        .all(|p| p.kind == KindOfPiece::ReadManually(Review::LiteralPlus)));

    // The crate has no context heuristic for this sentence. Without the
    // independently supplied choices it previews exactly the authored marks.
    let written = suggest_block_with_parsed_plus(text, all.clone(), &[], &marks).unwrap();
    for (surface, expected) in [("м+ука", "му́ка"), ("мук+у", "муку́")] {
        let word = written
            .pieces
            .iter()
            .find(|p| p.original == surface)
            .unwrap();
        assert!(
            matches!(&word.kind, KindOfPiece::Proposal(c) if c.origin == Origin::WrittenPlus && c.canonical_spelling == expected)
        );
    }

    let reviewed = suggest_block_with_parsed_plus(text, all, &independent, &marks).unwrap();
    assert_eq!(
        reviewed
            .pieces
            .iter()
            .map(|p| p.original)
            .collect::<String>(),
        text
    );
    for (surface, old, alternative) in [("м+ука", "му́ка", "мука́"), ("мук+у", "муку́", "му́ку")]
    {
        let token = reviewed
            .pieces
            .iter()
            .find(|p| p.original == surface)
            .unwrap();
        assert!(
            matches!(&token.kind, KindOfPiece::ConflictingReadings { written, alternative: other }
            if written.canonical_spelling == old && written.origin == Origin::WrittenPlus
            && other.canonical_spelling == alternative && other.origin == Origin::ContextReview)
        );
    }
}

#[test]
fn verified_correct_plus_and_invalid_parser_receipts() {
    let text = "мук+а и м+уку";
    let marks = [parsed(text, "мук+а"), parsed(text, "м+уку")];
    let p = suggest_block_with_parsed_plus(text, 0..text.chars().count(), &[], &marks).unwrap();
    assert!(
        matches!(&p.pieces[0].kind, KindOfPiece::Proposal(c) if c.canonical_spelling == "мука́")
    );
    assert!(
        matches!(&p.pieces[4].kind, KindOfPiece::Proposal(c) if c.canonical_spelling == "му́ку")
    );
    let mut invalid = marks[0].clone();
    invalid.plus_scalar += 1;
    assert_eq!(
        suggest_block_with_parsed_plus(text, 0..text.chars().count(), &[], &[invalid]),
        Err(RequestError::InvalidPlusAnchor)
    );
    let stale = marks[0].clone();
    let changed = "мук+у и м+уку";
    assert_eq!(
        suggest_block_with_parsed_plus(changed, 0..changed.chars().count(), &[], &[stale]),
        Err(RequestError::InvalidPlusAnchor)
    );
}

#[test]
fn ordinary_word_norms_and_closed_context_hints_are_different_outcomes() {
    for (s, expected) in [
        ("мама", "ˈmamə"),
        ("стол", "ˈstoɫ"),
        ("слово", "ˈsɫovə"),
        ("дом", "ˈdom"),
        ("река", "rʲɪˈka"),
        ("книга", "ˈknʲiɡə"),
    ] {
        assert!(
            matches!(unit(s), KindOfPiece::LexicalOption(ref c) if c.ipa == expected && c.origin == Origin::AuditedWord),
            "{s}: {:?}",
            unit(s)
        );
    }
    // One vowel alone is not evidence that a particle has isolated stress
    // when it is said with its neighbor.
    assert!(matches!(
        unit("не"),
        KindOfPiece::ReadManually(Review::OutsideAuditedVocabulary)
    ));
    let s = "замок";
    let hint = ScalarStressChoice {
        range: 0..5,
        exact: s,
        vowel: 1,
        origin: Origin::ContextReview,
    };
    assert!(
        matches!(&suggest_block(s, 0..5, &[hint]).unwrap().pieces[0].kind, KindOfPiece::ContextOption(c) if c.canonical_spelling == "замо́к")
    );
}

#[test]
fn any_author_span_overlap_overrides_generation_without_exposing_ipa() {
    let text = "ве́чер и ве́тер";
    let protected = ProtectedSpan {
        range: 1..4,
        exact: "е́ч",
    };
    let chosen = ScalarStressChoice {
        range: 0..6,
        exact: "ве́чер",
        vowel: 0,
        origin: Origin::ContextReview,
    };
    let result = suggest_with(
        text,
        0..text.chars().count(),
        ProposalInputs {
            choices: &[chosen],
            protected: std::slice::from_ref(&protected),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.pieces[0].original, "ве́чер");
    assert_eq!(result.pieces[0].kind, KindOfPiece::ProtectedAuthorReading);
    assert!(matches!(&result.pieces[4].kind, KindOfPiece::Proposal(c) if c.ipa.ends_with("tʲɪr")));
    assert_eq!(
        suggest_with(
            "ва́чер и ве́тер",
            0..text.chars().count(),
            ProposalInputs {
                protected: &[protected],
                ..Default::default()
            }
        ),
        Err(RequestError::InvalidProtectedAnchor)
    );
}
