//! HTTP helper client used by the Native Messaging host process and CLI to
//! communicate with the running local GUI integration server.

use crate::backend::IntegrationBackend;
use crate::error::{BridgeError, Result};
use crate::models::{AddDownloadsFromIntegration, ApiQueueModel, NewDownloadTask};
use crate::{API_KEY_HEADER, DEFAULT_HOST, DEFAULT_PORT};
use async_trait::async_trait;
use reqwest::Client;
use std::time::Duration;

/// Lightweight client for the local ABDM browser integration HTTP server.
#[derive(Debug, Clone)]
pub struct BridgeClient {
    base_url: String,
    port: u16,
    api_key: Option<String>,
    http: Client,
}

impl BridgeClient {
    /// Creates a client targeting `http://127.0.0.1:<port>`.
    pub fn new(port: u16) -> Result<Self> {
        Self::with_host_and_key(DEFAULT_HOST, port, None)
    }

    /// Creates a client targeting the default port `15151`.
    pub fn default_local() -> Result<Self> {
        Self::new(DEFAULT_PORT)
    }

    /// Creates a client with explicit host, port, and optional API key.
    pub fn with_host_and_key(host: &str, port: u16, api_key: Option<String>) -> Result<Self> {
        let http = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()?;
        let base_url = format!("http://{host}:{port}");
        let normalized_key = api_key.filter(|k| !k.trim().is_empty());
        Ok(Self {
            base_url,
            port,
            api_key: normalized_key,
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(key) => req.header(API_KEY_HEADER, key),
            None => req,
        }
    }

    async fn check_status(resp: reqwest::Response) -> Result<String> {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            Ok(body)
        } else if status == reqwest::StatusCode::UNAUTHORIZED {
            Err(BridgeError::Unauthorized)
        } else {
            Err(BridgeError::HttpStatus {
                status: status.as_u16(),
                body,
            })
        }
    }

    /// Calls `POST /ping` and returns `true` if the server replied `"pong"`.
    pub async fn check_server(&self) -> bool {
        let req = self.apply_auth(self.http.post(format!("{}/ping", self.base_url)));
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                resp.text().await.map(|t| t == "pong").unwrap_or(false)
            }
            _ => false,
        }
    }

    /// Calls `POST /ping` and propagates any transport/auth error.
    pub async fn ping(&self) -> Result<()> {
        let req = self.apply_auth(self.http.post(format!("{}/ping", self.base_url)));
        let resp = req.send().await?;
        let body = Self::check_status(resp).await?;
        if body != "pong" {
            return Err(BridgeError::Backend(format!(
                "unexpected /ping response: {body}"
            )));
        }
        Ok(())
    }

    /// Calls `POST /add` with an [`AddDownloadsFromIntegration`] payload.
    pub async fn send_add(&self, request: &AddDownloadsFromIntegration) -> Result<()> {
        let req = self
            .apply_auth(self.http.post(format!("{}/add", self.base_url)))
            .json(request);
        let resp = req.send().await?;
        Self::check_status(resp).await?;
        Ok(())
    }

    /// Calls `GET /queues` and deserializes the queue list.
    pub async fn list_queues(&self) -> Result<Vec<ApiQueueModel>> {
        let req = self.apply_auth(self.http.get(format!("{}/queues", self.base_url)));
        let resp = req.send().await?;
        let body = Self::check_status(resp).await?;
        let queues: Vec<ApiQueueModel> = serde_json::from_str(&body)?;
        Ok(queues)
    }

    /// Calls `POST /start-headless-download` (requires API key matching the server).
    pub async fn start_headless_download(&self, task: &NewDownloadTask) -> Result<()> {
        let req = self
            .apply_auth(
                self.http
                    .post(format!("{}/start-headless-download", self.base_url)),
            )
            .json(task);
        let resp = req.send().await?;
        Self::check_status(resp).await?;
        Ok(())
    }
}

/// Adapts a [`BridgeClient`] into an [`IntegrationBackend`] so the Native
/// Messaging host can forward requests to the running GUI HTTP bridge.
#[derive(Debug, Clone)]
pub struct HttpBackendAdapter {
    client: BridgeClient,
}

impl HttpBackendAdapter {
    pub fn new(client: BridgeClient) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &BridgeClient {
        &self.client
    }
}

#[async_trait]
impl IntegrationBackend for HttpBackendAdapter {
    async fn add_download_ui(&self, request: AddDownloadsFromIntegration) -> Result<()> {
        self.client.send_add(&request).await
    }

    async fn add_download_headless(&self, task: NewDownloadTask) -> Result<i64> {
        self.client.start_headless_download(&task).await?;
        // The HTTP /start-headless-download endpoint returns "OK" without an ID.
        Ok(0)
    }

    async fn list_queues(&self) -> Result<Vec<ApiQueueModel>> {
        self.client.list_queues().await
    }

    async fn ping(&self) -> Result<()> {
        self.client.ping().await
    }

    async fn get_integration_port(&self) -> Result<Option<u16>> {
        if self.client.check_server().await {
            Ok(Some(self.client.port()))
        } else {
            Ok(None)
        }
    }
}
