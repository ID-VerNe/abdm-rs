//! Browser extension integration bridge for ABDM-rs.
//!
//! Provides exact wire-protocol compatibility with the AB Download Manager
//! Chrome/Firefox browser extensions across both transports:
//! - Local HTTP REST server (`axum`, default `127.0.0.1:15151`)
//! - Chrome/Firefox Native Messaging host (4-byte LE length-prefixed UTF-8 JSON over stdio)
//!
//! Also includes Windows manifest generation and `HKCU` registry installation
//! with configurable paths for isolated testing.

pub mod backend;
pub mod client;
pub mod error;
pub mod http_server;
pub mod models;
pub mod native_messaging;

use std::time::Duration;

/// Default bind host for the local browser integration HTTP server.
pub const DEFAULT_HOST: &str = "127.0.0.1";

/// Default bind port for the local browser integration HTTP server.
pub const DEFAULT_PORT: u16 = 15151;

/// Legacy header name once used by the Ktor `apiKey` plugin. Kept in CORS
/// allow-lists so older browser extensions that still send it are not blocked;
/// the local bridge itself does not enforce authentication.
pub const API_KEY_HEADER: &str = "x-api-key";

/// TTL for deduplicating repeated `/add` requests with the same `requestId` (5 minutes).
pub const REQUEST_ID_TTL: Duration = Duration::from_secs(5 * 60);

/// Native Messaging host name matching AB Download Manager's `packageName`.
pub const NATIVE_MESSAGING_HOST_NAME: &str = "com.abdownloadmanager";

/// Native Messaging host description matching AB Download Manager's `displayName`.
pub const NATIVE_MESSAGING_DESCRIPTION: &str = "AB Download Manager";

/// Official Chrome Web Store extension ID.
pub const DEFAULT_CHROME_EXTENSION_ID: &str = "bbobopahenonfdgjgaleledndnnfhooj";

/// Official Chrome extension origin (`chrome-extension://<id>/`).
pub const DEFAULT_CHROME_EXTENSION_ORIGIN: &str =
    "chrome-extension://bbobopahenonfdgjgaleledndnnfhooj/";

/// Chrome Web Store update endpoint used by Windows external-extension registry entries.
pub const CHROME_WEB_STORE_UPDATE_URL: &str = "https://clients2.google.com/service/update2/crx";

/// Chrome Web Store listing for the official browser integration extension.
pub const CHROME_WEB_STORE_DETAIL_URL: &str =
    "https://chromewebstore.google.com/detail/bbobopahenonfdgjgaleledndnnfhooj";

/// Official Firefox extension ID.
pub const DEFAULT_FIREFOX_EXTENSION_ID: &str = "firefox-integration@abdownloadmanager.com";

pub use backend::{IntegrationBackend, RequestDeduplicator};
pub use client::{BridgeClient, HttpBackendAdapter};
pub use error::{BridgeError, Result};
pub use http_server::{
    build_router, IntegrationServer, IntegrationServerHandle, IntegrationSettings,
};
pub use models::{
    AddDownloadOptionsFromIntegration, AddDownloadsFromIntegration, ApiQueueModel,
    DownloadCredentialsFromIntegration, HlsDownloadCredentialsFromIntegration,
    HttpDownloadCredentialsFromIntegration, NewDownloadTask,
};
