//! Local experimental mode preference and narrowly scoped desktop authority.

use crate::AppState;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{ErrorKind, Read},
    path::Path,
    sync::OnceLock,
};
use subtle::ConstantTimeEq;

const FILE: &str = "acting-settings.json";
const TOKEN_HEADER: &str = "x-speech-settings-token";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Activation {
    pub acting: bool,
    pub line: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    enabled: bool,
}

fn preference(root: &Path) -> Result<Option<bool>, String> {
    match std::fs::File::open(root.join(FILE)) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(257)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > 256 {
                return Err("acting settings exceed the size limit".into());
            }
            serde_json::from_slice::<Preference>(&bytes)
                .map(|settings| Some(settings.enabled))
                .map_err(|e| e.to_string())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

impl Activation {
    fn resolve(saved: Result<Option<bool>, String>, legacy: Self) -> Self {
        match saved {
            Ok(None) => legacy,
            Ok(Some(enabled)) => Self {
                acting: enabled,
                line: enabled,
            },
            Err(_) => Self::default(),
        }
    }

    fn legacy() -> Self {
        let acting = std::env::var("SPEECH_STUDIO_ACTING").as_deref() == Ok("1");
        Self {
            acting,
            line: acting && std::env::var("SPEECH_STUDIO_ACTING_LINE").as_deref() == Ok("1"),
        }
    }

    pub(crate) fn load(root: &Path) -> Self {
        let saved = preference(root);
        if let Err(error) = &saved {
            tracing::warn!(%error, "invalid local acting settings; experimental routes will stay off");
        }
        Self::resolve(saved, Self::legacy())
    }
}

static STARTUP: OnceLock<Activation> = OnceLock::new();

pub(crate) fn register_startup(activation: Activation) {
    // The live server is owned by one process. Tests can build isolated routers
    // directly without replacing the process-wide MCP/attestation snapshot.
    let _ = STARTUP.set(activation);
}

pub(crate) fn startup() -> Activation {
    STARTUP.get().copied().unwrap_or_else(Activation::legacy)
}

/// One private per-launch credential shared only by the embedded server and
/// the desktop's main WebView. It is never written to disk or exposed by GET.
#[derive(Clone)]
pub struct DesktopActingSettings {
    origin: String,
    token: String,
}

impl DesktopActingSettings {
    pub fn new(port: u16) -> Self {
        Self {
            // A browser serializes the default HTTP port without ":80".
            origin: if port == 80 {
                "http://127.0.0.1".into()
            } else {
                format!("http://127.0.0.1:{port}")
            },
            token: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
        }
    }

    pub fn initialization_script(&self) -> String {
        // The script can also be evaluated on later documents and frames.
        // Never install a credential on an external origin or a child frame.
        format!(
            "if (window === window.top && location.origin === {}) Object.defineProperty(window, '__SPEECH_ACTING_SETTINGS_TOKEN__', {{ value: {} }});",
            json!(self.origin),
            json!(self.token),
        )
    }

    pub(crate) fn permits(&self, headers: &HeaderMap) -> bool {
        let equal_one = |name, expected: &[u8]| {
            let all = headers.get_all(name);
            let mut values = all.iter();
            values
                .next()
                .is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected)))
                && values.next().is_none()
        };
        !crate::app::tools::by_agent(headers)
            && equal_one(TOKEN_HEADER, self.token.as_bytes())
            && equal_one(header::ORIGIN.as_str(), self.origin.as_bytes())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    enabled: bool,
    partial: bool,
    active: bool,
    line_active: bool,
    restart_required: bool,
    can_write: bool,
}

fn view(st: &AppState, next: Activation) -> View {
    View {
        enabled: next.acting && next.line,
        partial: next.acting && !next.line,
        active: st.acting_at_startup.acting,
        line_active: st.acting_at_startup.line,
        restart_required: next != st.acting_at_startup,
        can_write: st.desktop_acting_settings.is_some(),
    }
}

pub(super) fn routes() -> Router<AppState> {
    Router::new().route(
        "/settings/acting",
        get(read).put(write).layer(DefaultBodyLimit::max(256)),
    )
}

async fn read(State(st): State<AppState>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(view(&st, Activation::load(&st.repo_root))),
    )
}

async fn write(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(p): Json<Preference>,
) -> Response {
    if !st
        .desktop_acting_settings
        .as_ref()
        .is_some_and(|access| access.permits(&headers))
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"code":"desktop_required"})),
        )
            .into_response();
    }
    let next = Activation::resolve(Ok(Some(p.enabled)), Activation::default());
    let root = st.repo_root.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let body = serde_json::to_vec(&p).map_err(|e| e.to_string())?;
        crate::platform::fs::write_atomic(&root.join(FILE), &body).map_err(|e| e.to_string())
    })
    .await;
    if !matches!(saved, Ok(Ok(()))) {
        tracing::warn!("could not persist local acting settings");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"code":"store_failed"})),
        )
            .into_response();
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(view(&st, next))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    #[test]
    fn default_legacy_and_explicit_preference_have_distinct_precedence() {
        let off = Activation::default();
        let legacy = Activation {
            acting: true,
            line: false,
        };
        let both = Activation {
            acting: true,
            line: true,
        };
        assert_eq!(Activation::resolve(Ok(None), off), off);
        assert_eq!(Activation::resolve(Ok(None), legacy), legacy);
        assert_eq!(Activation::resolve(Ok(None), both), both);
        assert_eq!(Activation::resolve(Ok(Some(false)), both), off);
        assert_eq!(Activation::resolve(Ok(Some(true)), off), both);
        assert_eq!(Activation::resolve(Ok(Some(true)), legacy), both);
        assert_eq!(Activation::resolve(Err("invalid".into()), both), off);
    }

    #[test]
    fn main_window_bootstrap_is_origin_and_top_frame_bound() {
        let access = DesktopActingSettings::new(8797);
        let script = access.initialization_script();
        assert!(script.contains("window === window.top"));
        assert!(script.contains("location.origin === \"http://127.0.0.1:8797\""));
        assert!(script.contains(&access.token));
        assert_eq!(access.token.len(), 64);
        assert_ne!(access.token, DesktopActingSettings::new(8797).token);
        let mut headers = HeaderMap::new();
        headers.insert(header::ORIGIN, "http://127.0.0.1:8797".parse().unwrap());
        headers.insert(TOKEN_HEADER, access.token.parse().unwrap());
        assert!(access.permits(&headers));
        headers.insert("x-speech-agent", "1".parse().unwrap());
        assert!(!access.permits(&headers));
        headers.remove("x-speech-agent");
        headers.append(TOKEN_HEADER, access.token.parse().unwrap());
        assert!(!access.permits(&headers));
    }

    #[tokio::test]
    async fn legacy_partial_status_can_enable_both_on_the_default_http_port() {
        let root = tempfile::tempdir().unwrap();
        let access = DesktopActingSettings::new(80);
        let legacy = Activation {
            acting: true,
            line: false,
        };
        let mut state = AppState::new(root.path());
        state.acting_at_startup = legacy;
        state.desktop_acting_settings = Some(access.clone());
        assert!(
            access
                .initialization_script()
                .contains("location.origin === \"http://127.0.0.1\"")
        );
        assert_eq!(
            serde_json::to_value(view(&state, legacy)).unwrap(),
            json!({
                "enabled":false,"partial":true,"active":true,
                "lineActive":false,"restartRequired":false,"canWrite":true,
            }),
        );
        let desktop = crate::build_router(state);
        let put = |origin| {
            Request::put("http://127.0.0.1/settings/acting")
                .header(header::ORIGIN, origin)
                .header(TOKEN_HEADER, access.token.as_str())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"enabled":true}"#))
                .unwrap()
        };
        let noncanonical = desktop
            .clone()
            .oneshot(put("http://127.0.0.1:80"))
            .await
            .unwrap();
        assert_eq!(noncanonical.status(), StatusCode::FORBIDDEN);
        let res = desktop
            .clone()
            .oneshot(put("http://127.0.0.1"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            payload(res).await,
            json!({
                "enabled":true,"partial":false,"active":true,
                "lineActive":false,"restartRequired":true,"canWrite":true,
            }),
        );
        assert_eq!(preference(root.path()).unwrap(), Some(true));
        let restarted = AppState::new(root.path());
        assert_eq!(
            restarted.acting_at_startup,
            Activation {
                acting: true,
                line: true
            },
        );
    }

    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        body: Option<&str>,
        origin: Option<&str>,
        token: Option<&str>,
    ) -> Response {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:8797");
        if let Some(origin) = origin {
            req = req.header(header::ORIGIN, origin);
        }
        if let Some(token) = token {
            req = req.header(TOKEN_HEADER, token);
        }
        if body.is_some() {
            req = req.header(header::CONTENT_TYPE, "application/json");
        }
        app.clone()
            .oneshot(
                req.body(Body::from(body.unwrap_or_default().to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn payload(res: Response) -> serde_json::Value {
        serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn normal_router_setting_is_local_authenticated_and_applied_only_on_restart() {
        let root = tempfile::tempdir().unwrap();
        let origin = "http://127.0.0.1:8797";
        let access = DesktopActingSettings::new(8797);
        let token = access.token.as_str();
        let mut state = AppState::new(root.path());
        // Make the test independent of a developer's shell environment.
        state.acting_at_startup = Activation::default();
        let standalone = crate::build_router(state.clone());
        let path = "/settings/acting";
        let enable = Some(r#"{"enabled":true}"#);
        let pid = uuid::Uuid::new_v4().simple().to_string();
        crate::speech::save(
            &root.path().join("workspace"),
            &pid,
            &crate::speech::from_text("Acting preference fixture", "First line.", "Narrator"),
        )
        .unwrap();
        let route = format!("/projects/{pid}/performance/status");
        let view = payload(request(&standalone, "GET", path, None, None, None).await).await;
        assert_eq!(view["active"], false);
        assert_eq!(view["canWrite"], false);
        assert!(!view.to_string().contains(token));
        assert_eq!(
            request(&standalone, "PUT", path, enable, Some(origin), Some(token))
                .await
                .status(),
            StatusCode::FORBIDDEN
        );

        state.desktop_acting_settings = Some(access.clone());
        let desktop = crate::build_router(state);
        assert_eq!(
            request(&desktop, "GET", &route, None, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        for (origin, token) in [
            (None, Some(token)),
            (Some(origin), None),
            (Some(origin), Some("wrong-token")),
            (Some("https://foreign.invalid"), Some(token)),
            (Some("http://127.0.0.1:8798"), Some(token)),
        ] {
            assert_eq!(
                request(&desktop, "PUT", path, enable, origin, token)
                    .await
                    .status(),
                StatusCode::FORBIDDEN
            );
        }
        assert!(
            !root.path().join(FILE).exists(),
            "an unauthorized request is never persisted"
        );

        let view =
            payload(request(&desktop, "PUT", path, enable, Some(origin), Some(token)).await).await;
        assert_eq!(
            view,
            json!({
                "enabled":true,"partial":false,"active":false,"lineActive":false,"restartRequired":true,"canWrite":true,
            })
        );
        assert_eq!(
            request(&desktop, "GET", &route, None, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        let mut state = AppState::new(root.path());
        assert_eq!(
            state.acting_at_startup,
            Activation {
                acting: true,
                line: true
            }
        );
        state.desktop_acting_settings = Some(access.clone());
        let restarted = crate::build_router(state);
        assert_eq!(
            request(&restarted, "GET", &route, None, None, None)
                .await
                .status(),
            StatusCode::OK
        );
        let view = payload(request(&restarted, "GET", path, None, None, None).await).await;
        assert_eq!(
            view,
            json!({
                "enabled":true,"partial":false,"active":true,"lineActive":true,"restartRequired":false,"canWrite":true,
            })
        );

        let view = payload(
            request(
                &restarted,
                "PUT",
                path,
                Some(r#"{"enabled":false}"#),
                Some(origin),
                Some(token),
            )
            .await,
        )
        .await;
        assert_eq!(
            view,
            json!({
                "enabled":false,"partial":false,"active":true,"lineActive":true,"restartRequired":true,"canWrite":true,
            })
        );
        let state = AppState::new(root.path());
        assert_eq!(state.acting_at_startup, Activation::default());
        assert_eq!(
            request(&crate::build_router(state), "GET", &route, None, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
}
