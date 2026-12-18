//! Author-initiated dictionary distributions. Separate from the generic
//! engine/model installer: no catalogue override, mirror, neighbor reuse,
//! authentication to the source, redirect, archive extraction or resume.

use super::suggestions::stress_hints::{self, RUACCENT_HOMO, RUACCENT_YO};
use crate::{
    app::{DownloadJob, DownloadStatus, McpCall, PartProgress},
    model_storage::MODEL_LOCATION,
    AppState,
};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use speech_ipa_proposal::stress_ru;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use stress_hints::local_file::{Destination, Fault, Stage};

#[derive(Clone, Copy)]
struct Asset {
    id: &'static str,
    name: &'static str,
    relative: &'static str,
    size: u64,
    sha256: &'static str,
    source: &'static str,
    url: &'static str,
    license: &'static str,
    license_url: &'static str,
    // Existing generic RUAccent downloader shares the exact destination.
    // Coordinate without adding our files to its manifest or authorizations.
    shared_component: Option<&'static str>,
}

impl Asset {
    #[cfg(windows)]
    fn model_directories(self) -> usize {
        self.relative.split('/').count()
    }
}

const FORK: &str = "alexeydott/uccharan";
const RUACCENT_LICENSE: &str = "https://github.com/alexeydott/uccharan/blob/ef1bd1f75824c6073b7e65e200464e51a1fb8e65/data/ruaccent-dictionaries/LICENSE.ruaccent";
static ASSETS: &[Asset] = &[
    Asset {
        id: "ipa-stress-ru", name: "stress-ru", relative: stress_ru::MODELS_REL,
        size: stress_ru::BYTES as u64, sha256: stress_ru::SHA256, source: FORK,
        url: "https://raw.githubusercontent.com/alexeydott/uccharan/115092916e32e6c039ed80592dc710311d0654f0/data/packs/stress-ru.ucd",
        license: stress_ru::LICENSE,
        license_url: "https://github.com/alexeydott/uccharan/blob/115092916e32e6c039ed80592dc710311d0654f0/DATA_LICENSES.md#russian-and-ukrainian-stress-packs",
        shared_component: None,
    },
    Asset {
        id: "ipa-ruaccent-homographs", name: "RUAccent homographs", relative: RUACCENT_HOMO.relative,
        size: RUACCENT_HOMO.bytes, sha256: RUACCENT_HOMO.sha256, source: FORK,
        url: "https://raw.githubusercontent.com/alexeydott/uccharan/ef1bd1f75824c6073b7e65e200464e51a1fb8e65/data/ruaccent-dictionaries/omographs.json.gz",
        license: RUACCENT_HOMO.license, license_url: RUACCENT_LICENSE, shared_component: Some("ruaccent"),
    },
    Asset {
        id: "ipa-ruaccent-yo-homographs", name: "RUAccent ё spellings", relative: RUACCENT_YO.relative,
        size: RUACCENT_YO.bytes, sha256: RUACCENT_YO.sha256, source: FORK,
        url: "https://raw.githubusercontent.com/alexeydott/uccharan/ef1bd1f75824c6073b7e65e200464e51a1fb8e65/data/ruaccent-dictionaries/yo_homographs.json.gz",
        license: RUACCENT_YO.license, license_url: RUACCENT_LICENSE, shared_component: Some("ruaccent"),
    },
];

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum AssetStatus {
    Installed,
    Missing,
    Blocked,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Cancelled,
    Busy,
    Unsafe,
    Conflict,
    Redirect,
    Http,
    Network,
    Size,
    Hash,
    Io,
    // The exact temporary file might not have been removed. A cancellation
    // request must not disguise this as a clean, restartable stop.
    Cleanup,
}

impl Failure {
    fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Busy => "busy",
            Self::Unsafe => "unsafe_destination",
            Self::Conflict => "conflict",
            Self::Redirect => "redirect_refused",
            Self::Http => "http_status",
            Self::Network => "network",
            Self::Size => "size_mismatch",
            Self::Hash => "hash_mismatch",
            Self::Io | Self::Cleanup => "io",
        }
    }
}

#[cfg(windows)]
impl From<Fault> for Failure {
    fn from(value: Fault) -> Self {
        match value {
            Fault::Missing | Fault::Unsafe => Self::Unsafe,
            Fault::Conflict => Self::Conflict,
            Fault::Io => Self::Io,
            Fault::Cleanup => Self::Cleanup,
        }
    }
}

type Body = Box<dyn Read>;

/// Use a separate HTTPS client: exactly the catalogued fork URL, never the
/// model proxy or mirror, and reject even same-origin redirects. The exact
/// digest is still checked regardless of what HTTPS returns.
fn fork_client(https_only: bool) -> Result<reqwest::blocking::Client, Failure> {
    reqwest::blocking::Client::builder()
        .https_only(https_only)
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| Failure::Network)
}

fn fork_body(asset: &Asset) -> Result<Body, Failure> {
    // Only the fixed HTTPS catalog reaches this client in production.
    let response = fork_client(true)?
        .get(asset.url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .map_err(|_| Failure::Network)?;
    check_response(response.status(), response.content_length(), asset.size)?;
    Ok(Box::new(response))
}

fn check_response(
    status: reqwest::StatusCode,
    supplied_length: Option<u64>,
    limit: u64,
) -> Result<(), Failure> {
    if status.is_redirection() {
        return Err(Failure::Redirect);
    }
    if status != reqwest::StatusCode::OK {
        return Err(Failure::Http);
    }
    if supplied_length.is_some_and(|found| found != limit) {
        return Err(Failure::Size);
    }
    Ok(())
}

fn verify_bytes(
    mut source: impl Read,
    mut writer: impl Write,
    asset: &Asset,
    live: &dyn Fn() -> bool,
    advance: &dyn Fn(u64),
) -> Result<(), Failure> {
    let mut buf = [0u8; 32 * 1024];
    let mut digest = Sha256::new();
    let mut size = 0;
    while live() {
        let remaining = (asset.size - size + 1).min(buf.len() as u64) as usize;
        let read = source
            .read(&mut buf[..remaining])
            .map_err(|_| Failure::Network)?;
        if !live() {
            return Err(Failure::Cancelled);
        }
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > asset.size {
            return Err(Failure::Size);
        }
        digest.update(&buf[..read]);
        writer.write_all(&buf[..read]).map_err(|_| Failure::Io)?;
        advance(size);
    }
    if !live() {
        return Err(Failure::Cancelled);
    }
    if size != asset.size {
        return Err(Failure::Size);
    }
    let hash: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hash != asset.sha256 {
        return Err(Failure::Hash);
    }
    Ok(())
}

#[cfg(windows)]
fn verified_existing(
    file: std::fs::File,
    asset: &Asset,
    live: &dyn Fn() -> bool,
) -> Result<(), Failure> {
    let size = file.metadata().map_err(|_| Failure::Unsafe)?.len();
    if size != asset.size {
        return Err(Failure::Conflict);
    }
    verify_bytes(file, std::io::sink(), asset, live, &|_| {}).map_err(|err| match err {
        Failure::Size | Failure::Hash => Failure::Conflict,
        Failure::Network => Failure::Io,
        rest => rest,
    })
}

fn disk_status(root: &Path, asset: &Asset, live: &dyn Fn() -> bool) -> AssetStatus {
    #[cfg(windows)]
    {
        if !live() {
            return AssetStatus::Unavailable;
        }
        match Destination::open(&root.join(asset.relative), false, asset.model_directories())
            .and_then(|path| path.existing())
        {
            Ok(Some(file)) => match verified_existing(file, asset, live) {
                Ok(()) => AssetStatus::Installed,
                Err(Failure::Conflict) => AssetStatus::Blocked,
                Err(_) => AssetStatus::Unavailable,
            },
            Ok(None) | Err(Fault::Missing) => AssetStatus::Missing,
            Err(Fault::Unsafe | Fault::Conflict) => AssetStatus::Blocked,
            Err(Fault::Io | Fault::Cleanup) => AssetStatus::Unavailable,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (root, asset, live);
        AssetStatus::Unavailable
    }
}

#[derive(Default)]
struct StateData {
    active: Option<DownloadJob>,
    worker_running: bool,
    publishing: bool,
    cancel: bool,
}

#[derive(Clone, Default)]
pub(crate) struct DictionaryDownloads {
    inner: Arc<Mutex<StateData>>,
    #[cfg(test)]
    testing: Option<Arc<TestScope>>,
}

#[cfg(test)]
struct TestScope {
    assets: &'static [Asset],
    fetch: Box<dyn Fn(&Asset) -> Result<Body, Failure> + Send + Sync>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl DictionaryDownloads {
    fn state(&self) -> MutexGuard<'_, StateData> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn assets(&self) -> &'static [Asset] {
        #[cfg(test)]
        if let Some(test) = &self.testing {
            return test.assets;
        }
        ASSETS
    }

    fn body(&self, asset: &Asset) -> Result<Body, Failure> {
        #[cfg(test)]
        if let Some(test) = &self.testing {
            return (test.fetch)(asset);
        }
        fork_body(asset)
    }

    fn active(&self) -> Option<DownloadJob> {
        self.state().active.clone()
    }

    fn live(&self) -> bool {
        !self.state().cancel
    }

    fn pause(&self, id: &str) -> bool {
        let mut guard = self.state();
        if guard.cancel
            || guard.publishing
            || !guard.worker_running
            || !guard
                .active
                .as_ref()
                .is_some_and(|job| job.id == id && job.status == DownloadStatus::Downloading)
        {
            return false;
        }
        guard.cancel = true;
        // Keep polling until both the staging file and the worker/claims
        // have been released. A successful request is not yet a clean stop.
        if let Some(job) = guard.active.as_mut() {
            job.phase = "stopping".into();
            job.speed_bps = 0;
            job.updated_at = now();
        }
        true
    }

    fn start(&self, models: PathBuf, asset: &'static Asset) -> Result<DownloadJob, Failure> {
        let _location = MODEL_LOCATION.try_read().map_err(|_| Failure::Busy)?;
        let mut guard = self.state();
        if guard.worker_running {
            return Err(Failure::Busy);
        }
        let shared = asset
            .shared_component
            .map(|id| crate::setup::try_claim(&[id.to_owned()]).ok_or(Failure::Busy))
            .transpose()?;
        let job = DownloadJob {
            id: uuid::Uuid::new_v4().simple().to_string(),
            ids: vec![asset.id.into()],
            status: DownloadStatus::Downloading,
            phase: "waiting".into(),
            downloaded: 0,
            total: asset.size,
            speed_bps: 0,
            waiting_s: 0,
            parts: vec![PartProgress {
                id: asset.id.into(),
                done: 0,
                total: asset.size,
            }],
            error_code: None,
            error: None,
            started_at: now(),
            updated_at: now(),
        };
        guard.worker_running = true;
        guard.publishing = false;
        guard.cancel = false;
        guard.active = Some(job.clone());
        drop(guard);
        let this = self.clone();
        let started = std::thread::Builder::new()
            .name("ipa-dictionary-download".into())
            .spawn(move || {
                let location_guard = _location;
                let shared_component = shared;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    this.install(&models, asset)
                }))
                .unwrap_or(Err(Failure::Cleanup));
                drop(shared_component);
                drop(location_guard);
                this.finish(result);
            });
        if started.is_err() {
            self.finish(Err(Failure::Io));
            return Err(Failure::Io);
        }
        Ok(job)
    }

    #[cfg(windows)]
    fn install(&self, models: &Path, asset: &Asset) -> Result<(), Failure> {
        if !self.live() {
            return Err(Failure::Cancelled);
        }
        let location = Destination::open(
            &models.join(asset.relative),
            true,
            asset.model_directories(),
        )?;
        if let Some(file) = location.existing()? {
            return verified_existing(file, asset, &|| self.live());
        }
        if !self.live() {
            return Err(Failure::Cancelled);
        }
        // Validate/stage the local destination before making a request.
        let mut stage = location.stage()?;
        let result = self.transfer(asset, &mut stage);
        if result.is_err() {
            stage.discard().map_err(|_| Failure::Cleanup)?;
        }
        result
    }

    #[cfg(windows)]
    fn transfer(&self, asset: &Asset, stage: &mut Stage<'_>) -> Result<(), Failure> {
        let start = Instant::now();
        self.progress("download", 0, start);
        if !self.live() {
            return Err(Failure::Cancelled);
        }
        let source = self.body(asset)?;
        verify_bytes(source, stage.file(), asset, &|| self.live(), &|n| {
            self.progress("download", n, start)
        })?;
        self.progress("verify", asset.size, start);
        stage.file().sync_all().map_err(|_| Failure::Io)?;
        self.publish(stage)
    }

    #[cfg(not(windows))]
    fn install(&self, _models: &Path, _asset: &Asset) -> Result<(), Failure> {
        Err(Failure::Unsafe)
    }

    #[cfg(windows)]
    fn progress(&self, phase: &str, n: u64, start: Instant) {
        let mut state = self.state();
        if state.cancel {
            return;
        }
        if let Some(job) = state
            .active
            .as_mut()
            .filter(|job| job.status == DownloadStatus::Downloading)
        {
            job.phase = phase.into();
            job.downloaded = n;
            job.speed_bps = (n as f64 / start.elapsed().as_secs_f64().max(0.01)) as u64;
            if let Some(part) = job.parts.first_mut() {
                part.done = n;
            }
            job.updated_at = now();
        }
    }

    #[cfg(windows)]
    fn publish(&self, stage: &mut Stage<'_>) -> Result<(), Failure> {
        // Linearize cancel vs. publication without holding the app state
        // mutex across a filesystem syscall. After claiming publication,
        // cancel returns false: an in-progress native rename isn't stoppable.
        {
            let mut state = self.state();
            if state.cancel {
                return Err(Failure::Cancelled);
            }
            state.publishing = true;
        }
        stage.publish().map_err(Failure::from)
    }

    fn finish(&self, result: Result<(), Failure>) {
        let mut state = self.state();
        state.worker_running = false;
        state.publishing = false;
        let cancelled = state.cancel;
        if let Some(job) = state.active.as_mut() {
            job.updated_at = now();
            job.speed_bps = 0;
            if (cancelled && result != Err(Failure::Cleanup)) || result == Err(Failure::Cancelled) {
                job.status = DownloadStatus::Paused;
                job.phase.clear();
            } else if let Err(err) = result {
                if err == Failure::Cleanup {
                    job.phase.clear();
                }
                job.status = DownloadStatus::Failed;
                job.error_code = Some(err.code().into());
            } else {
                complete(job);
            }
        }
    }
}

fn complete(job: &mut DownloadJob) {
    job.status = DownloadStatus::Completed;
    job.phase.clear();
    job.downloaded = job.total;
    job.speed_bps = 0;
    for part in &mut job.parts {
        part.done = part.total;
    }
    job.updated_at = now();
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
}

fn reply(value: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn error(status: StatusCode, code: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"code":code,"detail":code})),
    )
        .into_response()
}

fn authorized(state: &AppState, headers: &HeaderMap, agent: Option<Extension<McpCall>>) -> bool {
    agent.is_none()
        && state
            .desktop_acting_settings
            .as_ref()
            .is_some_and(|owner| owner.permits(headers))
}

async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
) -> Response {
    // This is a capability hint, not authorization: same-origin WebView GET
    // may omit Origin. POST still requires the exact per-launch credential
    // and Origin; the generic MCP reader always reports false.
    let can_download = cfg!(windows)
        && state.desktop_acting_settings.is_some()
        && agent.is_none()
        && !crate::app::agent::by_agent(&headers);
    let assets = state.ipa_dictionary_downloads.assets();
    let models = state.models_root.clone();
    // Snapshot the job before inspecting its file. If a job finishes during
    // the disk check, a poll still sees it as active and keeps polling rather
    // than observing Completed alongside a read from before publication.
    let active = state.ipa_dictionary_downloads.active();
    let available = tokio::task::spawn_blocking(move || {
        stress_hints::bounded_disk(move |live| {
            assets
                .iter()
                .map(|a| disk_status(&models, a, live))
                .collect::<Vec<_>>()
        })
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    let components=assets.iter().zip(available.into_iter().chain(std::iter::repeat(AssetStatus::Unavailable)))
        .map(|(asset,seen)|json!({"id":asset.id,"name":asset.name,"size":asset.size,"sha256":asset.sha256,
        "source":asset.source,"sourceUrl":asset.url,"license":asset.license,"licenseUrl":asset.license_url,"status":seen}))
        .collect::<Vec<_>>();
    reply(json!({"canDownload":can_download,"components":components,"active":active}))
}

async fn download(
    State(state): State<AppState>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Request>,
) -> Response {
    if !authorized(&state, &headers, agent) {
        return error(StatusCode::FORBIDDEN, "forbidden");
    }
    if !cfg!(windows) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "unsupported");
    }
    let dl = &state.ipa_dictionary_downloads;
    let Some(asset) = dl.assets().iter().find(|a| a.id == req.id) else {
        return error(StatusCode::BAD_REQUEST, "unknown_component");
    };
    match dl.start(state.models_root.clone(), asset) {
        Ok(job) => reply(json!({"download":job})),
        Err(Failure::Busy) => error(StatusCode::CONFLICT, "busy"),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, e.code()),
    }
}

async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    agent: Option<Extension<McpCall>>,
    Json(req): Json<Request>,
) -> Response {
    if !authorized(&state, &headers, agent) {
        return error(StatusCode::FORBIDDEN, "forbidden");
    }
    if !cfg!(windows) {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "unsupported");
    }
    reply(json!({"paused":state.ipa_dictionary_downloads.pause(&req.id)}))
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/setup/ipa-dictionaries", get(status))
        .route("/setup/ipa-dictionaries/download", post(download))
        .route("/setup/ipa-dictionaries/cancel", post(cancel))
        .layer(DefaultBodyLimit::max(256))
}

#[cfg(test)]
mod tests;
