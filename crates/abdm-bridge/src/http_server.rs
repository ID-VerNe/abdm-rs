//! Local `axum` HTTP REST bridge matching AB Download Manager's Ktor server
//! (`integration/server/src/main/kotlin/com/abdownloadmanager/integration/Endpoints.kt`).

use crate::backend::{IntegrationBackend, RequestDeduplicator};
use crate::error::{BridgeError, Result};
use crate::models::{AddDownloadsFromIntegration, NewDownloadTask};
use crate::{API_KEY_HEADER, DEFAULT_HOST, DEFAULT_PORT, REQUEST_ID_TTL};
use axum::extract::{Request, State};
use axum::http::request::Parts as RequestParts;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Configuration for the browser integration HTTP server.
///
/// The server binds to loopback only. When `api_token` is set, callers must
/// present it via `X-Api-Key` or `Authorization: Bearer <token>`.
#[derive(Debug, Clone)]
pub struct IntegrationSettings {
    pub host: String,
    pub port: u16,
    pub api_token: Option<String>,
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self {
            host: DEFAULT_HOST.to_owned(),
            port: DEFAULT_PORT,
            api_token: None,
        }
    }
}

impl IntegrationSettings {
    /// Creates settings bound to `127.0.0.1:<port>`.
    pub fn new(port: u16) -> Self {
        Self {
            port,
            ..Self::default()
        }
    }

    /// Configures an optional API token checked against `X-Api-Key` or
    /// `Authorization: Bearer <token>` using constant-time comparison.
    pub fn with_api_token(mut self, token: impl Into<String>) -> Self {
        let trimmed = token.into();
        self.api_token = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }
}

#[derive(Clone)]
struct AppState {
    backend: Arc<dyn IntegrationBackend>,
    dedup: Arc<RequestDeduplicator>,
    api_token: Option<String>,
}

fn is_allowed_origin_value(origin: &HeaderValue) -> bool {
    let Ok(raw) = origin.to_str() else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();

    for prefix in [
        "chrome-extension://",
        "moz-extension://",
        "safari-web-extension://",
        "extension://",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return !rest.is_empty() && !rest.contains('/');
        }
    }

    for host in ["http://127.0.0.1", "http://localhost", "http://[::1]"] {
        if let Some(rest) = lower.strip_prefix(host) {
            if rest.is_empty() {
                return true;
            }
            if let Some(port_str) = rest.strip_prefix(':') {
                return !port_str.is_empty() && port_str.bytes().all(|b| b.is_ascii_digit());
            }
            return false;
        }
    }

    false
}

fn is_allowed_origin(origin: &HeaderValue, _req: &RequestParts) -> bool {
    is_allowed_origin_value(origin)
}

fn parse_loopback_host_header(raw: &str) -> Option<(&str, Option<u16>)> {
    if raw.is_empty() || raw.bytes().any(|b| b.is_ascii_whitespace() || b == b',') {
        return None;
    }

    let (host, port_str) = if raw.starts_with('[') {
        let close = raw.find(']')?;
        let host = &raw[..=close];
        if !host.eq_ignore_ascii_case("[::1]") {
            return None;
        }
        let rest = &raw[close + 1..];
        if rest.is_empty() {
            (host, None)
        } else {
            let p = rest.strip_prefix(':')?;
            (host, Some(p))
        }
    } else if let Some((host, p)) = raw.split_once(':') {
        (host, Some(p))
    } else {
        (raw, None)
    };

    if !(host.eq_ignore_ascii_case("127.0.0.1")
        || host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case("[::1]"))
    {
        return None;
    }

    let port = match port_str {
        None => None,
        Some(p) => {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let parsed = p.parse::<u16>().ok()?;
            if parsed == 0 {
                return None;
            }
            Some(parsed)
        }
    };

    Some((host, port))
}

fn is_valid_loopback_host(headers: &HeaderMap, expected_port: Option<u16>) -> bool {
    let mut host_values = headers.get_all(header::HOST).iter();
    let Some(first) = host_values.next() else {
        return false;
    };
    if host_values.next().is_some() {
        return false;
    }
    let Ok(raw) = first.to_str() else {
        return false;
    };
    let Some((_host, port)) = parse_loopback_host_header(raw) else {
        return false;
    };
    if let Some(bound_port) = expected_port {
        let effective_port = port.unwrap_or(80);
        if effective_port != bound_port {
            return false;
        }
    }
    true
}

fn has_valid_optional_origin(headers: &HeaderMap, method: &Method) -> bool {
    if *method == Method::OPTIONS {
        return true;
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(first) = origins.next() else {
        return true;
    };
    if origins.next().is_some() {
        return false;
    }
    is_allowed_origin_value(first)
}

async fn host_and_origin_guard(
    State(expected_port): State<Option<u16>>,
    req: Request,
    next: Next,
) -> Response {
    if !is_valid_loopback_host(req.headers(), expected_port) {
        return plain_text(StatusCode::FORBIDDEN, "Forbidden: invalid Host header");
    }
    if !has_valid_optional_origin(req.headers(), req.method()) {
        return plain_text(StatusCode::FORBIDDEN, "Forbidden: disallowed Origin header");
    }
    next.run(req).await
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_authorized(headers: &HeaderMap, expected: Option<&str>) -> bool {
    let Some(expected) = expected.filter(|s| !s.is_empty()) else {
        return true;
    };
    let expected_bytes = expected.as_bytes();

    if let Some(val) = headers.get(API_KEY_HEADER).and_then(|v| v.to_str().ok()) {
        if constant_time_eq(val.trim().as_bytes(), expected_bytes) {
            return true;
        }
    }

    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(token) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            if constant_time_eq(token.trim().as_bytes(), expected_bytes) {
                return true;
            }
        }
    }

    false
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(val) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let media_type = val.split(';').next().unwrap_or("").trim();
    media_type.eq_ignore_ascii_case("application/json")
}

/// Build the `axum::Router` implementing all AB Download Manager HTTP endpoints.
pub fn build_router(backend: Arc<dyn IntegrationBackend>, settings: IntegrationSettings) -> Router {
    let expected_port = (settings.port != 0).then_some(settings.port);
    let state = AppState {
        backend,
        dedup: Arc::new(RequestDeduplicator::new(REQUEST_ID_TTL)),
        api_token: settings.api_token,
    };

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(is_allowed_origin))
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static(API_KEY_HEADER),
        ]);

    Router::new()
        .route("/add", post(handle_add))
        .route("/queues", get(handle_queues))
        .route("/ping", post(handle_ping))
        .route(
            "/start-headless-download",
            post(handle_start_headless_download),
        )
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            expected_port,
            host_and_origin_guard,
        ))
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
        let mut settings = self.settings;
        settings.port = local_addr.port();
        let router = build_router(self.backend, settings);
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
        let mut settings = self.settings;
        settings.port = local_addr.port();
        let router = build_router(self.backend, settings);
        tracing::info!(%local_addr, "browser integration HTTP server listening");
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                cancel.cancelled().await;
            })
            .await?;
        Ok(())
    }
}

fn plain_text(status: StatusCode, body: impl Into<String>) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body.into(),
    )
        .into_response()
}

async fn handle_add(State(state): State<AppState>, headers: HeaderMap, body: String) -> Response {
    if !is_authorized(&headers, state.api_token.as_deref()) {
        return plain_text(StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    if !is_json_content_type(&headers) {
        return plain_text(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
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
    if !is_authorized(&headers, state.api_token.as_deref()) {
        return plain_text(StatusCode::UNAUTHORIZED, "Unauthorized");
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
    if !is_authorized(&headers, state.api_token.as_deref()) {
        return plain_text(StatusCode::UNAUTHORIZED, "Unauthorized");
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
    if !is_authorized(&headers, state.api_token.as_deref()) {
        return plain_text(StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    if !is_json_content_type(&headers) {
        return plain_text(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_hosts(hosts: &[&str]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for h in hosts {
            map.append(header::HOST, HeaderValue::from_str(h).unwrap());
        }
        map
    }

    #[test]
    fn host_validation_accepts_loopback_and_rejects_invalid_hosts() {
        assert!(is_valid_loopback_host(
            &headers_with_hosts(&["127.0.0.1:15151"]),
            Some(15151)
        ));
        assert!(is_valid_loopback_host(
            &headers_with_hosts(&["LOCALHOST:15151"]),
            Some(15151)
        ));
        assert!(is_valid_loopback_host(
            &headers_with_hosts(&["[::1]:15151"]),
            Some(15151)
        ));
        assert!(is_valid_loopback_host(
            &headers_with_hosts(&["127.0.0.1"]),
            Some(80)
        ));
        assert!(is_valid_loopback_host(
            &headers_with_hosts(&["localhost"]),
            None
        ));

        // Missing, duplicate, wrong port, non-loopback, malformed
        assert!(!is_valid_loopback_host(
            &headers_with_hosts(&[]),
            Some(15151)
        ));
        assert!(!is_valid_loopback_host(
            &headers_with_hosts(&["127.0.0.1:15151", "127.0.0.1:15151"]),
            Some(15151)
        ));
        assert!(!is_valid_loopback_host(
            &headers_with_hosts(&["127.0.0.1:9999"]),
            Some(15151)
        ));
        assert!(!is_valid_loopback_host(
            &headers_with_hosts(&["127.0.0.1"]),
            Some(15151)
        ));
        for bad in [
            "rebind.example:15151",
            "127.0.0.1.evil.com:15151",
            "localhost.evil.com:15151",
            "127.0.0.1:",
            "127.0.0.1:0",
            "127.0.0.1:abc",
            "127.0.0.1:15151,127.0.0.1:15151",
            "[::2]:15151",
            "user@127.0.0.1:15151",
        ] {
            assert!(
                !is_valid_loopback_host(&headers_with_hosts(&[bad]), Some(15151)),
                "expected Host {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn origin_validation_rejects_disallowed_and_duplicate_origins() {
        let empty = HeaderMap::new();
        assert!(has_valid_optional_origin(&empty, &Method::POST));

        let mut bad = HeaderMap::new();
        bad.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example.com"),
        );
        assert!(!has_valid_optional_origin(&bad, &Method::GET));
        assert!(!has_valid_optional_origin(&bad, &Method::POST));
        assert!(has_valid_optional_origin(&bad, &Method::OPTIONS));

        let mut dup = HeaderMap::new();
        dup.append(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:15151"),
        );
        dup.append(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:15151"),
        );
        assert!(!has_valid_optional_origin(&dup, &Method::POST));
    }
}
