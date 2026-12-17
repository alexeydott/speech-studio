use super::*;
use speech_text::prep::Opts;

const TEXT: &str = "Я же сказал, что вернусь";

struct Fixture {
    p: Projection,
    snapshot: JobSnapshot,
    audio: AudioSlice,
    binding: BlockBinding,
    previous: FrozenTake,
}

impl Fixture {
    fn new() -> Self {
        let mut data: Performance = serde_json::from_str(include_str!(
            "../../../../contracts/performance-v1/example.json"
        ))
        .unwrap();
        let plan = data.plans.take().unwrap().remove(0);
        let mut binding = data.bindings.take().unwrap().remove(0);
        binding.sample = None;
        binding.style_rev = None;
        binding.pauses = None;
        let opts = Opts {
            lang: "ru",
            voice: None,
            engine: "qwen3-tts",
            entries: &[],
            normalize: false,
            normalize_off: &[],
        };
        let p = Projection::from_prepared(TEXT, &opts, TEXT, TEXT).unwrap();
        let mut snapshot = plan.snapshot;
        snapshot.map_version = p.map.version.clone();
        snapshot.reference_mode = Requested::Auto;
        snapshot.language_plan.direction_lang = Some(snapshot.language_plan.speech_lang.clone());
        let audio = plan.reference_policy.unwrap().audio;
        let previous = FrozenTake {
            block: "b16".into(),
            take: 1,
            audio: audio.clone(),
            recipe_hash: digest("recipe"),
            voice_fingerprint: snapshot.voice_fingerprint.clone(),
            speech_lang: "ru".into(),
            profile: "ru@1".into(),
            character_id: "a".into(),
            scene_id: None,
            mood_id: None,
            style_rev: None,
        };
        Self {
            p,
            snapshot,
            audio,
            binding,
            previous,
        }
    }
    fn input<'a>(&'a self, engine: &'a str) -> Input<'a> {
        Input {
            id: "test",
            route: Route::TtsStyle,
            engine,
            base_speed: crate::engines::supertonic::DEFAULT_SPEED,
            version: "request-test",
            kind: VoiceKind::Clone,
            voice: "voice",
            synthesis: Evidence::Checked,
            instruction_language_checked: true,
            projection: &self.p,
            snapshot: self.snapshot.clone(),
            sources: Sources {
                character: "a",
                library: Some(Clip {
                    audio: &self.audio,
                    transcript: Some("precise clip"),
                }),
                ..Default::default()
            },
            style: Style {
                layers: [None, None, None, Some(&self.binding), None],
                ..Default::default()
            },
        }
    }
    fn previous(&self) -> Previous<'_> {
        Previous {
            take: &self.previous,
            engine: "drama3",
            transcript: "previous",
            eligible: true,
        }
    }
}

#[test]
fn qwen_modes_same_excerpt_no_directions_and_no_asr_reinsertion() {
    let f = Fixture::new();
    for e in ["qwen3-tts", "qwen3-tts-ru"] {
        for requested in [
            Requested::Auto,
            Requested::InContext,
            Requested::XVectorOnly,
        ] {
            let mut r = f.input(e);
            r.snapshot.reference_mode = requested;
            let c = compile(r).unwrap();
            assert_eq!(c.text, TEXT);
            assert!(c.instruction.is_none());
            let clip = c.clip.unwrap();
            assert_eq!(clip.audio, &f.audio);
            let expected = if requested == Requested::XVectorOnly {
                None
            } else {
                Some("precise clip")
            };
            assert_eq!(needs_transcript(requested), expected.is_some());
            assert_eq!(clip.transcript, expected);
            let policy = c.plan.reference_policy.unwrap();
            assert_eq!(policy.transcript_hash, expected.map(digest));
            assert_eq!(policy.requested, requested);
            assert_eq!(
                policy.effective,
                if expected.is_some() {
                    Effective::InContext
                } else {
                    Effective::XVectorOnly
                }
            );
        }
        let mut r = f.input(e);
        r.snapshot.reference_mode = Requested::InContext;
        r.sources.library.as_mut().unwrap().transcript = None;
        assert_eq!(compile(r).err().unwrap().reason, MissingText);
    }
}

#[test]
fn explicit_modes_outside_clones_and_wrong_speech_are_blocked() {
    let f = Fixture::new();
    for (engine, kind) in [
        ("qwen3-tts", VoiceKind::Preset),
        ("qwen3-tts", VoiceKind::VoiceDesign),
        ("drama3", VoiceKind::Clone),
    ] {
        let mut r = f.input(engine);
        r.kind = kind;
        r.voice = "vivian";
        if kind != VoiceKind::Clone {
            r.sources.library = None;
        }
        if kind == VoiceKind::VoiceDesign {
            r.style.direction = Some("existing design")
        }
        r.snapshot.reference_mode = Requested::XVectorOnly;
        assert_eq!(compile(r).err().unwrap().reason, UnsupportedMode);
    }
    let mut r = f.input("qwen3-tts-ru");
    r.snapshot.language_plan.speech_lang.effective = "zh-Hans".into();
    assert_eq!(compile(r).err().unwrap().reason, WrongLanguage);
    let mut r = f.input("qwen3-tts");
    r.kind = VoiceKind::Preset;
    r.voice = "vivian";
    r.sources.library = None;
    assert_eq!(compile(r).unwrap().instruction, f.binding.intent);
}

#[test]
fn drama_one_direction_no_second_rate_or_unverified_language() {
    let f = Fixture::new();
    let mut r = f.input("drama3");
    r.sources.live = true;
    r.sources.previous = Some(f.previous());
    r.sources.own = r.sources.library;
    let c = compile(r).unwrap();
    assert_eq!(c.clip.unwrap().transcript, Some("previous"));
    assert_eq!(c.plan.snapshot.transition.mode, LinkMode::Live);
    assert_eq!(c.plan.commands.len(), 1);
    assert!(c.speed.is_none());
    assert_eq!(c.text, TEXT);
    let mut r = f.input("drama3");
    r.style.direction = Some("author…?\n[123]");
    assert_eq!(
        compile(r).unwrap().instruction.as_deref(),
        Some("author…?\n[123]")
    );
    let mut r = f.input("drama3");
    r.synthesis = Evidence::Unknown;
    assert_eq!(compile(r).err().unwrap().reason, MissingProfile);
    let mut r = f.input("drama3");
    r.instruction_language_checked = false;
    assert!(compile(r).unwrap().instruction.is_none());
}

#[test]
fn pinned_source_no_silent_substitution() {
    let mut f = Fixture::new();
    let mut r = f.input("drama3");
    r.sources.live = true;
    r.sources.own = r.sources.library;
    assert_eq!(compile(r).err().unwrap().reason, IncompatibleRecipe);
    let mut r = f.input("drama3");
    r.sources.previous = Some(f.previous());
    let m = MatchPrevious {
        block: "b16".into(),
        take: 9,
    };
    r.sources.explicit = Some(&m);
    assert_eq!(compile(r).err().unwrap().status, Stale);
    let mut r = f.input("higgs");
    r.sources.continuation = true;
    r.sources.previous = Some(Previous {
        engine: "higgs",
        ..f.previous()
    });
    assert_eq!(
        compile(r).unwrap().plan.snapshot.transition.source,
        Source::Continuation
    );
    f.previous.mood_id = Some("different".into());
    let mut r = f.input("higgs");
    r.sources.continuation = true;
    r.sources.previous = Some(Previous {
        engine: "higgs",
        ..f.previous()
    });
    let c = compile(r).unwrap();
    assert_eq!(c.plan.snapshot.transition.source, Source::Library);
    assert!(c
        .plan
        .losses
        .contains(&"continuation:incompatible_recipe".to_string()));
    let mut r = f.input("higgs");
    r.sources.own = r.sources.library;
    r.sources.continuation = true;
    assert_eq!(
        compile(r).unwrap().plan.snapshot.transition.source,
        Source::OwnRef
    );
}

#[test]
fn higgs_reprojects_exact_focus_zero_intensity_preserves_source() {
    let mut f = Fixture::new();
    f.binding.axes = Some(BTreeMap::from([("emotion:anger".into(), 1.)]));
    let c = compile(f.input("higgs")).unwrap();
    assert_eq!(c.text, format!("<|emotion:anger|> {TEXT}"));
    let ue = &c.plan.range_map.ue;
    let span = ue.project(TEXT, &c.text, [5, 11]).unwrap();
    assert_eq!(scalar_slice(&c.text, span).unwrap(), "сказал");
    assert!(c
        .plan
        .targets
        .contains_key(&format!("focus:{}:{}", span[0], span[1])));
    f.binding.intensity = Some(0.);
    let c = compile(f.input("higgs")).unwrap();
    assert_eq!(c.text, TEXT);
    assert!(c.plan.commands.is_empty());
    f.binding.focus.as_mut().unwrap()[0].expected = "edited".into();
    let err = compile(f.input("higgs")).err().unwrap();
    assert_eq!(err.status, Stale);
    assert_eq!(err.range, Some([5, 11]));
}

#[test]
fn rank_only_and_mandatory_loss() {
    let mut f = Fixture::new();
    f.binding.axes = Some(BTreeMap::from([("energy".into(), 2.)]));
    for engine in ["voxcpm2", "audio8"] {
        let c = compile(f.input(engine)).unwrap();
        assert!(c.instruction.is_none());
        assert_eq!(c.plan.provenance["axis:energy"], "rank_only");
        let mut r = f.input(engine);
        r.style.required = &["direction"];
        assert_eq!(compile(r).err().unwrap().reason, UnsupportedMode);
    }
    let mut r = f.input("supertonic");
    r.sources.library = None;
    assert_eq!(compile(r).err().unwrap().reason, UnsupportedMode);
}

#[test]
fn precedence_log_tempo_locks_and_off() {
    let mut f = Fixture::new();
    f.binding.intensity = Some(0.5);
    f.binding.axes = Some(BTreeMap::from([("pace_ratio".into(), 1.44)]));
    let mut project = f.binding.clone();
    project.axes = Some(BTreeMap::from([("pace_ratio".into(), 0.81)]));
    let mut r = f.input("supertonic");
    r.kind = VoiceKind::Preset;
    r.voice = "F1";
    r.style.layers[0] = Some(&project);
    r.sources.library = None;
    let c = compile(r).unwrap();
    assert!((c.speed.unwrap() - 1.2).abs() < 1e-9);
    let mut r = f.input("drama3");
    r.style.author_locks = &["rate"];
    assert_eq!(compile(r).err().unwrap().reason, ManualConflict);
    let mut r = f.input("drama3");
    r.sources.previous = Some(f.previous());
    r.sources.live = true;
    assert_eq!(compile(r).err().unwrap().reason, ManualConflict);
    f.binding.mode = Mode::Off;
    let mut r = f.input("drama3");
    r.style.layers[0] = Some(&project);
    assert!(compile(r).unwrap().plan.commands.is_empty());
}

#[test]
fn revalidation_distinguishes_audio_target_and_selection() {
    let f = Fixture::new();
    let plan = compile(f.input("qwen3-tts")).unwrap().plan;
    let mut current = plan.clone();
    assert_eq!(revalidate(&plan, &current).unwrap(), Freshness::Identical);
    current.targets.insert("energy".into(), 1.);
    assert_eq!(revalidate(&plan, &current).unwrap(), Freshness::Reevaluate);
    current.snapshot.selected.active = Some(3);
    assert_eq!(
        revalidate(&plan, &current).unwrap_err().reason,
        ProtectedBlock
    );
    current.snapshot.neighbors_hash = digest("changed");
    assert_eq!(
        revalidate(&plan, &current).unwrap_err().reason,
        ChangedNeighbor
    );
    current = plan.clone();
    current.reference_policy.as_mut().unwrap().audio.from += 1;
    assert_eq!(revalidate(&plan, &current).unwrap_err().reason, StaleSource);
}

#[test]
fn revision_changes_reproject_without_changing_the_anchor_or_reading() {
    let mut f = Fixture::new();
    let rev = StyleRevision {
        id: "calm".into(),
        rev: 1,
        name: "display only".into(),
        sample_lang: "ru".into(),
        purpose: Purpose::Style,
        features: BTreeMap::from([(
            "style:whispering".into(),
            Feature {
                low: 1.,
                high: 1.,
                confidence: 1.,
                origin: Origin::User,
                observations: vec![],
            },
        )]),
        analyzer_version: "1".into(),
    };
    let revisions = [
        rev.clone(),
        StyleRevision {
            rev: 2,
            features: BTreeMap::new(),
            ..rev
        },
    ];
    f.binding.style_rev = Some("calm@1".into());
    let mut r = f.input("higgs");
    r.style.revisions = &revisions;
    let one = compile(r).unwrap().plan;
    f.binding.style_rev = Some("calm@2".into());
    let mut r = f.input("higgs");
    r.style.revisions = &revisions;
    let two = compile(r).unwrap().plan;
    assert_eq!(one.snapshot.reading, two.snapshot.reading);
    assert_ne!(one.range_map.ue.dst_hash, two.range_map.ue.dst_hash);
    assert_eq!(
        revalidate(&one, &two).unwrap_err().reason,
        IncompatibleRecipe
    );
    assert_eq!(compile(f.input("higgs")).err().unwrap().status, Stale);
}

#[test]
fn sample_is_never_the_target_clip_and_mode_is_resolved_before_asr() {
    let mut f = Fixture::new();
    let data: Performance = serde_json::from_str(include_str!(
        "../../../../contracts/performance-v1/example.json"
    ))
    .unwrap();
    let mut sample = data.samples.unwrap().remove(0);
    sample.purpose = Purpose::Style;
    sample.reading = None;
    f.binding.sample = Some(SampleRef {
        id: sample.id.clone(),
        purpose: Purpose::Style,
    });
    f.binding.reference_mode = Some(Requested::XVectorOnly);
    let mut r = f.input("qwen3-tts");
    r.style.sample = Some(&sample);
    assert!(!needs_transcript(reference_mode(
        &r.style.layers,
        Requested::Auto
    )));
    let c = compile(r).unwrap();
    assert_ne!(c.clip.unwrap().audio.hash, sample.audio.hash);
    assert!(c.clip.unwrap().transcript.is_none());
    sample.audio = f.audio.clone();
    let mut r = f.input("qwen3-tts");
    r.style.sample = Some(&sample);
    assert_eq!(compile(r).err().unwrap().reason, ManualConflict);
}

#[test]
fn reviewed_relative_pace_requires_language_calibration_and_never_sets_pause_offsets() {
    let mut fixture = Fixture::new();
    fixture.binding.style_rev = Some("rhythm@1".into());
    let feature = |value| Feature {
        low: value, high: value, confidence: 0.65, origin: Origin::Measured,
        observations: vec!["demonstrated".into(), "neutral".into()],
    };
    for (qualified, ratio, base) in [
        (true, 1.25, crate::engines::supertonic::DEFAULT_SPEED),
        (true, 1.25, 1.2),
        (true, 1.0, 1.2),
        (true, 2.0, 1.5), // Result exceeds the adapter's speed range.
        (false, 1.25, 1.2),
    ] {
        let revisions = [StyleRevision {
            id: "rhythm".into(),
            name: "Rhythm".into(),
            rev: 1,
            sample_lang: if qualified { fixture.snapshot.language_plan.speech_lang.effective.clone() } else { "zh-Hans".into() },
            purpose: Purpose::Style,
            features: BTreeMap::from([
                ("pace_ratio".into(), ratio),
                ("rhythm_clause_quiet_fraction".into(), 0.17_f64),
            ]).into_iter().map(|(axis, value)| (axis, feature(value))).collect(),
            analyzer_version: "acting-relative-rhythm-v1".into(),
        }];
        let mut req = fixture.input("supertonic");
        req.kind = VoiceKind::Preset;
        req.voice = "F1";
        req.base_speed = base;
        req.sources.library = None;
        req.style.revisions = &revisions;
        let got = compile(req).unwrap();
        match got.speed {
            Some(speed) if qualified && ratio < 2. => {
                assert!((speed - base * ratio.powf(0.65)).abs() < 1e-12);
            }
            None if !qualified => assert!(got.plan.losses.iter().any(|loss| loss.contains("pace_requires_language_calibration"))),
            None if ratio == 2. => assert!(got.plan.losses.iter().any(|loss| loss.starts_with("pace_ratio:"))),
            _ => panic!("unexpected measured pace {:?}", got.speed),
        }
        if qualified {
            let mut req = fixture.input("supertonic");
            req.kind = VoiceKind::Preset;
            req.voice = "F1";
            req.base_speed = base;
            req.sources.library = None;
            req.style.revisions = &revisions;
            req.style.author_locks = &["rate"];
            assert_eq!(compile(req).err().unwrap().reason, ManualConflict);
        }
        assert!(!got.plan.targets.keys().any(|axis| axis.starts_with("pause:")));
    }
}