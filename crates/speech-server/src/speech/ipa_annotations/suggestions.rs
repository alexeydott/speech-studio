//! Local, transient linguistic proposals. No code in this module can write a
//! project, build engine input or schedule an audio job.
use super::*;
use speech_ipa_proposal::{
    suggest_with, Candidate, KindOfPiece, Origin, ProposalInputs, ProtectedSpan, Review,
    ScalarStressChoice, MAX_SELECTION_BYTES, MAX_SOURCE_BYTES, MAX_WORDS, PROVENANCE,
};
use std::ops::Range;

const TTL: Duration = Duration::from_secs(5 * 60);
const MAX_REQUESTS: usize = 32;
const MAX_PER_BLOCK: usize = 4;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Selection {
    start: usize,
    end: usize,
    source: String,
}

impl Selection {
    fn shape(&self) -> bool {
        self.source.len() <= MAX_SELECTION_BYTES
            && self.end <= MAX_SOURCE_BYTES
            && self.start < self.end
            && self.end - self.start == self.source.chars().count()
    }
    fn range(&self) -> Range<usize> {
        self.start..self.end
    }
    fn matches(&self, text: &str) -> bool {
        if !self.shape() || text.len() > MAX_SOURCE_BYTES {
            return false;
        }
        let mut cursor = text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain([text.len()]);
        let Some(start) = cursor.nth(self.start) else {
            return false;
        };
        let Some(end) = cursor.nth(self.end - self.start - 1) else {
            return false;
        };
        text.get(start..end) == Some(&self.source)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    revision: u64,
    selection: Selection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    start: usize,
    end: usize,
    source: String,
    vowel: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftRequest {
    revision: u64,
    selection: Selection,
    #[serde(default)]
    choices: Vec<Choice>,
}

fn supported(project: &SpeechProject, block: &Block) -> bool {
    project.lang_of(block) == "ru" && block.text.len() <= MAX_SOURCE_BYTES.min(MAX_LINE_BYTES)
}

pub(crate) fn capability(available: bool) -> Value {
    json!({"available":available,"language":"ru","notation":"ipa","provider":PROVENANCE,
        "max_selection_bytes":MAX_SELECTION_BYTES,"max_words":MAX_WORDS,"max_saved_per_block":PER_BLOCK})
}

pub(super) fn availability(project: &SpeechProject, block: &Block) -> Value {
    capability(supported(project, block))
}

/// Keep exact original-markup and author spans out of the phonemizer. Match
/// against the complete line, never the clipped selection: the opening bracket
/// or language directive may be just outside the highlighted word.
fn protected_markup(text: &str) -> Vec<(Range<usize>, &str)> {
    use crate::text::markup::{ACCENT, ACCENT_MARK, ANGLE, PAUSE, PHONEMES};
    let offsets: Vec<_> = text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([text.len()])
        .collect();
    let to_span = |range: Range<usize>| {
        let a = offsets.binary_search(&range.start).ok()?;
        let b = offsets.binary_search(&range.end).ok()?;
        Some((a..b, text.get(range)?))
    };
    let mut result: Vec<_> = [&*PAUSE, &*PHONEMES, &*ANGLE, &*ACCENT, &*ACCENT_MARK]
        .into_iter()
        .flat_map(|pattern| pattern.find_iter(text).filter_map(|m| to_span(m.range())))
        .collect();
    let mut group: Vec<char> = Vec::new();
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        let end = match ch {
            '[' => Some(']'),
            '<' => Some('>'),
            '{' => Some('}'),
            '(' => Some(')'),
            _ => None,
        };
        if let Some(end) = end {
            if group.is_empty() {
                start = i;
            }
            group.push(end);
        } else if group.last() == Some(&ch) {
            group.pop();
            if group.is_empty() {
                if let Some(span) = to_span(start..i + ch.len_utf8()) {
                    result.push(span);
                }
            }
        }
    }
    if !group.is_empty() {
        if let Some(span) = to_span(start..text.len()) {
            result.push(span);
        }
    }
    // Inline language markers, when present in imported text, are not a
    // host-issued RU span. The standard editor takes its language from the block.
    let lower = text.to_ascii_lowercase();
    if let Some(start) = [
        "[lang:", "[lang=", "<lang:", "<lang=", "<lang ", "<|lang", "{lang:",
    ]
    .into_iter()
    .filter_map(|marker| lower.find(marker))
    .min()
    {
        if let Some(span) = to_span(start..text.len()) {
            result.push(span);
        }
    }
    result
}

fn candidate(c: Candidate) -> Value {
    let origin = match c.origin {
        Origin::WrittenAcute => "written_acute",
        Origin::WrittenPlus => "written_plus",
        Origin::AuthorChoice => "author_choice",
        Origin::AcceptedDictionary => "accepted_dictionary",
        Origin::AuditedWord => "audited_word",
        Origin::ContextReview => "context_review",
    };
    json!({"ipa":c.ipa,"vowel":c.stressed_vowel,"origin":origin})
}

fn reason(value: Review) -> &'static str {
    match value {
        Review::DifferentOrMixedLanguage => "different_or_mixed_language",
        Review::LiteralPlus => "literal_plus",
        Review::CompoundOrLineHyphen => "compound",
        Review::InvalidMark => "invalid_mark",
        Review::ConflictingStress => "conflicting_stress",
        Review::ContextDependentReading => "context_dependent_reading",
        Review::OutsideAuditedVocabulary => "outside_audited_vocabulary",
        Review::StressNotAudited => "stress_not_audited",
        Review::PhoneticContractMismatch => "phonetic_contract_mismatch",
    }
}

fn describe(kind: KindOfPiece) -> Value {
    let positive = |name, value| {
        let mut mapped = candidate(value);
        mapped["status"] = json!(name);
        mapped
    };
    match kind {
        KindOfPiece::Proposal(c) => positive("candidate", c),
        KindOfPiece::LexicalOption(c) => positive("lexical_option", c),
        KindOfPiece::ContextOption(c) => positive("context_option", c),
        KindOfPiece::ConflictingReadings {
            written,
            alternative,
        } => {
            json!({"status":"conflict","options":[candidate(written),candidate(alternative)]})
        }
        KindOfPiece::NeedsStress { vowel_choices } => {
            json!({"status":"needs_stress","choices":vowel_choices})
        }
        KindOfPiece::ReadManually(value) => json!({"status":"unsupported","reason":reason(value)}),
        KindOfPiece::ProtectedAuthorReading => json!({"status":"preserved"}),
        KindOfPiece::Gap => json!({"status":"gap"}),
    }
}

fn proposal(
    project: &SpeechProject,
    block: &Block,
    revision: u64,
    selection: &Selection,
    choices: &[Choice],
) -> ResultOf<Value> {
    if !supported(project, block) {
        return Err(Error::Unsupported);
    }
    if !selection.matches(&block.text) || choices.len() > PER_BLOCK {
        return Err(Error::Selection);
    }
    if block.text.to_ascii_lowercase().contains("<|phoneme_") {
        // The provider requires original context and intentionally declines raw
        // engine phoneme blocks. Do not pass a stripped version.
        return Ok(
            json!({"revision":revision,"start":selection.start,"end":selection.end,
            "status":"linguistic_only","language":"ru","notation":"ipa","provider":PROVENANCE,
            "pieces":[{"start":selection.start,"end":selection.end,"source":selection.source,
                "status":"preserved","reason":"existing_engine_markup"}]}),
        );
    }
    let choices = choices
        .iter()
        .map(|choice| ScalarStressChoice {
            range: choice.start..choice.end,
            exact: &choice.source,
            vowel: choice.vowel,
            origin: Origin::AuthorChoice,
        })
        .collect::<Vec<_>>();
    let digest = line_hash(&block.text);
    let mut ranges = protected_markup(&block.text)
        .into_iter()
        .map(|(range, _)| range)
        .collect::<Vec<_>>();
    ranges.extend(
        notes(project, &block.id)
            .iter()
            .filter(|note| note.current_vowel(&block.text, &digest).is_some())
            .map(|note| note.start..note.end),
    );
    ranges.retain(|range| range.start < selection.end && selection.start < range.end);
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut joined: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = joined.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else {
            joined.push(range);
        }
    }
    let offsets: Vec<_> = block
        .text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([block.text.len()])
        .collect();
    let protected = joined
        .into_iter()
        .map(|range| {
            let exact = block
                .text
                .get(offsets[range.start]..offsets[range.end])
                .ok_or(Error::Selection)?;
            Ok(ProtectedSpan { range, exact })
        })
        .collect::<ResultOf<Vec<_>>>()?;
    // No arbitrary actor can declare an engine-ready pronunciation, a parser
    // receipt, an accepted dictionary result or a model-scored stress choice.
    let result = suggest_with(
        &block.text,
        selection.range(),
        ProposalInputs {
            choices: &choices,
            parsed_plus: &[],
            protected: &protected,
        },
    )
    .map_err(|_| Error::Selection)?;
    let pieces: Vec<_> = result
        .pieces
        .into_iter()
        .map(|piece| {
            let mut value = describe(piece.kind);
            value["start"] = json!(piece.scalar_range.start);
            value["end"] = json!(piece.scalar_range.end);
            value["source"] = json!(piece.original);
            value
        })
        .collect();
    Ok(
        json!({"revision":revision,"start":selection.start,"end":selection.end,
        "status":"linguistic_only","language":"ru","notation":"ipa","provider":PROVENANCE,"pieces":pieces}),
    )
}

pub(crate) async fn suggest(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<DraftRequest>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    work(move || {
        let (pid, bid) = scope.project_block();
        let (project, revision) = current_project(&st.workspace, pid, Some(req.revision))?;
        let block = only_block(&project, bid).ok_or(Error::Unavailable)?;
        let result = proposal(&project, block, revision, &req.selection, &req.choices)?;
        if crate::app::revision(pid) != revision {
            return Err(Error::Changed);
        }
        Ok(result)
    })
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

#[derive(Clone)]
enum Phase {
    Pending,
    Approved {
        owner: Scope,
        hash: String,
    },
    Running {
        owner: Scope,
        hash: String,
    },
    Ready {
        owner: Scope,
        hash: String,
        result: Value,
    },
    Failed {
        owner: Scope,
        hash: String,
    },
}

impl Phase {
    fn approved(&self) -> Option<(&Scope, &str)> {
        match self {
            Self::Pending => None,
            Self::Approved { owner, hash }
            | Self::Running { owner, hash }
            | Self::Ready { owner, hash, .. }
            | Self::Failed { owner, hash } => Some((owner, hash)),
        }
    }
}

struct Permit {
    request_id: Id,
    public_id: Id,
    expires: Instant,
    workspace: std::path::PathBuf,
    pid: String,
    bid: String,
    request: Request,
    phase: Phase,
}

impl Permit {
    fn matches(
        &self,
        workspace: &std::path::Path,
        (pid, bid): (&str, &str),
        request: &Request,
    ) -> bool {
        self.workspace == workspace
            && self.pid == pid
            && self.bid == bid
            && self.request == *request
    }
    fn display(&self) -> String {
        self.public_id.0.simple().to_string()[..8].to_owned()
    }
}

static PERMITS: LazyLock<Mutex<Vec<Permit>>> = LazyLock::new(Default::default);

fn permits() -> std::sync::MutexGuard<'static, Vec<Permit>> {
    let mut entries = PERMITS.lock().unwrap_or_else(|poison| poison.into_inner());
    entries.retain(|entry| entry.expires > Instant::now());
    entries
}

fn exact_source(
    workspace: &std::path::Path,
    (pid, bid): (&str, &str),
    request: &Request,
) -> ResultOf<String> {
    let (project, _) = current_project(workspace, pid, Some(request.revision))?;
    let block = only_block(&project, bid).ok_or(Error::Unavailable)?;
    if !supported(&project, block) {
        return Err(Error::Unsupported);
    }
    if !request.selection.matches(&block.text) {
        return Err(Error::Changed);
    }
    Ok(line_hash(&block.text))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthorRequest {
    revision: u64,
    selection: Selection,
    public_id: Id,
}

fn denied() -> Response {
    (
        StatusCode::FORBIDDEN,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"error":"ipa_suggestion_permission","detail":t!("stress-audition-window")})),
    )
        .into_response()
}

pub(crate) async fn pending(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Request>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    work(move || {
        let key = scope.project_block();
        let hash = exact_source(&st.workspace, key, &req)?;
        let entries = permits();
        if crate::app::revision(key.0) != req.revision {
            return Err(Error::Changed);
        }
        Ok(json!({"requests":entries.iter().filter_map(|entry| {
            if !entry.matches(&st.workspace,key,&req) {return None;}
            let state = match entry.phase.approved() {
                None => "pending",
                Some((owner,seen)) if owner == &scope && seen == hash => "approved",
                _ => return None,
            };
            Some(json!({"public_id":entry.public_id,"display_code":entry.display(),"state":state}))
        }).collect::<Vec<_>>()}))
    })
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

pub(crate) async fn allow(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<AuthorRequest>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    work(move || {
        let key = scope.project_block();
        let AuthorRequest {
            revision,
            selection,
            public_id,
        } = req;
        let request = Request {
            revision,
            selection,
        };
        let hash = exact_source(&st.workspace, key, &request)?;
        let mut entries = permits();
        let permit = entries
            .iter_mut()
            .find(|entry| {
                entry.public_id == public_id && entry.matches(&st.workspace, key, &request)
            })
            .ok_or(Error::Unavailable)?;
        if crate::app::revision(key.0) != revision {
            return Err(Error::Changed);
        }
        if let Some((owner, stored)) = permit.phase.approved() {
            // Recover a lost acknowledgement without extending or replaying
            // an already used grant.
            if owner != &scope || stored != hash {
                return Err(Error::Unavailable);
            }
        } else {
            permit.phase = Phase::Approved { owner: scope, hash };
            permit.expires = Instant::now() + TTL;
        }
        Ok(json!({"approved":true}))
    })
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

pub(crate) async fn revoke(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<AuthorRequest>,
) -> Response {
    let scope = match Scope::from_http(&st, &headers, agent, path) {
        Ok(s) => s,
        Err(e) => return e.into_response(),
    };
    let request = Request {
        revision: req.revision,
        selection: req.selection,
    };
    // Revoke the exact pending record too, even if an allow is still in flight
    // or the caller lost its acknowledgement. No disk I/O or current rev needed.
    permits().retain(|entry| {
        !(entry.public_id == req.public_id
            && entry.matches(&st.workspace, scope.project_block(), &request)
            && entry
                .phase
                .approved()
                .is_none_or(|(owner, _)| owner == &scope))
    });
    reply(json!({"revoked":true}))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Op {
    Request,
    Generate,
    Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Agent {
    operation: Op,
    revision: u64,
    selection: Option<Selection>,
    request_id: Option<Id>,
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn register(st: &AppState, (pid, bid): (String, String), req: Agent) -> ResultOf<Value> {
    let selection = req
        .selection
        .filter(Selection::shape)
        .ok_or(Error::Selection)?;
    if req.request_id.is_some() {
        return Err(Error::Selection);
    }
    let mut entries = permits();
    if entries.len() >= MAX_REQUESTS
        || entries
            .iter()
            .filter(|e| e.workspace == st.workspace && e.pid == pid && e.bid == bid)
            .count()
            >= MAX_PER_BLOCK
    {
        return Err(Error::Busy);
    }
    let permit = Permit {
        request_id: Id(Uuid::new_v4()),
        public_id: Id(Uuid::new_v4()),
        expires: Instant::now() + TTL,
        workspace: st.workspace.clone(),
        pid,
        bid,
        request: Request {
            revision: req.revision,
            selection,
        },
        phase: Phase::Pending,
    };
    let response = json!({"status":"awaiting_author","request_id":permit.request_id,"display_code":permit.display()});
    entries.push(permit);
    Ok(response)
}

fn run(st: AppState, (pid, bid): (String, String), req: Agent) -> ResultOf<Value> {
    if matches!(req.operation, Op::Request) {
        return register(&st, (pid, bid), req);
    }
    if req.selection.is_some() {
        return Err(Error::Selection);
    }
    let id = req.request_id.ok_or(Error::Unavailable)?;
    let matches = |entry: &Permit| {
        entry.request_id == id
            && entry.workspace == st.workspace
            && entry.pid == pid
            && entry.bid == bid
            && entry.request.revision == req.revision
    };
    let (snapshot, hash) = {
        let entries = permits();
        let entry = entries
            .iter()
            .find(|entry| matches(entry))
            .ok_or(Error::Unavailable)?;
        let Some((_, hash)) = entry.phase.approved() else {
            if matches!(req.operation, Op::Status) {
                return Ok(json!({"status":"awaiting_author"}));
            }
            return Err(Error::Unavailable);
        };
        (entry.request.clone(), hash.to_owned())
    };
    let (project, revision) = current_project(&st.workspace, &pid, Some(snapshot.revision))?;
    let block = only_block(&project, &bid).ok_or(Error::Unavailable)?;
    if !snapshot.selection.matches(&block.text) || line_hash(&block.text) != hash {
        return Err(Error::Changed);
    }
    {
        let mut entries = permits();
        let entry = entries
            .iter_mut()
            .find(|entry| matches(entry))
            .ok_or(Error::Unavailable)?;
        if crate::app::revision(&pid) != revision {
            return Err(Error::Changed);
        }
        if matches!(req.operation, Op::Status) {
            return Ok(match &entry.phase {
                Phase::Pending => return Err(Error::Unavailable),
                Phase::Approved { .. } => json!({"status":"ready_to_generate"}),
                Phase::Running { .. } => json!({"status":"generating"}),
                Phase::Ready { result, .. } => json!({"status":"ready","proposal":result}),
                Phase::Failed { .. } => json!({"status":"unavailable"}),
            });
        }
        let Phase::Approved { owner, hash } = entry.phase.clone() else {
            return Err(Error::Changed);
        };
        entry.phase = Phase::Running { owner, hash };
    }
    let result = proposal(&project, block, revision, &snapshot.selection, &[]);
    let mut entries = permits();
    let entry = entries
        .iter_mut()
        .find(|entry| matches(entry))
        .ok_or(Error::Unavailable)?;
    let Phase::Running { owner, hash } = entry.phase.clone() else {
        return Err(Error::Unavailable);
    };
    if crate::app::revision(&pid) != revision {
        return Err(Error::Changed);
    }
    match result {
        Ok(result) => {
            entry.phase = Phase::Ready {
                owner,
                hash,
                result,
            };
            Ok(json!({"status":"ready"}))
        }
        Err(error) => {
            entry.phase = Phase::Failed { owner, hash };
            Err(error)
        }
    }
}

pub(crate) async fn agent(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Agent>,
) -> Response {
    if agent.is_none() {
        return denied();
    }
    if !super::super::project::is_pid(&path.0) || !valid_id(&path.1) {
        return Error::Selection.into_response();
    }
    work(move || run(st, path, req))
        .await
        .unwrap_or_else(IntoResponse::into_response)
}

/// Embedded with the EXE rather than loaded from an optional runtime folder.
pub(crate) async fn notices() -> impl IntoResponse {
    const TEXT: &str = concat!(
        "Speech Studio | uccharan 1.2.2\n\n",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../speech-ipa-proposal/third_party/uccharan-1.2.2/NOTICE"
        )),
        "\n\n",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../speech-ipa-proposal/third_party/uccharan-1.2.2/LICENSE"
        )),
        "\n\n",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../speech-ipa-proposal/third_party/uccharan-1.2.2/DATA_LICENSES.md"
        ))
    );
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], TEXT)
}
