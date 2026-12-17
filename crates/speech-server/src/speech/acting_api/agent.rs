//! Scoped, non-executing proposals from MCP to a human editor.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const LIMIT: usize = 256;
const ACTIVE: usize = 24;
const TTL: Duration = Duration::from_secs(600);
const TOMBSTONE: Duration = Duration::from_secs(3600);
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Style,
    Role,
    Scenes,
    Cue,
    Line,
    LinePrivate,
    Reading,
    Batch,
    Blind,
    PairedStyle,
    RestoredHistory,
    Evidence,
    Prosody,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Target {
    mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chapter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    take: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Apply {
    pid: String,
    expected_revision: u64,
    request_id: String,
    target: Target,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusRequest {
    pid: String,
    proposal_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    pid: String,
    expected_revision: u64,
    target: Target,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capabilities {
    pid: String,
    expected_revision: u64,
    bid: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    AwaitingUser,
    Opened,
    Declined,
    Cancelled,
    Expired,
    Stale,
    Closed,
}
impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::AwaitingUser => "awaiting_user",
            Self::Opened => "opened",
            Self::Declined => "declined",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::Stale => "stale",
            Self::Closed => "editor_closed",
        }
    }
}
struct Entry {
    project: String,
    revision: u64,
    request: Uuid,
    id: Uuid,
    target: Target,
    at: Instant,
    phase: Phase,
    editor: Option<(Uuid, Arc<AtomicBool>)>,
    prepared_open: bool,
}
#[derive(Clone, Default)]
pub(crate) struct Proposals(Arc<Mutex<HashMap<Uuid, Entry>>>);
impl Entry {
    fn refresh(&mut self, rev: Option<u64>) {
        if self.phase != Phase::AwaitingUser {
            return;
        }
        if self.at.elapsed() >= TTL {
            self.phase = Phase::Expired;
        } else if rev.is_some_and(|rev| rev != self.revision) {
            self.phase = Phase::Stale;
        } else if self
            .editor
            .as_ref()
            .is_some_and(|(_, x)| x.load(Ordering::Acquire))
        {
            if self.prepared_open {
                // A dead lease could not acknowledge its handoff. Leave a pending
                // proposal available for a fresh editor, without reusing its proof.
                self.editor = None;
                self.prepared_open = false;
            } else {
                self.phase = Phase::Closed;
            }
        }
        if self.phase != Phase::AwaitingUser {
            self.editor = None;
        }
    }
    fn status(&self) -> Value {
        json!({"proposal_id":self.id.to_string(),"status":self.phase.label(),"revision":self.revision})
    }
    fn view(&self) -> Value {
        let mut view = json!(self.target);
        view["proposal_id"] = json!(self.id.to_string());
        view
    }
}
fn id(v: &str) -> Result<Uuid> {
    Uuid::parse_str(v)
        .ok()
        .filter(|u| u.get_version_num() == 4)
        .ok_or(Error::Invalid)
}
fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn get(st: &AppState, pid: &str) -> Result<(project::SpeechProject, u64)> {
    if !project::is_pid(pid) {
        return Err(Error::Invalid);
    }
    storage::load_with_revision(&st.workspace, pid).map_err(|_| Error::Missing)
}
fn revision(st: &AppState, pid: &str, expected: u64) -> Result<project::SpeechProject> {
    let (p, rev) = get(st, pid)?;
    if rev != expected {
        return Err(Error::Conflict);
    }
    Ok(p)
}
fn unavailable(reason: &str) -> Error {
    Error::Sample(reason.into())
}
fn private_line_blocker(p: &project::SpeechProject, b: &project::Block) -> Option<&'static str> {
    if crate::engines::is_cloud(p.engine_of(b)) || b.match_previous || p.settings.timeline {
        return Some("unsupported_mode");
    }
    let binding = p
        .performance
        .iter()
        .flat_map(|perf| perf.bindings.iter().flatten())
        .find(|binding| binding.block_id == b.id)?;
    if binding.mode == crate::performance::types::Mode::Off {
        return Some("manual_conflict");
    }
    // The editor selects its restricted reopen flow from this reference,
    // whether or not the underlying saved asset still passes fresh checks.
    binding.sample.as_ref().map(|sample| match sample.purpose {
        Purpose::Line => "line_private_retained_source",
        _ => "manual_conflict",
    })
}
fn prosody_comparison(b: &project::Block) -> bool {
    let Some(reference) = b.approved_take.or(b.active) else { return false; };
    b.takes.iter().any(|take| take.n == reference && take.text == b.text)
        && b.takes.iter().any(|take| take.n != reference && take.text == b.text)
}

fn validate(p: &project::SpeechProject, t: &Target, line: bool) -> Result<Value> {
    use self::Mode::*;
    let block = matches!(
        t.mode,
        Style
            | Role
            | Cue
            | Line
            | LinePrivate
            | Reading
            | Blind
            | PairedStyle
            | RestoredHistory
            | Evidence
            | Prosody
    );
    let chapter = matches!(t.mode, Scenes | Cue | Batch);
    let take = matches!(t.mode, Blind | RestoredHistory | Evidence);
    let profile = matches!(t.mode, Line | LinePrivate);
    if block != t.bid.is_some()
        || chapter != t.chapter.is_some()
        || take != t.take.is_some()
        || profile != t.profile.is_some()
        || (t.mode == Batch) != t.selected_ids.is_some()
        || t.bid.iter().chain(&t.chapter).any(|s| !name(s))
        || t.take == Some(0)
    {
        return Err(Error::Invalid);
    }
    if profile && (!line || !matches!(t.profile.as_deref(), Some("ru@1" | "zh@1"))) {
        return Err(if line { Error::Invalid } else { Error::Missing });
    }
    let chapter = t
        .chapter
        .as_ref()
        .map(|id| {
            p.chapters
                .iter()
                .find(|ch| &ch.id == id)
                .ok_or(Error::Missing)
        })
        .transpose()?;
    let b = t
        .bid
        .as_ref()
        .map(|id| {
            p.blocks()
                .find(|b| &b.id == id && !b.hidden)
                .ok_or(Error::Missing)
        })
        .transpose()?;
    if let (Some(ch), Some(b)) = (chapter, b) {
        if !ch.blocks.iter().any(|x| x.id == b.id) {
            return Err(Error::Missing);
        }
    }
    if let Some(ids) = &t.selected_ids {
        let ch = chapter.ok_or(Error::Invalid)?;
        let mut unique = std::collections::HashSet::new();
        if ids.is_empty() || ids.len() > 32 || ids.iter().any(|x| !name(x) || !unique.insert(x)) {
            return Err(Error::Invalid);
        }
        if ids
            .iter()
            .any(|id| !ch.blocks.iter().any(|b| &b.id == id && !b.hidden))
        {
            return Err(Error::Missing);
        }
    }
    if let Some(b) = b {
        if crate::engines::is_cloud(p.engine_of(b))
            && !matches!(t.mode, Role | Cue | Blind | Evidence | Reading | Prosody)
        {
            return Err(unavailable("unsupported_mode"));
        }
        if let Some(n) = t.take {
            let candidate = b.takes.iter().find(|x| x.n == n).ok_or(Error::Missing)?;
            if b.approved_take.or(b.active).is_none_or(|prior| prior == n)
                || !crate::speech::acting::managed(p, &b.id, candidate)
                || !super::super::director_review::performance_qc(candidate)
            {
                return Err(unavailable("comparison_unavailable"));
            }
        }
        if t.mode == Prosody && !prosody_comparison(b) {
            return Err(unavailable("comparison_unavailable"));
        }
        if t.mode == Reading && !reading::available_for_handoff(p, b) {
            return Err(unavailable("reading_unavailable"));
        }
        if t.mode == LinePrivate {
            if let Some(code) = private_line_blocker(p, b) {
                return Err(unavailable(code));
            }
        }
        if t.mode == Line {
            let perf = p
                .performance
                .as_ref()
                .ok_or_else(|| unavailable("line_retention_required"))?;
            let binding = perf
                .bindings
                .iter()
                .flatten()
                .find(|x| x.block_id == b.id && x.mode != crate::performance::types::Mode::Off)
                .ok_or_else(|| unavailable("line_retention_required"))?;
            let r = binding
                .sample
                .as_ref()
                .ok_or_else(|| unavailable("line_retention_required"))?;
            if r.purpose != Purpose::Line
                || !perf.samples.iter().flatten().any(|s| {
                    s.id == r.id
                        && s.purpose == Purpose::Line
                        && s.consent
                        && s.storage == Storage::Project
                        && s.availability == Availability::Available
                })
            {
                return Err(unavailable("line_retention_required"));
            }
            if binding.language_plan.as_ref().is_none_or(|lang| {
                t.profile.as_deref()
                    != Some(format!("{}@{}", lang.profile.id, lang.profile.version).as_str())
            }) {
                return Err(unavailable("missing_profile"));
            }
        }
    }
    let protected = b
        .is_some_and(|b| b.review == "approved" || b.approved_take.is_some() || b.pinned.is_some());
    Ok(
        json!({"eligible":true,"protected":protected,"execution":"user_editor","writes_project":false}),
    )
}
fn proposal_update(pid: &str) {
    crate::app::events::publish(json!({"changed":"performance_requests","pid":pid}));
}

pub(crate) fn run(st: &AppState, op: &str, args: Value) -> std::result::Result<Value, String> {
    if !st.acting_at_startup.acting {
        return Err("acting_missing".into());
    }
    run_enabled(st, op, args, st.acting_at_startup.line).map_err(|e| match e {
        Error::Conflict | Error::LeaseExpired => "acting_conflict".into(),
        Error::Busy => "acting_busy".into(),
        Error::Invalid => "acting_invalid".into(),
        Error::Missing => "acting_missing".into(),
        Error::Forbidden => "acting_forbidden".into(),
        Error::Sample(code) => code,
        Error::Unavailable(code) => code.into(),
    })
}
fn run_enabled(st: &AppState, op: &str, args: Value, line_flag: bool) -> Result<Value> {
    let decode = |_| Error::Invalid;
    let map = &st.performance_requests.0;
    match op {
        "caps" => {
            let a: Capabilities = serde_json::from_value(args).map_err(decode)?;
            let p = revision(st, &a.pid, a.expected_revision)?;
            let mut modes = vec![
                Mode::Style,
                Mode::Role,
                Mode::Scenes,
                Mode::Cue,
                Mode::Batch,
                Mode::Blind,
                Mode::PairedStyle,
                Mode::RestoredHistory,
                Mode::Evidence,
            ];
            if line_flag {
                modes.push(Mode::Line);
            }
            let block = a
                .bid
                .as_ref()
                .map(|id| {
                    p.blocks()
                        .find(|b| &b.id == id && !b.hidden)
                        .ok_or(Error::Missing)
                })
                .transpose()?;
            if line_flag && block.is_some_and(|b| private_line_blocker(&p, b).is_none()) {
                modes.push(Mode::LinePrivate);
            }
            if block.is_some_and(prosody_comparison) {
                modes.push(Mode::Prosody);
            }
            if block.is_some_and(|b| reading::available_for_handoff(&p, b)) {
                modes.push(Mode::Reading);
            }
            Ok(
                json!({"revision":a.expected_revision,"modes":modes,"block_exists":block.map(|_|true),
                 "voice_conversion":"unavailable","source_assets":"not_shared","execution":"user_editor"}),
            )
        }
        "preview" => {
            let a: Preview = serde_json::from_value(args).map_err(decode)?;
            let p = revision(st, &a.pid, a.expected_revision)?;
            let mut out = validate(&p, &a.target, line_flag)?;
            if a.target.mode == Mode::Batch {
                // Use the actual chapter planner with no audition authority or
                // candidate checksum assertion. "Ready" is intentionally not
                // available until a person reviews generated goals in GUI.
                let view = crate::speech::chapter_batch::review(
                    &st.workspace,
                    &a.pid,
                    a.target.chapter.as_deref().ok_or(Error::Invalid)?,
                    a.expected_revision,
                    a.target.selected_ids.as_deref().ok_or(Error::Invalid)?,
                    None,
                    &Default::default(),
                    |_| None,
                )
                .map_err(|_| unavailable("chapter_review_required"))?;
                out["rows"] = json!(view.rows);
            }
            if a.target.mode == Mode::Scenes {
                let chapter = a.target.chapter.as_deref().ok_or(Error::Invalid)?;
                let scenes = p
                    .performance
                    .iter()
                    .flat_map(|x| x.scenes.iter().flatten())
                    .filter(|s| s.chapter == chapter)
                    .cloned()
                    .collect::<Vec<_>>();
                let (rev, view) = crate::speech::scene_persistence::preview(
                    &st.workspace,
                    &a.pid,
                    chapter,
                    &scenes,
                )
                .map_err(|_| unavailable("chapter_review_required"))?;
                if rev != a.expected_revision {
                    return Err(Error::Conflict);
                }
                // Raw scene rows include context/intent; emit only the count.
                out["scene_rows"] = json!(json!(view)["rows"].as_array().map_or(0, Vec::len));
            }
            Ok(out)
        }
        "submit" => {
            let a: Apply = serde_json::from_value(args).map_err(decode)?;
            let request = id(&a.request_id)?;
            let (p, rev) = get(st, &a.pid)?;
            let mut all = map.lock().map_err(|_| Error::Busy)?;
            all.retain(|_, x| x.at.elapsed() < TOMBSTONE);
            for x in all.values_mut() {
                x.refresh((a.pid == x.project).then_some(rev));
            }
            if let Some(x) = all
                .values()
                .find(|x| x.project == a.pid && x.request == request)
            {
                return if x.revision == a.expected_revision && x.target == a.target {
                    Ok(x.status())
                } else {
                    Err(Error::Conflict)
                };
            }
            if rev != a.expected_revision {
                return Err(Error::Conflict);
            }
            validate(&p, &a.target, line_flag)?;
            if all.len() >= LIMIT
                || all
                    .values()
                    .filter(|x| x.phase == Phase::AwaitingUser)
                    .count()
                    >= ACTIVE
            {
                return Err(Error::Busy);
            }
            let x = Entry {
                project: a.pid.clone(),
                revision: rev,
                request,
                id: Uuid::new_v4(),
                target: a.target,
                at: Instant::now(),
                phase: Phase::AwaitingUser,
                editor: None,
                prepared_open: false,
            };
            let out = x.status();
            all.insert(x.id, x);
            drop(all);
            proposal_update(&a.pid);
            Ok(out)
        }
        "status" | "cancel" => {
            let a: StatusRequest = serde_json::from_value(args).map_err(decode)?;
            let rev = get(st, &a.pid)?.1;
            let mut all = map.lock().map_err(|_| Error::Busy)?;
            let x = all
                .get_mut(&id(&a.proposal_id)?)
                .filter(|x| x.project == a.pid)
                .ok_or(Error::Missing)?;
            x.refresh(Some(rev));
            let cancelled = op == "cancel" && x.phase == Phase::AwaitingUser;
            if cancelled {
                x.phase = Phase::Cancelled;
                x.editor = None;
            }
            let status = x.status();
            drop(all);
            if cancelled {
                proposal_update(&a.pid);
            }
            Ok(status)
        }
        _ => Err(Error::Missing),
    }
}
pub(super) fn person(st: &AppState, e: &Editor, s: &Scope, op: &str, v: &Value) -> Result<Value> {
    if s.owner != e.nonce {
        return Err(Error::Conflict);
    }
    if op == "agent/respond" {
        // Keep the acknowledgment linearized with every publication, including
        // writers that publish without taking the per-project update lock.
        if !project::is_pid(&s.pid) {
            return Err(Error::Invalid);
        }
        storage::with_revision_snapshot(&st.workspace, &s.pid, |project, revision| {
            if revision != s.expected_revision {
                return Err(Error::Conflict);
            }
            person_checked(st, e, s, op, v, &project)
        })
        .map_err(|_| Error::Missing)?
    } else {
        let p = revision(st, &s.pid, s.expected_revision)?;
        person_checked(st, e, s, op, v, &p)
    }
}

fn person_checked(
    st: &AppState,
    e: &Editor,
    s: &Scope,
    op: &str,
    v: &Value,
    p: &project::SpeechProject,
) -> Result<Value> {
    e.check()?;
    let mut all = st.performance_requests.0.lock().map_err(|_| Error::Busy)?;
    all.retain(|_, x| x.at.elapsed() < TOMBSTONE);
    if op == "agent/list" {
        let mut rows = Vec::new();
        for x in all.values_mut().filter(|x| x.project == s.pid) {
            x.refresh(Some(s.expected_revision));
            if x.phase != Phase::AwaitingUser
                || x.editor.as_ref().is_some_and(|(k, _)| *k != e.scope_key)
                || validate(p, &x.target, e.line_enabled).is_err()
            {
                continue;
            }
            x.editor = Some((e.scope_key, e.closed.clone()));
            rows.push(x.view());
        }
        rows.sort_by(|a, b| a["proposal_id"].as_str().cmp(&b["proposal_id"].as_str()));
        return Ok(json!({"requests":rows}));
    }
    let choice = field(v, "decision")?;
    let x = all
        .get_mut(&id(field(v, "proposal_id")?)?)
        .filter(|x| x.project == s.pid)
        .ok_or(Error::Missing)?;
    x.refresh(Some(s.expected_revision));
    if x.phase != Phase::AwaitingUser || x.editor.as_ref().is_none_or(|(k, _)| *k != e.scope_key) {
        return Err(Error::Conflict);
    }
    let result = match choice {
        "prepare_open" => {
            validate(p, &x.target, e.line_enabled)?;
            e.check()?;
            x.prepared_open = true;
            return Ok(json!({"status":x.phase.label(),"request":x.view()}));
        }
        "ack_open" if x.prepared_open => {
            validate(p, &x.target, e.line_enabled)?;
            e.check()?;
            x.phase = Phase::Opened;
            Value::Null
        }
        "ack_open" => return Err(Error::Conflict),
        "decline" => {
            x.phase = Phase::Declined;
            Value::Null
        }
        _ => return Err(Error::Invalid),
    };
    x.editor = None;
    x.prepared_open = false;
    Ok(json!({"status":x.phase.label(),"request":result}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reading_handoff_is_eligible_for_one_block_and_never_opens_or_mutates_reading() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let pid = Uuid::new_v4().simple().to_string();
        let mut p = project::from_text("Synthetic", "Only the human should see this.", "A");
        let bid = p.chapters[0].blocks[0].id.clone();
        let mut legacy = p.chapters[0].blocks[0].clone();
        legacy.id = "unmanaged".into();
        p.chapters[0].blocks.push(legacy);
        p.performance = Some(
            serde_json::from_value(json!({"schema":1,"bindings":[{
                "schema":1,"blockId":bid,"mode":"inherit"
            }]}))
            .unwrap(),
        );
        storage::save(&st.workspace, &pid, &p).unwrap();
        let rev = get(&st, &pid).unwrap().1;
        let has_mode = |bid: Option<&str>| {
            let mut args = json!({"pid":pid,"expected_revision":rev});
            if let Some(bid) = bid {
                args["bid"] = json!(bid);
            }
            let caps = run_enabled(&st, "caps", args, false).unwrap();
            assert!(!caps.to_string().contains("Only the human"));
            caps["modes"]
                .as_array()
                .unwrap()
                .contains(&json!("reading"))
        };
        assert!(!has_mode(None));
        assert!(!has_mode(Some("unmanaged")));
        assert!(has_mode(Some(&bid)));

        let target = json!({"mode":"reading","bid":bid});
        let preview = |target: Value| {
            run_enabled(
                &st,
                "preview",
                json!({"pid":pid,"expected_revision":rev,"target":target}),
                false,
            )
        };
        assert!(matches!(
            preview(json!({"mode":"reading"})),
            Err(Error::Invalid)
        ));
        assert!(matches!(
            preview(json!({"mode":"reading","bid":"missing"})),
            Err(Error::Missing)
        ));
        assert!(
            matches!(preview(json!({"mode":"reading","bid":"unmanaged"})),
            Err(Error::Sample(code)) if code == "reading_unavailable")
        );
        for (field, value) in [
            ("text", json!("private")),
            ("profile", json!("ru@1")),
            ("confirmed", json!(true)),
            ("plan_id", json!("fake")),
        ] {
            let mut invalid = target.clone();
            invalid[field] = value;
            assert!(matches!(preview(invalid), Err(Error::Invalid)));
        }
        let mut protected = p.clone();
        protected.chapters[0].blocks[0].review = "approved".into();
        let typed: Target = serde_json::from_value(target.clone()).unwrap();
        assert!(matches!(validate(&protected, &typed, false),
            Err(Error::Sample(code)) if code == "reading_unavailable"));
        assert_eq!(
            preview(target.clone()).unwrap(),
            json!({
                "eligible":true,"protected":false,"execution":"user_editor","writes_project":false
            })
        );

        let submitted = run_enabled(&st, "submit", json!({
            "pid":pid,"expected_revision":rev,"target":target,"request_id":Uuid::new_v4().to_string()
        }), false).unwrap();
        let id = &submitted["proposal_id"];
        assert_eq!(
            submitted,
            json!({"proposal_id":id,"status":"awaiting_user","revision":rev})
        );
        let editor = Editor::new(Capture::new(), false);
        let scope = Scope {
            pid: pid.clone(),
            expected_revision: rev,
            owner: editor.nonce,
        };
        let listed = person(&st, &editor, &scope, "agent/list", &json!({})).unwrap();
        let private_destination = json!({"proposal_id":id,"mode":"reading","bid":bid});
        assert_eq!(listed, json!({"requests":[private_destination]}));
        let acknowledge = json!({"proposal_id":id,"decision":"ack_open"});
        assert!(person(&st, &editor, &scope, "agent/respond", &acknowledge).is_err());
        let prepared = person(
            &st,
            &editor,
            &scope,
            "agent/respond",
            &json!({"proposal_id":id,"decision":"prepare_open"}),
        )
        .unwrap();
        assert_eq!(
            prepared,
            json!({"status":"awaiting_user","request":private_destination})
        );
        let opened = person(&st, &editor, &scope, "agent/respond", &acknowledge).unwrap();
        assert_eq!(opened, json!({"status":"opened","request":null}));
        assert_eq!(
            run_enabled(&st, "status", json!({"pid":pid,"proposal_id":id}), false).unwrap(),
            json!({"proposal_id":id,"status":"opened","revision":rev})
        );
        assert_eq!(get(&st, &pid).unwrap().1, rev);
        assert!(st.jobs.list(None).await.is_empty());
    }

    #[tokio::test]
    async fn proposal_lifecycle_is_scoped_to_revision_editor_and_unguessable_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let p = project::from_text("Synthetic", "Private test text.", "A");
        let pid = Uuid::new_v4().simple().to_string();
        storage::save(&st.workspace, &pid, &p).unwrap();
        let rev = get(&st, &pid).unwrap().1;
        let bid = &p.chapters[0].blocks[0].id;
        let mut args = json!({"pid":pid,"expected_revision":rev,"request_id":Uuid::new_v4().to_string(),"target":{"mode":"style","bid":bid}});
        let out = run_enabled(&st, "submit", args.clone(), false).unwrap();
        assert_eq!(out["status"], "awaiting_user");
        assert_eq!(
            out,
            run_enabled(&st, "submit", args.clone(), false).unwrap()
        );
        args["target"]["mode"] = json!("role");
        assert!(matches!(
            run_enabled(&st, "submit", args.clone(), false),
            Err(Error::Conflict)
        ));
        let a = Editor::new(Capture::new(), false);
        let b = Editor::new(Capture::new(), false);
        let scope = Scope {
            pid: pid.clone(),
            expected_revision: rev,
            owner: a.nonce,
        };
        let agent = |op: &str| {
            run_enabled(
                &st,
                op,
                json!({"pid":pid,"proposal_id":out["proposal_id"]}),
                false,
            )
        };
        let picked = person(&st, &a, &scope, "agent/list", &json!({})).unwrap();
        assert_eq!(picked["requests"][0]["bid"], *bid);
        assert!(!picked.to_string().contains("Private test text"));
        let other = Scope {
            owner: b.nonce,
            ..scope.clone()
        };
        assert_eq!(
            person(&st, &b, &other, "agent/list", &json!({})).unwrap()["requests"],
            json!([])
        );
        let reply = json!({"proposal_id":out["proposal_id"],"decision":"prepare_open"});
        let ack = json!({"proposal_id":out["proposal_id"],"decision":"ack_open"});
        assert!(person(&st, &a, &scope, "agent/respond", &ack).is_err());
        let prepared = person(&st, &a, &scope, "agent/respond", &reply).unwrap();
        assert_eq!(prepared["status"], "awaiting_user");
        assert_eq!(prepared["request"], picked["requests"][0]);
        assert_eq!(agent("status").unwrap()["status"], "awaiting_user");
        assert!(person(&st, &b, &other, "agent/respond", &ack).is_err());
        a.revoke();
        assert!(person(&st, &a, &scope, "agent/respond", &ack).is_err());
        assert_eq!(agent("status").unwrap()["status"], "awaiting_user");
        let reopened = person(&st, &b, &other, "agent/list", &json!({})).unwrap();
        assert_eq!(reopened, picked);
        assert!(person(&st, &b, &other, "agent/respond", &ack).is_err());
        person(&st, &b, &other, "agent/respond", &reply).unwrap();
        assert_eq!(
            person(&st, &b, &other, "agent/respond", &ack).unwrap(),
            json!({"status":"opened","request":null})
        );
        assert_eq!(agent("cancel").unwrap()["status"], "opened");
        assert!(person(&st, &b, &other, "agent/respond", &ack).is_err());
        assert!(st.jobs.list(None).await.is_empty());
        assert_eq!(get(&st, &pid).unwrap().1, rev);
        args["request_id"] = json!(Uuid::new_v4().to_string());
        let next = run_enabled(&st, "submit", args.clone(), false).unwrap();
        person(&st, &b, &other, "agent/list", &json!({})).unwrap();
        person(
            &st,
            &b,
            &other,
            "agent/respond",
            &json!({"proposal_id":next["proposal_id"],"decision":"prepare_open"}),
        )
        .unwrap();
        let mut newer = p;
        newer.name = "Edited".into();
        storage::save(&st.workspace, &pid, &newer).unwrap();
        assert_eq!(
            run_enabled(
                &st,
                "status",
                json!({"pid":pid,"proposal_id":next["proposal_id"]}),
                false
            )
            .unwrap()["status"],
            "stale"
        );
        assert!(person(
            &st,
            &b,
            &other,
            "agent/respond",
            &json!({"proposal_id":next["proposal_id"],"decision":"ack_open"})
        )
        .is_err());
    }

    #[tokio::test]
    async fn cancelling_a_pending_proposal_emits_one_scoped_editor_wake() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let pid = Uuid::new_v4().simple().to_string();
        let project = project::from_text("Synthetic", "Text.", "A");
        storage::save(&st.workspace, &pid, &project).unwrap();
        let revision = get(&st, &pid).unwrap().1;
        let submitted = run_enabled(
            &st,
            "submit",
            json!({"pid":pid,"expected_revision":revision,"request_id":Uuid::new_v4().to_string(),
                "target":{"mode":"style","bid":project.chapters[0].blocks[0].id}}),
            false,
        )
        .unwrap();
        let mut notices = crate::app::events::subscribe();
        let cancel = || {
            run_enabled(
                &st,
                "cancel",
                json!({"pid":pid,"proposal_id":submitted["proposal_id"]}),
                false,
            )
            .unwrap()
        };
        assert_eq!(cancel()["status"], "cancelled");
        assert_eq!(cancel()["status"], "cancelled");
        let relevant = std::iter::from_fn(|| notices.try_recv().ok())
            .map(|notice| serde_json::from_str::<Value>(&notice).unwrap())
            .filter(|notice| notice["pid"] == pid)
            .collect::<Vec<_>>();
        assert_eq!(
            relevant,
            vec![json!({"changed":"performance_requests","pid":pid})]
        );
    }

    #[tokio::test]
    async fn prosody_proposal_opens_only_a_block_and_never_names_a_take_or_an_observation() {
        let tmp = tempfile::tempdir().unwrap();
        let st = AppState::new(tmp.path());
        let mut p = project::from_text("Book", "Synthetic.", "A");
        let b = &mut p.chapters[0].blocks[0];
        b.active = Some(1);
        b.takes = (1..=2).map(|n| project::Take {n, text:b.text.clone(), ..Default::default()}).collect();
        let bid = b.id.clone();
        let pid = Uuid::new_v4().simple().to_string();
        storage::save(&st.workspace,&pid,&p).unwrap();
        let rev = get(&st,&pid).unwrap().1;
        let ctx = json!({"pid":pid,"expected_revision":rev,"bid":bid});
        let caps = run_enabled(&st,"caps",ctx,false).unwrap();
        assert!(caps["modes"].as_array().unwrap().contains(&json!("prosody")));
        let data = json!({"pid":pid,"expected_revision":rev,"target":{"mode":"prosody","bid":bid}});
        let preview = run_enabled(&st,"preview",data.clone(),false).unwrap();
        assert_eq!(preview,json!({"eligible":true,"protected":false,"execution":"user_editor","writes_project":false}));
        let mut invalid = data.clone();
        invalid["target"]["take"] = json!(2);
        assert!(matches!(run_enabled(&st,"preview",invalid,false),Err(Error::Invalid)));
        invalid = data.clone();
        invalid["expected_revision"] = json!(rev+1);
        assert!(matches!(run_enabled(&st,"preview",invalid,false),Err(Error::Conflict)));
        let mut submit = data;
        submit["request_id"] = json!(Uuid::new_v4().to_string());
        let reply = run_enabled(&st,"submit",submit,false).unwrap();
        let status = run_enabled(&st,"status",json!({"pid":pid,"proposal_id":reply["proposal_id"]}),false).unwrap();
        assert_eq!(status,json!({"proposal_id":reply["proposal_id"],"status":"awaiting_user","revision":rev}));
    }

    #[tokio::test]
    async fn real_router_routes_handoff_but_denies_agent_header_and_foreign_owner() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let tmp = tempfile::tempdir().unwrap();
        let st = AppState::new(tmp.path());
        let p = project::from_text("Book", "Synthetic.", "A");
        let bid = &p.chapters[0].blocks[0].id;
        let pid = Uuid::new_v4().simple().to_string();
        storage::save(&st.workspace, &pid, &p).unwrap();
        let rev = get(&st, &pid).unwrap().1;
        let incoming = run_enabled(
            &st,
            "submit",
            json!({"pid":pid,"expected_revision":rev,
            "request_id":Uuid::new_v4().to_string(),"target":{"mode":"style","bid":bid}}),
            false,
        )
        .unwrap();
        let app = configured(false).with_state(st.clone());
        let window = Uuid::new_v4().to_string();
        let editor = Uuid::new_v4().to_string();
        let req = |method: &str, tail: &str| {
            Request::builder()
                .method(method)
                .uri(format!("/projects/{pid}/performance{tail}"))
                .header("host", "localhost:8797")
                .header("origin", "http://localhost:8797")
                .header("x-speech-window", &window)
                .header("x-acting-editor", &editor)
                .header("content-type", "application/json")
        };
        let response = app
            .clone()
            .oneshot(req("GET", "").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let v: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(v["agentProposalsEnabled"], true);
        let nonce = v["nonce"].as_str().unwrap();
        let base = json!({"expected_revision":rev,"request_id":Uuid::new_v4().to_string()});
        let post = |tail: &str| req("POST", tail).header("x-acting-nonce", nonce);
        let r = app
            .clone()
            .oneshot(
                post("/agent/list")
                    .header("x-speech-agent", "1")
                    .body(Body::from(base.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        let r = app
            .clone()
            .oneshot(
                post("/agent/list")
                    .body(Body::from(base.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let v: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(v["requests"][0]["proposal_id"], incoming["proposal_id"]);
        let mut body = base;
        body["decision"] = json!("decline");
        body["proposal_id"] = incoming["proposal_id"].clone();
        let r = app
            .clone()
            .oneshot(
                post("/agent/respond")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let r = app
            .oneshot(
                post("/agent/respond")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK); // identical idempotent reply, never another decision
        assert_eq!(
            run_enabled(
                &st,
                "status",
                json!({"pid":pid,"proposal_id":incoming["proposal_id"]}),
                false
            )
            .unwrap()["status"],
            "declined"
        );
        assert!(st.jobs.list(None).await.is_empty());
        assert_eq!(get(&st, &pid).unwrap().1, rev);
    }

    #[tokio::test]
    async fn private_line_handoff_tracks_block_scope_and_the_saved_revision() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let pid = Uuid::new_v4().simple().to_string();
        let mut p = project::from_text("Synthetic", "First line.", "A");
        let bid = p.chapters[0].blocks[0].id.clone();
        let private = json!({"mode":"line_private","bid":bid,"profile":"ru@1"});
        storage::save(&st.workspace, &pid, &p).unwrap();
        let rev = get(&st, &pid).unwrap().1;
        let mode =
            |caps: Value, name: &str| caps["modes"].as_array().unwrap().contains(&json!(name));
        let project_args = json!({"pid":pid,"expected_revision":rev});
        assert!(!mode(
            run_enabled(&st, "caps", project_args, true).unwrap(),
            "line_private"
        ));
        let caps = json!({"pid":pid,"expected_revision":rev,"bid":bid});
        assert!(!mode(
            run_enabled(&st, "caps", caps.clone(), false).unwrap(),
            "line_private"
        ));
        assert!(mode(
            run_enabled(&st, "caps", caps, true).unwrap(),
            "line_private"
        ));
        let preview = json!({"pid":pid,"expected_revision":rev,"target":private});
        assert!(matches!(
            run_enabled(&st, "preview", preview.clone(), false),
            Err(Error::Missing)
        ));
        assert_eq!(
            run_enabled(&st, "preview", preview.clone(), true).unwrap()["eligible"],
            true
        );
        p.settings.timeline = true;
        storage::save(&st.workspace, &pid, &p).unwrap();
        let next = get(&st, &pid).unwrap().1;
        assert_ne!(rev, next);
        assert!(matches!(
            run_enabled(&st, "preview", preview, true),
            Err(Error::Conflict)
        ));
        let caps = json!({"pid":pid,"expected_revision":next,"bid":bid});
        let modes = run_enabled(&st, "caps", caps, true).unwrap();
        assert!(!mode(modes.clone(), "line_private"));
        assert!(mode(modes, "line"));
    }

    #[tokio::test]
    async fn a_retained_line_cannot_be_handed_off_as_private_even_if_its_sample_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::new(dir.path());
        let pid = Uuid::new_v4().simple().to_string();
        let (bid, rev) = crate::speech::acting::line_storage::saved_fixture(&st.workspace, &pid);
        let (mut p, current) = storage::load_with_revision(&st.workspace, &pid).unwrap();
        assert_eq!(current, rev);
        let target =
            |mode| serde_json::from_value(json!({"mode":mode,"bid":bid,"profile":"ru@1"})).unwrap();
        let private = target("line_private");
        let retained = target("line");
        assert_eq!(validate(&p, &retained, true).unwrap()["eligible"], true);
        let args = json!({"pid":pid,"expected_revision":rev,"bid":bid});
        let caps = run_enabled(&st, "caps", args, true).unwrap();
        assert!(!caps["modes"].as_array().unwrap().contains(&json!("line_private")));
        assert!(caps["modes"].as_array().unwrap().contains(&json!("line")));
        let submit = json!({
            "pid":pid,"expected_revision":rev,"target":private,"request_id":Uuid::new_v4().to_string(),
        });
        assert!(matches!(run_enabled(&st, "submit", submit, true), Err(Error::Sample(code)) if code == "line_private_retained_source"));
        assert!(st.performance_requests.0.lock().unwrap().is_empty());
        assert!(
            matches!(validate(&p, &private, true), Err(Error::Sample(code)) if code == "line_private_retained_source")
        );
        assert!(matches!(validate(&p, &private, false), Err(Error::Missing)));
        p.performance.as_mut().unwrap().samples = None;
        // Test the transitional selector state directly; normal persistence
        // must continue to reject this missing sample reference.
        assert!(storage::save(&st.workspace, &pid, &p).is_err());
        assert_eq!(get(&st, &pid).unwrap().1, rev);
        assert!(
            matches!(validate(&p, &retained, true), Err(Error::Sample(code)) if code == "line_retention_required")
        );
        assert!(
            matches!(validate(&p, &private, true), Err(Error::Sample(code)) if code == "line_private_retained_source")
        );
        p.performance.as_mut().unwrap().bindings.as_mut().unwrap()[0].mode =
            crate::performance::types::Mode::Off;
        assert!(
            matches!(validate(&p, &private, true), Err(Error::Sample(code)) if code == "manual_conflict")
        );
    }

    #[test]
    fn selectors_never_admit_private_data_or_mint_acting_authority() {
        for extra in [
            "wav",
            "transcript",
            "consent",
            "confirmed",
            "nonce",
            "job_id",
        ] {
            let mut body = json!({"mode":"line_private","bid":"target","profile":"ru@1"});
            body[extra] = json!(true);
            assert!(serde_json::from_value::<Target>(body).is_err(), "{extra}");
        }
        let mut p = project::from_text("Book", "Synthetic.", "A");
        let b = p.chapters[0].blocks[0].id.clone();
        let target =
            |mode| serde_json::from_value(json!({"mode":mode,"bid":b,"profile":"ru@1"})).unwrap();
        assert!(
            matches!(validate(&p,&target("line"),true),Err(Error::Sample(code)) if code=="line_retention_required")
        );
        assert!(matches!(
            validate(&p, &target("line_private"), false),
            Err(Error::Missing)
        ));
        p.settings.engine = "openrouter".into();
        assert!(
            matches!(validate(&p,&target("line_private"),true),Err(Error::Sample(code)) if code=="unsupported_mode")
        );
    }
}
