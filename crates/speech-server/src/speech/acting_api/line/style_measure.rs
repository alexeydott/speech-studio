//! Pair an editor's neutral and directed reviews of the same reading.
//! Only aggregate rhythm survives to a profile; never source timings or audio.
use super::*;
use crate::performance::{
    features::{self, PauseClass, ReviewedRhythm},
    types::{Feature, Origin},
};
use std::collections::BTreeMap;

struct Key {
    revision: u64,
    block: String,
    reading: TextRevision,
    prepared: String,
    lang: String,
    groups: String,
}

pub(super) struct Neutral {
    key: Key,
    audio: String,
    sample_id: String,
    rhythm: ReviewedRhythm,
}

fn unavailable() -> Error {
    Error::Sample("style_rhythm_unverified".into())
}

fn observations(r: &Review, wav: &[u8]) -> Result<(Key, ReviewedRhythm), Error> {
    let c = r.comparison()?;
    if !c.exact() {
        return Err(unavailable());
    }
    let mut groups: Vec<([u32; 2], usize)> = Vec::new();
    for change in c.changes {
        let span = change.source.ok_or_else(unavailable)?;
        let index = change.word.ok_or_else(unavailable)?;
        if let Some((last, prior_index)) = groups.last_mut() {
            if *prior_index == index {
                last[1] = last[1].max(span[1]);
                continue;
            }
            // A written expansion with lexical units in different timestamp
            // groups does not establish a reading-unit pace for this pilot.
            if last[1] > span[0] {
                return Err(unavailable());
            }
        }
        groups.push((span, index));
    }
    if groups.len() < 2 {
        return Err(unavailable());
    }
    let chars: Vec<_> = r.src.projection.source.chars().collect();
    let mut classes = Vec::with_capacity(groups.len() - 1);
    for pair in groups.windows(2) {
        let from = pair[0].0[1] as usize;
        let to = pair[1].0[0] as usize;
        let delim = chars.get(from..to).ok_or_else(unavailable)?;
        // Punctuation describes classes only. ASR words supply all timing.
        classes.push(
            if delim
                .iter()
                .any(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？'))
            {
                PauseClass::Sentence
            } else if delim
                .iter()
                .any(|c| matches!(c, ',' | ':' | ';' | '，' | '、' | '：' | '；'))
            {
                PauseClass::Clause
            } else {
                PauseClass::BetweenWords
            },
        );
    }
    let a = &r.sample.audio;
    let cut_wav = clip(wav, a, a.from, a.to)?;
    let reader = hound::WavReader::new(std::io::Cursor::new(cut_wav)).map_err(|_| unavailable())?;
    let pcm = reader
        .into_samples::<i16>()
        .map(|x| x.map(|x| f32::from(x) / 32768.))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())?;
    let acoustics = features::analyze_rhythm(&pcm, a.sample_rate).map_err(|_| unavailable())?;
    let mut units = Vec::with_capacity(groups.len());
    for (_, index) in &groups {
        let (_, from, to) = r.words.get(*index).ok_or_else(unavailable)?;
        let frame = |t: f64| (t * f64::from(a.sample_rate)).round() as u32;
        units.push(
            acoustics
                .native_interval(a.from..a.to, a.sample_rate, frame(*from)..frame(*to))
                .map_err(|_| unavailable())?,
        );
    }
    let grouping = groups.iter().map(|(span, _)| span).collect::<Vec<_>>();
    let hash = blake3::hash(&serde_json::to_vec(&(grouping, &classes)).map_err(|_| unavailable())?);
    let lang = r.sample.sample_lang.clone();
    let rhythm = features::reviewed_rhythm(&acoustics, &units, &classes, &lang)
        .map_err(|_| unavailable())?;
    Ok((
        Key {
            revision: r.rev,
            block: r.src.block.clone(),
            reading: r.src.seed.reading.selected.clone(),
            prepared: r.src.seed.reading.prepared_digest.clone(),
            lang,
            groups: hash.to_hex().to_string(),
        },
        rhythm,
    ))
}

impl Key {
    fn compatible(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.block == other.block
            && self.reading == other.reading
            && self.prepared == other.prepared
            && self.lang == other.lang
            && self.groups == other.groups
    }
}

pub(super) fn dispatch(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    v: &Value,
    state: &mut Workspace,
) -> Result<Value, Error> {
    if !e.line_enabled
        || v["language"] != true
        || v["pronunciation"] != true
        || v["same_speaker"] != true
    {
        return Err(Error::Forbidden);
    }
    let mode = field(v, "role")?;
    if !matches!(mode, "neutral" | "demonstrated") {
        return Err(Error::Invalid);
    }
    let r = state.review.as_ref().ok_or(Error::Conflict)?;
    r.check(s, v)?;
    if r.retained || r.sample.storage != Storage::Session {
        return Err(Error::Forbidden);
    }
    let wav = r.verified_audio(st, e, s)?;
    let now = source(
        st,
        s,
        &r.src.block,
        &r.src.profile,
        Some(&r.sample.sample_lang),
    )?;
    let p = current(st, s)?;
    let (sample, _) = prove(r, &now, &p, s, &wav)?;
    let (key, rhythm) = observations(r, &wav)?;
    e.check()?;
    current(st, s)?;
    if mode == "neutral" {
        state.neutral_rhythm = Some(Neutral {
            key,
            audio: sample.audio.hash,
            sample_id: sample.id,
            rhythm,
        });
        return Ok(json!({"status":"neutral_ready"}));
    }
    let neutral = state.neutral_rhythm.as_ref().ok_or_else(unavailable)?;
    if !neutral.key.compatible(&key)
        || neutral.audio == sample.audio.hash
        || neutral.sample_id == sample.id
    {
        return Err(unavailable());
    }
    let analysis = rhythm
        .relative_to(&neutral.rhythm)
        .map_err(|_| unavailable())?;
    let mut draft = e.draft.lock().map_err(|_| Error::Busy)?;
    let d = draft
        .as_mut()
        .filter(|d| d.revision == s.expected_revision && d.sample.id == sample.id)
        .ok_or(Error::Conflict)?;
    let mut axes = BTreeMap::new();
    let mut add = |name: &str, value| {
        axes.insert(
            name.to_owned(),
            Feature {
                low: value,
                high: value,
                confidence: 1.,
                origin: Origin::Measured,
                // These are opaque editor handles; no source identity or data.
                observations: vec![sample.id.clone(), neutral.sample_id.clone()],
            },
        );
    };
    // Only the active reading rate is an adapter pace target. The compiler
    // checks language and capability; the other axes remain advisory.
    add("rhythm_full_pace_ratio", analysis.full_pace_ratio);
    add("pace_ratio", analysis.active_pace_ratio);
    for (class, data) in &analysis.pause_classes {
        let name = match class {
            PauseClass::BetweenWords => "rhythm_word_quiet_fraction",
            PauseClass::Clause => "rhythm_clause_quiet_fraction",
            PauseClass::Sentence => "rhythm_sentence_quiet_fraction",
        };
        add(name, data.median_quiet_fraction);
    }
    for (class, factor) in &analysis.pause_ratios {
        let name = match class {
            PauseClass::BetweenWords => "rhythm_word_pause_ratio",
            PauseClass::Clause => "rhythm_clause_pause_ratio",
            PauseClass::Sentence => "rhythm_sentence_pause_ratio",
        };
        add(name, *factor);
    }
    let id = sid();
    let style = StyleRevision {
        name: format!("{} · {}", key.lang, &id[..6]),
        id,
        rev: 1,
        sample_lang: key.lang,
        purpose: Purpose::Style,
        features: axes,
        analyzer_version: "acting-relative-rhythm-v1".into(),
    };
    d.style = Some(style.clone());
    state.neutral_rhythm = None;
    Ok(json!({"status":"measured","style":style,"analysis":analysis}))
}
pub(super) fn check_replay(
    e: &Editor,
    state: &Workspace,
    r: &Review,
    response: &Value,
) -> Result<(), Error> {
    let valid = match response["status"].as_str() {
        Some("neutral_ready") => state
            .neutral_rhythm
            .as_ref()
            .is_some_and(|n| n.sample_id == r.sample.id),
        Some("measured") => e
            .draft
            .lock()
            .map_err(|_| Error::Busy)?
            .as_ref()
            .is_some_and(|d| {
                d.sample.id == r.sample.id
                    && d.style
                        .as_ref()
                        .is_some_and(|x| response["style"]["id"] == x.id)
            }),
        _ => false,
    };
    if valid { Ok(()) } else { Err(Error::Conflict) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn paired_review_persists_only_relative_aggregates_and_cannot_reuse_neutral_audio() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(dir.path());
        st.models_root = dir.path().join("no-models");
        st.voices_dir = dir.path().join("fixture-voices");
        std::fs::create_dir_all(&st.voices_dir).unwrap();
        let voice: Vec<_> = (0..48000).map(|i| (i as f32 * 0.03).sin() * 0.2).collect();
        crate::audio::wavio::write_mono_f32(&st.voices_dir.join("fixture.wav"), &voice, 24000)
            .unwrap();
        crate::voices::write_transcript(&st.voices_dir, "fixture", "Character voice only").unwrap();
        use axum::{
            body::{Body, to_bytes},
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        let capture = Capture::new();
        let rt = Arc::new(Runtime {
            sessions: Sessions::new(capture.clone(), true),
            capture,
        });
        let app = configured_runtime(rt.clone()).with_state(st.clone());
        let pid = sid();
        let text = "Привет, мир.";
        let mut p = project::from_text("Test", text, "A");
        p.settings.auto_stress = false;
        p.settings.engine = "qwen3-tts".into();
        p.settings.lang = "ru".into();
        p.settings.voice = Some("fixture".into());
        let mut other_block = p.chapters[0].blocks[0].clone();
        other_block.id = sid();
        other_block.text = "Горят новые огни.".into();
        let other = other_block.id.clone();
        p.chapters[0].blocks.push(other_block);
        storage::save(&st.workspace, &pid, &p).unwrap();
        let base = format!("/projects/{pid}/performance");
        let window = Uuid::new_v4().to_string();
        let editor_id = Uuid::new_v4().to_string();
        let request = |method, path: &str| {
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", "localhost:8797")
                .header("origin", "http://localhost:8797")
                .header("x-speech-window", &window)
                .header("x-acting-editor", &editor_id)
        };
        let get = || request("GET", &base);
        let view = app
            .clone()
            .oneshot(get().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(view.status(), StatusCode::OK);
        let view: Value =
            serde_json::from_slice(&to_bytes(view.into_body(), 256 * 1024).await.unwrap()).unwrap();
        let editor = rt
            .sessions
            .get(get().headers_ref().unwrap(), &pid, true)
            .unwrap();
        let rev = storage::load_with_revision(&st.workspace, &pid).unwrap().1;
        let bid = p.chapters[0].blocks[0].id.clone();
        let s = Scope {
            pid: pid.clone(),
            owner: editor.nonce,
            expected_revision: rev,
        };
        let capture = |long: bool, wrong_word: bool| {
            let reading = source(&st, &s, &bid, "ru@1", None)
                .unwrap()
                .seed
                .reading
                .selected;
            let end = if long { 24000 } else { 16000 };
            let second = if long { 11840 } else { 8000 };
            let mono: Vec<_> = (0..end)
                .map(|i| {
                    if (4800..second).contains(&i) {
                        0.
                    } else {
                        (i as f32 * 0.13).sin() * 0.2
                    }
                })
                .collect();
            let wav = crate::audio::wavio::encode_wav(&mono, 16000, 1);
            let intent = Intent {
                purpose: Purpose::Line,
                sample_lang: "ru".into(),
                reading: Some(reading),
                storage: Storage::Session,
                consent: true,
            };
            let asset = editor.capture.import(s.clone(), intent, &wav).unwrap();
            let sample = editor
                .capture
                .confirm(
                    &s,
                    &asset.asset_id,
                    [0, end],
                    true,
                    |sample, wav, signal| {
                        editor.replace_capture_draft(
                            &s,
                            Draft {
                                target: Some(bid.clone()),
                                revision: rev,
                                sample: sample.clone(),
                                wav: wav.to_vec(),
                                signal: Some(signal.to_vec()),
                                style: None,
                            },
                        )?;
                        Ok(sample.clone())
                    },
                )
                .unwrap();
            let id = sid();
            editor.line.lock().unwrap().review = Some(Review {
                current: Arc::new(AtomicBool::new(true)),
                id: id.clone(),
                rev,
                src: source(&st, &s, &bid, "ru@1", Some("ru")).unwrap(),
                sample,
                retained: false,
                text: text.to_owned(),
                words: vec![
                    ("Привет".into(), 0.01, 0.29),
                    (
                        if wrong_word { "мост" } else { "мир" }.into(),
                        f64::from(second) / 16000.,
                        f64::from(end) / 16000. - 0.01,
                    ),
                ],
                anchors: vec![],
            });
            id
        };
        let req = |id: &str, role: &str, same: bool| {
            json!({
                "block":bid,"review":id,"language":true,"pronunciation":true,"role":role,"same_speaker":same
            })
        };
        let call = |v| super::super::dispatch(&st, &editor, &s, "line/style-measure", &v);
        let neutral = capture(false, false);
        assert!(call(req(&neutral, "neutral", false)).is_err());
        assert_eq!(
            call(req(&neutral, "neutral", true)).unwrap()["status"],
            "neutral_ready"
        );
        assert!(call(req(&neutral, "demonstrated", true)).is_err());
        let bad = capture(true, true);
        assert!(call(req(&bad, "demonstrated", true)).is_err());
        let good = capture(true, false);
        let result = call(req(&good, "demonstrated", true)).unwrap();
        assert_eq!(result["status"], "measured");
        assert!((result["analysis"]["fullPaceRatio"].as_f64().unwrap() - 2. / 3.).abs() < 1e-12);
        assert_eq!(
            result["analysis"]["pauseClasses"]["clause"]["withAcousticQuiet"],
            1
        );
        assert!(
            result["analysis"]["pauseClasses"]["clause"]["medianQuietFraction"]
                .as_f64()
                .unwrap()
                > 0.
        );
        let factor = result["analysis"]["pauseRatios"]["clause"]
            .as_f64()
            .unwrap();
        assert!((1. ..=2.).contains(&factor));
        assert_eq!(
            result["style"]["features"]["rhythm_clause_pause_ratio"]["low"],
            factor
        );
        assert!(result["analysis"]["pauseRatios"]["sentence"].is_null());
        assert_eq!(result["style"]["purpose"], "style");
        assert!(!result.to_string().contains("Привет"));
        assert!(!result.to_string().contains("Character voice"));
        assert!(!result.to_string().contains("pitch"));
        assert!(
            editor
                .draft
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .style
                .is_some()
        );
        assert_eq!(
            storage::load_with_revision(&st.workspace, &pid).unwrap().1,
            rev
        );
        assert!(call(req(&good, "demonstrated", true)).is_err());

        // The regular public editor preview may use the style directly on
        // different text without first writing it to the calibration line.
        let id = result["style"]["id"].as_str().unwrap();
        let request_body = json!({"block":other,"expected_revision":rev,
            "request_id": Uuid::new_v4().to_string(),
            "edit":{"target":"block","mode":"explicit","styleRev":format!("{id}@1"),"unlink":false}});
        let plan = app
            .oneshot(
                request("POST", &format!("{base}/plan"))
                    .header("x-acting-nonce", view["nonce"].as_str().unwrap())
                    .header("content-type", "application/json")
                    .body(Body::from(request_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = plan.status();
        let buf = to_bytes(plan.into_body(), 256 * 1024).await.unwrap();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&buf));
        let plan: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(plan["blocked"], json!([]));
        assert_eq!(plan["canApply"], true);
        assert!(
            plan["axes"]
                .as_array()
                .unwrap()
                .contains(&json!("pace_ratio"))
        );
        let (saved, observed_rev) = storage::load_with_revision(&st.workspace, &pid).unwrap();
        assert_eq!(observed_rev, rev);
        assert_eq!(saved.settings.voice.as_deref(), Some("fixture"));
        assert!(saved.performance.is_none());
    }
}
