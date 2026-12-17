use super::*;

#[test]
fn target_quiet_and_native_tempo_remain_independent_on_two_readings() {
    let reading=|active:f64, quiet:f64, class:PauseClass| ReviewedRhythm{
        rates:[4./(active+quiet),4./active],
        pause_classes:[(class,PauseDistribution{observed_boundaries:1,
            with_acoustic_quiet:usize::from(quiet>0.),median_quiet_fraction:quiet/active})].into_iter().collect(),
    };
    let c=PauseClass::Clause;
    let base=reading(2.,0.2,c);
    for (active,quiet,pace,pause) in [(1.6,0.2,1.25,1.),(2.,0.32,1.,1.6),(1.6,0.32,1.25,1.6)] {
        let x=reading(active,quiet,c).relative_to(&base).unwrap();
        assert!((x.active_pace_ratio-pace).abs()<1e-8);
        assert!((x.pause_ratios[&c]-pause).abs()<1e-8);
        assert!((x.pause_classes[&c].median_quiet_fraction-quiet/active).abs()<1e-8);
    }
    assert!(reading(2.,0.,c).relative_to(&base).unwrap().pause_ratios.is_empty());
    assert!(reading(2.,0.2,PauseClass::Sentence).relative_to(&base).unwrap().pause_ratios.is_empty());
    let mut mixed=reading(2.,0.3,c);
    mixed.pause_classes.get_mut(&c).unwrap().observed_boundaries=2;
    let x=mixed.relative_to(&base).unwrap();
    assert_eq!(x.pause_classes[&c].observed_boundaries,2);
    assert!(x.pause_ratios.is_empty());
    let mut absent=reading(2.,0.2,c);
    absent.pause_classes.get_mut(&c).unwrap().with_acoustic_quiet=0;
    assert!(reading(2.,0.3,c).relative_to(&absent).unwrap().pause_ratios.is_empty());
}
use std::f64::consts::TAU;

fn tone(sr: usize, hz: f64, n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.4 * (TAU * hz * i as f64 / sr as f64).sin()) as f32).collect()
}
fn noise(n: usize, gain: f32) -> Vec<f32> {
    let mut state = 13u32;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            gain * (state as i32 as f32 / i32::MAX as f32)
        })
        .collect()
}

#[test]
fn s16_tone_error_and_misses_are_separate() {
    for hz in [65., 100., 200., 400., 500.] {
        let a = analyze(&tone(RATE, hz, RATE), 16000).unwrap();
        let m = a.melody.as_ref().unwrap();
        let mut errors = a
            .frames
            .iter()
            .filter_map(|f| Some((1200. * (f.pitch.as_ref().ok()?.hz / hz).log2()).abs()))
            .collect::<Vec<_>>();
        errors.sort_by(f64::total_cmp);
        let cents = quantile(&errors, 0.5);
        eprintln!(
            "S16 {hz} Hz: {cents:.4} cents, measured {}, misses {}/{}",
            errors.len(),
            a.frames.len() - errors.len(),
            a.frames.len()
        );
        assert!(cents < 2. && m.coverage >= 0.95 && m.confidence > 0.94);
        assert!(errors.iter().all(|&v| v < 4.));
        assert_eq!(errors.len(), 95);
    }
}

#[test]
fn boundary_window_not_padded_and_silence_not_zero_hz() {
    let x = tone(RATE, 100., NEEDED);
    let short = analyze(&x[..NEEDED - 1], 16000).unwrap();
    assert_eq!(short.frames[0].pitch.as_ref().unwrap_err(), &Missing::Boundary);
    let exact = analyze(&x, 16000).unwrap();
    assert!(exact.frames[0].pitch.is_ok());
    assert!(exact.melody.is_err());
    assert!(analyze(&[], 16000).is_err());
    assert!(analyze(&x, 0).is_err());
    assert!(analyze(&[f32::NAN], 16000).is_err());
    let silent = analyze(&[0.; 4000], 16000).unwrap();
    assert_eq!(silent.melody.unwrap_err(), Missing::Silence);
    assert!(silent.frames.iter().all(|f| f.pitch.is_err()));
    assert_eq!(yin(&[0.1; NEEDED]).unwrap_err(), Missing::Aperiodic);
    let clipped = analyze(&[1.; 4000], 16000).unwrap();
    assert_eq!(clipped.contrast_db.unwrap_err(), Missing::Clipped);
    assert!(clipped.frames.iter().all(|f| f.pitch.is_err()));
}

#[test]
fn masked_edges_inserted_and_confirmed_gaps_keep_original_clock() {
    let t = tone(RATE, 200., 3200);
    let x = [&[0.; 1600][..], &t, &[0.; 4000], &t, &[0.; 1600]].concat();
    let a = analyze(&x, 16000).unwrap();
    let units = [1600..4800, 8800..12000];
    let gaps = a.gaps(&units, &[]).unwrap();
    assert_eq!(gaps.len(), 3);
    assert_eq!(gaps[0].kind, GapKind::Edge);
    assert_eq!(gaps[1].kind, GapKind::Between(0));
    assert_eq!(gaps[1].samples, 4800..8800);
    assert_eq!(gaps[2].kind, GapKind::Edge);
    assert_eq!(a.gaps(&[], &[]).unwrap()[1].kind, GapKind::Unconfirmed);
    let edit = 5000..6000;
    assert_eq!(a.gaps(&units, std::slice::from_ref(&edit)).unwrap()[1].kind, GapKind::Inserted);
    assert!(a.frames[25..55].iter().all(|f| f.pitch.is_err()));
    let [full, active] = measured_pace(&a, &units, Unit::ReadingPerSecondV1, "ru", "v1").unwrap();
    assert_eq!(active.value, 5.);
    assert!(full.value < active.value);
    assert!(pace_target(full, active, full, 1.).is_err());
    assert!(measured_pace(&a, &[0..1600, 1600..4800], Unit::ReadingPerSecondV1, "ru", "v1").is_err());
}

#[test]
fn ramp_octave_gain_rate_and_no_tone_leakage() {
    let mut phase = 0.;
    let glide = (0..RATE)
        .map(|i| {
            phase += TAU * (140. + i as f64 * 100. / RATE as f64) / RATE as f64;
            (phase.sin() * 0.3) as f32
        })
        .collect::<Vec<_>>();
    let a = analyze(&glide, 16000).unwrap();
    assert!(a.melody.as_ref().unwrap().final_st_per_s.unwrap() > 4.);
    let f = &a.frames[12];
    assert!(line_pitch(f, Tone::NonTonal, None).unwrap() < 0.);
    assert_eq!(line_pitch(f, Tone::Review, Some(f)), Err(Missing::LexicalTone));
    assert_eq!(line_pitch(f, Tone::MatchedNeutral, None), Err(Missing::LexicalTone));
    assert_eq!(line_pitch(f, Tone::MatchedNeutral, Some(f)), Ok(0.));
    assert!(!a.style("obs", Tone::MatchedNeutral, true).unwrap().features.contains_key("span_st"));
    for sr in [8000, 16000, 24000, 44100, 48000] {
        let mut low = tone(sr, 100., sr / 2);
        low.extend(tone(sr, 200., sr / 2).into_iter().map(|v| v * 0.5));
        let a = analyze(&low, sr as u32).unwrap();
        assert_eq!(a.samples, RATE);
        assert!((a.melody.unwrap().span_st - 12.).abs() < 0.05);
        assert!((a.contrast_db.unwrap() - 6.0206).abs() < 0.05);
    }
}

#[test]
fn u02_noise_and_whisper_proxy_retain_energy_not_identity() {
    for gain in [0.5, 0.003] {
        let x = [noise(4000, gain), vec![0.; 1600], noise(4000, gain * 0.5)].concat();
        let a = analyze(&x, 16000).unwrap();
        assert!(a.frames.iter().all(|f| f.pitch.is_err()));
        assert_eq!(a.gaps(&[], &[]).unwrap()[0].samples, 4000..5600);
        let report = a.style("sample-1", Tone::NonTonal, true).unwrap();
        assert_eq!(report.unavailable["span_st"], Missing::Aperiodic);
        assert_eq!(report.features.len(), 1);
        assert_eq!(report.features["contrast_db"].observations, ["sample-1"]);
        assert!(report.features["contrast_db"].low > 5.);
        let removed = a.style("sample-1", Tone::NonTonal, false).unwrap();
        assert_eq!(removed.unavailable["span_st"], Missing::Excluded);
        assert_eq!(removed.features, report.features);
    }
}

#[test]
fn normalization_is_symmetric_and_rejects_confounded_units() {
    let p = Pace {
        language: "ru",
        rules: "verified-v1",
        basis: Basis::Active,
        unit: Unit::VerifiedSyllablesPerSecondV1,
        value: 5.,
    };
    let d = Pace { value: 4., ..p };
    let t = Pace { value: 4.5, ..p };
    assert_eq!(pace_target(d, p, t, 1.), Ok(3.6));
    for strength in [0., 0.5, 1.] {
        let x = pace_target(d, p, t, strength).unwrap();
        let y = pace_target(p, d, t, strength).unwrap();
        assert!((x * y - 4.5 * 4.5).abs() < 1e-9);
    }
    for other in [
        Pace { language: "zh", ..p },
        Pace { rules: "v2", ..p },
        Pace {
            unit: Unit::ReadingPerSecondV1,
            ..p
        },
        Pace { value: 0., ..p },
    ] {
        assert!(pace_target(p, other, t, 1.).is_err());
        assert!(pace_target(other, p, t, 1.).is_err());
    }
    assert_eq!(pace_target(d, p, t, f64::NAN), Err(Missing::Incompatible));
    let prior = QcPrior::from(flags::Norm {
        secs_per_syllable: Some(0.4),
        lufs: Some(f64::NAN),
    });
    assert_eq!(prior.voice_or_project_seconds_per_syllable, Some(0.4));
    assert_eq!(prior.voice_lufs, None);
    let result = (Some(120.), Some(160.));
    assert!(k8(result, "ru", "k8", false).iter().all(Option::is_none));
    let [full, spoken] = k8(result, "ru", "k8", true);
    assert!(pace_target(full.unwrap(), spoken.unwrap(), t, 1.).is_err());
}

#[test]
fn pool_is_per_phrase_and_language_and_preserves_disagreement() {
    let mut set = [
        ("a", "ru", "question", 0.5, 0.8),
        ("b", "ru", "question", 1., 0.9),
        ("c", "ru", "question", 1.5, 0.7),
    ];
    let d = aggregate(&set).unwrap();
    assert_eq!(
        (d.interval.low, d.median, d.interval.high, d.interval.confidence),
        (0.75, 1., 1.25, 0.7)
    );
    set[0].2 = "statement";
    assert!(aggregate(&set).is_err());
    set[0].2 = "question";
    set[0].1 = "zh";
    assert!(aggregate(&set).is_err());
}

#[test]
fn cut_is_applied_once_and_analysis_can_stop() {
    let x = tone(RATE, 100., RATE);
    let a = analyze(&x, 16000).unwrap();
    assert_eq!(a.native_interval(44100..88200, 44100, 44100..66150), Ok(0..8000));
    assert_eq!(a.native_interval(44100..88200, 44100, 66150..88200), Ok(8000..16000));
    assert!(a.native_interval(44100..88200, 44100, 0..22050).is_err());
    assert!(a.native_interval(44100..88200, 48000, 44100..66150).is_err());
    let calls = std::cell::Cell::new(0);
    let result = analyze_until(&x, 16000, || {
        calls.set(calls.get() + 1);
        calls.get() > 3
    });
    assert_eq!(result.unwrap_err(), Missing::Cancelled);
    let report = analyze(&[0.; 3200], 16000).unwrap().style("id", Tone::Review, false).unwrap();
    assert_eq!(report.pitch_missing, Some(Missing::Silence));
    assert_eq!(report.unavailable["span_st"], Missing::Excluded);
    assert_eq!(report.tone, Tone::Review);
    assert_eq!(report.version, VERSION);
}

#[test]
fn pitch_is_relative_and_limited_to_the_target_range() {
    let f = |bounds, tone| pitch_target(125., 100., 160., bounds, 1., tone);
    assert_eq!(f([90., 240.], Tone::NonTonal), Ok(200.));
    assert_eq!(f([90., 180.], Tone::NonTonal), Ok(180.));
    assert_eq!(f([90., 180.], Tone::Review), Err(Missing::LexicalTone));
    assert_eq!(f([175., 180.], Tone::NonTonal), Err(Missing::Incompatible));
    let quarter = 200. * 2f64.powf(1. / 24.);
    let a = analyze(&tone(RATE, quarter, RATE / 2), 16000).unwrap();
    assert!((1200. * (a.melody.unwrap().median_hz / 200.).log2() - 50.).abs() < 2.);
    // Do not report an octave-down substitute when the tone lies outside the supported band.
    assert!(analyze(&tone(RATE, 750., RATE / 2), 16000).unwrap().melody.is_err());
}

#[test]
fn same_duration_limit_as_capture_before_resampling() {
    for rate in [8000, 16000, 44100, 96000] {
        let x = vec![0.; 120 * rate as usize + 1];
        assert_eq!(analyze(&x, rate).unwrap_err(), Missing::TooLong);
        if rate == 16000 {
            assert_eq!(analyze(&x[1..], rate).unwrap().samples, 120 * RATE);
        }
    }
}

#[test]
fn partial_hop_preflight_cancel_and_high_rate_duration() {
    for len in [1, STEP - 1, STEP] {
        let a = analyze(&vec![0.1; len], 16000).unwrap();
        assert_eq!(a.samples, len);
        assert_eq!(a.frames.len(), 1);
        assert!(a.melody.is_err());
        assert!(a.style("short", Tone::NonTonal, true).unwrap().features.is_empty());
    }
    assert_eq!(analyze_until(&[0.1], 16000, || true).unwrap_err(), Missing::Cancelled);
    let native = vec![0.; 96000 * 21]; // More samples than a 120-second 16 kHz buffer.
    assert_eq!(analyze(&native, 96000).unwrap().samples, RATE * 21);
}
