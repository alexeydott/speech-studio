use super::super::features::{analyze, Tone};
use super::*;
use Review::Clear;
const RU: &str = "Я не просил его уходить.";
const ZH: &str = "我没说要走。";
static TEXT: [Span<'static>; 2] = [
    Span {
        profile: "ru-pilot-1",
        prepared: RU,
        heard: Some(RU),
        aligned: true,
    },
    Span {
        profile: "zh-mandarin-pilot-1",
        prepared: ZH,
        heard: Some(ZH),
        aligned: true,
    },
];
fn take<'a>(saved: &'a str) -> Take<'a> {
    let mut observations = Observations::default();
    observations.record(Axis::PaceRatio, 1.);
    Take {
        control: Control {
            base: "key",
            voice: "role",
            reference: "ref",
            cohort: "c",
            render_budget: 2,
        },
        saved,
        measured: saved,
        spans: &TEXT,
        events: &[],
        embedding: Some(&[1., 0.]),
        quality: Quality {
            fresh: true,
            text_checked: true,
            acoustic: Clear,
            linked_transition: false,
        },
        listening: Listening {
            language: Clear,
            accent: Clear,
            pronunciation: Clear,
            diction: Clear,
            neighbors: Clear,
        },
        observations,
    }
}
fn voice_pair() -> Identity<'static> {
    Identity {
        target: Reference {
            wav_hash: "t",
            vector: &[2., 0.],
            independent: true,
        },
        actor: Some(Reference {
            wav_hash: "d",
            vector: &[0., 1.],
            independent: true,
        }),
        same_speaker: false,
        calibration: Some(Calibration {
            cohort: "c",
            min_target: 0.8,
            min_delta: 0.2,
        }),
    }
}
fn goal() -> Goal {
    Goal {
        low: 1.,
        high: 1.,
        tolerance: 0.2,
        required: false,
    }
}
fn goals() -> BTreeMap<Axis, Goal> {
    BTreeMap::from([(Axis::PaceRatio, goal())])
}

#[test]
fn separate_pilots_no_compensation_or_authority() {
    assert!(include_str!("../../data/acting/speech-studio-ru-acting.json").contains(RU));
    assert!(include_str!("../../data/acting/speech-studio-zh-acting.json").contains(ZH));
    let mut a = take("a");
    let spans = [
        Span {
            heard: Some("я просил его уходить"),
            ..TEXT[0]
        },
        Span {
            heard: Some("我说要走"),
            ..TEXT[1]
        },
    ];
    a.spans = &spans;
    a.events = &[(Event::Negation, Review::ConfirmedDefect)];
    let [r, c] = compare(&a, &take("b"), &voice_pair(), &goals(), || false).unwrap();
    for (e, m) in r.reading.iter().zip([Metric::Wer, Metric::Cer]) {
        let e = e.as_ref().unwrap();
        assert_eq!((e.metric, e.units, e.errors), (m, 5, 1));
    }
    assert_eq!(r.style.match_score, Some(1.));
    assert_eq!(r.advice, Advice::Excluded);
    assert_eq!(c.advice, Advice::Comparable);
    assert!(!c.authorizes_adoption);
}
#[test]
fn reading_boundaries_and_script() {
    for (p, x, y, want) in [
        ("ru-pilot-1", "всё", "все", Some(1)),
        ("ru-pilot-1", "за́мок", "з+амок", Some(0)),
        ("ru-pilot-1", "не", "", Some(1)),
        ("ru-pilot-1", "не", "не я не я", Some(3)),
        ("ru-pilot-1", "...", "не", None),
        ("ru-pilot-1", "我", "我", None),
        ("new", "a", "a", None),
        ("zh-mandarin-pilot-1", "我 𠀀。", "我𠀀", Some(0)),
        ("zh-mandarin-pilot-1", "說", "说", Some(1)),
    ] {
        let s = Span {
            profile: p,
            prepared: x,
            heard: Some(y),
            aligned: true,
        };
        let result = reading(&s, &mut 4096, &|| false).unwrap();
        assert_eq!(result.map(|m| m.errors), want);
    }
}
#[test]
fn common_denominator_mandatory_and_threshold() {
    let mut g = goals();
    g.insert(Axis::ContrastDb, goal());
    g.insert(Axis::Focus, goal());
    let mut a = take("a");
    let mut b = take("b");
    a.observations.record(Axis::ContrastDb, 1.);
    b.observations.record(Axis::ContrastDb, 0.);
    a.observations.record(Axis::Focus, 0.);
    let [x, y] = compare(&a, &b, &voice_pair(), &g, || false).unwrap();
    assert_eq!(x.style.coverage, Some(0.70));
    assert_eq!(x.style.match_score, Some(1.));
    assert_eq!(y.style.match_score, Some(1. - 10. / 35.));
    assert_eq!(x.advice, Advice::Comparable);
    g.get_mut(&Axis::Focus).unwrap().required = true;
    assert!(compare(&a, &b, &voice_pair(), &g, || false)
        .unwrap()
        .iter()
        .all(|r| r.style.mandatory_failure));
    b.observations = Observations::default();
    let [x, _] = compare(&a, &b, &voice_pair(), &g, || false).unwrap();
    assert_eq!(x.style.match_score, None);
    assert_eq!(x.style.coverage, Some(0.));
    assert_eq!(
        style(&BTreeMap::new(), &a.observations, &b.observations)
            .unwrap()
            .coverage,
        None
    );
    g.get_mut(&Axis::Focus).unwrap().tolerance = f64::NAN;
    assert_eq!(
        compare(&a, &b, &voice_pair(), &g, || false).unwrap_err(),
        Stop::InvalidGoal
    );
}
#[test]
fn a05_never_invents_tonal_melody() {
    let pcm = (0..16000)
        .map(|i| 0.3 * (i as f32 * std::f32::consts::TAU / 80.).sin())
        .collect::<Vec<_>>();
    let sample = analyze(&pcm, 16000).unwrap();
    let ru = Observations::from_style(&sample.style("a", Tone::NonTonal, true).unwrap());
    let zh = Observations::from_style(&sample.style("b", Tone::Review, true).unwrap());
    assert!(ru.0.contains_key(&Axis::SpanSt));
    assert!(!zh.0.contains_key(&Axis::SpanSt));
    assert!(zh.0.contains_key(&Axis::ContrastDb));
}
#[test]
fn leakage_and_missing_evidence() {
    let mut id = voice_pair();
    let mut t = take("a");
    t.embedding = Some(&[0., 1.]);
    let v = voice(&id, &t);
    assert_eq!(v.delta, Some(-1.));
    assert_eq!(v.passes_calibration, Some(false));
    id.same_speaker = true;
    assert_eq!(voice(&id, &t).delta, None);
    id.same_speaker = false;
    id.actor = None;
    assert_eq!(voice(&id, &t).passes_calibration, None);
    id.target.wav_hash = t.control.reference;
    assert_eq!(voice(&id, &t).target, None);
    assert_eq!(cosine(&[0.], &[0.]), None);
    assert_eq!(cosine(&[f32::NAN], &[1.]), None);
}
#[test]
fn absence_and_listening_are_not_failures_or_successes() {
    let mut t = take("a");
    let spans = [
        Span {
            heard: None,
            ..TEXT[0]
        },
        Span {
            aligned: false,
            ..TEXT[1]
        },
    ];
    t.spans = &spans;
    t.quality.text_checked = false;
    t.listening.pronunciation = Review::Missing;
    t.embedding = None;
    let [x, _] = compare(&t, &take("b"), &voice_pair(), &goals(), || false).unwrap();
    assert_eq!(x.advice, Advice::Listen);
    assert_eq!(x.reading, [None, None]);
    t.quality.linked_transition = true;
    assert_eq!(
        compare(&t, &take("b"), &voice_pair(), &goals(), || false).unwrap()[0].advice,
        Advice::Excluded
    );
    let mut c = take("c");
    c.listening.neighbors = Review::ConfirmedDefect;
    assert_eq!(
        compare(&c, &take("b"), &voice_pair(), &goals(), || false).unwrap()[0].advice,
        Advice::Excluded
    );
}
#[test]
fn mismatched_clip_and_bounded_work() {
    let mut t = take("a");
    t.measured = "original";
    assert_eq!(
        compare(&t, &take("b"), &voice_pair(), &goals(), || false).unwrap_err(),
        Stop::DifferentControl
    );
    t.measured = t.saved;
    t.control.reference = "another-wav";
    assert_eq!(
        compare(&t, &take("b"), &voice_pair(), &goals(), || false).unwrap_err(),
        Stop::DifferentControl
    );
    assert_eq!(reading(&TEXT[0], &mut 1, &|| false), Err(Stop::Budget));
    let calls = std::cell::Cell::new(0);
    assert_eq!(
        compare(&take("a"), &take("b"), &voice_pair(), &goals(), || {
            calls.set(calls.get() + 1);
            calls.get() > 3
        })
        .unwrap_err(),
        Stop::Cancelled
    );
}
