#[allow(dead_code)]
#[path = "../src/performance/types.rs"]
mod types;
#[path = "../src/performance/focus_range.rs"]
mod focus_range;
use serde_json::{Value, from_str, from_value, json, to_value};
use types::Status::*;
use types::*;

const EXAMPLE: &str = include_str!("../../../contracts/performance-v1/example.json");
const RU: &str = include_str!("../data/acting/speech-studio-ru-acting.json");
const ZH: &str = include_str!("../data/acting/speech-studio-zh-acting.json");
const REGISTRY: &str = include_str!("../data/acting/speech-studio-acting-corpora.json");

fn example() -> Performance {
    from_str(EXAMPLE).unwrap()
}
fn plan() -> PerformancePlan {
    example().plans.unwrap().remove(0)
}
fn sample() -> PerformanceSample {
    example().samples.unwrap().remove(0)
}

#[test]
fn shared_wire_roundtrip_and_rejections() {
    let dto = example();
    assert_eq!(to_value(&dto).unwrap(), from_str::<Value>(EXAMPLE).unwrap());
    dto.plans.as_ref().unwrap()[0]
        .check(Some(&sample()))
        .unwrap();
    let text = sample().transcript.unwrap().text;
    dto.bindings.unwrap()[0].focus.as_ref().unwrap()[0]
        .check(&text)
        .unwrap();
    for bad in [
        json!({"schema":2}),
        json!({"schema":1,"plans":null}),
        json!({"schema":1,"unexpected":1}),
        json!({}),
    ] {
        assert!(from_value::<Performance>(bad).is_err());
    }
    for (pointer, value) in [
        ("/bindings/0/intensity", json!(-0.5)),
        ("/bindings/0/intent", Value::Null),
        ("/bindings/0/blockId", json!(" ")),
        ("/bindings/0/sample/purpose", json!("invalid")),
        ("/takes/0/seed", json!("18446744073709551616")),
        ("/samples/0/audio/hash", json!("path")),
        ("/samples/0/audio/sampleRate", json!(0)),
        ("/plans/0/snapshot/revision", json!(9007199254740992_u64)),
    ] {
        let mut wire: Value = from_str(EXAMPLE).unwrap();
        *wire.pointer_mut(pointer).unwrap() = value;
        assert!(from_value::<Performance>(wire).is_err(), "{pointer}");
    }
    let mut binding = example().bindings.unwrap().remove(0);
    binding.intensity = Some(0.);
    assert_eq!(to_value(&binding).unwrap()["intensity"], 0.);
    binding.intensity = None;
    assert!(to_value(&binding).unwrap().get("intensity").is_none());
    assert!(
        from_value::<Performance>(json!({"schema":1,"plans":[]}))
            .unwrap()
            .is_empty()
    );
    let failure: Failure =
        from_value(json!({"schema":1,"status":409,"reason":"changed_neighbor"})).unwrap();
    assert_eq!(failure.status, Stale);
}

#[test]
fn frozen_reference_is_not_the_card() {
    let card = String::from("  exact excerpt  ");
    for engine in ["qwen3-tts", "qwen3-tts-ru"] {
        let prepare = |kind, mode, text| prepare_reference(engine, kind, mode, text);
        let mut policy = plan().reference_policy.unwrap();
        let x = prepare(VoiceKind::Clone, Some(Requested::XVectorOnly), Some(&card))
            .unwrap()
            .unwrap();
        assert_eq!(x.ref_text, None);
        assert_eq!(x.x_vector_only_mode, Some(true));
        policy.check(&x, &policy.audio).unwrap();
        let context = prepare(VoiceKind::Clone, Some(Requested::InContext), Some(&card))
            .unwrap()
            .unwrap();
        assert_eq!(context.ref_text, Some(card.as_str()));
        assert_eq!(context.x_vector_only_mode, None);
        policy.requested = Requested::InContext;
        policy.effective = Effective::InContext;
        policy.transcript_hash = Some(digest(&card));
        policy.check(&context, &policy.audio).unwrap();
        let mut moved = policy.audio.clone();
        moved.from += 1;
        assert_eq!(policy.check(&context, &moved), Err(Stale));
        assert_eq!(
            prepare(VoiceKind::Clone, None, Some(&card)).unwrap(),
            Some(context)
        );
        assert_eq!(prepare(VoiceKind::Clone, None, None).unwrap(), Some(x));
        assert_eq!(
            prepare(VoiceKind::Clone, Some(Requested::InContext), Some("  ")),
            Err(Inapplicable)
        );
        for kind in [VoiceKind::Preset, VoiceKind::VoiceDesign] {
            assert_eq!(
                prepare(kind, Some(Requested::XVectorOnly), None),
                Err(Inapplicable)
            );
            assert_eq!(prepare(kind, None, None), Ok(None));
        }
    }
    assert_eq!(
        prepare_reference(
            "higgs",
            VoiceKind::Clone,
            Some(Requested::InContext),
            Some(&card)
        ),
        Err(Inapplicable)
    );
    assert_eq!(card, "  exact excerpt  ");
}

fn step(src: [u32; 2], dst: [u32; 2], kind: MapKind) -> MapStep {
    MapStep {
        src,
        dst,
        kind,
        rule: "fixture".into(),
        group: None,
        owner: None,
    }
}
fn mapping(src: &str, dst: &str, steps: Vec<MapStep>) -> TextMap {
    TextMap {
        src_hash: digest(src),
        dst_hash: digest(dst),
        steps,
    }
}
/// A deterministic normalization double, not an alignment search or pronunciation test.
fn fixture_map(s: &str, t: &str) -> TextMap {
    let mut x = 0;
    let mut y = 0;
    let mut steps = vec![];
    let mut a = s;
    let mut b = t;
    while !a.is_empty() {
        let (n, m, kind) = if a.starts_with("15:30") || a.starts_with("15:00") {
            let target = [
                "пятнадцать тридцать",
                "пятнадцать ноль ноль",
                "十五点三十分",
                "十五点整",
            ]
            .into_iter()
            .find(|p| b.starts_with(p))
            .unwrap();
            (5, target.chars().count() as u32, MapKind::Replace)
        } else if a.starts_with('7') {
            (1, 4, MapKind::Replace)
        } else if a.chars().next() == b.chars().next() {
            (1, 1, MapKind::Copy)
        } else if b.starts_with('+') {
            (0, 1, MapKind::Insert)
        } else {
            (1, 1, MapKind::Replace)
        };
        steps.push(step([x, x + n], [y, y + m], kind));
        if kind == MapKind::Insert {
            steps.last_mut().unwrap().owner = Some([x, x + 1]);
        }
        x += n;
        y += m;
        a = &a[a
            .chars()
            .take(n as usize)
            .map(char::len_utf8)
            .sum::<usize>()..];
        b = &b[b
            .chars()
            .take(m as usize)
            .map(char::len_utf8)
            .sum::<usize>()..];
    }
    assert!(b.is_empty());
    mapping(s, t, steps)
}
#[test]
fn two_corpora_three_maps_and_atomic_edges() {
    for corpus in [RU, ZH] {
        let j: Value = from_str(corpus).unwrap();
        let mut counts = [0, 0];
        for check in j["alignment_checks"].as_array().unwrap() {
            let c = j["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == check["case_id"])
                .unwrap();
            let s = c["text"].as_str().unwrap();
            let n = check["normalized"].as_str().unwrap();
            let u = check["stressed"].as_str().unwrap();
            let range: [u32; 2] = from_value(c["range"].clone()).unwrap();
            assert_eq!(scalar_slice(s, range).unwrap(), c["focus"]);
            let sn = fixture_map(s, n);
            let nu = fixture_map(n, u);
            let ue = fixture_map(u, u);
            sn.check(s, n).unwrap();
            nu.check(n, u).unwrap();
            ue.check(u, u).unwrap();
            let out = sn.project(s, n, range);
            if check["expected"] == "blocked_422" {
                assert_eq!(out, Err(Inapplicable));
                counts[1] += 1;
            } else {
                let nr = out.unwrap();
                assert_eq!(json!(nr), check["normalized_range"]);
                let ur = nu.project(n, u, nr).unwrap();
                assert_eq!(json!(ur), check["stressed_range"]);
                assert_eq!(ue.project(u, u, ur), Ok(ur));
                counts[0] += 1;
            }
        }
        assert_eq!(counts, [4, 2]);
    }
}
#[test]
fn malformed_maps_and_stale_text() {
    use MapKind::*;
    let mut m = mapping(
        "abc",
        "a+c",
        vec![
            step([0, 1], [0, 1], Copy),
            step([1, 2], [1, 1], Delete),
            step([2, 2], [1, 2], Insert),
            step([2, 3], [2, 3], Copy),
        ],
    );
    assert_eq!(m.project("abc", "a+c", [1, 2]), Err(Inapplicable));
    assert_eq!(m.check("abc", "a-c"), Err(Stale));
    m.steps[2].dst[0] = 0;
    assert_eq!(m.check("abc", "a+c"), Err(Invalid));
    m.steps[2].dst[0] = 1;
    m.steps.pop();
    assert_eq!(m.check("abc", "a+c"), Err(Invalid));
    assert_eq!(
        Focus {
            from: 0,
            to: 1,
            expected: "x".into()
        }
        .check("y"),
        Err(Stale)
    );
    assert_eq!(scalar_slice("🙂", [0, 2]), Err(Invalid));
}

#[test]
fn language_registry_uses_selected_not_ui_or_reference() {
    let registry: Value = from_str(REGISTRY).unwrap();
    let cases = registry["language_checks"].as_array().unwrap();
    let find = |id: &str| cases.iter().find(|row| row["id"] == id).unwrap();
    let mut snap = plan().snapshot;
    let allow = |_: u32| true;
    let l = &mut snap.language_plan;
    let translation = find("translation");
    let reading = &mut snap.reading;
    reading.original.digest = digest(translation["source"].as_str().unwrap());
    reading.selected.id = "translation".into();
    reading.selected.digest = digest(translation["text"].as_str().unwrap());
    reading.requires_translation = true;
    l.source_lang = l.voice_ref_lang.clone().unwrap();
    l.check(translation["text"].as_str().unwrap(), reading, &allow)
        .unwrap();
    assert_eq!(
        l.check(translation["source"].as_str().unwrap(), reading, &allow),
        Err(Stale)
    );
    reading.approved = find("no_translation")["approvedReading"].as_bool().unwrap();
    assert_eq!(
        l.check(translation["text"].as_str().unwrap(), reading, &allow),
        Err(Inapplicable)
    );
    let mixed = find("mixed");
    let text = mixed["text"].as_str().unwrap();
    reading.selected.digest = digest(text);
    reading.approved = true;
    reading.requires_translation = false;
    let zh = l.source_lang.clone();
    let s = Segment {
        from: 11,
        to: 15,
        expected: "明天回来".into(),
        text_lang: zh.clone(),
        speech_lang: Language {
            effective: "zh".into(),
            source: LanguageSource::Segment,
            ..zh.clone()
        },
        profile: l.profile.clone(),
    };
    l.segments.push(s.clone());
    l.check(text, reading, &allow).unwrap();
    assert_eq!(l.speech_at(10).effective, "ru");
    assert_eq!(l.speech_at(11).effective, "zh");
    assert_eq!(l.speech_at(15).effective, "ru");
    l.segments.push(s);
    assert_eq!(l.check(text, reading, &allow), Err(Invalid));
    l.segments.clear();
    let third = find("third_language");
    l.speech_lang.effective = third["speechLang"].as_str().unwrap().into();
    l.sample_lang = Some(Language {
        effective: "es".into(),
        ..zh.clone()
    });
    assert_eq!(resolve_speech(&zh, None, None, None, None), &zh);
    assert_eq!(
        resolve_speech(&zh, Some(&zh), Some(&l.speech_lang), None, None).effective,
        "fr"
    );
    assert_eq!(
        resolve_speech(&zh, None, Some(&l.speech_lang), Some(&zh), None),
        &zh
    );
    assert_eq!(
        resolve_speech(&zh, None, None, Some(&zh), Some(&l.speech_lang)).effective,
        "fr"
    );
    let wrong = find("wrong_line");
    let mut p = plan();
    let mut line = sample();
    line.sample_lang = wrong["sampleLang"].as_str().unwrap().into();
    p.snapshot.language_plan.speech_lang.effective = "fr".into();
    p.reference_policy.as_mut().unwrap().speech_lang = "fr".into();
    assert_eq!(p.check(Some(&line)), Err(Inapplicable));
    let mut old = p.snapshot.clone();
    for target in find("switch")["speechLangSequence"].as_array().unwrap() {
        p.snapshot.language_plan.speech_lang.effective = target.as_str().unwrap().into();
        assert_eq!(old.check(&p.snapshot), Err(Stale));
        old = p.snapshot.clone();
    }
    assert_eq!(old.check(&p.snapshot), Ok(()));
}

#[test]
fn first_use_stale_selection_live_link_and_conflicts() {
    let mut p = plan();
    let mut candidate:Candidate=from_value(json!({"request_id":"r","expected_revision":1,"performance":{"plan_id":"plan-1","route":"tts_line","variant":"one","budget":1}})).unwrap();
    candidate.check(&p).unwrap();
    let mut accept:Accept=from_value(json!({"request_id":"r","expected_revision":1,"plan_id":"plan-1","candidate_take":2,"selection":"use_first","confirmed":true})).unwrap();
    accept.check(&p, &p.snapshot, true).unwrap();
    assert_eq!(accept.check(&p, &p.snapshot, false), Err(Inapplicable));
    accept.selection = Selection::Approve;
    assert_eq!(accept.check(&p, &p.snapshot, true), Err(Inapplicable));
    p.snapshot.selected.active = Some(1);
    accept.comparison = Some("fresh-token".into());
    accept.fingerprint = Some("fingerprint".into());
    accept.approved_take = Some(1);
    accept.check(&p, &p.snapshot, true).unwrap();
    let mut stale = p.snapshot.clone();
    stale.selected.pinned = Some(1);
    assert_eq!(accept.check(&p, &stale, true), Err(Stale));
    candidate.match_previous = Some(MatchPrevious {
        block: "b16".into(),
        take: 3,
    });
    assert_eq!(candidate.check(&p), Err(Inapplicable));
    candidate.voice = Some("voice-1".into());
    assert_eq!(candidate.check(&p), Err(Invalid));
    candidate.voice = None;
    let audio = p.reference_policy.take().unwrap().audio;
    p.engine = "drama".into();
    p.snapshot.reference_mode = Requested::Auto;
    p.snapshot.transition = TransitionSnapshot {
        mode: LinkMode::Live,
        source: Source::MatchPrevious,
        previous: Some(FrozenTake {
            block: "b16".into(),
            take: 3,
            audio,
            recipe_hash: digest("left"),
            voice_fingerprint: p.snapshot.voice_fingerprint.clone(),
            speech_lang: "ru".into(),
            profile: "ru".into(),
            character_id: "a".into(),
            scene_id: None,
            mood_id: None,
            style_rev: None,
        }),
        style_source: None,
        unavailable: None,
    };
    candidate.check(&p).unwrap();
    candidate.match_previous = None;
    candidate.check(&p).unwrap();
    let mut changed = p.snapshot.clone();
    changed.transition.previous.as_mut().unwrap().audio.hash = digest("replaced left file");
    assert_eq!(p.snapshot.check(&changed), Err(Stale));
    p.snapshot.transition.mode = LinkMode::Explicit;
    assert_eq!(candidate.check(&p), Err(Invalid));
}

#[test]
fn conversion_is_not_a_fallback_or_voice_swap() {
    let mut p = plan();
    let mut line = sample();
    p.route = Route::VoiceConversion;
    p.engine = "fixture-converter".into();
    p.snapshot.reference_mode = Requested::Auto;
    let target = p.reference_policy.take().unwrap().audio;
    p.conversion = Some(Conversion {
        sample_id: line.id.clone(),
        sample_rev: line.rev,
        input: line.audio.clone(),
        target,
        voice_rev: 1,
        consent: true,
        storage: line.storage,
        full_line: true,
        transcript_confirmed: true,
        graph_version: "v1".into(),
        preparation_version: "v1".into(),
        postprocess_version: "v1".into(),
    });
    p.check(Some(&line)).unwrap();
    line.consent = false;
    assert_eq!(p.check(Some(&line)), Err(Inapplicable));
    line.consent = true;
    p.conversion.as_mut().unwrap().target = line.audio.clone();
    assert_eq!(p.check(Some(&line)), Err(Inapplicable));
    line.availability = Availability::Deleted;
    assert_eq!(line.check(), Err(Invalid));
    line.asset_id = None;
    line.transcript = None;
    line.check().unwrap();
    assert_eq!(p.check(Some(&line)), Err(Inapplicable));
}

#[test]
fn marks_belong_to_the_unit_not_its_neighbors() {
    use MapKind::*;
    let mut m = mapping(
        "a b c",
        "a +b! c",
        vec![
            step([0, 2], [0, 2], Copy),
            step([2, 2], [2, 3], Insert),
            step([2, 3], [3, 4], Copy),
            step([3, 3], [4, 5], Insert),
            step([3, 5], [5, 7], Copy),
        ],
    );
    m.steps[1].owner = Some([2, 3]);
    m.steps[3].owner = Some([2, 3]);
    assert_eq!(m.project("a b c", "a +b! c", [2, 3]), Ok([2, 5]));
    assert_eq!(m.project("a b c", "a +b! c", [0, 2]), Ok([0, 2]));
    assert_eq!(m.project("a b c", "a +b! c", [3, 5]), Ok([5, 7]));
    m.steps[1].owner = Some([1, 3]);
    assert_eq!(m.check("a b c", "a +b! c"), Err(Invalid));
    m.steps[1].owner = None;
    m.steps[3].owner = None;
    assert_eq!(m.project("a b c", "a +b! c", [2, 3]), Ok([3, 4]));
    assert_eq!(m.project("a b c", "a +b! c", [0, 5]), Err(Inapplicable));
}

#[test]
fn legacy_section_is_omitted_including_when_empty() {
    // Test the extension point only, without importing or changing project storage.
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Envelope {
        #[serde(
            default,
            deserialize_with = "types::present",
            skip_serializing_if = "types::omit_performance"
        )]
        performance: Option<Performance>,
        #[serde(flatten)]
        legacy: std::collections::BTreeMap<String, Value>,
    }
    let legacy: Value = from_str(include_str!(
        "../../../contracts/performance-v1/legacy.json"
    ))
    .unwrap();
    let mut project: Envelope = from_value(legacy.clone()).unwrap();
    assert!(project.performance.is_none());
    assert_eq!(to_value(&project).unwrap(), legacy);
    project.performance = Some(from_value(json!({"schema":1,"bindings":[]})).unwrap());
    assert_eq!(to_value(&project).unwrap(), legacy);
    assert!(from_value::<Envelope>(json!({"performance":null})).is_err());
}

#[test]
fn scene_transition_details_roundtrip_without_reinterpreting_legacy_ids() {
    let wire: Value = from_str(EXAMPLE).unwrap();
    let scene_wire = &wire["scenes"][0];
    let scene: ScenePlan = from_value(scene_wire.clone()).unwrap();
    assert_eq!(to_value(&scene).unwrap(), *scene_wire);
    let blocks = ["b15", "b16", "b17", "b18", "b19", "b20", "b21"];
    let index = |id: &str| blocks.iter().position(|candidate| *candidate == id);
    assert_eq!(scene.check_transitions(index), Ok(()));
    let mut legacy = scene_wire.clone();
    legacy.as_object_mut().unwrap().remove("transitionDetails");
    let old: ScenePlan = from_value(legacy.clone()).unwrap();
    assert!(old.transition_details.is_none());
    assert_eq!(to_value(&old).unwrap(), legacy);
    assert_eq!(old.check_transitions(|_| None), Ok(()));

    let mut unknown = scene_wire.clone();
    unknown["transitionDetails"][0]["action"] = json!("unknown");
    assert_eq!(
        from_value::<ScenePlan>(unknown.clone())
            .unwrap()
            .transition_details
            .unwrap()[0]
            .action,
        SceneAction::Unknown
    );
    assert_eq!(
        to_value(from_value::<ScenePlan>(unknown.clone()).unwrap()).unwrap(),
        unknown
    );

    for (pointer, invalid) in [
        ("/transitionDetails", Value::Null),
        ("/transitionDetails/0/action", json!("future_action")),
        ("/transitionDetails/0/steps", json!(0)),
        ("/transitionDetails/0/strength", json!(1.01)),
        (
            "/transitionDetails/0/blockId",
            json!({"path":"fixture.wav"}),
        ),
    ] {
        let mut invalid_wire = scene_wire.clone();
        *invalid_wire.pointer_mut(pointer).unwrap() = invalid;
        assert!(from_value::<ScenePlan>(invalid_wire).is_err(), "{pointer}");
    }

    for (field, invalid, status) in [
        ("id", "no-legacy-id", Invalid),
        ("blockId", "b15", Invalid),
        ("untilBlock", "b16", Invalid),
        ("untilBlock", "b21", Invalid),
        ("untilBlock", "missing", Stale),
        ("addressee", "unlisted", Inapplicable),
    ] {
        let mut invalid_wire = scene_wire.clone();
        invalid_wire["transitionDetails"][0][field] = json!(invalid);
        assert_eq!(
            from_value::<ScenePlan>(invalid_wire)
                .unwrap()
                .check_transitions(index),
            Err(status),
            "{field}={invalid}"
        );
    }

    let mut repeated = scene.clone();
    let details = repeated.transition_details.as_mut().unwrap();
    details.push(details[0].clone());
    assert_eq!(repeated.check_transitions(index), Err(Invalid));
}

#[test]
fn server_line_review_witness_uses_full_current_context_and_checked_boundaries() {
    let example = include_str!("../../../contracts/performance-v1/line-review-example.json");
    let wire: Value = from_str(example).unwrap();
    let receipt: LineReviewReceipt = from_value(wire.clone()).unwrap();
    assert_eq!(to_value(&receipt).unwrap(), wire);
    let evidence = LineReviewEvidence::from_server_review(receipt.clone()).unwrap();
    assert_eq!(evidence.revalidate(&receipt.context).unwrap(), &receipt);
    assert!(!format!("{evidence:?}").contains(&receipt.context.sample_id));

    for (field, replacement) in [
        ("projectId", json!("different-project")),
        ("blockId", json!("different-block")),
        ("sampleId", json!("different-sample")),
        ("sampleRev", json!(2)),
        ("transcriptRev", json!(3)),
        ("transcriptDigest", json!(digest("different transcript"))),
        ("preparedDigest", json!(digest("different reading"))),
        ("languagePlanRev", json!(4)),
        (
            "languagePlanDigest",
            json!(digest("different language plan")),
        ),
    ] {
        let mut current = wire["context"].clone();
        current[field] = replacement;
        assert_eq!(
            evidence.revalidate(&from_value(current).unwrap()),
            Err(Stale),
            "{field}"
        );
    }
    let mut current = receipt.context.clone();
    current.audio.from -= 1;
    assert_eq!(evidence.revalidate(&current), Err(Stale));
    current = receipt.context.clone();
    current.audio.hash = digest("new PCM");
    assert_eq!(evidence.revalidate(&current), Err(Stale));
    current = receipt.context.clone();
    current.selected.rev += 1;
    assert_eq!(evidence.revalidate(&current), Err(Stale));

    let mut unsigned = receipt.clone();
    unsigned.pronunciation_confirmed = false;
    assert!(matches!(
        LineReviewEvidence::from_server_review(unsigned),
        Err(Inapplicable)
    ));
    let mut invalid = receipt.clone();
    invalid.anchors.push(LineAnchor {
        after: 12,
        frame: 4900,
    });
    assert!(matches!(
        LineReviewEvidence::from_server_review(invalid),
        Err(Invalid)
    ));
    let mut invalid = receipt;
    invalid.units[1].frames = [1000, 1500];
    assert!(matches!(
        LineReviewEvidence::from_server_review(invalid),
        Err(Invalid)
    ));

    for status in [
        "confirmed",
        "lexical_mismatch",
        "ambiguous_alignment",
        "pronunciation_required",
        "unavailable",
        "stale",
    ] {
        let value = json!({"schema":1,"status":status});
        assert_eq!(
            to_value(from_value::<LineReviewOutcome>(value.clone()).unwrap()).unwrap(),
            value
        );
    }
    for bad in [
        json!({"schema":2,"status":"confirmed"}),
        json!({"schema":1,"status":"unknown"}),
    ] {
        assert!(from_value::<LineReviewOutcome>(bad).is_err());
    }
}
