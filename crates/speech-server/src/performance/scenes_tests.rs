use super::super::types::{StateChange, TextRevision};
use super::*;
use serde_json::json;

fn people() -> Vec<CharacterProfile> {
    ["a", "b", "n"]
        .iter()
        .map(|id| {
            serde_json::from_value(json!({
        "id":id,"speaker":id,"traits":[],"defaultStyleRev":"base@1","moods":{"angry":"sharp@2"},
        "locks":[],"overrides":{},"calibrations":[]
    })).unwrap()
        })
        .collect()
}
fn line<'a>(id: &'a str, role: &'a str) -> LineInput<'a> {
    LineInput {
        id,
        role,
        part: if role == "n" {
            Part::Narration
        } else {
            Part::Dialogue
        },
        original: "Слово.",
        selected: "Слово.",
        reading: None,
        languages: None,
        hidden: false,
        protected: false,
        manual: false,
        linked: true,
        style_override: None,
    }
}
fn chapter<'a>(lines: &'a [LineInput<'a>], people: &'a [CharacterProfile]) -> ChapterInput<'a> {
    ChapterInput {
        project: "p",
        revision: 7,
        id: "ch1",
        lines,
        characters: people,
        marks: &[],
        current: &[],
    }
}
fn scenes() -> Vec<ScenePlan> {
    let mut scene = ScenePlan {
        id: "s".into(),
        chapter: "ch1".into(),
        first_block: "b1".into(),
        last_block: "b5".into(),
        participants: vec!["a".into(), "b".into(), "n".into()],
        addressees: vec![],
        intent: "promise".into(),
        changes: vec![],
        tempo_marks: vec![],
        transitions: vec![],
        transition_details: None,
        reset: true,
        origin: Origin::User,
    };
    let next = ScenePlan {
        id: "next".into(),
        first_block: "b6".into(),
        last_block: "b6".into(),
        ..scene.clone()
    };
    scene.changes.push(StateChange {
        block_id: "b3".into(),
        character_id: "a".into(),
        mood_id: Some("angry".into()),
        reset: false,
        origin: Origin::User,
    });
    scene.transitions.push("t".into());
    scene.transition_details = Some(vec![SceneTransition {
        id: "t".into(),
        block_id: "b3".into(),
        steps: 2,
        until_block: None,
        action: Action::Hide,
        strength: 0.8,
        addressee: Some("b".into()),
    }]);
    vec![scene, next]
}
fn lines() -> [LineInput<'static>; 6] {
    [
        line("b1", "a"),
        line("b2", "b"),
        line("b3", "a"),
        line("b4", "n"),
        line("b5", "a"),
        line("b6", "a"),
    ]
}
fn reading(text: &str) -> Reading {
    let rev = TextRevision {
        id: "r".into(),
        rev: 1,
        digest: digest(text),
    };
    Reading {
        original: rev.clone(),
        selected: rev,
        approved: true,
        requires_translation: false,
        prepared_digest: digest(text),
    }
}
fn lang(code: &str) -> LanguagePlan {
    let l = json!({"selected":code,"effective":code,"source":"block"});
    serde_json::from_value(json!({"sourceLang":l,"speechLang":l,"textLang":l,"segments":[],
        "profile":{"id":"p","version":"1","rules":[],"segmenter":"s","alignmentUnit":"word","metricUnit":"unit","pronunciation":[]}})).unwrap()
}

#[test]
fn u04_book_order_reopen_resume_roles_and_explicit_carry() {
    let p = people();
    let lines = lines();
    let input = chapter(&lines, &p);
    let mut s = scenes();
    let plan = preview(&input, &s).unwrap();
    let rows = plan.rows();
    assert_eq!(plan.resume("b3").unwrap(), &rows[2..]);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[1].link, Link::RoleChanged);
    assert_eq!(rows[2].state.fraction, 0.5);
    assert_eq!(rows[3].state.style.as_deref(), Some("base@1"));
    assert_eq!(rows[4].state.fraction, 1.);
    assert_eq!(rows[4].state.style.as_deref(), Some("sharp@2"));
    assert_eq!(rows[4].link, Link::RoleChanged);
    assert_eq!(rows[5].link, Link::SceneChanged);
    assert_eq!(rows[5].state.mood, None);
    let accepted = plan.apply(&input, &["s".into(), "next".into()]).unwrap();
    let reopened: Vec<ScenePlan> =
        serde_json::from_str(&serde_json::to_string(&accepted).unwrap()).unwrap();
    assert_eq!(preview(&input, &reopened).unwrap().rows[2..], rows[2..]);
    s[1].reset = false;
    assert_eq!(
        preview(&input, &s).unwrap().rows[5].state.mood.as_deref(),
        Some("angry")
    );
    s[0].transition_details.as_mut().unwrap()[0].until_block = Some("b4".into());
    assert_eq!(preview(&input, &s).unwrap().rows[4].state.mood, None);
}

#[test]
fn p02_visibility_changes_exact_join_not_role_state() {
    let p = people();
    let mut l = lines();
    let s = scenes();
    let view = preview(&chapter(&l, &p), &s).unwrap();
    l[3].hidden = true;
    let input = chapter(&l, &p);
    assert_eq!(view.apply(&input, &["s".into()]), Err(Stale));
    let v = preview(&input, &s).unwrap();
    assert_eq!(v.rows[3].previous_visible.as_deref(), Some("b3"));
    assert_eq!(v.rows[3].state, view.rows[4].state);
    assert_eq!(v.rows[3].link, Link::StateChanged);
    assert_ne!(v.rows[3].context, view.rows[4].context);
    l[2].hidden = true;
    assert_eq!(preview(&chapter(&l, &p), &s).unwrap_err(), Inapplicable);
    l[2].id = "deleted";
    assert_eq!(preview(&chapter(&l, &p), &s).unwrap_err(), Stale);
}

#[test]
fn strict_cue_unicode_approved_reading_and_manual_protection() {
    let p = people();
    let s = scenes();
    let mut l = lines();
    let zh = lang("zh-Hans");
    let mut r = reading("Слово.");
    let text = "🦊 还好吗？ ";
    r.selected = TextRevision {
        id: "zh".into(),
        rev: 2,
        digest: digest(text),
    };
    r.requires_translation = true;
    l[4].reading = Some(&r);
    l[4].languages = Some(&zh);
    l[4].selected = text;
    let input = chapter(&l, &p);
    let view = preview(&input, &s).unwrap();
    let cue = view.rows[4].suggestion.clone().unwrap();
    assert_eq!(cue.evidence.from, 5);
    assert_eq!(cue.language, "zh-Hans");
    assert_eq!(view.check_cues(&input, std::slice::from_ref(&cue)), Ok(()));
    let mut injected = serde_json::to_value(&cue).unwrap();
    injected["command"] = json!("overwrite");
    assert!(serde_json::from_value::<Cue>(injected).is_err());
    let mut bad = cue.clone();
    bad.evidence.expected = "?".into();
    assert_eq!(view.check_cues(&input, &[bad]), Err(Stale));
    let mut wrong = cue.clone();
    wrong.language = "ru".into();
    assert_eq!(view.check_cues(&input, &[wrong]), Err(Stale));
    assert_eq!(l[4].original, "Слово.");
    l[4].manual = true;
    let updated = chapter(&l, &p);
    assert_eq!(view.check_cues(&updated, &[cue]), Err(Stale));
    let reviewed = preview(&updated, &s).unwrap();
    assert!(reviewed.rows[4].suggestion.is_none());
    assert_eq!(reviewed.apply(&updated, &["s".into()]), Err(Inapplicable));
    l[4].selected = "不是";
    assert_eq!(preview(&chapter(&l, &p), &s).unwrap_err(), Stale);
}

#[test]
fn protect_approved_revision_and_tempo() {
    let p = people();
    let mut l = lines();
    l[2].protected = true;
    let mut s = scenes();
    s[0].tempo_marks.push("pace".into());
    let marks = [TempoInput {
        id: "pace",
        chapter: "ch1",
        first: "b2",
        last: "b3",
        fingerprint: "v1",
    }];
    let mut input = chapter(&l, &p);
    input.marks = &marks;
    let plan = preview(&input, &s).unwrap();
    assert_eq!(plan.rows[2].tempo_marks, ["pace"]);
    assert!(plan.rows[3].tempo_marks.is_empty());
    assert_eq!(plan.apply(&input, &["s".into()]), Err(Inapplicable));
    assert_eq!(
        plan.apply(&input, &["next".into()]).unwrap(),
        [s[1].clone()]
    );
    input.revision += 1;
    assert_eq!(plan.apply(&input, &["next".into()]), Err(Stale));
    s[1].first_block = "b5".into();
    assert_eq!(preview(&input, &s).unwrap_err(), Invalid);
}

#[test]
fn bounded_windows_have_one_owner_and_local_invalidation() {
    let p = people();
    let ids: Vec<_> = (0..5000).map(|i| format!("b{i}")).collect();
    let mut l: Vec<_> = ids.iter().map(|id| line(id, "a")).collect();
    let mut s = scenes();
    s.truncate(1);
    s[0].first_block = "b0".into();
    s[0].last_block = "b4999".into();
    let v = preview(&chapter(&l, &p), &s).unwrap();
    assert_eq!(v.rows.len(), 5000);
    assert!(v
        .rows
        .iter()
        .zip(&ids)
        .all(|(r, id)| r.block_id == *id && r.window.len() <= 5));
    l[200].original = "Changed";
    l[200].selected = "Changed";
    let w = preview(&chapter(&l, &p), &s).unwrap();
    assert_eq!(
        v.rows
            .iter()
            .zip(w.rows)
            .filter(|(a, b)| a.context != b.context)
            .count(),
        5
    );
}

#[test]
fn mixed_language_boundary_unknown_language_and_crossing_quote() {
    use super::super::types::Segment;
    let p = people();
    let mut s = scenes();
    s[0].changes.clear();
    s[0].transition_details = None;
    let mut l = lines();
    let mut mixed = lang("ru");
    let zh = lang("zh-Hans");
    mixed.segments.push(Segment {
        from: 2,
        to: 4,
        expected: "是？".into(),
        text_lang: zh.text_lang.clone(),
        speech_lang: zh.speech_lang.clone(),
        profile: zh.profile.clone(),
    });
    let r = reading("Я 是？");
    let right = reading("Слово.");
    let ru = lang("ru");
    l[0].original = "Я 是？";
    l[0].selected = l[0].original;
    l[0].languages = Some(&mixed);
    l[0].reading = Some(&r);
    l[1].role = "a";
    l[1].languages = Some(&ru);
    l[1].reading = Some(&right);
    let input = chapter(&l, &p);
    let plan = preview(&input, &s).unwrap();
    assert_eq!(plan.rows[1].link, Link::LanguageChanged);
    assert_eq!(plan.rows[2].link, Link::UnknownLanguage);
    let mut cue = plan.rows[0].suggestion.clone().unwrap();
    assert_eq!(cue.language, "zh-Hans");
    cue.evidence = Focus {
        from: 0,
        to: 4,
        expected: l[0].selected.into(),
    };
    cue.language = "ru".into();
    assert_eq!(plan.check_cues(&input, &[cue]), Err(Stale));
}

#[test]
fn proposed_state_wrong_role_and_dangling_transition_are_not_commands() {
    let p = people();
    let l = lines();
    let input = chapter(&l, &p);
    let mut s = scenes();
    s[0].changes[0].origin = Origin::Proposed;
    assert_eq!(preview(&input, &s).unwrap_err(), Inapplicable);
    s[0].changes[0].origin = Origin::User;
    s[0].changes[0].character_id = "b".into();
    assert_eq!(preview(&input, &s).unwrap_err(), Invalid);
    s[0].changes.clear();
    assert_eq!(preview(&input, &s).unwrap_err(), Invalid);
    s[0].transition_details = None;
    s[1].reset = false;
    let v = preview(&input, &s).unwrap();
    assert_eq!(v.apply(&input, &["next".into()]), Err(Inapplicable));
}
