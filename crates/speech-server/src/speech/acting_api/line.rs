//! Local, editor-only line review. No raw words/audio in job events or proof supplied by clients.
use super::*;
use crate::performance::{
    alignment::{Projection, line as align},
    compile::Evidence,
};
use crate::speech::{
    acting::{language, line_storage as retained},
    jobs::acting as engine,
};
use serde::Deserialize;

mod rhythm_proposals;
pub(super) use rhythm_proposals::prepare_trial;
mod style_measure;

fn invalid(s: Status) -> Error {
    match s {
        Status::Invalid => Error::Invalid,
        Status::Stale => Error::Conflict,
        Status::Inapplicable => Error::Sample("ambiguous_alignment".into()),
    }
}
fn sid() -> String {
    Uuid::new_v4().simple().to_string()
}

struct Source {
    block: String,
    profile: String,
    voice: String,
    seed: retained::LineSeed,
    projection: Projection,
    opts: engine::Options,
}

fn source(
    st: &AppState,
    s: &Scope,
    bid: &str,
    profile: &str,
    sample_lang: Option<&str>,
) -> Result<Source, Error> {
    let p = current(st, s)?;
    let block = p
        .blocks()
        .find(|b| b.id == bid && !b.hidden)
        .ok_or(Error::Missing)?;
    if crate::engines::is_cloud(p.engine_of(block)) || block.match_previous || p.settings.timeline {
        return Err(Error::Sample("unsupported_mode".into()));
    }
    let perf = p.performance.as_ref();
    let mut binding = perf
        .into_iter()
        .flat_map(|x| x.bindings.iter().flatten())
        .find(|b| b.block_id == bid)
        .cloned()
        .unwrap_or_else(|| BlockBinding {
            schema: Version,
            block_id: bid.into(),
            mode: Mode::Inherit,
            style_rev: None,
            intensity: None,
            intent: None,
            axes: None,
            locks: None,
            focus: None,
            pauses: None,
            sample: None,
            language_plan: None,
            reading: None,
            reference_mode: None,
        });
    if binding.mode == Mode::Off
        || binding
            .sample
            .as_ref()
            .is_some_and(|r| r.purpose != Purpose::Line)
    {
        return Err(Error::Sample("manual_conflict".into()));
    }
    // Before capture no sample language has been asserted. Once actual consented
    // audio is selected, bind its declaration separately, never copy the UI or
    // engine code. A frozen plan cannot be silently changed for a new sample.
    let authored = language::line_authored_completion(&binding);
    let plan = language::resolve_line(&p, block, &binding, sample_lang, profile)
        .map_err(plans::failure)?;
    if sample_lang.is_some_and(|tag| {
        tag != plan.speech_lang.effective
            || plan
                .sample_lang
                .as_ref()
                .is_none_or(|lang| lang.effective != tag)
    }) {
        return Err(Error::Sample("wrong_language".into()));
    }
    binding.language_plan = Some(plan);
    // Identical reads in this revision produce the same registered reading identity.
    if binding.reading.is_none() {
        let hash = digest(&block.text);
        let id = digest(&json!([s.pid, bid, hash]).to_string());
        let text = TextRevision {
            id: format!("reading-{}", &id[..32]),
            rev: 1,
            digest: hash.clone(),
        };
        binding.reading = Some(Reading {
            original: text.clone(),
            selected: text,
            approved: true,
            requires_translation: false,
            prepared_digest: hash,
        });
    }
    let speaker = &block.speaker;
    let character = perf
        .into_iter()
        .flat_map(|x| x.characters.iter().flatten())
        .find(|c| &c.speaker == speaker)
        .cloned()
        .unwrap_or_else(|| CharacterProfile {
            id: sid(),
            speaker: speaker.clone(),
            traits: vec![],
            default_style_rev: None,
            moods: Default::default(),
            locks: vec![],
            speech_lang: None,
            overrides: Default::default(),
            calibrations: vec![],
        });
    let voice = digest(
        &json!([
            p.engine_of(block),
            p.voice_of(block),
            block.id,
            s.expected_revision
        ])
        .to_string(),
    );
    let mut opts = engine::Options {
        binding,
        previous: None,
        draft: Some(engine::Draft {
            character: Some(character),
            style: None,
        }),
        evidence: Evidence::Trial,
        instruction_language_checked: false,
        version: format!("{}:acting-line-v1", env!("CARGO_PKG_VERSION")),
        seed: None,
        variant: "line".into(),
    };
    let (reading, language_plan, projection) =
        engine::prepare_line_reading(&api::paths(st), &s.pid, bid, s.expected_revision, &opts)
            .map_err(plans::failure)?;
    if authored && opts.binding.reading.as_ref() != Some(&reading) {
        // A changed dictionary/stress pass cannot retarget an authored U.
        return Err(Error::Conflict);
    }
    opts.binding.reading = Some(reading.clone());
    let seed = retained::LineSeed {
        reading,
        language_plan,
        selected_text: projection.source.clone(),
    };
    Ok(Source {
        block: bid.into(),
        profile: profile.into(),
        voice,
        seed,
        projection,
        opts,
    })
}

#[derive(Default)]
pub(super) struct Workspace {
    analysis: std::sync::Weak<()>,
    assets: std::collections::HashMap<String, String>,
    pub(super) target: Option<(u64, String, TextRevision)>,
    pub(super) draft: Option<(u64, String, String)>,
    review: Option<Review>,
    neutral_rhythm: Option<style_measure::Neutral>,
    measured_styles: std::collections::VecDeque<(blake3::Hash, blake3::Hash)>,
    rhythm_trials: Vec<(String, engine::target_rhythm::Goal)>,
    pub(super) pending: Option<String>,
}

// Held by the blocking preflight and then the queued closure. A cancelled
// request or a dropped queued job releases the permit without another callback.
impl Workspace {
    pub(super) fn affects(&self, block: &str, rev: u64) -> bool {
        self.draft.as_ref().is_some_and(|(draft_rev, b, _)| *draft_rev == rev && b == block)
            || self.review.as_ref().is_some_and(|r| r.rev == rev && r.src.block == block)
    }

    fn admit(&mut self) -> Result<Arc<()>, Error> {
        if self.analysis.upgrade().is_some() {
            return Err(Error::Busy);
        }
        let permit = Arc::new(());
        self.analysis = Arc::downgrade(&permit);
        Ok(permit)
    }
}

pub(super) fn reading(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Value, Error> {
    let bid = field(v, "block")?;
    let src = source(st, s, bid, field(v, "profile")?, None)?;
    let p = current(st, s)?;
    let b = p.blocks().find(|b| b.id == bid).ok_or(Error::Conflict)?;
    let mut result = json!({"reading":{"original":b.text,"selected":src.projection.source,"prepared":src.projection.pronounced,
        "languages":src.seed.language_plan,"reading":src.seed.reading.selected},"voiceFingerprint":src.voice});
    if e.line_enabled {
        result["styleMeasureEnabled"] = json!(true);
    }
    e.check()?;
    let mut state = e.line.lock().map_err(|_| Error::Busy)?;
    let target = Some((s.expected_revision, bid.into(), src.seed.reading.selected));
    if state.target != target {
        e.clear_audition();
    }
    state.target = target;
    Ok(result)
}

fn cut(a: &AudioSlice) -> [f64; 2] {
    let rate = f64::from(a.sample_rate);
    [f64::from(a.from) / rate, f64::from(a.to) / rate]
}
fn clip(wav: &[u8], a: &AudioSlice, from: u32, to: u32) -> Result<Vec<u8>, Error> {
    if a.from > from || from >= to || to > a.to {
        return Err(Error::Invalid);
    }
    let mut reader =
        hound::WavReader::new(std::io::Cursor::new(wav)).map_err(|_| Error::Invalid)?;
    reader.seek(from).map_err(|_| Error::Invalid)?;
    let len = (to - from) as usize;
    let samples = reader
        .samples::<i16>()
        .take(len)
        .map(|x| x.map(|n| f32::from(n) / 32768.))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Error::Invalid)?;
    if samples.len() != len {
        return Err(Error::Conflict);
    }
    Ok(crate::audio::wavio::encode_wav(
        &samples,
        a.sample_rate as i32,
        1,
    ))
}
struct Review {
    current: Arc<AtomicBool>,
    id: String,
    rev: u64,
    src: Source,
    sample: PerformanceSample,
    retained: bool,
    text: String,
    words: Vec<(String, f64, f64)>,
    anchors: Vec<Anchor>,
    // Ephemeral evidence for precisely this verified source/trim, never a
    // durable decision or an editable client field. None = not evaluated.
    source_pause: Option<Option<crate::performance::prosody_qc::source_pause::SourcePause>>,
    pause_unverified: bool,
    pause_cores: Vec<[u32; 2]>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Anchor {
    kind: String,
    selection: Focus,
    audio_frame: u32,
}

// A queued renderer can retain an Arc to an earlier Prepared even after a
// correction. Invalidate its witness before publishing the replacement ID.
impl Drop for Review {
    fn drop(&mut self) {
        self.current.store(false, Ordering::Release)
    }
}
impl Review {
    fn check(&self, s: &Scope, v: &Value) -> Result<(), Error> {
        if self.rev != s.expected_revision
            || self.id != field(v, "review")?
            || self.src.block != field(v, "block")?
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    fn verified_audio(&self, st: &AppState, e: &Editor, s: &Scope) -> Result<Vec<u8>, Error> {
        let (sample, wav) = audio(st, e, s, &self.src.block, &self.sample.id, self.retained)?;
        if sample != self.sample {
            return Err(Error::Conflict);
        }
        Ok(wav)
    }
    fn comparison(&self) -> Result<align::Comparison, Error> {
        let bounds = Some(cut(&self.sample.audio));
        align::compare(&self.src.projection, &self.words, bounds, bounds).map_err(invalid)
    }
    fn view(&self, s: &Scope) -> Result<Value, Error> {
        let c = self.comparison()?;
        let mut issues = Vec::new();
        if c.ambiguous {
            issues.push("ambiguousAnchor")
        } else if !c.exact() {
            issues.push("differentLine")
        }
        if self.sample.sample_lang != self.src.seed.language_plan.speech_lang.effective {
            issues.push("wrongLanguage")
        }
        let editable =
            !self.retained && issues.is_empty() && c.presentation_edit(&self.text, &self.text);
        let mut timings = Vec::new();
        // Expansions and Han words share endpoints. Show one reviewed interval per
        // indivisible word group; never invent subword timing by interpolation.
        let mut groups: Vec<([u32; 2], usize, usize, bool)> = Vec::new();
        for change in c.changes {
            let (Some(span), Some(index)) = (change.source, change.word) else {
                continue;
            };
            let matched = change.edit == align::Edit::Match;
            if let Some((prev, _, last, ok)) = groups.last_mut() {
                if prev[1] > span[0] || *last == index {
                    prev[1] = prev[1].max(span[1]);
                    *last = index;
                    *ok &= matched;
                    continue;
                }
            }
            groups.push((span, index, index, matched));
        }
        let rate = self.sample.audio.sample_rate;
        for ([from, to], left, right, ok) in groups {
            let expected =
                scalar_slice(&self.src.projection.source, [from, to]).map_err(invalid)?;
            let [a,b] = align::reported_frames([self.words[left].1,self.words[right].2],rate)
                .ok_or_else(|| Error::Sample("ambiguous_alignment".into()))?;
            timings.push(json!({"id":format!("{left}:{right}"),"expected":{"from":from,"to":to,"expected":expected},
                "from":a,"to":b,"required":true,"status":if ok{"matched"}else{"different"}}));
        }
        Ok(
            json!({"id":self.id,"reading":self.src.seed.reading.selected,"projectId":s.pid,
            "blockId":self.src.block,"revision":self.rev,"audio":self.sample.audio,
            "transcript":self.text,"timings":timings,"issues":issues,"canEditTranscript":editable}),
        )
    }
}

// Use the asset's native bytes for all integrity checks; only a bounded working
// copy of the requested cut goes to ASR. No user-supplied file path is opened.
fn audio(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    bid: &str,
    id: &str,
    retained: bool,
) -> Result<(PerformanceSample, Vec<u8>), Error> {
    e.check()?;
    if retained {
        let data = retained::load_retained(&st.workspace, &s.pid, bid, id, s.expected_revision)
            .map_err(plans::failure)?;
        return Ok((data.sample, data.wav));
    }
    let draft = e.draft.lock().map_err(|_| Error::Busy)?;
    let d = draft
        .as_ref()
        .filter(|d| {
            d.revision == s.expected_revision
                && d.sample.id == id
                && d.sample.purpose == Purpose::Line
                && d.target.as_deref() == Some(bid)
        })
        .ok_or(Error::Conflict)?;
    // Capture confirmation takes the capture lock before the draft lock.
    // Release the draft before looking up session audio in that same capture.
    let sample = d.sample.clone();
    let project = (sample.storage == Storage::Project).then(|| d.wav.clone());
    drop(draft);
    let wav = match sample.storage {
        Storage::Project => project.ok_or(Error::Conflict)?,
        Storage::Session => e
            .capture
            .listen(s, sample.asset_id.as_deref().ok_or(Error::Conflict)?)
            .map_err(super::sample)?,
        Storage::Parameters => return Err(Error::Invalid),
    };
    storage::check_wav(&sample, &wav).map_err(|_| Error::Conflict)?;
    Ok((sample, wav))
}

pub(super) async fn analyze(
    st: AppState,
    e: Arc<Editor>,
    s: Scope,
    v: Value,
    retained: bool,
) -> Result<Value, Error> {
    let bid = field(&v, "block")?.to_owned();
    let id = field(&v, "sample_id")?.to_owned();
    let profile = field(&v, "profile")?.to_owned();
    let check_st = st.clone();
    let check_s = s.clone();
    let check_e = e.clone();
    let (src, sample, code, token, permit) = blocking(move || {
        check_e.check()?;
        let permit = check_e.line.lock().map_err(|_| Error::Busy)?.admit()?;
        let (sample, _) = audio(&check_st, &check_e, &check_s, &bid, &id, retained)?;
        if !sample.consent {
            return Err(Error::Conflict);
        }
        let src = source(
            &check_st,
            &check_s,
            &bid,
            &profile,
            Some(&sample.sample_lang),
        )?;
        if sample.reading.as_ref() != Some(&src.seed.reading.selected) {
            return Err(Error::Conflict);
        }
        let code = src
            .seed
            .language_plan
            .speech_lang
            .engine_code
            .clone()
            .ok_or(Error::Invalid)?;
        let paths = api::paths(&check_st);
        render::check_recognizer(&paths.repo_root, &paths.models_root, &code)?;
        let token = sid();
        let _guard = check_e.live()?;
        let mut state = check_e.line.lock().map_err(|_| Error::Busy)?;
        if !retained
            && !state
                .draft
                .as_ref()
                .is_some_and(|(rev, b, k)| *rev == check_s.expected_revision && *b == src.block && *k == sample.id)
        {
            return Err(Error::Conflict);
        }
        check_e.clear_audition();
        state.review = None;
        state.pending = Some(token.clone());
        Ok((src, sample, code, token, permit))
    })
    .await?;
    let meta = jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&s.pid));
    let state = st.clone();
    let run: jobs::JobFn = Box::new(move |_| {
        let _permit = permit;
        let active = || {
            jobs::check_cancelled()?;
            e.check().map_err(|_| "acting_conflict")?;
            if e.line.lock().map_err(|_| "acting_busy")?.pending.as_ref() != Some(&token) {
                return Err("acting_conflict".to_owned());
            }
            Ok(())
        };
        active()?;
        current(&state, &s).map_err(|_| "acting_conflict")?;
        // No PCM or path in queued state. Re-read under current authority at
        // execution, even when the file changed without a revision update.
        let pcm = {
            let (checked, wav) = audio(&state, &e, &s, &src.block, &sample.id, retained)
                .map_err(|_| "acting_conflict")?;
            if checked != sample {
                return Err("acting_conflict".into());
            }
            let a = &sample.audio;
            clip(&wav, a, a.from, a.to).map_err(|_| "acting_conflict")?
        };
        active()?;
        let dir = tempfile::tempdir().map_err(|_| "acting_store_failed")?;
        let path = dir.path().join("cut.wav");
        std::fs::write(&path, pcm).map_err(|_| "acting_store_failed")?;
        let (text, words) =
            engine::line_words(&api::paths(&state), &path, &code, cut(&sample.audio))
                .map_err(render::job_error)?;
        drop(dir);
        active()?;
        if text.trim().is_empty() || text.len() > 64 * 1024 || words.len() > 4096 {
            return Err("acting_asr_failed".into());
        }
        let mut review = Review {
            current: Arc::new(AtomicBool::new(true)),
            id: sid(),
            rev: s.expected_revision,
            src,
            sample,
            retained,
            text,
            words,
            anchors: vec![], source_pause: None, pause_unverified: false, pause_cores: vec![],
        };
        let comparison = review.comparison().map_err(|_| "ambiguous_alignment")?;
        if retained {
            let stored = review
                .sample
                .transcript
                .as_ref()
                .filter(|t| t.confirmed)
                .ok_or("transcription_requires_recheck")?;
            if stored.text != review.text {
                if !comparison.presentation_edit(&review.text, &stored.text) {
                    return Err("transcription_requires_recheck".into());
                }
                review.text = stored.text.clone();
            }
        }
        let _guard = e.live().map_err(|_| "acting_conflict")?;
        current(&state, &s).map_err(|_| "acting_conflict")?;
        review
            .verified_audio(&state, &e, &s)
            .map_err(|_| "acting_conflict")?;
        active()?;
        let mut line = e.line.lock().map_err(|_| "acting_busy")?;
        if line.pending.as_ref() != Some(&token) {
            return Err("acting_conflict".into());
        }
        let result = json!({"review":review.id});
        line.pending = None;
        line.review = Some(review);
        Ok(result)
    });
    st.jobs
        .enqueue(meta, run)
        .await
        .map(|job_id| json!({"job_id":job_id}))
        .map_err(|_| Error::Busy)
}

pub(super) fn listen(st: &AppState, e: &Editor, s: &Scope, v: &Value) -> Result<Vec<u8>, Error> {
    let _guard = e.live()?;
    current(st, s)?;
    let state = e.line.lock().map_err(|_| Error::Busy)?;
    let review = state.review.as_ref().ok_or(Error::Conflict)?;
    review.check(s, v)?;
    let wav = review.verified_audio(st, e, s)?;
    let frame = |k: &str| {
        v[k].as_u64()
            .and_then(|x| u32::try_from(x).ok())
            .ok_or(Error::Invalid)
    };
    let result = clip(&wav, &review.sample.audio, frame("from")?, frame("to")?)?;
    e.check()?;
    Ok(result)
}
const PAUSE_UNVERIFIED: &str = "source_pause_unverified";
fn recheck(r: &mut Review, s: &Scope, v: &Value, wav: &[u8], editor: &Editor) -> Result<Value, Error> {
    let view = r.view(s)?;
    let required = view["timings"].as_array().ok_or(Error::Invalid)?;
    let proposed = v["timings"].as_array().ok_or(Error::Invalid)?;
    let text = v["transcript"].as_str().ok_or(Error::Invalid)?;
    if required.len() != proposed.len()
        || required
            .iter()
            .zip(proposed)
            .any(|(old, new)| *new != json!({"id":old["id"],"from":old["from"],"to":old["to"]}))
    {
        return Err(Error::Sample("transcription_requires_recheck".into()));
    }
    let anchors: Vec<Anchor> =
        serde_json::from_value(v["anchors"].clone()).map_err(|_| Error::Invalid)?;
    let mut last = None;
    let mut cores = Vec::new();
    let c = r.comparison()?;
    if text != r.text && (r.retained || !anchors.is_empty() || !c.presentation_edit(&r.text, text))
    {
        return Err(Error::Sample("transcription_requires_recheck".into()));
    }
    let a = &r.sample.audio;
    for anchor in &anchors {
        let f = &anchor.selection;
        if !matches!(anchor.kind.as_str(), "pause" | "focus")
            || anchor.audio_frame < a.from
            || anchor.audio_frame > a.to
        {
            return Err(Error::Invalid);
        }
        f.check(&r.src.projection.source).map_err(invalid)?;
        if anchor.kind == "pause" {
            if last.is_some_and(|(i, t)| f.to <= i || anchor.audio_frame <= t) {
                return Err(Error::Invalid);
            }
            c.boundary(
                f.to,
                Some(f64::from(anchor.audio_frame) / f64::from(a.sample_rate)),
                Some(cut(a)),
            )
            .map_err(invalid)?;
            // Only a point on an exact neighbouring ASR pair may be checked
            // acoustically. The lexical clock alone is not proof of silence.
            let intervals = c.pause_word_frames(&r.src.projection, &r.words, f.to, a.sample_rate);
            let measured = intervals.and_then(|(left, right, gap)| {
                // Word and gap are shrunk independently. Do not enlarge the
                // fractional gap by reusing the inward ends of the words.
                if !(gap[0]..gap[1]).contains(&anchor.audio_frame) { return None; }
                let evidence = r.source_pause.get_or_insert_with(|| {
                    crate::performance::prosody_qc::source_pause::SourcePause::read(
                        wav, a.sample_rate, a.from, a.to, || editor.check().is_err(),
                    )
                });
                evidence.as_ref()?.core(left, right, gap, anchor.audio_frame)
            });
            editor.check()?;
            let Some(core) = measured else {
                // Keep the recording and its timings available for listening.
                // Cancel the previous transient render authority until the
                // user rechecks a different point or removes this marker.
                r.current.store(false, Ordering::Release);
                r.current = Arc::new(AtomicBool::new(true));
                r.anchors.clear();
                r.pause_cores.clear();
                r.pause_unverified = true;
                editor.clear_audition();
                *editor.ticket.lock().map_err(|_| Error::Busy)? = None;
                return Err(Error::Sample(PAUSE_UNVERIFIED.into()));
            };
            cores.push(core);
            last = Some((f.to, anchor.audio_frame));
        } else {
            r.src.projection.checked_line_focus(f).map_err(invalid)?;
            if !c.contains_focus(f, a.sample_rate, anchor.audio_frame) {
                return Err(Error::Sample("ambiguous_alignment".into()));
            }
        }
    }
    r.current.store(false, Ordering::Release);
    r.current = Arc::new(AtomicBool::new(true));
    r.text = text.to_owned();
    r.anchors = anchors;
    r.pause_unverified = false;
    r.pause_cores = cores;
    r.id = sid();
    r.view(s)
}

// Seal only the server-recognized timing snapshot. Manual anchors can constrain a
// verified gap, not turn missing or mismatched lexical evidence into a match.
fn prove(
    r: &Review,
    now: &Source,
    p: &project::SpeechProject,
    s: &Scope,
    wav: &[u8],
) -> Result<(PerformanceSample, LineReviewEvidence), Error> {
    let seed = &r.src.seed;
    if now.seed.reading != seed.reading
        || now.seed.language_plan != seed.language_plan
        || now.projection.map != r.src.projection.map
        || now.voice != r.src.voice
    {
        return Err(Error::Conflict);
    }
    let mut confirmed = r.sample.clone();
    let a = &confirmed.audio;
    if !r.retained {
        confirmed.transcript = Some(Transcript {
            text: r.text.clone(),
            rev: 1,
            confirmed: true,
        });
        confirmed.segments = vec![AudioSegment {
            from: a.from,
            to: a.to,
            sample_lang: confirmed.sample_lang.clone(),
            confirmed: true,
        }];
    }
    // Redacted imports and changed ASR readings cannot inherit an earlier review.
    let t = confirmed
        .transcript
        .as_ref()
        .filter(|t| t.confirmed && t.text == r.text)
        .ok_or_else(|| Error::Sample("transcription_requires_recheck".into()))?;
    let checked_context = LineReviewContext {
        project_id: s.pid.clone(),
        block_id: r.src.block.clone(),
        sample_id: r.sample.id.clone(),
        sample_rev: r.sample.rev,
        audio: r.sample.audio.clone(),
        transcript_rev: t.rev,
        transcript_digest: digest(&r.text),
        original: seed.reading.original.clone(),
        selected: seed.reading.selected.clone(),
        prepared_digest: seed.reading.prepared_digest.clone(),
        language_plan_digest: line_language_plan_digest(&seed.language_plan).map_err(invalid)?,
        language_plan_rev: r.rev,
    };
    let current = retained::review_context(
        p,
        &s.pid,
        &r.src.block,
        s.expected_revision,
        &confirmed,
        Some(&now.seed),
    )
    .map_err(plans::failure)?;
    let anchors = r
        .anchors
        .iter()
        .filter(|x| x.kind == "pause")
        .map(|x| {
            (
                x.selection.to,
                Some(f64::from(x.audio_frame) / f64::from(a.sample_rate)),
            )
        })
        .collect::<Vec<_>>();
    let langs = [confirmed.sample_lang.as_str()];
    let bounds = Some(cut(a));
    let (evidence, _) = align::witness(align::WitnessInput {
        projection: &now.projection,
        plan: &now.seed.language_plan,
        reading: &now.seed.reading,
        sample: &confirmed,
        context: &current,
        checked_context: &checked_context,
        wav,
        checked: align::CheckedLine {
            sample: &confirmed,
            reading: &seed.reading,
            words: &r.words,
            cut: bounds,
        },
        review: align::Review {
            languages: &langs,
            pronunciation_confirmed: true,
            anchors: &anchors,
            current_cut: bounds,
        },
    })
    .map_err(|f| match f.status {
        Status::Inapplicable => Error::Sample(
            json!(f.outcome.status)
                .as_str()
                .unwrap_or("unavailable")
                .to_owned(),
        ),
        other => invalid(other),
    })?;
    let evidence = evidence.with_source_pauses(&r.pause_cores).map_err(invalid)?;
    Ok((confirmed, evidence))
}

pub(super) fn replay(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    op: &str,
    v: &Value,
    receipt: Value,
) -> Result<Value, Error> {
    let _guard = e.live()?;
    let project = current(st, s)?;
    let state = e.line.lock().map_err(|_| Error::Busy)?;
    let review = state.review.as_ref().ok_or(Error::Conflict)?;
    // A failed pause check keeps the review ID for listening and correction,
    // but revokes the checked view and plan receipts for that ID.
    if review.pause_unverified || !review.current.load(Ordering::Acquire) {
        return Err(Error::Conflict);
    }
    let result = match op {
        "line/plan" => {
            review.check(s, v)?;
            if !review.retained {
                return Err(Error::Conflict);
            }
            let plan_id = receipt["plan"]["id"].as_str().ok_or(Error::Conflict)?;
            let ticket = e
                .ticket
                .lock()
                .map_err(|_| Error::Busy)?
                .as_ref()
                .filter(|t| t.plan.id == plan_id)
                .cloned()
                .ok_or(Error::Conflict)?;
            let paths = api::paths(st);
            render::check_similarity(&paths.models_root, &project, &ticket)?;
            ticket
                .verify_retained_line_replay(
                    &paths,
                    &s.pid,
                    &review.src.block,
                    &project,
                    s.expected_revision,
                )
                .map_err(|_| Error::Conflict)?;
            receipt
        }
        "line/recheck" => {
            // The receipt names the resulting review, not the old input ID.
            review.check(
                s,
                &json!({"block": v["block"], "review": receipt["review"]}),
            )?;
            review.verified_audio(st, e, s)?;
            review.view(s)?
        }
        _ => return Err(Error::Invalid),
    };
    // An ordinary project save can occur outside this editor's lease while
    // the checks run. Do not reload the book and dictionary just to see it.
    if crate::app::revision(&s.pid) != s.expected_revision {
        return Err(Error::Conflict);
    }
    e.check()?;
    Ok(result)
}

pub(super) fn check_style_replay(st: &AppState, e: &Editor, s: &Scope, v: &Value, response: &Value) -> Result<(), Error> {
    current(st, s)?;
    e.check()?;
    let state = e.line.lock().map_err(|_| Error::Busy)?;
    let review = state.review.as_ref().ok_or(Error::Conflict)?;
    review.check(s, v)?;
    style_measure::check_replay(e, &state, review, response)
}

pub(super) fn dispatch(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    op: &str,
    v: &Value,
) -> Result<Value, Error> {
    if op == "line/reading" {
        return reading(st, e, s, v);
    }
    if op == "line/rhythm-proposals" {
        return rhythm_proposals::dispatch(st, e, s, v);
    }
    let mut state = e.line.lock().map_err(|_| Error::Busy)?;
    if op == "line/style-measure" {
        return style_measure::dispatch(st, e, s, v, &mut state);
    }
    let r = state.review.as_mut().ok_or(Error::Conflict)?;
    r.check(s, v)?;
    let wav = r.verified_audio(st, e, s)?;
    match op {
        "line/result" => return r.view(s),
        "line/recheck" => {
            let result = recheck(r, s, v, &wav, e)?;
            e.clear_audition();
            *e.ticket.lock().map_err(|_| Error::Busy)? = None;
            return Ok(result);
        }
        "line/retain"
            if !r.retained && r.sample.storage == Storage::Project && v["confirmed"] == true => {}
        "line/retain" => return Err(Error::Forbidden),
        "line/plan" | "line/audition/plan" if r.pause_unverified => { return Err(Error::Sample(PAUSE_UNVERIFIED.into())); }
        "line/plan" if r.retained => {}
        "line/audition/plan" if !r.retained && r.sample.storage == Storage::Session => {}
        "line/audition/plan" => return Err(Error::Forbidden),
        "line/plan" => return Err(Error::Sample("line_retention_required".into())),
        _ => return Err(Error::Missing),
    }
    if v["language"] != true || v["pronunciation"] != true {
        return Err(Error::Sample("pronunciation_required".into()));
    }
    let bid = &r.src.block;
    let mut now = source(st, s, bid, &r.src.profile, Some(&r.sample.sample_lang))?;
    let project = current(st, s)?;
    let (sample, evidence) = prove(r, &now, &project, s, &wav)?;
    e.check()?;
    if op == "line/retain" {
        let revision = retained::persist_reviewed(
            &st.workspace,
            &s.pid,
            bid,
            s.expected_revision,
            &sample,
            &wav,
            &evidence,
            Some(&now.seed),
        )
        .map_err(plans::failure)?;
        *e.draft.lock().map_err(|_| Error::Busy)? = None;
        state.review = None;
        state.draft = None;
        return Ok(json!({"revision":revision}));
    }
    let focus: Vec<_> = r
        .anchors
        .iter()
        .filter(|a| a.kind == "focus")
        .map(|a| a.selection.clone())
        .collect();
    if focus.is_empty() && now.opts.binding.focus.as_ref().is_some_and(|f| !f.is_empty()) {
        // A prior textual target is not an explicit audio-frame selection
        // on this review. Preserve the saved binding, but request re-selection.
        return Err(Error::Sample("ambiguous_alignment".into()));
    }
    if !focus.is_empty() {
        if now
            .opts
            .binding
            .focus
            .as_ref()
            .is_some_and(|prior| prior != &focus)
        {
            return Err(Error::Sample("manual_conflict".into()));
        }
        now.opts.binding.focus = Some(focus);
    }
    if op == "line/audition/plan" {
        now.opts.binding.sample = Some(SampleRef {
            id: sample.id.clone(),
            purpose: Purpose::Line,
        });
        let scope = s.clone();
        let cap = e.capture.clone();
        let mut source = sample.clone();
        source.transcript = None; // The capture lease needs only audio identity.
        let asset = source.asset_id.clone().ok_or(Error::Conflict)?;
        let review = r.current.clone();
        let live = review.clone();
        let fresh = Arc::new(move || {
            live.load(Ordering::Acquire)
                && cap
                    .listen(&scope, &asset)
                    .is_ok_and(|wav| storage::check_wav(&source, &wav).is_ok())
                && live.load(Ordering::Acquire)
        });
        let verified = fresh.clone();
        let author = s.pid.clone();
        let expected = sample.clone();
        let proof = engine::SessionLineProof {
            evidence: Arc::new(evidence),
            sample,
            audio: Arc::new(move |_, pid, actual| {
                if pid != author || actual != &expected || !verified() {
                    return Err("performance: stale line source".into());
                }
                Ok(actual.audio.clone())
            }),
        };
        let paths = api::paths(st);
        let mut prepared =
            engine::preview_session_line(&paths, &s.pid, bid, s.expected_revision, now.opts, proof)
                .map_err(plans::failure)?;
        render::check_similarity(&paths.models_root, &project, &prepared)?;
        render::check_installed(&paths, &prepared.plan)?;
        e.check()?;
        prepared.lease = Some(e.closed.clone());
        let plan = &prepared.plan;
        let result = json!({"plan": {"id":plan.id,"route":plan.route,"engine":plan.engine,
            "voiceId":plan.voice_id,"commands":[],"losses":plan.losses},
            "limitations":plan.losses,"canAudition":true,"listenOnly":true});
        let mut ticket = e.ticket.lock().map_err(|_| Error::Busy)?;
        let mut slot = e.audition.lock().map_err(|_| Error::Busy)?;
        e.check()?;
        slot.arm(super::audition::CandidateLease::new(
            s.clone(),
            bid.clone(),
            plan.id.clone(),
            review,
            move || fresh(),
        ));
        *ticket = Some(Arc::new(prepared));
        return Ok(result);
    }

    // This callback is also run under the writer. Never recurse into load_retained.
    let author = s.pid.clone();
    let current = r.current.clone();
    let proof = engine::LineProof {
        evidence: Arc::new(evidence),
        audio: Arc::new(move |paths, pid, actual| {
            use std::io::Read;
            let stale = || "performance: stale line source".to_owned();
            if !current.load(Ordering::Acquire) || author != pid || *actual != sample {
                return Err(stale());
            }
            let path =
                storage::asset_path(&paths.workspace.join(pid), actual).map_err(|_| stale())?;
            let f = std::fs::File::open(path).map_err(|_| stale())?;
            let mut bytes = Vec::new();
            let max = crate::performance::capture::MAX_BYTES;
            f.take(max as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| stale())?;
            if bytes.len() > max {
                return Err(stale());
            }
            storage::check_wav(actual, &bytes).map_err(|_| stale())?;
            if !current.load(Ordering::Acquire) {
                return Err(stale());
            }
            Ok(actual.audio.clone())
        }),
    };
    let paths = api::paths(st);
    let mut prepared = engine::preview_line(
        &paths,
        &s.pid,
        bid,
        s.expected_revision,
        now.opts,
        proof,
    )
    .map_err(plans::failure)?;
    render::check_similarity(&paths.models_root, &project, &prepared)?;
    e.check()?;
    prepared.lease = Some(e.closed.clone());
    let mut safe = prepared.plan.clone();
    safe.provenance.remove("params");
    let result = json!({"plan":safe,"limitations":safe.losses,"canAudition":true});
    *e.ticket.lock().map_err(|_| Error::Busy)? = Some(Arc::new(prepared));
    e.clear_audition();
    Ok(result)
}


pub(super) fn target(
    e: &Editor,
    s: &Scope,
    v: &Value,
    i: &Intent,
) -> Result<Option<String>, Error> {
    match i.purpose {
        Purpose::Style if v.get("target_block").is_none() => Ok(None),
        Purpose::Line if e.line_enabled && i.storage != Storage::Parameters => {
            let bid = field(v, "target_block")?;
            let w = e.line.lock().map_err(|_| Error::Busy)?;
            if !w.target.as_ref().is_some_and(|(rev, block, reading)| {
                *rev == s.expected_revision && block == bid && i.reading.as_ref() == Some(reading)
            }) {
                return Err(Error::Conflict);
            }
            Ok(Some(bid.to_owned()))
        }
        _ => Err(Error::Sample("sample_purpose".into())),
    }
}
pub(super) fn track(e: &Editor, token: &str, target: Option<String>) -> Result<(), Error> {
    if let Some(block) = target {
        let mut state = e.line.lock().map_err(|_| Error::Busy)?;
        let active = e.capture.active_tokens(e.nonce).map_err(sample)?;
        state.assets.retain(|k, _| active.contains(k));
        if active.contains(token) {
            state.assets.insert(token.into(), block);
        }
    }
    Ok(())
}
pub(super) fn check_target(e: &Editor, token: &str, v: &Value) -> Result<Option<String>, Error> {
    let w = e.line.lock().map_err(|_| Error::Busy)?;
    let expected = w.assets.get(token);
    if let Some(b) = expected {
        if !e.line_enabled || field(v, "target_block")? != b {
            return Err(Error::Conflict);
        }
    } else if v.get("target_block").is_some() {
        return Err(Error::Conflict);
    }
    Ok(expected.cloned())
}

#[cfg(test)]
pub(super) fn fixture_review(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    bid: &str,
    profile: &str,
    sample_id: &str,
    retained: bool,
    text: &str,
    words: Vec<(String, f64, f64)>,
) -> Result<Value, Error> {
    let (sample, _) = audio(st, e, s, bid, sample_id, retained)?;
    let src = source(st, s, bid, profile, Some(&sample.sample_lang))?;
    let review = Review {
        current: Arc::new(AtomicBool::new(true)),
        id: sid(),
        rev: s.expected_revision,
        src, sample, retained, text: text.into(), words, anchors: vec![], source_pause: None, pause_unverified: false, pause_cores: vec![],
    };
    let view = review.view(s)?;
    e.line.lock().map_err(|_| Error::Busy)?.review = Some(review);
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIRST: &str = "\u{41c}\u{430}\u{43c}\u{430}";
    const SECOND: &str = "\u{43c}\u{44b}\u{43b}\u{430}";
    const THIRD: &str = "\u{440}\u{430}\u{43c}\u{443}";

    #[test]
    fn tracked_line_assets_prune_cancelled_tokens_without_evicting_live_scopes() {
        let capture = Capture::new();
        let editor = Editor::new(capture.clone(), true);
        let scope = Scope { pid: sid(), owner: editor.nonce, expected_revision: 1 };
        let next = Scope { expected_revision: 2, ..scope.clone() };
        let pcm: Vec<_> = (0..8000).map(|i| (i as f32 * 0.13).sin() * 0.2).collect();
        let wav = crate::audio::wavio::encode_wav(&pcm, 16000, 1);
        let intent = Intent { purpose: Purpose::Line, sample_lang: "ru".into(),
            reading: Some(TextRevision { id: sid(), rev: 1, digest: digest("Fixture") }),
            storage: Storage::Session, consent: true };
        let old = capture.import(scope.clone(), intent.clone(), &wav).unwrap();
        let check = json!({"target_block":"old"});
        track(&editor, &old.asset_id, Some("old".into())).unwrap();
        for _ in 0..16 {
            let current = capture.import(next.clone(), intent.clone(), &wav).unwrap();
            track(&editor, &current.asset_id, Some("new".into())).unwrap();
            assert_eq!(editor.line.lock().unwrap().assets.len(), 2);
            assert_eq!(check_target(&editor, &old.asset_id, &check).unwrap().as_deref(), Some("old"));
            assert!(check_target(&editor, &current.asset_id, &check).is_err());
            capture.cancel(&next, &current.asset_id).unwrap();
        }
        assert!(capture.listen(&scope, &old.asset_id).is_ok());
    }

    #[test]
    fn one_queued_analysis_per_editor_released_even_before_start() {
        let mut w = Workspace::default();
        let permit = w.admit().unwrap();
        let job: jobs::JobFn = Box::new(move |_| {
            drop(permit);
            Ok(json!({}))
        });
        assert!(matches!(w.admit(), Err(Error::Busy)));
        drop(job);
        assert!(w.admit().is_ok());
    }

    // Real capture, projection, comparison, witness and persistence; only ASR
    // timings are synthetic. This is not a model-quality or listening test.
    #[tokio::test]
    async fn reviewed_line_blocks_forged_timing_then_seals_only_explicit_project_retention() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AppState::new(dir.path());
        st.models_root = dir.path().join("no-models");
        st.voices_dir = dir.path().join("fixture-voices");
        std::fs::create_dir_all(&st.voices_dir).unwrap();
        let voice: Vec<_> = (0..48000).map(|i| (i as f32 * 0.03).sin() * 0.2).collect();
        crate::audio::wavio::write_mono_f32(&st.voices_dir.join("fixture.wav"), &voice, 24000)
            .unwrap();
        crate::voices::write_transcript(&st.voices_dir, "fixture", "Original words").unwrap();
        let editor = Editor::new(Capture::new(), true);
        let pid = sid();
        let text = format!("{FIRST} {SECOND} {THIRD}.");
        let mut p = project::from_text("Test", &text, "A");
        p.settings.auto_stress = false;
        p.settings.engine = "qwen3-tts".into();
        p.settings.lang = "ru".into();
        p.settings.voice = Some("fixture".into());
        storage::save(&st.workspace, &pid, &p).unwrap();
        let rev = storage::load_with_revision(&st.workspace, &pid).unwrap().1;
        let bid = p.chapters[0].blocks[0].id.clone();
        let s = Scope {
            pid: pid.clone(),
            owner: editor.nonce,
            expected_revision: rev,
        };
        let src = source(&st, &s, &bid, "ru@1", None).unwrap();
        assert!(src.seed.language_plan.sample_lang.is_none());
        let reading = src.seed.reading.selected.clone();
        let intent = Intent {
            purpose: Purpose::Line,
            sample_lang: "ru".into(),
            reading: Some(reading),
            storage: Storage::Project,
            consent: true,
        };
        // Native source with an actual quiet region between the verified words.
        let signal: Vec<_> = (0..16000).map(|i| if (5120..6400).contains(&i) {
            0.
        } else { (i as f32 * 0.1).sin() * 0.2 }).collect();
        let wav = crate::audio::wavio::encode_wav(&signal, 16000, 1);
        let asset = editor.capture.import(s.clone(), intent, &wav).unwrap();
        let sample = editor
            .capture
            .confirm(
                &s,
                &asset.asset_id,
                [1600, 14400],
                true,
                |sample, wav, _| {
                    *editor.draft.lock().unwrap() = Some(Draft {
                        target: Some(bid.clone()),
                        revision: rev,
                        sample: sample.clone(),
                        wav: wav.to_vec(),
                        signal: None,
                        style: None,
                    });
                    Ok(sample.clone())
                },
            )
            .unwrap();
        let id = sample.id.clone();
        assert!(source(&st, &s, &bid, "ru@1", Some("zh")).is_err());
        let src = source(&st, &s, &bid, "ru@1", Some(&sample.sample_lang)).unwrap();
        assert_eq!(
            src.seed
                .language_plan
                .sample_lang
                .as_ref()
                .unwrap()
                .effective,
            "ru"
        );
        let review = Review {
            current: Arc::new(AtomicBool::new(true)),
            id: sid(),
            rev,
            src,
            sample,
            retained: false,
            text,
            words: vec![
                (FIRST.into(), 0.11, 0.3),
                (SECOND.into(), 0.43, 0.57),
                (THIRD.into(), 0.64, 0.86),
            ],
            anchors: vec![], source_pause: None, pause_unverified: false, pause_cores: vec![],
        };
        let fresh_words = review.words.clone();
        let view = review.view(&s).unwrap();
        assert_eq!(view["issues"], json!([]));
        assert_eq!(view["canEditTranscript"], true);
        assert_eq!(view["timings"][0]["from"], 1760);
        let mut body = json!({"block":bid,"review":review.id,"language":true,"pronunciation":true,"confirmed":true});
        let authority = review.current.clone();
        editor.line.lock().unwrap().review = Some(review);
        let pcm = listen(
            &st,
            &editor,
            &s,
            &json!({"block":bid,"review":body["review"],"from":1760,"to":4800}),
        )
        .unwrap();
        assert_eq!(
            hound::WavReader::new(std::io::Cursor::new(pcm))
                .unwrap()
                .duration(),
            3040
        );
        let mut correction = json!({"block":bid,"review":body["review"],"transcript":view["transcript"],"timings":view["timings"].as_array().unwrap().iter()
            .map(|t|json!({"id":t["id"],"from":t["from"],"to":t["to"]})).collect::<Vec<_>>(),
            "anchors":[{"kind":"pause","selection":view["timings"][0]["expected"],"audioFrame":5600}]});
        correction["timings"][0]["to"] = json!(6000);
        assert!(dispatch(&st, &editor, &s, "line/recheck", &correction).is_err());
        correction["timings"][0]["to"] = json!(4800);
        let anchors = correction["anchors"].take();
        correction["anchors"] = json!([]);
        for hypothesis in [
            format!("{FIRST} {THIRD}."),
            format!("{FIRST} \u{43d}\u{435} {SECOND} {THIRD}."),
            format!("+{FIRST} {SECOND} {THIRD}."),
            format!("{FIRST} {SECOND} {THIRD}?"),
        ] {
            correction["transcript"] = json!(hypothesis);
            assert!(
                matches!(dispatch(&st, &editor, &s, "line/recheck", &correction),Err(Error::Sample(code)) if code=="transcription_requires_recheck")
            );
            assert!(authority.load(Ordering::Acquire));
        }
        let edited = format!("{}  {SECOND} {THIRD}", FIRST.to_lowercase());
        correction["transcript"] = json!(edited);
        let checked = dispatch(&st, &editor, &s, "line/recheck", &correction).unwrap();
        assert_eq!(checked["transcript"], edited);
        assert_eq!(checked["timings"], view["timings"]);
        let op = "line/recheck";
        let request_id = Uuid::new_v4();
        let hash = blake3::hash(&serde_json::to_vec(&correction).unwrap());
        assert!(editor.replay.begin(op, request_id, hash).unwrap().is_none());
        editor
            .replay
            .finish(op.into(), request_id, Ok(checked.clone()))
            .unwrap();
        let receipt = editor.replay.begin(op, request_id, hash).unwrap().unwrap();
        assert_eq!(receipt, json!({"review":checked["id"]}));
        let replay = json!({"block":bid,"review":receipt["review"]});
        assert_eq!(
            dispatch(&st, &editor, &s, "line/result", &replay).unwrap(),
            checked
        );
        assert!(
            editor
                .replay
                .begin(op, request_id, blake3::hash(b"forged"))
                .is_err()
        );
        assert!(!authority.load(Ordering::Acquire));
        correction["anchors"] = anchors;
        correction["review"] = checked["id"].clone();
        let next = dispatch(&st, &editor, &s, "line/recheck", &correction).unwrap();
        assert!(matches!(
            dispatch(&st, &editor, &s, "line/result", &replay),
            Err(Error::Conflict)
        ));
        assert!(!authority.load(Ordering::Acquire));
        assert!(dispatch(&st, &editor, &s, "line/retain", &body).is_err());
        body["review"] = next["id"].clone();
        body["pronunciation"] = json!(false);
        assert!(dispatch(&st, &editor, &s, "line/retain", &body).is_err());
        assert_eq!(
            storage::load_with_revision(&st.workspace, &pid).unwrap().1,
            rev
        );
        body["pronunciation"] = json!(true);
        let saved = dispatch(&st, &editor, &s, "line/retain", &body).unwrap();
        assert_eq!(saved["revision"], rev + 1);
        let persisted = retained::load_retained(&st.workspace, &pid, &bid, &id, rev + 1).unwrap();
        let saved = persisted.sample.transcript.as_ref().unwrap();
        assert!(saved.confirmed);
        assert_eq!(saved.text, edited);
        assert!(editor.line.lock().unwrap().review.is_none());
        assert!(editor.draft.lock().unwrap().is_none());
        // New revision and independent timing snapshot; neither old anchors nor
        // the old ID are accepted. The actual preview uses the character fixture,
        // not this line as voice reference, and loads no model.
        let s = Scope {
            expected_revision: rev + 1,
            ..s
        };
        let src = source(&st, &s, &bid, "ru@1", Some(&persisted.sample.sample_lang)).unwrap();
        let fresh = Review {
            current: Arc::new(AtomicBool::new(true)),
            id: sid(),
            rev: rev + 1,
            src,
            text: saved.text.clone(),
            sample: persisted.sample,
            retained: true,
            words: fresh_words,
            anchors: vec![], source_pause: None, pause_unverified: false, pause_cores: vec![],
        };
        correction["review"] = json!(fresh.id);
        editor.line.lock().unwrap().review = Some(fresh);
        assert!(dispatch(&st, &editor, &s, "line/plan", &body).is_err());
        let reopened = dispatch(&st, &editor, &s, "line/recheck", &correction).unwrap();
        assert_eq!(reopened["canEditTranscript"], false);
        body["review"] = reopened["id"].clone();
        let response = dispatch(&st, &editor, &s, "line/plan", &body).unwrap();
        assert_eq!(response["canAudition"], true);
        assert_eq!(
            response["plan"]["snapshot"]["languagePlan"]["sampleLang"]["effective"],
            "ru"
        );
        assert_eq!(
            storage::load_with_revision(&st.workspace, &pid).unwrap().1,
            rev + 1
        );
        assert!(!st.models_root.exists());
        assert!(
            storage::load(&st.workspace, &pid)
                .unwrap()
                .blocks()
                .all(|b| b.takes.is_empty())
        );

        // A style render is separate from the retained Line input. Its
        // prepared binding must still preserve the reference for Accept.
        let edit = serde_json::from_value(json!({
            "target":"block","mode":"inherit","intensity":0.75,"unlink":false
        })).unwrap();
        let style = crate::speech::acting::style::preview(
            &st.workspace, &pid, &bid, s.expected_revision, edit, None,
        ).unwrap();
        let prepared = render::prepare(&st, &editor, &s, &style, "style", None, None, None).unwrap();
        assert_eq!(prepared.plan.route, Route::TtsStyle);
        assert!(prepared.plan.sample.is_none());
        assert_eq!(prepared.binding().sample.as_ref().unwrap().id, id);
        assert!(!prepared.plan.snapshot.references.iter().any(|hash| {
            hash == &editor.line.lock().unwrap().review.as_ref().unwrap().sample.audio.hash
        }));
    }
}
