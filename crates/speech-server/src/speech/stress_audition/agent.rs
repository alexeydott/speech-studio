//! An MCP requester receives an opaque, initially unprivileged handle. The owning editor
//! approves only its exact matching preview, without learning or copying that handle.
use super::*;

#[cfg(all(test, windows))]
mod tests;

const GRANT_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_PENDING: usize = 32;
const MAX_FOR_BLOCK: usize = 4;

struct Pending {
    request: Uuid,
    public: Uuid,
    until: Instant,
    workspace: PathBuf,
    pid: String,
    bid: String,
    snapshot: Snapshot,
    selection: Selection,
}

impl Pending {
    fn display(&self) -> String {
        self.public.simple().to_string()[..8].to_owned()
    }
    fn scope(&self, scope: &Scope) -> bool {
        self.workspace == scope.workspace && self.pid == scope.pid && self.bid == scope.bid
    }
    fn matches_preview(&self, scope: &Scope, plan: &Plan) -> bool {
        self.scope(scope) && self.snapshot == plan.snapshot && self.selection == plan.selection
    }
}

static PENDING: LazyLock<Mutex<Vec<Pending>>> = LazyLock::new(Default::default);

fn pending() -> Result<std::sync::MutexGuard<'static, Vec<Pending>>> {
    let mut entries = PENDING.lock().map_err(|_| Error::join())?;
    let now = Instant::now();
    entries.retain(|r| r.until > now);
    Ok(entries)
}

pub(super) struct Grant {
    code: Uuid,
    public: Uuid,
    until: Instant,
    synth_job: Option<String>,
    jev_job: Option<String>,
    pub(super) advisory_started: bool,
    pub(super) advisory_unavailable: bool,
}

#[derive(Clone)]
pub(super) struct Lease {
    scope: Scope,
    token: Uuid,
    code: Uuid,
}

pub(super) enum Work {
    Render,
    Advisory,
}

impl Lease {
    pub(super) fn grant<'a>(&self, slot: &'a mut Entry) -> Result<&'a mut Grant> {
        if slot.token != self.token || slot.scope != self.scope {
            return Err(Error::forbidden());
        }
        slot.grant
            .as_mut()
            .filter(|a| a.code == self.code && a.until > Instant::now())
            .ok_or_else(Error::forbidden)
    }

    pub(super) async fn attach_job(
        &self,
        queue: &jobs::JobQueue,
        id: &str,
        work: Work,
    ) -> Result<()> {
        let recorded = (|| {
            let mut slots = cache()?;
            let active = self.grant(entry(&mut slots, &self.scope, self.token)?)?;
            match work {
                Work::Render => active.synth_job = Some(id.to_owned()),
                Work::Advisory => active.jev_job = Some(id.to_owned()),
            }
            Ok(())
        })();
        if recorded.is_err() {
            // A revoke can arrive between queue admission and returning the ID.
            let _ = queue.cancel(id).await;
        }
        recorded
    }
}

pub(super) fn check(slot: &mut Entry, lease: Option<&Lease>) -> Result<()> {
    if let Some(l) = lease {
        l.grant(slot)?;
    }
    Ok(())
}

pub(super) fn job_error(error: Error) -> String {
    if matches!(error.0, StatusCode::CONFLICT | StatusCode::FORBIDDEN) {
        t!("speech-fragment-edited")
    } else {
        t!("stress-audition-failed")
    }
}

/// The separate editor routes may explain local I/O errors. MCP never gets those
/// details, whether or not this particular request has been approved.
pub(super) fn private_error(error: Error) -> Error {
    match error.1 {
        "stress_audition_changed" => Error::stale(),
        "stress_audition_scope" => Error::scope(),
        "mandarin_pinyin_scope" => Error::scope_for("zh"),
        "mandarin_pinyin_selection" => Error::mandarin_selection(),
        "stress_audition_selection" => Error::selection(),
        "stress_audition_engine" => Error::unavailable(),
        "stress_audition_busy" => Error::busy(),
        "stress_audition_window" => Error::forbidden(),
        _ => Error(
            error.0,
            "stress_audition_error",
            t!("stress-audition-failed"),
        ),
    }
}

fn no_store(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn checked_plan(p: &SpeechPaths, scope: &Scope, token: Uuid) -> Result<Arc<Plan>> {
    let plan = {
        let mut slots = cache()?;
        entry(&mut slots, scope, token)?.plan.clone()
    };
    let project = read_project(p, scope, plan.snapshot)?;
    source_audio(p, scope, &project, &plan)?;
    Ok(plan)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Approve {
    token: String,
    public_id: String,
}

pub(crate) async fn pending_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Token>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        let plan = checked_plan(&p, &scope, token)?;
        let offers = pending()?
            .iter()
            .filter(|req| req.matches_preview(&scope, &plan))
            .map(|req| json!({"public_id":req.public.to_string(),"display_code":req.display()}))
            .collect::<Vec<_>>();
        Ok(json!({"requests":offers}))
    })
    .await
}

/// Only a current editor session can delegate its already authored preview, never just a project ID.
pub(crate) async fn allow_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Approve>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let public = token(&req.public_id)?;
    let token = token(&req.token)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        let plan = checked_plan(&p, &scope, token)?;
        // Never look up a request while holding the trial cache lock elsewhere.
        let mut offers = pending()?;
        let at = offers
            .iter()
            .position(|req| req.public == public && req.matches_preview(&scope, &plan))
            .ok_or_else(Error::forbidden)?;
        let mut slots = cache()?;
        let e = entry(&mut slots, &scope, token)?;
        if !Arc::ptr_eq(&e.plan, &plan)
            || e.started
            || crate::app::revision(&scope.pid) != plan.snapshot.revision
        {
            return Err(Error::stale());
        }
        if e.grant
            .as_ref()
            .is_some_and(|grant| grant.until > Instant::now())
        {
            return Err(Error::busy());
        }
        let request = offers.remove(at);
        e.grant = Some(Grant {
            code: request.request,
            public: request.public,
            until: Instant::now() + GRANT_TTL,
            synth_job: None,
            jev_job: None,
            advisory_started: false,
            advisory_unavailable: false,
        });
        Ok(json!({"approved":true}))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Revoke {
    token: String,
    public_id: Option<String>,
}

pub(crate) async fn revoke_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Revoke>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    let public = req.public_id.as_deref().map(super::token).transpose()?;
    let grant = revoke(&scope, token, public)?;
    if let Some(grant) = grant {
        for id in [grant.synth_job, grant.jev_job].into_iter().flatten() {
            let _ = st.jobs.cancel(&id).await;
        }
    }
    Ok(no_store(json!({"revoked":true})))
}

fn revoke(scope: &Scope, token: Uuid, public: Option<Uuid>) -> Result<Option<Grant>> {
    // The same order as allow_route: revoke invalidates even an allow request whose
    // worker is still checking the preview and has not published a grant.
    let mut offers = pending()?;
    let mut slots = cache()?;
    let Ok(e) = entry(&mut slots, scope, token) else {
        return Ok(None);
    };
    if let Some(public) = public {
        offers.retain(|req| req.public != public || !req.matches_preview(scope, &e.plan));
    }
    Ok(
        if e.grant
            .as_ref()
            .is_some_and(|g| public.is_none_or(|id| id == g.public))
        {
            e.grant.take()
        } else {
            None
        },
    )
}

pub(crate) async fn owner_state_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Token>,
) -> Result<Response> {
    let scope = Scope::from_http(&st, &headers, agent, path)?;
    let token = token(&req.token)?;
    let p = super::super::api::paths(&st);
    blocking(move || {
        checked_plan(&p, &scope, token)?;
        let mut slots = cache()?;
        let e = entry(&mut slots, &scope, token)?;
        Ok(json!({"ready":e.sound.is_some(),"started":e.started}))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Op {
    Preview,
    Render,
    Jev,
    Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentQuery {
    operation: Op,
    request_id: Option<String>,
    selection: Option<Selection>,
    revision: u64,
    take: u32,
}

fn resolve(st: &AppState, (pid, bid): &(String, String), query: &AgentQuery) -> Result<Lease> {
    let code = request_id(query)?;
    let slots = cache()?;
    let e = slots
        .iter()
        .find(|e| {
            e.scope.workspace == st.workspace
                && e.scope.pid == *pid
                && e.scope.bid == *bid
                && e.grant
                    .as_ref()
                    .is_some_and(|a| a.code == code && a.until > Instant::now())
        })
        .ok_or_else(Error::forbidden)?;
    if e.plan.snapshot
        != (Snapshot {
            revision: query.revision,
            take: query.take,
        })
    {
        return Err(Error::stale());
    }
    Ok(Lease {
        scope: e.scope.clone(),
        token: e.token,
        code,
    })
}

fn request_id(query: &AgentQuery) -> Result<Uuid> {
    query
        .request_id
        .as_deref()
        .and_then(|id| token(id).ok())
        .ok_or_else(Error::forbidden)
}

fn validate_offer(
    p: &SpeechPaths, project: &SpeechProject, block: &Block, id: &Identity, selection: &Selection,
) -> Result<()> {
    // A Mandarin occurrence must survive the same preparation as the editor's preview.
    // Preparing the input locally does not grant the caller access to it.
    let baseline;
    let text = if id.method == Method::DramaPinyin {
        (_, baseline) = baseline_of(p, project, block, id)?;
        baseline.as_str()
    } else {
        &block.text
    };
    selection.overlay(id.method, &block.text, text).map(drop)
}

fn propose(
    p: &SpeechPaths,
    scope: Scope,
    snapshot: Snapshot,
    selection: Selection,
) -> Result<Value> {
    let project = read_project(p, &scope, snapshot)?;
    let (block, take) = find(&project, &scope, snapshot)?;
    resolve_trial_inventory(p, project.engine_of(block))?;
    let id = identity(p, &project, block, take)?;
    if id.method == Method::DramaPinyin {
        if runtime::Dll::verify(&p.models_root, Mode::MandarinPinyin).map_err(Error::detail)?.tag != id.model {
            return Err(Error::stale());
        }
    }
    validate_offer(p, &project, block, &id, &selection)?;
    let mut offers = pending()?;
    if crate::app::revision(&scope.pid) != snapshot.revision {
        return Err(Error::stale());
    }
    if offers.len() >= MAX_PENDING
        || offers.iter().filter(|r| r.scope(&scope)).count() >= MAX_FOR_BLOCK
    {
        return Err(Error::busy());
    }
    let item = Pending {
        request: Uuid::new_v4(),
        public: Uuid::new_v4(),
        until: Instant::now() + GRANT_TTL,
        workspace: scope.workspace,
        pid: scope.pid,
        bid: scope.bid,
        snapshot,
        selection,
    };
    let answer = json!({"status":"awaiting_author","request_id":item.request.to_string(),"display_code":item.display()});
    offers.push(item);
    Ok(answer)
}

fn pending_display(scope: &Scope, snapshot: Snapshot, code: Uuid) -> Result<String> {
    pending()?
        .iter()
        .find(|r| r.request == code && r.snapshot == snapshot && r.scope(scope))
        .map(Pending::display)
        .ok_or_else(Error::forbidden)
}

pub(crate) async fn tool_route(
    State(st): State<AppState>,
    Path(path): Path<(String, String)>,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<AgentQuery>,
) -> Result<Response> {
    if agent.is_none() {
        return Err(Error::forbidden());
    }
    dispatch_tool(st, path, req).await.map_err(private_error)
}

async fn dispatch_tool(st: AppState, path: (String, String), req: AgentQuery) -> Result<Response> {
    let p = super::super::api::paths(&st);
    let snapshot = Snapshot {
        revision: req.revision,
        take: req.take,
    };
    if matches!(req.operation, Op::Preview) && req.request_id.is_none() {
        let selection = req.selection.ok_or_else(Error::selection)?;
        let scope = Scope::new(&st, Uuid::nil(), path)?;
        return blocking(move || propose(&p, scope, snapshot, selection)).await;
    }
    if req.selection.is_some() {
        return Err(Error::selection());
    }
    let lease = match resolve(&st, &path, &req) {
        Ok(lease) => lease,
        Err(error)
            if error.0 == StatusCode::FORBIDDEN
                && matches!(req.operation, Op::Preview | Op::Status) =>
        {
            let code = request_id(&req)?;
            let scope = Scope::new(&st, Uuid::nil(), path)?;
            return blocking(move || {
                pending_display(&scope, snapshot, code)?;
                read_project(&p, &scope, snapshot)?;
                let display = pending_display(&scope, snapshot, code)?;
                if crate::app::revision(&scope.pid) != snapshot.revision {
                    return Err(Error::stale());
                }
                Ok(json!({"status":"awaiting_author","display_code":display}))
            })
            .await;
        }
        Err(error) => return Err(error),
    };
    let scope = lease.scope.clone();
    let token = lease.token;
    let plan = {
        let p = p.clone();
        let scope = scope.clone();
        tokio::task::spawn_blocking(crate::app::carry(move || checked_plan(&p, &scope, token)))
            .await
            .map_err(|_| Error::join())??
    };
    match req.operation {
        Op::Render => enqueue_render(&st, p, scope, token, Some(lease)).await,
        Op::Jev => jev::start(&st, p, scope, token, Some(lease)).await,
        Op::Preview | Op::Status => {
            let mut slots = cache()?;
            let e = entry(&mut slots, &scope, token)?;
            lease.grant(e)?;
            if !Arc::ptr_eq(&plan, &e.plan)
                || crate::app::revision(&scope.pid) != plan.snapshot.revision
            {
                return Err(Error::stale());
            }
            Ok(no_store(match req.operation {
                Op::Preview => {
                    let selection = match &plan.selection {
                        Selection::Russian(w) => json!({"start":w.start,"end":w.end,"vowel":w.vowel}),
                        Selection::Mandarin(w) => json!({"start":w.start,"end":w.end,"literal":w.literal,"pinyin":w.pinyin}),
                    };
                    let mut info = json!({"revision":plan.snapshot.revision,"take":plan.snapshot.take,
                        "status":"approved",
                        "selection":selection,"mode":plan.identity.method,
                        "wire":plan.exact,"current_preparation":plan.baseline,"original_audio_origin":"saved_take",
                        "seed":plan.identity.params.seed,"author_selects_take":true});
                    if let Selection::Mandarin(w) = &plan.selection { info["pronunciation"] = w.evidence(&plan.source); }
                    info
                }
                _ => json!({"revision":plan.snapshot.revision,"take":plan.snapshot.take,
                    "trial":if e.sound.is_some() {"ready"} else if e.started {"rendering"} else {"preview"},
                    "jev":jev::agent_status(e),"author_selects_take":true}),
            }))
        }
    }
}
