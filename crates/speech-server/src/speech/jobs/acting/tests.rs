use super::*;
use std::fs;
pub(in crate::speech) mod target_quiet;

struct Setup {
    _dir: tempfile::TempDir,
    p: SpeechPaths,
    pid: String,
    opts: BlockBinding,
}
const TEXT: &str = "Я же сказал, что вернусь";
const VOICE: &str = "Acting-test";
fn wave(shift: f32) -> Vec<f32> {
    (0..SR * 2)
        .map(|i| (i as f32 * 0.03 + shift).sin() * 0.2)
        .collect()
}
fn setup(engine: &str) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let p = SpeechPaths {
        repo_root: dir.path().into(),
        models_root: dir.path().join("models"),
        voices_dir: dir.path().join("voices"),
        workspace: dir.path().join("workspace"),
    };
    fs::create_dir_all(&p.voices_dir).unwrap();
    crate::audio::wavio::write_mono_f32(&p.voices_dir.join(format!("{VOICE}.wav")), &wave(0.), SR)
        .unwrap();
    crate::voices::write_transcript(&p.voices_dir, VOICE, "Original words").unwrap();
    let mut perf: Performance = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/performance-v1/example.json"
    )))
    .unwrap();
    let plan = perf.plans.take().unwrap().remove(0);
    let mut opts = perf.bindings.take().unwrap().remove(0);
    opts.focus = None;
    opts.pauses = None;
    opts.sample = None;
    opts.intent = None;
    opts.reading = Some(plan.snapshot.reading);
    opts.language_plan = Some(plan.snapshot.language_plan);
    perf.scenes = None;
    perf.styles.as_mut().unwrap()[0].features.clear();
    perf.samples = None;
    perf.takes = None;
    let mut proj = sp::from_text("test", TEXT, "A");
    proj.chapters[0].blocks[0].id = "b17".into();
    proj.settings.auto_stress = false;
    proj.settings.engine = engine.into();
    proj.settings.voice = Some(VOICE.into());
    proj.settings.lang = "ru".into();
    proj.reading_revisions.insert("b17@1".into(), TEXT.into());
    proj.performance = Some(perf);
    let pid = sp::new_id();
    storage::save(&p.workspace, &pid, &proj).unwrap();
    Setup {
        _dir: dir,
        p,
        pid,
        opts,
    }
}
impl Setup {
    fn options(&self) -> Options {
        Options {
            draft: None,
            binding: self.opts.clone(),
            previous: None,
            evidence: compile::Evidence::Checked,
            instruction_language_checked: false,
            version: "synthetic".into(),
            seed: Some(23),
            variant: "style".into(),
        }
    }
    fn load(&self) -> SpeechProject {
        storage::load(&self.p.workspace, &self.pid).unwrap()
    }
    fn preview(&self) -> Prepared {
        preview_impl(
            &self.p,
            &self.pid,
            "b17",
            crate::app::revision(&self.pid),
            self.options(),
            None,
            None,
            None,
        )
        .unwrap()
    }
    fn run(
        &self,
        d: &Prepared,
        run: impl FnMut(&tts_host::Request) -> Result<tts_host::Synth, String>,
    ) -> Result<Value, String> {
        execute(
            &self.p,
            &self.pid,
            "b17",
            d,
            &request(d),
            &d.plan.losses,
            run,
            |_, _, _, _, _| {
                Ok(crate::audio::qc::Check {
                    passed: true,
                    text_checked: true,
                    ..Default::default()
                })
            },
        )
    }
    fn use_first(&self, d: &Prepared) -> Result<Value, String> {
        accept(&self.p, &self.pid, "b17", d, &first(d), |_, _, _, _| {
            panic!("no fabricated pair")
        })
    }
}
fn request(d: &Prepared) -> Candidate {
    Candidate {
        request_id: "req".into(),
        expected_revision: d.plan.snapshot.revision,
        performance: CandidatePerformance {
            plan_id: d.plan.id.clone(),
            route: Route::TtsStyle,
            variant: d.variant.clone(),
            seed: Some("23".into()),
            budget: if d.variant == "pair" { 2 } else { 1 },
        },
        match_previous: None,
        voice: None,
        rate: None,
        check: None,
    }
}
fn first(d: &Prepared) -> Accept {
    Accept {
        request_id: "use".into(),
        expected_revision: d.plan.snapshot.revision + 1,
        plan_id: d.plan.id.clone(),
        candidate_take: d.number,
        approved_take: None,
        fingerprint: None,
        mode: None,
        comparison: None,
        selection: Selection::UseFirst,
        confirmed: true,
    }
}
fn backend(req: &tts_host::Request) -> Result<tts_host::Synth, String> {
    assert_eq!(req.params.seed_mode, "fixed");
    assert_eq!(req.params.seed, 23);
    assert!(req.ref_wav.unwrap().is_file());
    assert_eq!(req.lang, "ru");
    assert_eq!(req.instruct, None);
    Ok(tts_host::Synth {
        samples: wave(1.),
        sr: SR as i32,
        seed: req.params.seed,
        temperature: req.params.temperature,
        defects: vec![],
        seconds: 1.,
        flawed: None,
    })
}

#[test]
fn drama_ipa_trials_cannot_prepare_render_or_adopt_an_acting_take() {
    use crate::speech::{corpus, drama_ipa::{Mode, CASES, CORPUS}};
    let s = setup("qwen3-tts");
    let before = s.preview();
    let old = s.load();
    for mode in [Mode::Plain, Mode::Ipa, Mode::Compat] {
        let mut trial = old.clone();
        trial.settings = corpus::optional_project(CORPUS, "trial", "voice").unwrap().settings;
        trial.settings.drama_ipa_trial = Some(mode);
        trial.chapters[0].blocks[0].text = CASES[0].text(Mode::Plain, false);
        storage::save(&s.p.workspace, &s.pid, &trial).unwrap();
        let rev = crate::app::revision(&s.pid);
        assert_eq!(preview_impl(&s.p, &s.pid, "b17", rev, s.options(), None, None, None).err(), Some(unsupported()));
        assert_eq!(prepare_line_reading(&s.p, &s.pid, "b17", rev, &s.options()).err(), Some(unsupported()));
        let b = block(&trial, "b17").unwrap();
        assert_eq!(render::synth(&before, &trial, b, |_| panic!("must not call an ordinary TTS engine")).err(), Some(unsupported()));
        let mut accept_old = first(&before);
        accept_old.expected_revision = rev;
        assert_eq!(accept(&s.p, &s.pid, "b17", &before, &accept_old, |_, _, _, _| panic!("cannot compare an acting trial")).err(), Some(unsupported()));
        let b = &s.load().chapters[0].blocks[0];
        assert!(b.takes.is_empty() && b.active.is_none());
    }
}

#[test]
fn actual_first_candidate_is_audition_until_checked_use() {
    let s = setup("qwen3-tts");
    let d = s.preview();
    let response = s
        .run(&d, |req| {
            assert_eq!(req.ref_text, Some("Original words"));
            backend(req)
        })
        .unwrap();
    assert_eq!(response["first"], true);
    let p = s.load();
    let b = block(&p, "b17").unwrap();
    assert_eq!(b.active, None);
    for field in ["active", "pinned", "approved"] {
        let mut forged = p.clone();
        let changed = forged.block_mut("b17").unwrap();
        match field {
            "active" => changed.active = Some(1),
            "pinned" => changed.pinned = Some(1),
            _ => changed.approved_take = Some(1),
        }
        assert!(storage::save(&s.p.workspace, &s.pid, &forged).is_err());
    }
    assert!(judged_takes(b, &[1], &block_key(&s.p, &p, b).unwrap())
        .next()
        .is_none());
    assert!(!alignment::can_accept(&s.p, &s.pid, &p, b, &b.takes[0]).unwrap());
    let mut bad = first(&d);
    bad.confirmed = false;
    assert!(accept(&s.p, &s.pid, "b17", &d, &bad, |_, _, _, _| Ok(())).is_err());
    let result = s.use_first(&d).unwrap();
    assert_eq!(result["active"], 1);
    assert!(result["approved_take"].is_null());
    assert!(s.use_first(&d).is_err());
    let p = s.load();
    let b = block(&p, "b17").unwrap();
    assert_eq!(b.takes[0].key, keys_cached(&s.p, &p)["b17"]);
    assert_eq!(b.active, Some(1));
    assert_eq!(b.approved_take, None);
    assert_eq!(b.review, "");
    assert!(b.pinned.is_none());
    assert_eq!(b.text, TEXT);
}
#[test]
fn same_excerpt_different_effective_policy_and_no_xvector_asr() {
    let mut s = setup("qwen3-tts");
    let a = s.preview();
    s.opts.reference_mode = Some(Requested::XVectorOnly);
    let b = s.preview();
    assert_eq!(a.clip.unwrap().audio, b.clip.as_ref().unwrap().audio);
    assert_ne!(a.input_key, b.input_key);
    s.run(&b, |r| {
        assert!(r.ref_text.is_none());
        backend(r)
    })
    .unwrap();
    assert_eq!(
        crate::voices::read_transcript(&s.p.voices_dir, VOICE).as_deref(),
        Some("Original words")
    );
    crate::voices::write_transcript(&s.p.voices_dir, VOICE, "").unwrap();
    let c = s.preview(); // no ASR models
    assert!(c.clip.unwrap().text.is_none())
}
#[test]
fn rating_and_requested_seed_are_separate_keys() {
    let mut s = setup("qwen3-tts");
    let a = s.preview();
    s.opts.axes = Some(BTreeMap::from([("energy".into(), 0.5)]));
    let b = s.preview();
    assert_eq!(a.input_key, b.input_key);
    assert_ne!(a.target_key, b.target_key);
    let mut o = s.options();
    o.seed = Some(24);
    let c = preview(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), o).unwrap();
    assert_ne!(c.input_key, b.input_key);
    assert_eq!(c.target_key, b.target_key);
}

#[test]
fn cancelled_failed_or_mutated_source_cannot_publish() {
    let s = setup("qwen3-tts");
    for error in [crate::jobs::CANCELLED, "engine failed"] {
        let d = s.preview();
        assert_eq!(s.run(&d, |_| Err(error.into())).unwrap_err(), error);
    }
    let d = s.preview();
    assert!(s
        .run(&d, |r| {
            crate::audio::wavio::write_mono_f32(
                &s.p.voices_dir.join(format!("{VOICE}.wav")),
                &wave(0.4),
                SR,
            )
            .unwrap();
            backend(r)
        })
        .is_err());
    assert!(block(&s.load(), "b17").unwrap().takes.is_empty());
}
#[test]
fn approval_or_ordinary_take_between_preview_and_accept_is_protected() {
    let s = setup("qwen3-tts");
    let a = s.preview();
    s.run(&a, backend).unwrap();
    storage::edit(&s.p.workspace, &s.pid, |p| {
        let b = p.block_mut("b17").unwrap();
        b.takes.push(Take {
            n: 2,
            source: "own".into(),
            ..Default::default()
        });
        b.active = Some(2);
        b.approved_take = Some(2);
        b.review = "approved".into();
    })
    .unwrap();
    assert!(s.use_first(&a).is_err());
    assert_eq!(block(&s.load(), "b17").unwrap().approved_take, Some(2));
}
#[test]
fn candidate_file_substitution_blocks_use() {
    let s = setup("qwen3-tts");
    let d = s.preview();
    s.run(&d, backend).unwrap();
    fs::write(
        takes_dir(&s.p, &s.pid).join(&block(&s.load(), "b17").unwrap().takes[0].file),
        b"replacement",
    )
    .unwrap();
    assert!(s.use_first(&d).is_err());
    assert_eq!(block(&s.load(), "b17").unwrap().active, None);
}
#[test]
fn first_character_draft_checks_saved_key_before_overlay_on_an_existing_binding() {
    let mut s = setup("qwen3-tts");
    let mut project = s.load();
    let perf = project.performance.as_mut().unwrap();
    let mut o = s.options();
    o.draft = Some(Draft {
        character: Some(perf.characters.take().unwrap().remove(0)),
        style: None,
    });
    perf.bindings = Some(vec![o.binding.clone()]);
    s.pid = sp::new_id();
    storage::save(&s.p.workspace, &s.pid, &project).unwrap();
    let original = block_key(&s.p, &project, block(&project, "b17").unwrap()).unwrap();
    let d = preview(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), o).unwrap();
    assert_eq!(d.plan.snapshot.original_key, original);
    assert_ne!(d.plan.snapshot.proposed_key, original);
    assert!(s.load().performance.unwrap().characters.is_none());
    s.run(&d, backend).unwrap();
    assert!(s.load().performance.unwrap().characters.is_none());
    s.use_first(&d).unwrap();
    assert!(s.load().performance.unwrap().characters.is_some());
}

#[test]
fn draft_for_a_legacy_project_registers_only_provenance_before_use() {
    let mut s = setup("qwen3-tts");
    let mut project = s.load();
    let mut perf = project.performance.take().unwrap();
    let mut o = s.options();
    o.draft = Some(Draft {
        character: Some(perf.characters.take().unwrap().remove(0)),
        style: Some(perf.styles.take().unwrap().remove(0)),
    });
    project.reading_revisions.clear();
    s.pid = sp::new_id();
    storage::save(&s.p.workspace, &s.pid, &project).unwrap();
    let d = preview(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), o).unwrap();
    assert!(s.load().performance.is_none());
    s.run(&d, backend).unwrap();
    let staged = s.load().performance.unwrap();
    assert!(staged.characters.is_none() && staged.styles.is_none() && staged.bindings.is_none());
    s.use_first(&d).unwrap();
    let applied = s.load().performance.unwrap();
    assert!(applied.characters.is_some() && applied.styles.is_some() && applied.bindings.is_some());
}

#[test]
fn during_qc_a_concurrent_edit_survives_and_no_file_is_published() {
    let s = setup("qwen3-tts");
    let d = s.preview();
    let res = execute(
        &s.p,
        &s.pid,
        "b17",
        &d,
        &request(&d),
        &d.plan.losses,
        backend,
        |_, _, _, _, _| {
            storage::edit(&s.p.workspace, &s.pid, |p| {
                p.block_mut("b17").unwrap().direction = "manual".into()
            })?;
            Ok(crate::audio::qc::Check {
                passed: true,
                ..Default::default()
            })
        },
    );
    assert!(res.unwrap_err().contains("409"));
    let p = s.load();
    assert_eq!(block(&p, "b17").unwrap().direction, "manual");
    assert!(block(&p, "b17").unwrap().takes.is_empty());
}

#[test]
fn checked_pair_needs_actual_comparison_and_preserves_pin() {
    let s = setup("qwen3-tts");
    let a = s.preview();
    s.run(&a, backend).unwrap();
    s.use_first(&a).unwrap();
    storage::edit(&s.p.workspace, &s.pid, |p| {
        p.block_mut("b17").unwrap().pinned = Some(1)
    })
    .unwrap();
    let d = s.preview();
    assert_eq!(s.run(&d, backend).unwrap()["first"], false);
    assert!(s.use_first(&d).is_err());
    let mut req = first(&d);
    req.selection = Selection::Approve;
    req.approved_take = Some(1);
    req.comparison = Some("pair".into());
    req.fingerprint = Some("fingerprint".into());
    assert!(accept(&s.p, &s.pid, "b17", &d, &req, |_, _, _, _| Err(stale())).is_err());
    assert_eq!(block(&s.load(), "b17").unwrap().active, Some(1));
    accept(&s.p, &s.pid, "b17", &d, &req, |_, b, t, _| {
        assert_eq!(b.active, Some(1));
        assert_eq!(t.n, 2);
        Ok(())
    })
    .unwrap();
    let live = s.load();
    let b = block(&live, "b17").unwrap();
    assert_eq!(
        (b.active, b.pinned, b.approved_take),
        (Some(2), Some(2), Some(2))
    );
}

fn linked(engine: &str) -> (Setup, SpeechProject) {
    let s = setup(engine);
    let d = s.preview();
    s.run(&d, backend).unwrap();
    s.use_first(&d).unwrap();
    let mut p = s.load();
    p.settings.continuation = true;
    p.block_mut("b17").unwrap().pinned = Some(1);
    let mut right = Block {
        id: "right".into(),
        text: TEXT.into(),
        speaker: "A".into(),
        ..Default::default()
    };
    right.match_previous = engine == "drama3";
    p.chapters[0].blocks.push(right);
    let mut r = d.binding.clone();
    r.block_id = "right".into();
    bind(&mut p, &r, false).unwrap();
    (s, p)
}

#[test]
fn higgs_has_one_resolver_for_direct_index_and_preview() {
    let (s, p) = linked("higgs");
    let verify = |p: &SpeechProject, allow: bool| {
        let r = block(p, "right").unwrap();
        assert_eq!(sp::continuation_source(p, r).is_some(), allow);
        assert_eq!(sp::continuation_index(p).contains_key("right"), allow);
        assert_eq!(
            block_key(&s.p, p, r).unwrap(),
            keys_cached(&s.p, p)["right"]
        );
    };
    verify(&p, true);
    for change in [
        "voice",
        "role",
        "style",
        "mood",
        "scene",
        "reset",
        "own",
        "off",
        "unpin",
        "profile",
        "lang",
        "return",
        "narrator",
        "trim",
        "unconfirmed",
    ] {
        let mut q = p.clone();
        fn binding(q: &mut SpeechProject) -> &mut BlockBinding {
            q.performance
                .as_mut()
                .unwrap()
                .bindings
                .as_mut()
                .unwrap()
                .last_mut()
                .unwrap()
        }
        match change {
            "voice" => q.block_mut("right").unwrap().voice = Some("other".into()),
            "role" => q.block_mut("right").unwrap().speaker = "B".into(),
            "style" => binding(&mut q).style_rev = Some("contained@4".into()),
            "mood" | "scene" | "reset" => {
                let mut scene:ScenePlan=serde_json::from_value(json!({"id":"s2","chapter":q.chapters[0].id,"firstBlock":"right","lastBlock":"right","participants":["a"],"addressees":[],"intent":"calm","changes":[],"tempoMarks":[],"transitions":[],"reset":true,"origin":"user"})).unwrap();
                if change != "scene" {
                    scene.changes.push(StateChange {
                        block_id: "right".into(),
                        character_id: "a".into(),
                        mood_id: (change == "mood").then(|| "calm".into()),
                        reset: change == "reset",
                        origin: Origin::User,
                    })
                }
                q.performance.as_mut().unwrap().scenes = Some(vec![scene]);
            }
            "own" => {
                q.block_mut("right").unwrap().own_ref = Some(sp::OwnRef {
                    file: "other.wav".into(),
                    text: "x".into(),
                    whole: true,
                })
            }
            "off" => q.settings.continuation = false,
            "unpin" => q.block_mut("b17").unwrap().pinned = None,
            "profile" => {
                binding(&mut q)
                    .language_plan
                    .as_mut()
                    .unwrap()
                    .profile
                    .version = "2".into()
            }
            "lang" | "unconfirmed" => {
                binding(&mut q)
                    .language_plan
                    .as_mut()
                    .unwrap()
                    .speech_lang
                    .effective = if change == "lang" {
                    "en".into()
                } else {
                    "und".into()
                }
            }
            "trim" => q.block_mut("b17").unwrap().takes[0].cut = Some([0.1, 1.]),
            _ => q.chapters[0].blocks.insert(
                1,
                Block {
                    id: "break".into(),
                    speaker: if change == "return" {
                        "A".into()
                    } else {
                        "Narrator".into()
                    },
                    text: TEXT.into(),
                    ..Default::default()
                },
            ),
        }
        verify(&q, change == "narrator");
    }
    storage::save(&s.p.workspace, &s.pid, &p).unwrap();
    let mut o = s.options();
    o.binding = ctx::binding(&p, block(&p, "right").unwrap())
        .unwrap()
        .clone();
    let d = preview(&s.p, &s.pid, "right", crate::app::revision(&s.pid), o).unwrap();
    assert_eq!(d.plan.snapshot.transition.source, Source::Continuation);
    assert_eq!(
        d.plan.snapshot.transition.previous.as_ref().unwrap().block,
        "b17"
    );
}

#[test]
fn drama_match_binds_the_immediate_visible_source_and_rejects_substitution() {
    let (s, mut p) = linked("drama3");
    p.settings.continuation = false;
    storage::save(&s.p.workspace, &s.pid, &p).unwrap();
    let mut o = s.options();
    o.binding = ctx::binding(&p, block(&p, "right").unwrap())
        .unwrap()
        .clone();
    let d = preview(&s.p, &s.pid, "right", crate::app::revision(&s.pid), o).unwrap();
    assert_eq!(d.plan.snapshot.transition.source, Source::MatchPrevious);
    let (hint, prev) = source_hint(&s.p, &p, block(&p, "right").unwrap());
    assert_eq!(hint, d.plan.snapshot.transition.source);
    assert_eq!(
        prev,
        Some(MatchPrevious {
            block: "b17".into(),
            take: block(&p, "b17").unwrap().active.unwrap()
        })
    );
    let src = block(&p, "b17").unwrap();
    fs::write(takes_dir(&s.p, &s.pid).join(&src.takes[0].file), b"other").unwrap();
    assert!(d
        .verify(&s.p, &s.pid, "right", &p, crate::app::revision(&s.pid))
        .is_err());
}

#[test]
fn rejected_confirmations_and_failed_qc_never_apply() {
    let s = setup("qwen3-tts");
    let d = s.preview();
    let mut wrong = request(&d);
    wrong.performance.seed = Some("24".into());
    assert!(execute(
        &s.p,
        &s.pid,
        "b17",
        &d,
        &wrong,
        &d.plan.losses,
        |_| panic!("must stop before host"),
        |_, _, _, _, _| unreachable!()
    )
    .is_err());
    let result = execute(
        &s.p,
        &s.pid,
        "b17",
        &d,
        &request(&d),
        &d.plan.losses,
        backend,
        |_, _, _, _, _| Ok(crate::audio::qc::Check::default()),
    )
    .unwrap();
    assert_eq!(result["qc"], "failed");
    assert!(s.use_first(&d).unwrap_err().contains("failed_qc"));
    assert!(block(&s.load(), "b17").unwrap().active.is_none());
}

#[test]
fn stale_trim_clears_qc_and_alignment_on_an_edited_recording() {
    let (_s, mut p) = linked("drama3");
    let t = &mut p.block_mut("b17").unwrap().takes[0];
    t.alignment = Some(sp::Alignment {
        block: "prev".into(),
        take: 1,
        fingerprint: "sample".into(),
        rate: 1.,
    });
    let mut changed = p.clone();
    changed.block_mut("b17").unwrap().takes[0].cut = Some([0.25, 1.5]);
    sp::reset_moved_checks(&mut changed, &p);
    let t = &block(&changed, "b17").unwrap().takes[0];
    assert!(t.qc.is_none() && t.alignment.is_none());
    assert!(sp::previous_match(&changed, block(&changed, "right").unwrap()).is_none());
}
#[test]
fn rotation_uses_words_for_the_same_bounds_and_checks_the_timing_revision() {
    let mut s = setup("qwen3-tts");
    let mut samples = Vec::new();
    for i in 0..14 {
        samples.extend(wave(i as f32));
    }
    crate::audio::wavio::write_mono_f32(&s.p.voices_dir.join(format!("{VOICE}.wav")), &samples, SR)
        .unwrap();
    let card = crate::voices::VoiceCard {
        rotate: true,
        ..Default::default()
    };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    let mut words = vec![
        crate::voices::ref_pick::Word {
            word: "One.".into(),
            start: 1.,
            end: 10.,
        },
        crate::voices::ref_pick::Word {
            word: "Two.".into(),
            start: 15.,
            end: 24.,
        },
    ];
    crate::voices::write_words(&s.p.voices_dir, VOICE, &words).unwrap();
    let d = s.preview();
    let clip = d.clip.as_ref().unwrap();
    assert!(["One.", "Two."].contains(&clip.text.as_deref().unwrap()));
    assert!(clip.audio.from > 0);
    s.opts.reference_mode = Some(Requested::XVectorOnly);
    let paired = s.preview();
    assert_eq!(paired.clip.as_ref().unwrap().audio, clip.audio);
    assert!(paired.clip.as_ref().unwrap().text.is_none());
    s.run(&d, backend).unwrap();
    let next = s.preview();
    assert_ne!(next.clip.as_ref().unwrap().audio.from, clip.audio.from);
    words[0].start += 0.1;
    crate::voices::write_words(&s.p.voices_dir, VOICE, &words).unwrap();
    assert!(s.use_first(&d).is_err());
}

#[test]
fn change_of_selected_model_artifact_refuses_the_old_snapshot() {
    let s = setup("qwen3-tts");
    let d = s.preview();
    let folder = crate::engines::qwen_tts::dir(&s.p.models_root);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(crate::engines::qwen_tts::CODEC), b"replacement").unwrap();
    assert!(s
        .run(&d, |_| panic!("never synthesize after artifact change"))
        .is_err());
}

#[test]
fn confirmed_scene_state_uses_typed_transitions_and_resets() {
    let s = setup("higgs");
    let mut p = s.load();
    let mut b = p.chapters[0].blocks[0].clone();
    b.id = "right".into();
    p.chapters[0].blocks.push(b);
    let scene:ScenePlan=serde_json::from_value(json!({
        "id":"typed","chapter":p.chapters[0].id,"firstBlock":"b17","lastBlock":"right",
        "participants":["a"],"addressees":[],"intent":"calm",
        "changes":[{"blockId":"b17","characterId":"a","moodId":"calm","reset":false,"origin":"user"}],
        "tempoMarks":[],"transitions":["entry"],"transitionDetails":[{"id":"entry","blockId":"b17","steps":2,"action":"ask","strength":0.8}],
        "reset":true,"origin":"user"
    })).unwrap();
    p.performance.as_mut().unwrap().scenes = Some(vec![scene]);
    let a = ctx::context(&p, block(&p, "b17").unwrap()).unwrap();
    let b = ctx::context(&p, block(&p, "right").unwrap()).unwrap();
    assert_eq!(a.scene.as_deref(), Some("typed"));
    assert_eq!((a.state.fraction, b.state.fraction), (0.5, 1.));
    assert_eq!(a.state.mood.as_deref(), Some("calm"));
}
#[test]
fn ending_editor_lease_stops_qc_publication_and_activation() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let s = setup("qwen3-tts");
    let mut d = s.preview();
    let lease = Arc::new(AtomicBool::new(false));
    d.lease = Some(lease.clone());
    let closed = execute(
        &s.p,
        &s.pid,
        "b17",
        &d,
        &request(&d),
        &d.plan.losses,
        backend,
        |_, _, _, _, _| {
            lease.store(true, Ordering::Release);
            Ok(crate::audio::qc::Check {
                passed: true,
                ..Default::default()
            })
        },
    );
    assert_eq!(closed.unwrap_err(), crate::jobs::CANCELLED);
    assert!(block(&s.load(), "b17").unwrap().takes.is_empty());
    let mut next = s.preview();
    let lease = Arc::new(AtomicBool::new(false));
    next.lease = Some(lease.clone());
    s.run(&next, backend).unwrap();
    lease.store(true, Ordering::Release);
    assert_eq!(s.use_first(&next).unwrap_err(), crate::jobs::CANCELLED);
    assert!(block(&s.load(), "b17").unwrap().active.is_none());
}

fn paired(s: &Setup, axis: Option<&str>) -> Prepared {
    let mut o = s.options();
    o.variant = "pair".into();
    o.binding.axes = axis.map(|a| BTreeMap::from([(a.to_owned(), 1.)]));
    preview(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), o).unwrap()
}

#[test]
fn pair_honors_budget_shared_reference_first_use_and_managed_neutral() {
    let s = setup("higgs");
    let d = paired(&s, Some("emotion:anger"));
    assert_eq!(d.plan.provenance["style_pair_mode"], "matched");
    let mut invalid = request(&d);
    for budget in [0, 1, 3, 4] {
        invalid.performance.budget = budget;
        assert!(execute(
            &s.p,
            &s.pid,
            "b17",
            &d,
            &invalid,
            &d.plan.losses,
            |_| panic!("invalid budget"),
            |_, _, _, _, _| unreachable!()
        )
        .is_err());
    }
    let mut calls = Vec::new();
    let reply = s
        .run(&d, |req| {
            calls.push((
                req.text.to_owned(),
                req.ref_wav.unwrap().to_owned(),
                req.ref_text.map(str::to_string),
                req.params.clone(),
            ));
            backend(req)
        })
        .unwrap();
    assert_eq!(reply["renders"], 2);
    assert_eq!(calls.len(), 2);
    calls[0].0 = calls[0]
        .0
        .strip_prefix("<|emotion:anger|> ")
        .unwrap()
        .into();
    assert_eq!(calls[0], calls[1]);
    let p = s.load();
    let b = block(&p, "b17").unwrap();
    assert_eq!(b.takes.len(), 2);
    assert!(b.active.is_none() && b.approved_take.is_none());
    let control = ctx::frozen(&p, "b17", 2).unwrap();
    assert_eq!(
        control.provenance["style_pair_control"],
        d.plan.provenance["style_pair_control"]
    );
    assert_eq!(control.provenance["style_pair_arm"], "neutral");
    assert!(control.commands.is_empty() && control.targets.is_empty());
    let mut fake = first(&d);
    fake.candidate_take = 2;
    for id in [&d.plan.id, &control.id] {
        fake.plan_id = id.clone();
        assert!(accept(&s.p, &s.pid, "b17", &d, &fake, |_, _, _, _| panic!()).is_err());
    }
    assert_eq!(s.use_first(&d).unwrap()["active"], 1);
    assert_eq!(
        block(&s.load(), "b17").unwrap().takes[1].source,
        "acting_candidate"
    );
}

#[test]
fn reuse_identical_render_rank_only_changes_seed_and_no_other_input() {
    let s = setup("qwen3-tts");
    let d = paired(&s, None);
    assert_eq!(d.plan.provenance["style_pair_mode"], "reused");
    let mut n = 0;
    let result = s
        .run(&d, |r| {
            n += 1;
            backend(r)
        })
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(result["neutral_take"], result["candidate_take"]);
    s.use_first(&d).unwrap();
    let s = setup("qwen3-tts");
    let d = paired(&s, Some("energy"));
    assert_eq!(d.plan.provenance["style_pair_mode"], "rank_only");
    assert!(!d.plan.provenance.contains_key("style_pair_control"));
    let mut seeds = Vec::new();
    let result = s
        .run(&d, |r| {
            seeds.push(r.params.seed);
            Ok(tts_host::Synth {
                samples: wave(0.),
                sr: SR as i32,
                seed: r.params.seed,
                temperature: r.params.temperature,
                defects: vec![],
                seconds: 1.,
                flawed: None,
            })
        })
        .unwrap();
    assert_eq!(result["renders"], 2);
    assert_eq!(seeds, [23, 24]);
}

#[test]
fn second_arm_fault_revocation_or_source_change_rolls_back_both_and_spends_ticket() {
    for mode in ["fault", "close", "source"] {
        let s = setup("higgs");
        let mut d = paired(&s, Some("emotion:anger"));
        d.lease = Some(Default::default());
        let mut count = 0;
        let res = s.run(&d, |r| {
            count += 1;
            if count == 2 {
                match mode {
                    "fault" => return Err("control failed".into()),
                    "close" => d
                        .lease
                        .as_ref()
                        .unwrap()
                        .store(true, std::sync::atomic::Ordering::Release),
                    _ => crate::audio::wavio::write_mono_f32(
                        &s.p.voices_dir.join(format!("{VOICE}.wav")),
                        &wave(0.4),
                        SR,
                    )
                    .unwrap(),
                }
            }
            backend(r)
        });
        assert!(res.is_err());
        assert_eq!(count, 2);
        assert!(block(&s.load(), "b17").unwrap().takes.is_empty());
        assert!(s.run(&d, |_| panic!("ticket reused")).is_err());
        assert_eq!(crate::app::revision(&s.pid), d.plan.snapshot.revision);
    }
}

#[test]
fn tampered_control_bytes_block_style_use() {
    let s = setup("higgs");
    let d = paired(&s, Some("emotion:anger"));
    s.run(&d, backend).unwrap();
    let p = s.load();
    let control = &block(&p, "b17").unwrap().takes[1];
    fs::write(takes_dir(&s.p, &s.pid).join(&control.file), b"substitute").unwrap();
    assert!(s.use_first(&d).is_err());
    assert!(block(&s.load(), "b17").unwrap().active.is_none());
}

fn line_fixture(
    mode: Storage,
) -> (
    Setup,
    Options,
    PerformanceSample,
    Vec<u8>,
    LineReviewReceipt,
    Projection,
) {
    line_fixture_with_similarity(mode, false)
}

fn line_fixture_with_similarity(
    mode: Storage,
    similarity: bool,
) -> (
    Setup,
    Options,
    PerformanceSample,
    Vec<u8>,
    LineReviewReceipt,
    Projection,
) {
    let s = setup("qwen3-tts");
    if similarity {
        let mut p = s.load();
        p.settings.qc.similarity = true;
        storage::save(&s.p.workspace, &s.pid, &p).unwrap();
    }
    let mut o = s.options();
    o.variant = "line".into();
    let l = o.binding.language_plan.as_mut().unwrap();
    l.sample_lang = Some(l.speech_lang.clone());
    let reading = o.binding.reading.clone().unwrap();
    let revision = reading.selected.clone();
    use sha2::{Digest, Sha256};
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: 1,
            sample_rate: SR,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    let mut hash = Sha256::new();
    hash.update(b"pcm_s16le_mono\0");
    hash.update(SR.to_le_bytes());
    for n in 0..(3 * SR) {
        // Physical quiet in the two synthetic source intervals. The mock
        // ASR clock alone does not establish these source targets.
        let v = if (SR/5..SR/2).contains(&n) || (7*SR/10..SR).contains(&n) { 0 }
            else { (n as f32 * 0.042).sin().mul_add(2500., 0.) as i16 };
        writer.write_sample(v).unwrap();
        hash.update(v.to_le_bytes());
    }
    writer.finalize().unwrap();
    let audio = AudioSlice {
        hash: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        format: "pcm_s16le_mono".into(),
        from: 0,
        to: 3 * SR,
        sample_rate: SR,
    };
    let sample = PerformanceSample {
        id: "recording".into(),
        rev: 1,
        purpose: Purpose::Line,
        asset_id: Some("line".into()),
        audio: audio.clone(),
        sample_lang: "ru".into(),
        segments: vec![],
        transcript: Some(Transcript {
            text: TEXT.into(),
            rev: 1,
            confirmed: true,
        }),
        quality: vec![],
        storage: mode,
        consent: true,
        availability: Availability::Available,
        reading: Some(revision.clone()),
    };
    o.binding.sample = Some(SampleRef {
        id: sample.id.clone(),
        purpose: Purpose::Line,
    });
    if mode == Storage::Project {
        let mut proj = s.load();
        proj.performance.as_mut().unwrap().samples = Some(vec![sample.clone()]);
        storage::save_samples_checked_revision(
            &s.p.workspace,
            &s.pid,
            &proj,
            &[(&sample, bytes.get_ref())],
            crate::app::revision(&s.pid),
        )
        .unwrap();
    }
    let rev = crate::app::revision(&s.pid);
    let (reading, language, mapping) = prepare_line_reading(&s.p, &s.pid, "b17", rev, &o).unwrap();
    let first_word = TEXT.split_whitespace().next().unwrap();
    let anchor = first_word.chars().count() as u32;
    let words = TEXT
        .split_whitespace()
        .enumerate()
        .scan(0u32, |offset, (i, word)| {
            let n = word.trim_end_matches(',').chars().count() as u32;
            let unit = LineLexicalUnit {
                source: [*offset, *offset + n],
                transcript: [*offset, *offset + n],
                frames: [i as u32 * SR / 2, i as u32 * SR / 2 + SR / 5],
                speech_lang: "ru".into(),
            };
            *offset += word.chars().count() as u32 + 1;
            Some(unit)
        })
        .collect::<Vec<_>>();
    let receipt = LineReviewReceipt {
        schema: Version,
        context: LineReviewContext {
            project_id: s.pid.clone(),
            block_id: "b17".into(),
            sample_id: "recording".into(),
            sample_rev: 1,
            audio,
            transcript_rev: 1,
            transcript_digest: digest(TEXT),
            original: reading.original.clone(),
            selected: revision,
            prepared_digest: reading.prepared_digest,
            language_plan_digest: line_language_plan_digest(&language).unwrap(),
            language_plan_rev: rev,
        },
        units: words.clone(),
        pronunciation_confirmed: true,
        anchors: vec![LineAnchor {
            after: anchor,
            frame: SR / 4,
        }],
    };

    (s, o, sample, bytes.into_inner(), receipt, mapping)
}

fn source_witness_fixture(receipt: LineReviewReceipt, bytes: &[u8]) -> LineReviewEvidence {
    let a=&receipt.context.audio;
    let waveform=crate::performance::prosody_qc::source_pause::SourcePause::read(
        bytes, a.sample_rate, a.from, a.to, || false).unwrap();
    let cores = receipt.anchors.iter().map(|anchor| {
        let i=receipt.units.iter().rposition(|u|u.source[1]==anchor.after).unwrap();
        let (l,r)=(receipt.units[i].frames,receipt.units[i+1].frames);
        waveform.core(l,r,[l[1],r[0]],anchor.frame).unwrap()
    }).collect::<Vec<_>>();
    LineReviewEvidence::from_server_review(receipt).unwrap().with_source_pauses(&cores).unwrap()
}

#[test]
fn reviewed_line_uses_character_voice_and_publishes_measured_timing() {
    reviewed_line_timing(1. / 3., 0.5, 0., TimedQuiet::Here, false, true);
}

#[test]
fn reviewed_line_rejects_already_oversized_pause_without_publishing() {
    // Character synthesis already left a 500 ms gap at a 300 ms target.
    // Generic word and acoustic QC can pass, but don't claim timing matched.
    reviewed_line_timing(0.7, 0.7, 0., TimedQuiet::Here, false, false);
}

#[test]
fn reviewed_line_keeps_a_natural_pause_within_timing_tolerance() {
    // An acceptable natural pause should not be shortened or re-rendered.
    reviewed_line_timing(0.575, 0.575, 0., TimedQuiet::Here, false, true);
}

#[test]
fn reviewed_line_keeps_an_already_acceptable_shorter_pause_without_splicing() {
    // Natural measured gap 225 ms, target 300 ms. Do not demand a
    // splice window for a waveform that needs no corrective edit.
    reviewed_line_timing(0.425, 0.425, 0., TimedQuiet::Here, false, true);
}

#[test]
fn reviewed_line_preserves_one_gap_and_certifies_the_other_insertion() {
    reviewed_line_timing(0.425, 0.425, 0., TimedQuiet::Here, true, true);
}

#[test]
fn reviewed_line_rejects_loud_output_under_an_apparent_225ms_asr_pause() {
    reviewed_line_timing(0.425, 0.425, 0., TimedQuiet::Nowhere, false, false);
}

#[test]
fn reviewed_line_rejects_correct_duration_when_the_gap_moves_off_inserted_pcm() {
    // Report a 300 ms gap and passing ordinary QC, but displace both
    // recognized neighbors far enough that the inserted PCM is outside it.
    reviewed_line_timing(1. / 3., 0.5, 0.16, TimedQuiet::Here, false, false);
}

#[test]
fn reviewed_line_does_not_borrow_an_equally_long_real_pause_at_another_word_boundary() {
    // Same 3-s waveform length, exact text, five ASR spans, goal and 225-ms total quiet
    // as the positive no-splice twin; only the quiet moves from the first to the last join.
    reviewed_line_timing(0.425, 0.425, 0., TimedQuiet::AnotherJoin, false, false);
}

enum TimedQuiet { Here, Nowhere, AnotherJoin }

fn reviewed_line_timing(
    dry_start: f64,
    final_start: f64,
    shift_final_by: f64,
    quiet: TimedQuiet,
    mixed: bool,
    expect_pass: bool,
) {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let (s, o, _, bytes, mut receipt, mapping) = line_fixture(Storage::Project);
    if mixed {
        receipt.anchors.push(LineAnchor {
            after: receipt.units[1].source[1],
            frame: 3 * SR / 4,
        });
    }
    let rev = crate::app::revision(&s.pid);
    let alive = Arc::new(AtomicBool::new(true));
    let flag = alive.clone();
    let proof = LineProof {
        evidence: Arc::new(source_witness_fixture(receipt, &bytes)),
        audio: Arc::new(move |paths, pid, s| {
            if !flag.load(Ordering::Acquire) {
                return Err(stale());
            }
            let wav = fs::read(
                paths
                    .workspace
                    .join(pid)
                    .join("performance/sample-line.wav"),
            )
            .map_err(|_| stale())?;
            storage::check_wav(s, &wav)?;
            Ok(s.audio.clone())
        }),
    };
    let d = preview_line(&s.p, &s.pid, "b17", rev, o, proof).unwrap();
    assert_eq!(d.plan.range_map, mapping.map);
    let mut req = request(&d);
    req.performance.route = Route::TtsLine;
    let utterance = TEXT
        .split_whitespace()
        .map(|s| s.trim_end_matches(',').to_owned())
        .collect::<Vec<_>>();
    let mut checks = 0;
    let outcome = execute(
        &s.p,
        &s.pid,
        "b17",
        &d,
        &req,
        &d.plan.losses,
        |req| {
            let mut synth = backend(req)?;
            assert_eq!(req.ref_text, Some("Original words"));
            synth.samples = vec![0.2; 3 * SR as usize];
            match quiet {
                TimedQuiet::Here => {
                    synth.samples[SR as usize / 5..(dry_start * f64::from(SR)).round() as usize].fill(0.);
                }
                TimedQuiet::AnotherJoin => {
                    synth.samples[SR as usize * 1325 / 1000..SR as usize * 1550 / 1000].fill(0.);
                }
                TimedQuiet::Nowhere => {}
            }
            if mixed {
                synth.samples[(SR as usize * 625 / 1000)..(SR as usize * 775 / 1000)].fill(0.);
            }
            Ok(synth)
        },
        |_, _, _, _, _| {
            let shift = checks > 0;
            checks += 1;
            Ok(crate::audio::qc::Check {
                passed: true,
                text_checked: true,
                timed: utterance
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        let start = if i == 0 {
                            0.
                        } else {
                            (i as f64 - 1.) * 0.35 + if shift { final_start } else { dry_start }
                                + if mixed && shift && i >= 2 { 0.16 } else { 0. }
                        };
                        // The no-op twins have two equally wide potential ASR gaps,
                        // [.200,.425) and [1.325,1.550). Only the marked first is relevant.
                        let last_gap = if !mixed && dry_start == 0.425 && i == 4 { 0.075 } else { 0. };
                        let start = start + last_gap + if shift { shift_final_by } else { 0. };
                        (w.clone(), start, start + 0.2)
                    })
                    .collect(),
                ..Default::default()
            })
        },
    );
    assert_eq!(checks, if !mixed && dry_start == final_start { 1 } else { 2 });
    if !expect_pass {
        assert!(outcome.unwrap_err().contains("failed_qc"));
        let p = s.load();
        let b = block(&p, "b17").unwrap();
        assert!(b.takes.is_empty() && b.active.is_none() && b.approved_take.is_none());
        assert_eq!(crate::app::revision(&s.pid), rev);
        return;
    }
    assert_eq!(outcome.unwrap()["first"], true);
    let p = s.load();
    let plan = ctx::frozen(&p, "b17", 1).unwrap();
    assert_eq!(plan.route, Route::TtsLine);
    let measurements:Vec<Value>=serde_json::from_str(&plan.provenance["line_timing"]).unwrap();
    for m in &measurements {
        assert_eq!(m["target_ms"],300);
        assert!(m["final_ms"].as_u64().unwrap().abs_diff(300)<=100);
    }
    if dry_start==0.425 {
        // The ASR gap is 225 ms; complete PCM windows cover only 220 ms.
        assert_eq!(measurements[0]["dry_ms"],220);
        assert_eq!(measurements[0]["final_ms"],220);
        assert_eq!(measurements[0]["inserted_ms"],0);
        assert!(measurements[0]["inserted_frames"].is_null());
    }
    assert!(block(&p, "b17").unwrap().active.is_none());
    alive.store(false, Ordering::Release);
    assert!(s.use_first(&d).is_err());
    assert!(block(&s.load(), "b17").unwrap().active.is_none());
}

#[test]
fn reviewed_line_qc_allows_only_the_fresh_inserted_boundary() {
    use crate::{app::recognition::Heard, audio::flags::Features, voices::ref_pick::Word};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    for case in [
        "exact",
        "clause_punctuation",
        "wide_envelope",
        "unrelated_wide_gap",
        "wrong",
        "oversized",
        "dry_long_pause",
        "stale",
        "changed_output",
        "changed_reading",
        "changed_cut",
        "out_of_bounds",
    ] {
        let (s, mut opts, _, sample_bytes, receipt, _) = line_fixture(Storage::Project);
        opts.binding.pauses = Some(vec![Pause {
            after: receipt.anchors[0].after,
            ms: if case == "out_of_bounds" {2001} else if matches!(case,"wide_envelope"|"unrelated_wide_gap"){1600}else{2000},
        }]);
        let alive = Arc::new(AtomicBool::new(true));
        let witness = alive.clone();
        let proof = LineProof {
            evidence: Arc::new(source_witness_fixture(receipt, &sample_bytes)),
            audio: Arc::new(move |_, _, sample| {
                if !witness.load(Ordering::Acquire) {
                    return Err(stale());
                }
                storage::check_wav(sample, &sample_bytes)?;
                Ok(sample.audio.clone())
            }),
        };
        let rev = crate::app::revision(&s.pid);
        let prepared = preview_line(&s.p, &s.pid, "b17", rev, opts, proof);
        if case == "out_of_bounds" {
            assert!(prepared.is_err());
            continue;
        }
        let d = prepared.unwrap();
        let mut req = request(&d);
        req.performance.route = Route::TtsLine;
        let spoken = TEXT
            .split_whitespace()
            .map(|s| s.trim_end_matches(',').to_owned())
            .collect::<Vec<_>>();
        let mut checks = 0;
        let answer = execute(
            &s.p,
            &s.pid,
            "b17",
            &d,
            &req,
            &d.plan.losses,
            |req| {
                let mut s = backend(req)?;
                if matches!(case,"wide_envelope"|"unrelated_wide_gap") {
                    // Two different audible witness tones flank a physically silent core;
                    // later inspect the exported WAV independently of ASR and of the production masks.
                    s.samples=(0..5*SR).map(|i|{
                        let freq=if i*100<27*SR{320.}else{710.};
                        0.2*(std::f32::consts::TAU*freq*i as f32/SR as f32).sin()
                    }).collect();
                    s.samples[(SR as usize*27/100)..(SR as usize*47/100)].fill(0.);
                } else {
                    s.samples=vec![0.2;3 * SR as usize];
                    if case=="dry_long_pause" {
                        for (i,v) in s.samples.iter_mut().enumerate(){*v=0.2*(i as f32*0.113).sin();}
                        s.samples[SR as usize..(SR as usize*235/100)].fill(0.);
                    }
                    s.samples[SR as usize/5..SR as usize/3].fill(0.);
                }
                Ok(s)
            },
            |_, _, take, path, reviewed| {
                checks += 1;
                assert_eq!(checks == 2, reviewed.is_some());
                let wide=matches!(case,"wide_envelope"|"unrelated_wide_gap");
                let mut delta=(take.duration-if wide{5.}else{3.}).max(0.);
                if wide && reviewed.is_some(){assert!((delta-1.4).abs()<1e-9);}
                if case == "oversized" && reviewed.is_some() {
                    delta += 0.4;
                }
                let boundary = if case == "wrong" && reviewed.is_some() {
                    1
                } else {
                    0
                };
                let mut words: Vec<_> = spoken
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        let original_start = match (case, i) {
                            // A real second 1.35 s quiet run ends at 2.35. These words
                            // are actually spoken / timed after it, not in that silence.
                            ("dry_long_pause", 3) => 2.35,
                            ("dry_long_pause", 4) => 2.63,
                            (_, 0) => 0.,
                            _ => (i as f64 - 1.) * 0.35 + if wide { 0.6 } else { 1./3. },
                        };
                        let start = original_start + if i > boundary { delta } else { 0. }
                            + if case == "unrelated_wide_gap" && reviewed.is_some() && i >= 3 { 1.6 } else { 0. };
                        let length = match (case, i) {
                            ("dry_long_pause", 3) => 0.22,
                            ("dry_long_pause", 4) => 0.36,
                            _ => 0.2,
                        };
                        Word { word: w.clone(), start, end: start + length }
                    })
                    .collect();
                if case == "clause_punctuation" {
                    let start = words[0].end;
                    words.insert(1, Word { word: ",".into(), start, end: start + 0.02 });
                }
                if wide {
                    // A real comma in TEXT after the third word; preserve this row
                    // for the line witness only, never as an additional spoken word on export.
                    let a=words[2].end;
                    words.insert(3,Word{word:",".into(),start:a,end:a+0.02});
                }
                let features = if case=="dry_long_pause" {
                    let observed=tempfile::tempdir().unwrap();
                    let wav=observed.path().join("verified-input.wav");
                    crate::audio::media::extract_audio(path,&wav,SR,1)?;
                    let (encoded,hz)=crate::audio::wavio::read_mono_f32(&wav)?;
                    let got=crate::audio::flags::measure(&encoded,hz,false,false);
                    assert!(got.max_pause_s>=1.2); // a genuinely long, independent second silence
                    got
                } else {Features {
                    speech_end_s: words.last().unwrap().end,
                    max_pause_s: if reviewed.is_some() {if wide{1.6}else{2.}} else {0.15},
                    ..Default::default()
                }};
                let mut flags = crate::audio::flags::flags(
                    &features,
                    &["long_pause".into()],
                    &take.spoken,
                    Default::default(),
                    Default::default(),
                );
                assert_eq!(flags.iter().any(|s| s == "long_pause"), reviewed.is_some() || case=="dry_long_pause");
                flags.push("quiet".into());
                let heard = || Heard {
                    text: TEXT.into(),
                    words: words.clone(),
                };
                let legacy = qc_shared::heard_check(
                    take,
                    &take.spoken,
                    &take.text,
                    "ru",
                    "ru",
                    "strict",
                    heard(),
                    Some(&features),
                )?;
                // The shared legacy path still sees the long gap and does not
                // treat the aggregate inserted-silence record as authority.
                assert_eq!(legacy.issues.iter().any(|s| s == "gap"), reviewed.is_some());
                let mut swapped = take.clone();
                if reviewed.is_some() {
                    match case {
                        "stale" => {
                            alive.store(false, Ordering::Release);
                        }
                        "changed_output" => {
                            fs::write(path, b"changed").map_err(|e| e.to_string())?;
                        }
                        "changed_reading" => swapped.spoken.push('x'),
                        "changed_cut" => swapped.cut = Some([0., 3.]),
                        _ => {}
                    }
                }
                let original_rows:Vec<_>=words.iter().map(|w|(w.word.clone(),w.start,w.end)).collect();
                let mut q = qc_shared::heard_check_with_reviewed_gaps(
                    take,
                    &take.spoken,
                    &take.text,
                    "ru",
                    "ru",
                    "strict",
                    {
                        let mut heard = heard();
                        line::lexical_pause_timings(&mut heard.words);
                        heard
                    },
                    Some(&features),
                    |words| {
                        reviewed.map_or_else(
                            || Ok(Vec::new()),
                            |r| r.gap_allowances(&swapped, path, words, &original_rows, &mut flags),
                        )
                    },
                )?;
                if reviewed.is_some() {
                    assert_eq!(
                        q.issues.iter().any(|s| s == "gap"),
                        matches!(case,"wrong"|"oversized"|"unrelated_wide_gap")
                    );
                    assert_eq!(
                        flags.iter().any(|s| s == "long_pause"),
                        matches!(case,"wrong"|"oversized"|"dry_long_pause"|"unrelated_wide_gap")
                    );
                }
                q.timed=original_rows;
                assert!(flags.iter().any(|s| s == "quiet"));
                let suspects = qc_shared::sound_check(&mut q, &take.spoken, &features, flags);
                let second=(case=="dry_long_pause" && reviewed.is_none()).then_some(TEXT);
                qc_shared::acting_suspects(&mut q,&take.spoken,"ru",suspects,second)?;
                if second.is_some(){assert!(q.notes.iter().any(|n|n=="long_pause"));}
                Ok(q)
            },
        );
        assert_eq!(checks, if case=="clause_punctuation"{1}else{2}, "{case}");
        let p = s.load();
        let b = block(&p, "b17").unwrap();
        assert!(b.active.is_none() && b.approved_take.is_none());
        if matches!(case,"exact"|"wide_envelope") {
            assert!(answer.is_ok(), "{answer:?}");
            assert_eq!(b.takes.len(), 1);
            assert!(b.takes[0].qc.as_ref().unwrap().ok());
            if case=="wide_envelope" {
                let proof=ctx::frozen(&p,"b17",b.takes[0].n).unwrap();
                assert_eq!(proof.provenance["line_pause_measurement"],"native_flac_neighbor_core_v2");
                let timing:Vec<Value>=serde_json::from_str(&proof.provenance["line_timing"]).unwrap();
                assert_eq!((timing[0]["dry_ms"].as_u64(),timing[0]["inserted_ms"].as_u64(),timing[0]["final_ms"].as_u64()),(Some(200),Some(1400),Some(1600)));
                let q=b.takes[0].qc.as_ref().unwrap();
                assert_eq!(q.timed.len(),5);
                assert_eq!(q.timed.iter().map(|(w,_,_)|w.as_str()).collect::<Vec<_>>(),["Я","же","сказал","что","вернусь"]);
                assert!((q.timed[1].1-2.0).abs()<1e-9);
                // The real retained project now has a single inactive candidate. Explicitly
                // accept only in this isolated synthetic fixture and exercise the normal book export.
                s.use_first(&d).unwrap();
                let opts=ExportOpts{format:"wav".into(),chapter:None,per_block:false,part_minutes:None,
                    per_chapter:false,stems:false,allow_duration:false,allow_unvoiced:false,
                    quality:crate::audio::media::Quality{rate:Some(SR),..Default::default()}};
                let files=export(&s.p,&s.pid,&opts,&|_|{}).unwrap();
                let dir=s.p.workspace.join(&s.pid).join("exports");
                let timing:Value=serde_json::from_slice(&fs::read(dir.join(files["timings"].as_str().unwrap())).unwrap()).unwrap();
                let row=&timing["blocks"][0];
                assert_eq!(row["text"],TEXT);
                let shown=row["words"].as_array().unwrap();
                assert_eq!(shown.len(),TEXT.split_whitespace().count()); // read-along's exact, not weighted fallback
                assert_eq!(shown[1]["word"],"же");
                let offset=shown[0]["start"].as_f64().unwrap();
                assert!((shown[1]["start"].as_f64().unwrap()-offset-2.).abs()<0.005);
                // Observe exported PCM too, rather than trusting the plan, encoder or word clock.
                let (pcm,hz)=crate::audio::wavio::read_mono_f32(&dir.join(files["file"].as_str().unwrap())).unwrap();
                assert_eq!(hz,SR);
                let base=(offset*f64::from(hz)).round() as usize;
                let frame=|ms:usize|base+ms*hz as usize/1000;
                let rms=|v:&[f32]|(v.iter().map(|&v|f64::from(v).powi(2)).sum::<f64>()/v.len() as f64).sqrt();
                let hz_at=|a:usize,z:usize|{
                    pcm[frame(a)..frame(z)].windows(2).filter(|w|w[0]<=0. && w[1]>0.).count() as f64 *1000./(z-a) as f64
                };
                let flank=rms(&pcm[frame(100)..frame(200)]).min(rms(&pcm[frame(1930)..frame(2030)]));
                assert!(flank>1e-3);
                assert!((hz_at(80,200)-320.).abs()<12. && (hz_at(1920,2040)-710.).abs()<12.);
                // The exact 160 consecutive quiet 10-ms windows are bounded by
                // the original two tones. No claim of bit-identity after export gain.
                for ms in (270..1870).step_by(10){assert!(rms(&pcm[frame(ms)..frame(ms+10)])<flank*0.02,"{ms}");}
                for ms in [260,1870]{assert!(rms(&pcm[frame(ms)..frame(ms+10)])>flank*0.3,"flank {ms}");}
                let srt=fs::read_to_string(dir.join(files["subtitles"].as_str().unwrap())).unwrap();
                assert!(srt.contains(TEXT));
                let lrc=files["subtitle_files"].as_array().unwrap().iter().find_map(|p|p.as_str().filter(|v|v.ends_with(".lrc"))).unwrap();
                assert_eq!(fs::read_to_string(dir.join(lrc)).unwrap().matches('<').count(),shown.len());
                let html=fs::read_to_string(dir.join(files["player"].as_str().unwrap())).unwrap();
                assert!(html.contains(TEXT) && !html.contains(r#""word":",""#));
            }
        } else {
            assert!(answer.is_err(), "{case}");
            assert!(b.takes.is_empty());
            assert_eq!(crate::app::revision(&s.pid), rev);
        }
    }
}

fn history_setup() -> (Setup, u32, String, u64) {
    let s = setup("qwen3-tts");
    let initial = s.preview();
    s.run(&initial, backend).unwrap();
    s.use_first(&initial).unwrap();
    let candidate = s.preview();
    s.run(&candidate, backend).unwrap();
    let n = candidate.number;
    let id = candidate.plan.id.clone();
    let rev = crate::app::revision(&s.pid);
    drop(candidate);
    (s, n, id, rev)
}

pub(in crate::speech) fn history_router_fixture(
) -> (tempfile::TempDir, crate::AppState, String, u32, String, u64) {
    let (s, n, id, rev) = history_setup();
    let mut st = crate::AppState::new(&s.p.repo_root);
    st.workspace = s.p.workspace;
    st.voices_dir = s.p.voices_dir;
    st.models_root = s.p.models_root;
    (s._dir, st, s.pid, n, id, rev)
}

#[test]
fn history_explicit_reattest_is_read_only_cannot_render_and_needs_fresh_neighbors() {
    let (s, n, id, rev) = history_setup();
    let lease: std::sync::Arc<std::sync::atomic::AtomicBool> = Default::default();
    let state = s.load();
    assert!(attestation::reopen(&s.p, &s.pid, "b17", rev, &id, n, lease.clone(), false).is_err());
    let d = attestation::reopen(&s.p, &s.pid, "b17", rev, &id, n, lease.clone(), true).unwrap();
    assert!(s.run(&d, |_| panic!("restore cannot render")).is_err());
    assert_eq!(state, s.load());
    assert_eq!(rev, crate::app::revision(&s.pid));
    let mut req = first(&d);
    req.selection = Selection::Approve;
    req.approved_take = Some(1);
    req.comparison = Some("fresh".into());
    req.fingerprint = Some("fingerprint".into());
    assert!(accept(&s.p, &s.pid, "b17", &d, &req, |_, _, _, _| Err(stale())).is_err());
    accept(&s.p, &s.pid, "b17", &d, &req, |_, b, t, _| {
        assert_eq!(b.active, Some(1));
        assert_eq!(t.n, n);
        Ok(())
    })
    .unwrap();
    assert_eq!(block(&s.load(), "b17").unwrap().approved_take, Some(n));
    assert!(attestation::reopen(&s.p, &s.pid, "b17", rev, &id, n, lease, true).is_err());
}

#[test]
fn history_refuses_missing_authority_altered_candidate_source_context_or_reference() {
    for change in [
        "candidate",
        "voice",
        "active_wav",
        "trim",
        "reading",
        "witness",
        "wrong_block",
        "new_revision",
        "lease",
    ] {
        let (s, n, id, rev) = history_setup();
        let lease: std::sync::Arc<std::sync::atomic::AtomicBool> = Default::default();
        let bid = if change == "wrong_block" {
            "other"
        } else {
            "b17"
        };
        let p = s.load();
        let b = block(&p, "b17").unwrap();
        match change {
            "candidate" => fs::write(
                takes_dir(&s.p, &s.pid).join(&b.takes.last().unwrap().file),
                b"changed",
            )
            .unwrap(),
            "active_wav" => {
                fs::write(takes_dir(&s.p, &s.pid).join(&b.takes[0].file), b"changed").unwrap()
            }
            "voice" => crate::audio::wavio::write_mono_f32(
                &s.p.voices_dir.join(format!("{VOICE}.wav")),
                &wave(0.5),
                SR,
            )
            .unwrap(),
            "trim" | "reading" | "new_revision" => {
                // Even a concurrent write retaining the expected revision cannot fool the snapshot guard.
                let mut proj = p.clone();
                match change {
                    "trim" => proj.block_mut("b17").unwrap().takes[0].cut = Some([0.1, 1.]),
                    "reading" => proj
                        .reading_revisions
                        .insert("b17@1".into(), "Wrong reading".into())
                        .map(|_| ())
                        .unwrap(),
                    _ => proj.name = "Edited".into(),
                };
                if change == "new_revision" {
                    storage::save(&s.p.workspace, &s.pid, &proj).unwrap();
                } else {
                    fs::write(
                        s.p.workspace.join(&s.pid).join("project.json"),
                        serde_json::to_vec(&proj).unwrap(),
                    )
                    .unwrap();
                }
            }
            "witness" => fs::remove_file(
                s.p.workspace
                    .join(&s.pid)
                    .join(".acting-local")
                    .join(format!("witness-{id}.json")),
            )
            .unwrap(),
            "lease" => lease.store(true, std::sync::atomic::Ordering::Release),
            _ => {}
        }
        assert!(
            attestation::reopen(&s.p, &s.pid, bid, rev, &id, n, lease, true).is_err(),
            "{change}"
        );
        let raw: SpeechProject = serde_json::from_slice(
            &fs::read(s.p.workspace.join(&s.pid).join("project.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(block(&raw, "b17").unwrap().active, Some(1));
    }
}

#[test]
fn history_neutral_arm_never_restores_a_ticket() {
    let s = setup("higgs");
    let d = paired(&s, Some("emotion:anger"));
    let reply = s.run(&d, backend).unwrap();
    let rev = crate::app::revision(&s.pid);
    let n = reply["neutral_take"].as_u64().unwrap() as u32;
    let id = reply["neutral_plan_id"].as_str().unwrap();
    assert!(
        attestation::reopen(&s.p, &s.pid, "b17", rev, id, n, Default::default(), true).is_err()
    );
    assert!(attestation::reopen(
        &s.p,
        &s.pid,
        "b17",
        rev,
        &d.plan.id,
        d.number,
        Default::default(),
        true
    )
    .is_err());
    s.use_first(&d).unwrap();
    let d = paired(&s, Some("emotion:anger"));
    let next = s.run(&d, backend).unwrap();
    let rev = crate::app::revision(&s.pid);
    let neutral = next["neutral_take"].as_u64().unwrap() as u32;
    let neutral_id = next["neutral_plan_id"].as_str().unwrap();
    assert!(attestation::reopen(
        &s.p,
        &s.pid,
        "b17",
        rev,
        neutral_id,
        neutral,
        Default::default(),
        true
    )
    .is_err());
    let restored = attestation::reopen(
        &s.p,
        &s.pid,
        "b17",
        rev,
        &d.plan.id,
        d.number,
        Default::default(),
        true,
    )
    .unwrap();
    assert_eq!(restored.neutral.as_ref().unwrap().number, neutral);
}
#[test]
fn history_archive_does_not_carry_local_authority_to_import() {
    let (s, n, id, rev) = history_setup();
    let private =
        s.p.workspace
            .join(&s.pid)
            .join(".acting-local")
            .join(format!("witness-{id}.json"));
    assert!(private.is_file());
    let (name, _) = crate::speech::package::pack(&s.p, &s.pid, true).unwrap();
    let portable = fs::read(s.p.workspace.join(&s.pid).join("exports").join(name)).unwrap();
    let archive = zip::ZipArchive::new(std::io::Cursor::new(&portable)).unwrap();
    assert!(archive.file_names().all(|x| {
        let x = x.unwrap();
        !x.contains("witness") && !x.contains("acting-local")
    }));
    let (copy, _) = crate::speech::package::unpack(&s.p, &portable).unwrap();
    let new_rev = storage::load_with_revision(&s.p.workspace, &copy)
        .unwrap()
        .1;
    assert!(attestation::reopen(
        &s.p,
        &copy,
        "b17",
        new_rev,
        &id,
        n,
        Default::default(),
        true
    )
    .is_err());
    assert!(
        attestation::reopen(&s.p, &s.pid, "b17", rev, &id, n, Default::default(), true).is_ok()
    );
}

fn session_fixture() -> (
    Setup,
    Prepared,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    session_fixture_with_similarity(false)
}

fn session_fixture_with_similarity(similarity: bool) -> (
    Setup,
    Prepared,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let (s, o, sample, bytes, receipt, _) = line_fixture_with_similarity(Storage::Session, similarity);
    let alive = Arc::new(AtomicBool::new(true));
    let a = alive.clone();
    let proof = SessionLineProof {
        evidence: Arc::new(source_witness_fixture(receipt, &bytes)),
        sample,
        audio: Arc::new(move |_, _, sample| {
            if !a.load(Ordering::Acquire) {
                return Err(stale());
            }
            storage::check_wav(sample, &bytes)?;
            Ok(sample.audio.clone())
        }),
    };
    let mut d =
        preview_session_line(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), o, proof).unwrap();
    d.lease = Some(Default::default());
    (s, d, alive)
}

pub(in crate::speech) fn similarity_fixture(
    preset: bool,
    private: bool,
    enabled: bool,
) -> (tempfile::TempDir, crate::AppState, String, Prepared, Candidate) {
    let (s, d) = if private {
        let (s, d, _) = session_fixture_with_similarity(enabled);
        (s, d)
    } else {
        let s = setup("qwen3-tts");
        let mut project = s.load();
        project.settings.qc.similarity = enabled;
        if preset {
            project.settings.voice = Some(crate::engines::get("qwen3-tts").unwrap().presets[0].id.into());
        }
        storage::save(&s.p.workspace, &s.pid, &project).unwrap();
        let d = s.preview();
        (s, d)
    };
    let mut req = request(&d);
    req.performance.route = d.plan.route;
    let mut st = crate::AppState::new(&s.p.repo_root);
    st.workspace = s.p.workspace;
    st.voices_dir = s.p.voices_dir;
    st.models_root = s.p.models_root;
    (s._dir, st, s.pid, d, req)
}

fn session_job(
    s: &Setup,
    d: &Prepared,
    mut synth: impl FnMut(&tts_host::Request) -> Result<tts_host::Synth, String>,
    mut after: impl FnMut(usize),
) -> Result<SessionAudition, String> {
    let mut req = request(d);
    req.performance.route = Route::TtsLine;
    let utterance = TEXT
        .split_whitespace()
        .map(|w| w.trim_end_matches(',').to_owned())
        .collect::<Vec<_>>();
    let mut checks = 0;
    execute_session(
        &s.p,
        &s.pid,
        "b17",
        d,
        &req,
        &d.plan.losses,
        &mut synth,
        |_, _, _, _, _| {
            after(checks);
            let shift = checks > 0;
            checks += 1;
            Ok(crate::audio::qc::Check {
                passed: true,
                text_checked: true,
                timed: utterance
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        let start = if i == 0 {
                            0.
                        } else {
                            (i as f64 - 1.) * 0.35 + if shift { 0.5 } else { 1. / 3. }
                        };
                        (w.clone(), start, start + 0.2)
                    })
                    .collect(),
                ..Default::default()
            })
        },
    )
}

fn session_synth(req: &tts_host::Request) -> Result<tts_host::Synth, String> {
    assert_eq!(req.ref_text, Some("Original words"));
    let mut s = backend(req)?;
    s.samples = vec![0.2; 3 * SR as usize];
    s.samples[SR as usize / 5..SR as usize / 3].fill(0.);
    Ok(s)
}

fn project_files(s: &Setup) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn read(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            if path.is_dir() {
                read(root, &path, out)
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().into(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let dir = s.p.workspace.join(&s.pid);
    let mut out = Default::default();
    read(&dir, &dir, &mut out);
    out
}

#[test]
fn private_line_auditions_only_in_memory_without_project_or_k7_artifacts() {
    use std::sync::atomic::Ordering;
    let (s, d, capture) = session_fixture();
    let before = project_files(&s);
    let rev = crate::app::revision(&s.pid);
    let req = request(&d);
    assert!(candidate(&s.p, &s.pid, "b17", &d, &req, &d.plan.losses).is_err());
    assert!(s.use_first(&d).is_err());
    let mut renders = 0;
    let out = session_job(
        &s,
        &d,
        |r| {
            renders += 1;
            session_synth(r)
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(renders, 1);
    assert!(out.bytes.starts_with(b"fLaC") && out.duration > 3.);
    assert_eq!(project_files(&s), before);
    assert_eq!(crate::app::revision(&s.pid), rev);
    assert!(s.load().performance.unwrap().samples.is_none());
    assert!(block(&s.load(), "b17").unwrap().takes.is_empty());
    assert!(d.verify_session_audition(&s.p, &s.pid, "b17").is_ok());
    capture.store(false, Ordering::Release);
    assert!(d.verify_session_audition(&s.p, &s.pid, "b17").is_err());
}

#[test]
fn private_line_revocation_before_or_after_synthesis_yields_no_result_or_file() {
    use std::sync::atomic::Ordering;
    for reason in [
        "missing_lease",
        "close_before",
        "capture_during",
        "close_final",
        "edit_during",
    ] {
        let (s, mut d, capture) = session_fixture();
        let before = project_files(&s);
        if reason == "missing_lease" {
            d.lease = None
        }
        if reason == "close_before" {
            d.lease.as_ref().unwrap().store(true, Ordering::Release)
        }
        let mut n = 0;
        let outcome = session_job(
            &s,
            &d,
            |r| {
                n += 1;
                if reason == "capture_during" {
                    capture.store(false, Ordering::Release)
                }
                if reason == "edit_during" {
                    storage::edit(&s.p.workspace, &s.pid, |p| {
                        p.name = "edited elsewhere".into()
                    })
                    .unwrap()
                }
                session_synth(r)
            },
            |check| {
                if reason == "close_final" && check == 1 {
                    d.lease.as_ref().unwrap().store(true, Ordering::Release)
                }
            },
        );
        assert!(outcome.is_err(), "{reason}");
        let wanted = if matches!(reason, "missing_lease" | "close_before") {
            0
        } else {
            1
        };
        assert_eq!(n, wanted, "{reason}");
        if reason != "edit_during" {
            assert_eq!(project_files(&s), before)
        }
        assert!(block(&s.load(), "b17").unwrap().takes.is_empty());
    }
}

#[test]
fn private_line_ticket_is_one_shot_including_host_failure() {
    let (s, d, _) = session_fixture();
    assert!(session_job(&s, &d, |_| Err("synthetic fault".into()), |_| {}).is_err());
    assert!(session_job(&s, &d, |_| panic!("must never retry"), |_| {}).is_err());
}

#[test]
fn approved_acting_history_survives_neighbours_export_and_archive() {
    check_acting_history_export_archive(3);
}

#[test]
#[ignore = "long chapter acceptance check; uses local ffmpeg"]
fn approved_acting_history_survives_ten_minute_chapter_and_archive() {
    assert!(check_acting_history_export_archive(201) >= 600);
}

fn check_acting_history_export_archive(sentinel_seconds: u32) -> u32 {
    use crate::speech::{director_review, package};
    let (s, _, mut private, private_bytes, _, _) = line_fixture(Storage::Session);
    private.storage = Storage::Project;
    private.transcript.as_mut().unwrap().text =
        r"PRIVATE_DEMO_FIXTURE C:\PRIVATE_DEMO_FIXTURE\demo.wav".into();
    let tone = |hz: f32, secs: u32| {
        (0..secs * SR)
            .map(|i| {
                let phase = (i % SR) as f32 * hz * std::f32::consts::TAU / SR as f32;
                phase.sin() * 0.10
            })
            .collect::<Vec<_>>()
    };
    let mut p = s.load();
    p.settings.loudness = "off".into();
    p.settings.breaths = false;
    p.settings.room_tone = false;
    p.settings.pause_same_ms = 0;
    p.settings.pause_switch_ms = 0;
    p.block_mut("b17").unwrap().pause_ms = Some(0);
    p.settings.tidy_pauses = false;
    p.settings.level_pieces = false;
    p.dictionary = vec![crate::text::pron_dict::Entry {
        id: "roundtrip-dict".into(),
        find: "synthetic".into(),
        say: "artificial".into(),
        ..Default::default()
    }];
    p.performance.as_mut().unwrap().samples = Some(vec![private.clone()]);
    let takes = takes_dir(&s.p, &s.pid);
    fs::create_dir_all(&takes).unwrap();
    for (pos, id, speaker, hz) in [
        (0, "left", "A", 318.),
        (2, "right", "B", 522.),
        (3, "last", "A", 618.),
    ] {
        let file = format!("{id}.wav");
        let samples = tone(hz, sentinel_seconds);
        crate::audio::wavio::write_mono_f32(&takes.join(&file), &samples, SR).unwrap();
        let b = Block {
            id: id.into(),
            text: format!("Synthetic {id}."),
            speaker: speaker.into(),
            active: Some(1),
            approved_take: Some(1),
            review: "approved".into(),
            takes: vec![Take {
                n: 1,
                file,
                duration: f64::from(sentinel_seconds),
                key: format!("fixture-{id}"),
                source: "synth".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        p.chapters[0].blocks.insert(pos, b);
    }
    storage::save_samples(&s.p.workspace, &s.pid, &p, &[(&private, &private_bytes)]).unwrap();
    let first_ticket = s.preview();
    s.run(&first_ticket, backend).unwrap();
    s.use_first(&first_ticket).unwrap();
    let candidate = s.preview();
    s.run(&candidate, |req| {
        let mut synth = backend(req)?;
        synth.samples = tone(704., 2);
        Ok(synth)
    })
    .unwrap();
    let n = candidate.number;
    let id = candidate.plan.id.clone();
    drop(candidate);
    let rev = crate::app::revision(&s.pid);
    let before = s.load();
    let old = block(&before, "b17").unwrap().clone();
    assert_eq!(old.approved_take, None);
    let selected = old.takes.iter().find(|t| t.n == n).unwrap();
    let expected = source::hash(&takes.join(&selected.file)).unwrap();
    let d =
        attestation::reopen(&s.p, &s.pid, "b17", rev, &id, n, Default::default(), true).unwrap();
    let proof = director_review::acting_neighbors(&s.p, &s.pid, "b17", n).unwrap();
    assert_eq!(proof["mode"], "neighbors");
    assert_eq!(proof["can_accept"], true);
    assert_eq!(proof["identical_audio"], false);
    assert_eq!(proof["reference_take"], 1);
    let previews = proof["sides"].as_array().unwrap();
    assert_eq!(previews.len(), 2);
    for side in previews {
        let token = side["audio_url"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        assert!(token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()));
        let wav =
            s.p.workspace
                .join(&s.pid)
                .join("director-review")
                .join(format!("{token}.wav"));
        let (x, rate) = crate::audio::wavio::read_mono_f32(&wav).unwrap();
        assert_eq!(rate, SR);
        // Two seconds from each neighbour plus the whole two-second take,
        // with no configured inter-block gap.
        assert_eq!(x.len(), 6 * SR as usize);
        assert_eq!(side["anchor"], 2.);
        assert_eq!(side["duration"], 2.);
        assert_eq!(side["playback_duration"], 6.);
    }
    let mut req = first(&d);
    req.expected_revision = rev;
    req.selection = Selection::Approve;
    req.approved_take = Some(1);
    req.mode = Some(ComparisonMode::Neighbors);
    req.comparison = proof["comparison"].as_str().map(str::to_owned);
    req.fingerprint = proof["fingerprint"].as_str().map(str::to_owned);
    let verify = |p: &SpeechProject, b: &Block, t: &Take, r: &Accept| {
        director_review::verify_performance_pair(&s.p, &s.pid, p, b, t, r)
    };
    let mut forged = req.clone();
    forged.fingerprint = Some("different".into());
    assert!(accept(&s.p, &s.pid, "b17", &d, &forged, verify).is_err());
    assert_eq!(s.load(), before);
    accept(&s.p, &s.pid, "b17", &d, &req, verify).unwrap();
    let accepted = s.load();
    assert_eq!(block(&accepted, "b17").unwrap().approved_take, Some(n));
    assert_eq!(block(&accepted, "b17").unwrap().active, Some(n));
    for id in ["left", "right", "last"] {
        assert_eq!(block(&accepted, id).unwrap(), block(&before, id).unwrap());
    }
    let verify_export = |paths: &SpeechPaths, pid: &str, chapter: String| {
        let opts = ExportOpts {
            format: "wav".into(),
            chapter: Some(chapter),
            per_block: false,
            part_minutes: None,
            per_chapter: false,
            stems: false,
            allow_duration: false,
            allow_unvoiced: false,
            quality: crate::audio::media::Quality {
                rate: Some(SR),
                ..Default::default()
            },
        };
        let out = export(paths, pid, &opts, &|_| {}).unwrap();
        assert_eq!(out["skipped"], 0);
        let e = paths.workspace.join(pid).join("exports");
        let timing: Value =
            serde_json::from_slice(&fs::read(e.join(out["timings"].as_str().unwrap())).unwrap())
                .unwrap();
        let rows = timing["blocks"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        let (audio, rate) =
            crate::audio::wavio::read_mono_f32(&e.join(out["file"].as_str().unwrap())).unwrap();
        let expected_seconds = 3 * sentinel_seconds + 2;
        assert_eq!(rate, SR);
        assert_eq!(audio.len(), (expected_seconds * SR) as usize);
        assert!(audio.iter().all(|v| v.is_finite()));
        let speakers = ["A", "A", "B", "A"];
        for (i, (row, hz)) in rows.iter().zip([318_f64, 704., 522., 618.]).enumerate() {
            assert_eq!(row["speaker"], speakers[i]);
            let (a, z) = (row["start"].as_f64().unwrap(), row["end"].as_f64().unwrap());
            if i > 0 {
                assert!(a >= rows[i - 1]["end"].as_f64().unwrap() - 0.02);
            }
            let from = ((a + z) * 0.5 * SR as f64) as usize;
            let window = &audio[from..from + SR as usize / 5];
            let upward = window
                .windows(2)
                .filter(|w| w[0] <= 0. && w[1] > 0.)
                .count();
            assert!(
                (upward as f64 * 5. - hz).abs() < 12.,
                "marker mismatch at {i}: {upward}"
            );
        }
        (timing["blocks"].clone(), expected_seconds)
    };
    let timing = verify_export(&s.p, &s.pid, accepted.chapters[0].id.clone());
    let (filename, _) = package::pack(&s.p, &s.pid, true).unwrap();
    let bytes = fs::read(s.p.workspace.join(&s.pid).join("exports").join(filename)).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(zip.file_names().all(|raw| {
        let n = raw.unwrap();
        !n.starts_with("performance/")
            && !n.contains("witness")
            && !n.contains("director-review")
            && !n.contains(':')
    }));
    let mut project_json = String::new();
    use std::io::Read;
    zip.by_name("project.json")
        .unwrap()
        .read_to_string(&mut project_json)
        .unwrap();
    assert!(
        !project_json.contains("PRIVATE_DEMO_FIXTURE") && !project_json.contains("Original words")
    );
    let dst = tempfile::tempdir().unwrap();
    let imported_paths = SpeechPaths {
        repo_root: dst.path().into(),
        workspace: dst.path().join("workspace"),
        voices_dir: dst.path().join("voices"),
        models_root: dst.path().join("models"),
    };
    let (pid, _) = package::unpack(&imported_paths, &bytes).unwrap();
    let loaded = storage::load(&imported_paths.workspace, &pid).unwrap();
    let selected = block(&loaded, "b17").unwrap();
    assert_eq!(selected.approved_take, Some(n));
    assert_eq!(selected.active, Some(n));
    assert_eq!(
        source::hash(
            &takes_dir(&imported_paths, &pid)
                .join(&selected.takes.iter().find(|t| t.n == n).unwrap().file)
        )
        .unwrap(),
        expected
    );
    assert_eq!(loaded.dictionary, accepted.dictionary);
    assert_eq!(
        loaded
            .performance
            .as_ref()
            .unwrap()
            .samples
            .as_ref()
            .unwrap()[0]
            .availability,
        Availability::Detached
    );
    assert!(!imported_paths
        .workspace
        .join(&pid)
        .join(".acting-local")
        .exists());
    assert_eq!(
        verify_export(&imported_paths, &pid, loaded.chapters[0].id.clone()),
        timing
    );
    assert_eq!(s.load(), accepted);
    timing.1
}

#[test]
fn editor_source_index_matches_single_block_hints() {
    for engine in ["higgs", "drama3"] {
        let (s, p) = linked(engine);
        let hints = SourceHints::new(&s.p, &p);
        for b in p.blocks() {
            assert_eq!(hints.hint(b), source_hint(&s.p, &p, b), "{}", b.id);
        }
    }

    let (s, mut p) = linked("higgs");
    p.performance = None;
    p.settings.continuation = true;
    p.settings.one_voice = false;
    let left = &mut p.chapters[0].blocks[0];
    left.takes[0].duration = crate::engines::qwen_tts::STRESS_REF_SECS + 0.6;
    left.takes[0].source.clear();
    let right = &mut p.chapters[0].blocks[1];
    right.match_previous = false;
    right.own_ref = None;
    let mut stress = right.clone();
    stress.id = "stress".into();
    stress.engine = Some(crate::engines::qwen_tts::ENGINE_STRESS.into());
    p.chapters[0].blocks.push(stress);
    fs::create_dir_all(&s.p.models_root).unwrap();
    fs::write(s.p.models_root.join("active.json"), br#"{"higgs_ref_secs":"60"}"#).unwrap();
    let hints = SourceHints::new(&s.p, &p);
    for b in p.blocks() {
        assert_eq!(hints.hint(b), source_hint(&s.p, &p, b), "{}", b.id);
    }
    assert_eq!(hints.hint(block(&p, "right").unwrap()).0, Source::Continuation);
    assert_eq!(hints.hint(block(&p, "stress").unwrap()).0, Source::Library);

    // One coherent setting per response, no cache surviving into the next request.
    fs::write(s.p.models_root.join("active.json"), br#"{"higgs_ref_secs":"3"}"#).unwrap();
    let right = block(&p, "right").unwrap();
    assert_eq!(hints.hint(right).0, Source::Continuation);
    assert_eq!(SourceHints::new(&s.p, &p).hint(right).0, Source::Library);
}

#[test]
#[ignore = "synthetic timing receipt; run explicitly"]
fn editor_source_index_large_book() {
    use std::{hint::black_box, time::Instant};
    let (s, mut p) = linked("higgs");
    p.performance = None;
    p.settings.continuation = true;
    let mut template = p.chapters[0].blocks[0].clone();
    template.takes[0].source.clear();
    p.chapters[0].blocks = (0..6000)
        .map(|i| Block { id: format!("book-{i}"), ..template.clone() })
        .collect();
    fs::create_dir_all(&s.p.models_root).unwrap();
    fs::write(s.p.models_root.join("active.json"), br#"{"higgs_ref_secs":"15"}"#).unwrap();
    let start = Instant::now();
    let old: Vec<_> = p.blocks().map(|b| source_hint(&s.p, &p, b)).collect();
    let unindexed = start.elapsed();
    let start = Instant::now();
    let index = SourceHints::new(&s.p, &p);
    let new: Vec<_> = p.blocks().map(|b| index.hint(b)).collect();
    let indexed = start.elapsed();
    assert_eq!(black_box(new), old);
    assert!(old.iter().any(|(s, _)| *s == Source::Continuation));
    eprintln!("{} rows: baseline {unindexed:?}; indexed {indexed:?}", old.len());
}

#[test]
fn managed_anchor_stops_ordinary_same_clone_continuation_without_looking_behind_it() {
    let (s, mut p) = linked("higgs");
    let mut older = p.chapters[0].blocks[0].clone();
    older.id = "older".into();
    older.speaker = "Narrator".into();
    older.takes[0].source.clear();
    p.chapters[0].blocks.insert(0, older);
    p.performance.as_mut().unwrap().bindings.as_mut().unwrap().last_mut().unwrap().mode = Mode::Off;
    p.block_mut("right").unwrap().speaker = "Narrator".into();
    let check = |p: &SpeechProject, expected| {
        let b = block(p, "right").unwrap();
        assert_eq!(sp::continuation_source(p, b).map(|(left, _)| left.id.as_str()), expected);
        assert_eq!(sp::continuation_index(p).get("right").map(|(left, _)| left.id.as_str()), expected);
        assert_eq!(SourceHints::new(&s.p, p).hint(b), source_hint(&s.p, p, b));
    };
    check(&p, None);

    let mut unbound = p.clone();
    unbound.performance = None;
    check(&unbound, None); // The historical take remains acting after removing its binding.
    unbound.block_mut("b17").unwrap().takes[0].source.clear();
    check(&unbound, Some("b17"));
    unbound.block_mut("b17").unwrap().active = None;
    check(&unbound, Some("older"));

    p.block_mut("b17").unwrap().active = None;
    check(&p, None); // A managed but not yet voiced block is still a boundary.
    p.block_mut("b17").unwrap().hidden = true;
    check(&p, Some("older")); // Invisible blocks have no effect on ordinary continuation.
}

#[test]
fn ordinary_drama_link_cannot_use_an_acting_take_after_unbinding() {
    let (s, mut p) = linked("drama3");
    let right = block(&p, "right").unwrap();
    assert!(sp::continuation_source(&p, right).is_some());
    p.performance = None;
    let check = |p: &SpeechProject, expected| {
        let b = block(p, "right").unwrap();
        assert_eq!(sp::continuation_source(p, b).is_some(), expected);
        assert_eq!(sp::continuation_index(p).contains_key("right"), expected);
        assert_eq!(SourceHints::new(&s.p, p).hint(b), source_hint(&s.p, p, b));
    };
    check(&p, false);
    p.block_mut("b17").unwrap().takes[0].source.clear();
    check(&p, true);
}

#[test]
fn frozen_language_change_is_rejected_by_native_preview_without_touching_approved_history() {
    let s = setup("drama3");
    let d = s.preview();
    let mut p = s.load();
    let b = p.chapters[0].blocks.first_mut().unwrap();
    b.lang = "zh".into();
    b.active = Some(1);
    b.approved_take = Some(1);
    b.review = "approved".into();
    b.takes.push(Take { n:1, file:"approved.flac".into(), duration:1.0, text:b.text.clone(), source:"synth".into(), ..Default::default() });
    storage::save(&s.p.workspace, &s.pid, &p).unwrap();
    let before = storage::load_with_revision(&s.p.workspace, &s.pid).unwrap();
    let mut o=s.options();
    o.binding.language_plan = Some(d.plan.snapshot.language_plan.clone());
    assert!(preview(&s.p,&s.pid,"b17",before.1,o).is_err_and(|error| error==stale()));
    let after=storage::load_with_revision(&s.p.workspace, &s.pid).unwrap();
    assert_eq!(before,after);
}

fn observed_reference_review(s: &Setup, mode: Requested) -> ReferenceReview {
    let v = source::reviewed_reference(&s.p, VOICE, mode, "qwen3-tts").unwrap();
    serde_json::from_value(json!({
        "audioRevision": v.audio_revision,
        "proof": v.proof,
        "transcriptDigest": v.transcript.as_deref().map(digest),
        "consent": true
    })).unwrap()
}

#[test]
fn editor_reference_review_freezes_whole_clip_and_only_changes_reference_mode() {
    let s = setup("qwen3-tts");
    let card = crate::voices::VoiceCard {
        lang: "zh".into(), consent: "own".into(), ..Default::default()
    };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    let v = crate::voices::get(&s.p.voices_dir, VOICE).unwrap();
    let transcript_digest = digest(v.transcript.as_deref().unwrap().trim());
    let in_context = observed_reference_review(&s, Requested::InContext);
    let x_vector = observed_reference_review(&s, Requested::XVectorOnly);
    assert!(in_context.valid(Requested::InContext));
    assert!(x_vector.valid(Requested::XVectorOnly));
    assert!(!in_context.valid(Requested::XVectorOnly));
    let mut unreviewed = s.options();
    unreviewed.binding.reference_mode = Some(Requested::XVectorOnly);
    assert!(preview(&s.p, &s.pid, "b17", crate::app::revision(&s.pid), unreviewed).is_err());
    let prepare = |mode, review| preview_reference(
        &s.p, &s.pid, "b17", crate::app::revision(&s.pid), s.options(), mode, review,
    );
    let a = prepare(Requested::InContext, &in_context).unwrap();
    let b = prepare(Requested::XVectorOnly, &x_vector).unwrap();
    let ap = a.plan.reference_policy.as_ref().unwrap();
    let bp = b.plan.reference_policy.as_ref().unwrap();
    assert_eq!(ap.voice_ref_lang, "zh");
    assert_eq!(ap.speech_lang, "ru");
    assert_eq!(ap.audio, bp.audio);
    assert_eq!(ap.transcript_hash.as_deref(), Some(transcript_digest.as_str()));
    assert!(bp.transcript_hash.is_none());
    assert_eq!(a.text, b.text);
    assert_eq!(a.plan.snapshot.proposed_key,b.plan.snapshot.proposed_key);
    assert_ne!(a.input_key, b.input_key);
    assert!(a.binding.reference_mode.is_none());
    assert!(b.binding.reference_mode.is_none());
    s.run(&b, |req| {
        assert!(req.ref_text.is_none());
        assert_eq!(req.lang, "ru");
        assert_eq!(req.text, b.text);
        backend(req)
    }).unwrap();

    // Revoke the locally recorded permission after a plan exists, before publishing.
    crate::voices::write_card(&s.p.voices_dir, VOICE, &crate::voices::VoiceCard {
        consent: String::new(), ..card
    }).unwrap();
    assert!(s.use_first(&b).is_err());
    assert_eq!(s.load().chapters[0].blocks[0].text, TEXT);
}

#[test]
fn editor_reference_review_does_not_infer_language_or_fall_back_to_asr() {
    let s = setup("qwen3-tts");
    let valid_card = crate::voices::VoiceCard { lang: "zh".into(), consent: "own".into(), ..Default::default() };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &valid_card).unwrap();
    let review = observed_reference_review(&s, Requested::InContext);
    let prepare = || preview_reference(
        &s.p, &s.pid, "b17", crate::app::revision(&s.pid), s.options(), Requested::InContext, &review,
    );
    let card = crate::voices::VoiceCard { consent: "own".into(), ..Default::default() };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    assert!(prepare().err().unwrap().contains("ambiguous_language"));
    let card = crate::voices::VoiceCard { lang: "zh".into(), ..card };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    crate::voices::write_transcript(&s.p.voices_dir, VOICE, "").unwrap();
    assert!(prepare().err().unwrap().contains("missing_text"));
    crate::voices::write_transcript(&s.p.voices_dir, VOICE, "Replacement words").unwrap();
    assert!(prepare().err().unwrap().contains("stale_source"));
    crate::voices::write_transcript(&s.p.voices_dir, VOICE, "Original words").unwrap();
    crate::voices::write_card(&s.p.voices_dir, VOICE, &crate::voices::VoiceCard {
        rotate: true, ..card
    }).unwrap();
    assert!(prepare().err().unwrap().contains("unsupported_mode"));
}

#[test]
fn editor_reference_review_cannot_authorize_changed_card_or_same_revision_wav() {
    let s = setup("qwen3-tts");
    let card = crate::voices::VoiceCard { lang: "zh".into(), consent: "own".into(), ..Default::default() };
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    let mode = Requested::XVectorOnly;
    let review = observed_reference_review(&s, mode);
    let prepare = || preview_reference(
        &s.p, &s.pid, "b17", crate::app::revision(&s.pid), s.options(), mode, &review,
    );
    assert!(prepare().is_ok());
    for modified in [
        crate::voices::VoiceCard { lang: "en".into(), ..card.clone() },
        crate::voices::VoiceCard { source: "new source".into(), ..card.clone() },
        crate::voices::VoiceCard { source_revision: "new authority revision".into(), ..card.clone() },
        crate::voices::VoiceCard { consent: "permitted".into(), ..card.clone() },
    ] {
        crate::voices::write_card(&s.p.voices_dir, VOICE, &modified).unwrap();
        assert!(prepare().err().unwrap().contains("stale_source"));
    }
    for (modified, reason) in [
        (crate::voices::VoiceCard { consent: String::new(), ..card.clone() }, "missing_consent"),
        (crate::voices::VoiceCard { kind: "design".into(), ..card.clone() }, "unsupported_mode"),
    ] {
        crate::voices::write_card(&s.p.voices_dir, VOICE, &modified).unwrap();
        assert!(prepare().err().unwrap().contains(reason));
    }
    crate::voices::write_card(&s.p.voices_dir, VOICE, &card).unwrap();
    let current = crate::voices::get(&s.p.voices_dir, VOICE).unwrap();
    let path = s.p.voices_dir.join(format!("{VOICE}.wav"));
    let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(stamp)).unwrap();
    assert_eq!(crate::voices::get(&s.p.voices_dir, VOICE).unwrap().audio_revision, current.audio_revision);
    assert!(prepare().err().unwrap().contains("stale_source"));
    let evidence = source::reviewed_reference(&s.p, VOICE, mode, "qwen3-tts").unwrap();
    assert_eq!(evidence.audio, bytes);
    std::fs::write(&path, b"not a WAV despite its extension").unwrap();
    assert!(source::reviewed_reference(&s.p, VOICE, mode, "qwen3-tts").err().unwrap().contains("unsupported_mode"));
}
#[test]
fn native_line_times_preserve_fractional_ms_after_nonzero_trim() {
    use crate::performance::alignment::line::reported_frames;
    use crate::voices::ref_pick::Word;
    let w=|a,b| Word{word:"слово".into(),start:a,end:b};
    let cut=[0.15,0.9];
    let times=super::source_line_times(vec![w(0.0504,0.1504),w(0.1504,0.2505)],cut).unwrap();
    let spans=times.iter().map(|(_,a,b)| reported_frames([*a,*b],24000).unwrap()).collect::<Vec<_>>();
    assert_eq!(spans,[[4810,7209],[7210,9612]]);
    assert_eq!(reported_frames([0.20049,0.20050],24000),None);
    assert_eq!(reported_frames([0.2005,0.3005],24000),Some([4812,7212]));
    assert!(super::source_line_times(vec![w(f64::NAN,0.1)],cut).is_err());
}
