//! Advisory only: scoped to this editor's exact generated and saved audio.
use super::*;
use crate::{audio::wavio, engines::audio_jev, speech::acting::raw_take};
use std::path::Path as FsPath;

#[cfg(all(test, windows))]
mod tests;

const MAX_CLIP_SECS: u64 = 24;
const QUESTION_DEADLINE: Duration = Duration::from_secs(30);
const QUESTION_BUDGET: Duration = Duration::from_secs(75);
const UNSURE: &str = "недостаточно данных";
const SYLLABLES: [&str; 8] = [
    "первый слог",
    "второй слог",
    "третий слог",
    "четвёртый слог",
    "пятый слог",
    "шестой слог",
    "седьмой слог",
    "восьмой слог",
];

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Stress {
    Matches,
    Different,
    Unsure,
    #[default]
    NoData,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Observation {
    Clear,
    Weak,
    Unclear,
    Concern,
    Unsure,
    NotApplicable,
    #[default]
    NoData,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Issue {
    Overlong,
    Unavailable,
}

#[derive(Clone, Debug, Default, Serialize)]
struct Side {
    issue: Option<Issue>,
    stress: Stress,
    heard_syllable: Option<usize>,
    prominence: Observation,
    clarity: Observation,
    surroundings: Observation,
}

#[derive(Clone, Debug, Serialize)]
struct Report {
    original: Side,
    candidate: Side,
}

pub(super) struct Advisory {
    run: Uuid,
    result: Option<tokio::sync::oneshot::Receiver<std::result::Result<Value, String>>>,
    report: Option<Report>,
}

pub(super) fn prune(advisory: &mut Option<Advisory>) {
    let Some(a) = advisory else { return };
    let Some(result) = &mut a.result else { return };
    use tokio::sync::oneshot::error::TryRecvError;
    match result.try_recv() {
        Ok(Ok(_)) => a.result = None,
        Ok(Err(_)) | Err(TryRecvError::Closed) => *advisory = None,
        Err(TryRecvError::Empty) => {}
    }
}

struct Review {
    scope: Scope,
    token: Uuid,
    run: Uuid,
}

impl Drop for Review {
    fn drop(&mut self) {
        if let Ok(mut entries) = CACHE.lock() {
            if let Ok(slot) = entry(&mut entries, &self.scope, self.token) {
                if slot
                    .advisory
                    .as_ref()
                    .is_some_and(|a| a.run == self.run && a.report.is_none())
                {
                    slot.advisory = None;
                }
            }
        }
    }
}

fn reserve_review(scope: Scope, token: Uuid, lease: Option<&agent::Lease>) -> Result<Review> {
    let mut entries = cache()?;
    let slot = entry(&mut entries, &scope, token)?;
    if slot.sound.is_none() {
        return Err(Error::stale());
    }
    if slot.advisory.as_ref().is_some_and(|a| a.report.is_none()) {
        return Err(Error::busy());
    }
    if let Some(lease) = lease {
        let grant = lease.grant(slot)?;
        if grant.advisory_started {
            return Err(Error::stale());
        }
        grant.advisory_started = true;
    }
    let run = Uuid::new_v4();
    slot.advisory = Some(Advisory {
        run,
        result: None,
        report: None,
    });
    Ok(Review { scope, token, run })
}

fn no_store(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn current_pair(p: &SpeechPaths, scope: &Scope, token: Uuid) -> Result<(Arc<Plan>, Sound, Bytes)> {
    let (plan, sound) = ready(scope, token)?;
    let project = read_project(p, scope, plan.snapshot)?;
    let original = source_audio(p, scope, &project, &plan)?;
    let mut entries = cache()?;
    entry(&mut entries, scope, token)?;
    Ok((plan, sound, original))
}

fn check_run<'a>(slot: &'a mut Entry, plan: &Arc<Plan>, run: Uuid) -> Result<&'a mut Advisory> {
    if !Arc::ptr_eq(&slot.plan, plan) {
        return Err(Error::stale());
    }
    slot.advisory
        .as_mut()
        .filter(|a| a.run == run)
        .ok_or_else(Error::stale)
}

fn evaluate(
    p: &SpeechPaths,
    review: Review,
    lease: Option<&agent::Lease>,
    inspect: impl FnOnce(&SpeechPaths, &words::ListeningTarget, &Bytes, &Bytes) -> Report,
) -> std::result::Result<Value, String> {
    let Review { scope, token, run } = &review;
    let convert = agent::job_error;
    let (plan, sound, original) = current_pair(p, scope, *token).map_err(convert)?;
    {
        let mut entries = cache().map_err(convert)?;
        let slot = entry(&mut entries, scope, *token).map_err(convert)?;
        agent::check(slot, lease).map_err(convert)?;
        check_run(slot, &plan, *run).map_err(convert)?;
    }
    jobs::check_cancelled()?;
    let report = inspect(p, plan.listening.as_ref().ok_or_else(|| convert(Error::scope()))?, &original, &sound.flac);
    jobs::check_cancelled()?;
    current_pair(p, scope, *token).map_err(convert)?;
    let mut entries = cache().map_err(convert)?;
    let slot = entry(&mut entries, scope, *token).map_err(convert)?;
    agent::check(slot, lease).map_err(convert)?;
    let a = check_run(slot, &plan, *run).map_err(convert)?;
    if let Some(job) = jobs::current() {
        job.begin_commit()?;
    }
    a.report = Some(report);
    // The common job status/events are not a private report channel.
    Ok(json!({"ready":true}))
}

async fn enqueue_review(
    st: &AppState,
    p: SpeechPaths,
    scope: Scope,
    token: Uuid,
    lease: Option<agent::Lease>,
    inspect: impl FnOnce(&SpeechPaths, &words::ListeningTarget, &Bytes, &Bytes) -> Report
        + Send
        + 'static,
) -> Result<Response> {
    let review = reserve_review(scope.clone(), token, lease.as_ref())?;
    let run = review.run;
    let meta = jobs::JobMeta::new(jobs::JobKind::Analyze, Some(&scope.pid));
    let worker = lease.clone();
    Ok(
        match st
            .jobs
            .enqueue_awaitable(
                meta,
                Box::new(move |_| evaluate(&p, review, worker.as_ref(), inspect)),
            )
            .await
        {
            Ok((job_id, receipt)) => {
                {
                    let mut entries = cache()?;
                    if let Ok(slot) = entry(&mut entries, &scope, token) {
                        if let Some(a) = slot.advisory.as_mut().filter(|a| a.run == run) {
                            a.result = Some(receipt);
                        }
                    }
                }
                if let Some(lease) = &lease {
                    lease
                        .attach_job(&st.jobs, &job_id, agent::Work::Advisory)
                        .await?;
                    no_store(json!({"status":"queued","job_id":job_id}))
                } else {
                    no_store(json!({"status":"queued","job_id":job_id,"run":run.to_string()}))
                }
            }
            Err(e) => crate::app::enqueue_error(e),
        },
    )
}

pub(crate) async fn start_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Token>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    let p = super::super::api::paths(&st);
    start(&st, p, scope, token, None).await
}

pub(super) async fn start(
    st: &AppState,
    p: SpeechPaths,
    scope: Scope,
    token: Uuid,
    lease: Option<agent::Lease>,
) -> Result<Response> {
    let available = {
        let p = p.clone();
        let scope = scope.clone();
        tokio::task::spawn_blocking(crate::app::carry(move || {
            let (plan, _, _) = current_pair(&p, &scope, token)?;
            Ok::<_, Error>(
                audio_jev::locally_available(&p.repo_root, &p.models_root)
                    && plan.listening.as_ref().is_some_and(|v| (2..=SYLLABLES.len()).contains(&v.vowels)),
            )
        }))
        .await
        .map_err(|_| Error::join())??
    };
    {
        let mut slots = cache()?;
        let slot = entry(&mut slots, &scope, token)?;
        agent::check(slot, lease.as_ref())?;
        if let Some(result) = slot.advisory.as_ref().filter(|a| a.report.is_some()) {
            return Ok(if lease.is_some() {
                no_store(json!({"status":"ready"}))
            } else {
                no_store(json!({"status":"ready","run":result.run.to_string()}))
            });
        }
        if !available {
            if let Some(lease) = &lease {
                lease.grant(slot)?.advisory_unavailable = true;
            }
            return Ok(no_store(json!({"status":"unavailable"})));
        }
    }
    enqueue_review(st, p, scope, token, lease, local_report).await
}

pub(super) fn agent_status(slot: &Entry) -> Value {
    if let Some(a) = &slot.advisory {
        return match &a.report {
            Some(report) => json!({"status":"ready","report":report}),
            None => json!({"status":"running"}),
        };
    }
    let state = match slot.grant.as_ref() {
        Some(g) if g.advisory_unavailable => "unavailable",
        Some(g) if g.advisory_started => "stopped",
        _ => "not_started",
    };
    json!({"status":state})
}

#[cfg(all(test, windows))]
pub(super) async fn enqueue_agent_fixture(
    st: &AppState,
    p: SpeechPaths,
    scope: Scope,
    token: Uuid,
    lease: agent::Lease,
) -> Result<Response> {
    enqueue_review(
        st,
        p,
        scope,
        token,
        Some(lease),
        |_, _, original, candidate| {
            assert_ne!(original, candidate);
            Report {
                original: Side {
                    stress: Stress::Different,
                    heard_syllable: Some(1),
                    ..Side::default()
                },
                candidate: Side {
                    stress: Stress::Matches,
                    heard_syllable: Some(2),
                    ..Side::default()
                },
            }
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewQuery {
    token: String,
    run: String,
}

pub(crate) async fn result_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<ReviewQuery>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let run = token(&req.run)?;
    let token = token(&req.token)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        let (plan, _, _) = current_pair(&p, &scope, token)?;
        let mut entries = cache()?;
        let a = check_run(entry(&mut entries, &scope, token)?, &plan, run)?;
        let report = a.report.as_ref().ok_or_else(Error::stale)?;
        Ok(json!({"token":token.to_string(),"run":run.to_string(),"revision":plan.snapshot.revision,
            "take":plan.snapshot.take,"report":report}))
    }).await
}

fn whole_wav(bytes: &Bytes, dir: &FsPath) -> std::result::Result<PathBuf, Issue> {
    let unavailable = |_| Issue::Unavailable;
    jobs::check_cancelled().map_err(unavailable)?;
    let (sr, channels, count) = raw_take::flac_streaminfo(bytes.as_ref()).map_err(unavailable)?;
    if channels != 1 || !(8_000..=96_000).contains(&sr) || count < u64::from(sr) / 10 {
        return Err(Issue::Unavailable);
    }
    if count > u64::from(sr) * MAX_CLIP_SECS {
        return Err(Issue::Overlong);
    }
    let id = Uuid::new_v4();
    let flac = dir.join(format!("{id}.flac"));
    let wav = dir.join(format!("{id}.wav"));
    std::fs::write(&flac, bytes).map_err(|_| Issue::Unavailable)?;
    let take = Take {
        duration: count as f64 / f64::from(sr),
        ..Default::default()
    };
    let (pcm, rate) = raw_take::staged_mono_flac(&flac, &take, &drama_ipa::sha256(bytes), &|| {
        jobs::current().is_some_and(|ctl| ctl.is_cancelled())
    })
    .map_err(unavailable)?;
    if pcm.len() as u64 != count || rate != sr || pcm.iter().all(|x| x.abs() < 0.00001) {
        return Err(Issue::Unavailable);
    }
    wavio::write_mono_f32(&wav, &wavio::to_16k(&pcm, sr), 16_000).map_err(unavailable)?;
    Ok(wav)
}

type Ask<'a> = dyn Fn(&FsPath, &str, Value) -> std::result::Result<Value, String> + 'a;

enum Answer {
    Choice(usize),
    Unsure,
    NoData,
}

fn ask(call: &Ask<'_>, wav: &FsPath, prompt: &str, labels: &[&str], deadline: Instant) -> Answer {
    if Instant::now() >= deadline
        || jobs::check_cancelled().is_err()
        || prompt.chars().count() > 600
    {
        return Answer::NoData;
    }
    let input = json!({"decision_type":"choice","criteria":json!(labels).to_string()});
    let Some(value) = call(wav, prompt, input).ok().and_then(|answer| {
        audio_jev::normalize_choice(
            answer.pointer("/custom_schema_output/data/answers/q1")?,
            labels,
        )
    }) else {
        return Answer::NoData;
    };
    if Instant::now() >= deadline || jobs::check_cancelled().is_err() {
        return Answer::NoData;
    }
    let Some(choice) = value["choice"].as_str() else {
        return Answer::NoData;
    };
    let other_tied = |label: &str| {
        label != choice
            && value["probabilities"][label]
                .as_f64()
                .zip(value["probabilities"][choice].as_f64())
                .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
    };
    if choice == UNSURE || labels.iter().any(|s| other_tied(s)) {
        Answer::Unsure
    } else {
        labels
            .iter()
            .position(|v| *v == choice)
            .map_or(Answer::NoData, Answer::Choice)
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Stress,
    Prominence,
    Clarity,
    Surroundings,
}

fn assess_axis(
    call: &Ask<'_>,
    wav: &FsPath,
    target: &words::ListeningTarget,
    deadline: Instant,
    axis: Axis,
    side: &mut Side,
) {
    let prefix = format!(
        "Прослушай реплику целиком: «{}». Цель — слово №{} в двойных скобках. Не угадывай по тексту. ",
        target.line, target.ordinal,
    );
    if matches!(axis, Axis::Stress) {
        let Some(syllables) = SYLLABLES.get(..target.vowels) else {
            return;
        };
        let labels = syllables
            .iter()
            .copied()
            .chain([UNSURE])
            .collect::<Vec<_>>();
        match ask(call, wav, &format!("{prefix}Какой слог в указанном вхождении слышится ударным? Если слово или слог неясны, выбери «недостаточно данных»."), &labels, deadline) {
            Answer::Choice(i) => {
                side.heard_syllable = Some(i + 1);
                side.stress = if i + 1 == target.expected { Stress::Matches } else { Stress::Different };
            }
            Answer::Unsure => side.stress = Stress::Unsure,
            Answer::NoData => {}
        }
        return;
    }
    let question = |instruction: &str, labels: &[&str], negative| match ask(
        call,
        wav,
        &format!("{prefix}{instruction}"),
        labels,
        deadline,
    ) {
        Answer::Choice(0) => Observation::Clear,
        Answer::Choice(1) => negative,
        Answer::Unsure => Observation::Unsure,
        _ => Observation::NoData,
    };
    match axis {
        Axis::Prominence => {
            side.prominence = question(
                "Насколько отчётливо различим ударный слог независимо от того, правильный ли он?",
                &[
                    "ударный слог отчётливо различим",
                    "ударный слог выражен слабо",
                    UNSURE,
                ],
                Observation::Weak,
            )
        }
        Axis::Clarity => {
            side.clarity = question(
                "Насколько отчётливо слышны звуки указанного слова независимо от ударения?",
                &[
                    "звуки слова чётко слышны",
                    "часть звуков трудно разобрать",
                    UNSURE,
                ],
                Observation::Unclear,
            )
        }
        Axis::Surroundings => {
            side.surroundings = if target.other_words {
                question(
                "Есть ли в остальной реплике, включая начало, слышимый пропуск, подмена или неясно звучащее слово? Не оценивай слово в скобках.",
                &["остальные слова различимы", "в остальных словах есть сомнительное место", UNSURE],
                Observation::Concern,
            )
            } else {
                Observation::NotApplicable
            }
        }
        Axis::Stress => unreachable!(),
    }
}

fn assess_pair(
    call: &Ask<'_>,
    original: &std::result::Result<PathBuf, Issue>,
    candidate: &std::result::Result<PathBuf, Issue>,
    target: &words::ListeningTarget,
    deadline: Instant,
) -> Report {
    let init = |wave: &std::result::Result<PathBuf, Issue>| Side {
        issue: wave.as_ref().err().copied(),
        ..Side::default()
    };
    let mut report = Report {
        original: init(original),
        candidate: init(candidate),
    };
    // Spend the budget on identifying the stressed syllable in BOTH takes before
    // asking about clarity, prominence, or the rest of the phrase in either take.
    for axis in [
        Axis::Stress,
        Axis::Prominence,
        Axis::Clarity,
        Axis::Surroundings,
    ] {
        for (wave, side) in [
            (original, &mut report.original),
            (candidate, &mut report.candidate),
        ] {
            if let Ok(wav) = wave {
                assess_axis(call, wav, target, deadline, axis, side);
            }
        }
    }
    report
}

fn local_report(p: &SpeechPaths, target: &words::ListeningTarget, a: &Bytes, b: &Bytes) -> Report {
    let from_issue = |issue| Side {
        issue: Some(issue),
        ..Side::default()
    };
    let unavailable = || from_issue(Issue::Unavailable);
    let Ok(dir) = tempfile::tempdir() else {
        return Report {
            original: unavailable(),
            candidate: unavailable(),
        };
    };
    let original = whole_wav(a, dir.path());
    let candidate = whole_wav(b, dir.path());
    let missing = |wave: &std::result::Result<PathBuf, Issue>| match wave {
        Ok(_) => unavailable(),
        Err(issue) => from_issue(*issue),
    };
    let fallback = || Report {
        original: missing(&original),
        candidate: missing(&candidate),
    };
    if (original.is_err() && candidate.is_err()) || jobs::check_cancelled().is_err() {
        return fallback();
    }
    audio_jev::with_offline_deadline(&p.repo_root, &p.models_root, QUESTION_DEADLINE, |call| {
        let deadline = Instant::now() + QUESTION_BUDGET;
        let bounded = |wav: &FsPath, prompt: &str, options: Value| {
            if deadline.saturating_duration_since(Instant::now()) < QUESTION_DEADLINE {
                return Err(t!("stress-audition-failed"));
            }
            call(wav, prompt, options)
        };
        Ok(assess_pair(
            &bounded, &original, &candidate, target, deadline,
        ))
    })
    .unwrap_or_else(|_| fallback())
}
