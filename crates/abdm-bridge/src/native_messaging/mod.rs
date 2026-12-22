//! Chrome & Firefox Native Messaging protocol, router, host runner, and
//! Windows manifest/registry installer.

pub mod host;
pub mod manifest;
pub mod messages;
pub mod router;
pub mod stdio;

pub use host::{NativeMessagingHost, NativeMessagingHostStats};
pub use manifest::{
    default_manifest_base_dir, install_manifests, query_manifest_status, uninstall_manifests,
    Browser, ChromeNativeMessagingManifest, FirefoxNativeMessagingManifest, ManifestConfig,
    ManifestStatus,
};
pub use messages::{
    generate_id, ErrorPayload, MessageContent, NativeMessagingMessage, BROWSER_ID_PREFIX,
    NATIVE_ID_PREFIX,
};
pub use router::{
    defined_handlers, AddDownloadNativeRequestHandler, NativeMessagingMessageHandler,
    NativeMessagingRouter, PingNativeRequestHandler,
};
pub use stdio::{
    StdioProtocol, TypeSafeStdioProtocol, MAX_BROWSER_TO_HOST_SIZE, MAX_HOST_TO_BROWSER_SIZE,
};
