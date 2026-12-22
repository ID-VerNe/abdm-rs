//! Local `axum` HTTP REST bridge matching AB Download Manager's Ktor server
//! (`integration/server/src/main/kotlin/com/abdownloadmanager/integration/Endpoints.kt`).

use crate::backend::{IntegrationBackend, RequestDeduplicator};
use crate::error::{BridgeError, Result};
use crate::models::{AddDownloadsFromIntegration, NewDownloadTask};
use crate::{API_KEY_HEADER, DEFAULT_HOST, DEFAULT_PORT, REQUEST_ID_TTL};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderName, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{Any, CorsLayer};

/// Configuration for the browser integration HTTP server.
#[derive(Debug, Clone)]
pub struct IntegrationSettings {
    pub host: String,
    pub port: u16,
    pub api_key_enforced: bool,
    pub api_key: Option<String>,
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self {
            host: DEFAULT_HOST.to_owned(),
            port: DEFAULT_PORT,
            api_key_enforced: false,
            api_key: None,
        }
    }
}

impl IntegrationSettings {
    /// Creates settings bound to `127.0.0.1:<port>` with optional API auth disabled.
    pub fn new(port: u16) -> Self {
        Self {
            port,
            ..Self::default()
        }
    }

    /// Creates settings with an API key configured (enforced optionally on `/add`, `/queues`, `/ping`,
    /// always enforced on `/start-headless-download` matching Ktor `AuthRequired`).
    pub fn with_api_key(port: u16, api_key: impl Into<String>, api_key_enforced: bool) -> Self {
        let key = api_key.into();
        let valid_key = if key.trim().is_empty() {
            None
        } else {
            Some(key)
        };
        Self {
            host: DEFAULT_HOST.to_owned(),
            port,
            api_key_enforced,
            api_key: valid_key,
        }
    }

    /// Returns the normalized non-blank API key if configured.
    fn normalized_api_key(&self) -> Option<&str> {
        self.api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
    }
}

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn IntegrationBackend>,
    settings: Arc<IntegrationSettings>,
    dedup: Arc<RequestDeduplicator>,
}

/// Build the `axum::Router` implementing all AB Download Manager HTTP endpoints.
pub fn build_router(
    backend: Arc<dyn IntegrationBackend>,
    settings: IntegrationSettings,
) -> Router {
    let state = AppState {
        backend,
        settings: Arc::new(settings),
        dedup: Arc::new(RequestDeduplicator::new(REQUEST_ID_TTL)),
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, HeaderName::from_static(API_KEY_HEADER)]);

    Router::new()
        .route("/add", post(handle_add))
        .route("/queues", get(handle_queues))
        .route("/ping", post(handle_ping))
        .route(
            "/start-headless-download",
            post(handle_start_headless_download),
        )
        .layer(cors)
        .with_state(state)
}

/// Handle to a running [`IntegrationServer`].
pub struct IntegrationServerHandle {
    addr: SocketAddr,
    cancel: CancellationToken,
    task: JoinHandle<std::io::Result<()>>,
}

impl IntegrationServerHandle {
    /// Actual bound socket address (useful when started with port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Actual bound port.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Returns the `CancellationToken` that triggers graceful shutdown.
    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Request graceful shutdown without waiting for exit.
    pub fn trigger_shutdown(&self) {
        self.cancel.cancel();
    }

    /// Request graceful shutdown and await task completion.
    pub async fn shutdown(self) -> Result<()> {
        self.cancel.cancel();
        match self.task.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(BridgeError::Io(e)),
            Err(join_err) => Err(BridgeError::Backend(format!(
                "HTTP server task panicked or cancelled: {join_err}"
            ))),
        }
    }
}

/// Local HTTP integration server wrapper.
pub struct IntegrationServer {
    backend: Arc<dyn IntegrationBackend>,
    settings: IntegrationSettings,
}

impl IntegrationServer {
    pub fn new(backend: Arc<dyn IntegrationBackend>, settings: IntegrationSettings) -> Self {
        Self { backend, settings }
    }

    /// Bind the TCP listener and spawn the `axum` server with graceful shutdown.
    pub async fn start(self) -> Result<IntegrationServerHandle> {
        let addr_str = format!("{}:{}", self.settings.host, self.settings.port);
        let listener = TcpListener::bind(&addr_str).await?;
        let local_addr = listener.local_addr()?;
        let cancel = CancellationToken::new();
        let router = build_router(self.backend, self.settings);
        let shutdown_signal = cancel.clone();

        tracing::info!(%local_addr, "browser integration HTTP server listening");

        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    shutdown_signal.cancelled().await;
                    tracing::info!("browser integration HTTP server shutting down");
                })
                .await
        });

        Ok(IntegrationServerHandle {
            addr: local_addr,
            cancel,
            task,
        })
    }

    /// Run until `cancel` is triggered (convenience for callers owning a task).
    pub async fn serve_until(self, cancel: CancellationToken) -> Result<()> {
        let addr_str = format!("{}:{}", self.settings.host, self.settings.port);
        let listener = TcpListener::bind(&addr_str).await?;
        let local_addr = listener.local_addr()?;
        let router = build_router(self.backend, self.settings);
        tracing::info!(%local_addr, "browser integration HTTP server listening");
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                cancel.cancelled().await;
            })
            .await?;
        Ok(())
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_api_key(headers: &HeaderMap) -> Option<&str> {
    headers.get(API_KEY_HEADER).and_then(|v| v.to_str().ok())
}

fn verify_auth_required(settings: &IntegrationSettings, headers: &HeaderMap) -> bool {
    let Some(expected) = settings.normalized_api_key() else {
        return false;
    };
    let Some(received) = extract_api_key(headers) else {
        return false;
    };
    constant_time_eq(expected.as_bytes(), received.as_bytes())
}

fn verify_auth_optional(settings: &IntegrationSettings, headers: &HeaderMap) -> bool {
    if !settings.api_key_enforced {
        return true;
    }
    verify_auth_required(settings, headers)
}

fn plain_text(status: StatusCode, body: impl Into<String>) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body.into(),
    )
        .into_response()
}

fn unauthorized_response() -> Response {
    plain_text(StatusCode::UNAUTHORIZED, "Unauthorized")
}

async fn handle_add(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if !verify_auth_optional(&state.settings, &headers) {
        return unauthorized_response();
    }

    let request = match AddDownloadsFromIntegration::from_json_str(&body) {
        Ok(req) => req,
        Err(err) => {
            tracing::warn!(error = %err, "invalid /add JSON body");
            return plain_text(StatusCode::BAD_REQUEST, format!("Invalid JSON: {err}"));
        }
    };

    if state.dedup.is_duplicate(request.request_id.as_deref()) {
        tracing::debug!(request_id = ?request.request_id, "ignoring duplicate /add request");
        return plain_text(StatusCode::OK, "OK");
    }

    match state.backend.add_download_ui(request).await {
        Ok(()) => plain_text(StatusCode::OK, "OK"),
        Err(err) => {
            tracing::error!(error = %err, "add_download_ui failed");
            plain_text(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
        }
    }
}

async fn handle_queues(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_auth_optional(&state.settings, &headers) {
        return unauthorized_response();
    }

    match state.backend.list_queues().await {
        Ok(queues) => match serde_json::to_string(&queues) {
            Ok(json) => (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                json,
            )
                .into_response(),
            Err(err) => {
                tracing::error!(error = %err, "failed to serialize queues");
                plain_text(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
            }
        },
        Err(err) => {
            tracing::error!(error = %err, "list_queues failed");
            plain_text(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
        }
    }
}

async fn handle_ping(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if !verify_auth_optional(&state.settings, &headers) {
        return unauthorized_response();
    }

    match state.backend.ping().await {
        Ok(()) => plain_text(StatusCode::OK, "pong"),
        Err(err) => {
            tracing::error!(error = %err, "ping failed");
            plain_text(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
        }
    }
}

async fn handle_start_headless_download(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if !verify_auth_required(&state.settings, &headers) {
        return unauthorized_response();
    }

    let task: NewDownloadTask = match serde_json::from_str(&body) {
        Ok(t) => t,
        Err(err) => {
            tracing::warn!(error = %err, "invalid /start-headless-download JSON body");
            return plain_text(StatusCode::BAD_REQUEST, format!("Invalid JSON: {err}"));
        }
    };

    match state.backend.add_download_headless(task).await {
        Ok(_id) => plain_text(StatusCode::OK, "OK"),
        Err(err) => {
            tracing::error!(error = %err, "add_download_headless failed");
            plain_text(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
        }
    }
}
