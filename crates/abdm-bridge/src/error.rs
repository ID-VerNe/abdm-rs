//! Error types for `abdm-bridge`.

use thiserror::Error;

/// Convenience result alias using [`BridgeError`].
pub type Result<T> = std::result::Result<T, BridgeError>;

/// Errors produced by HTTP server, client, Native Messaging framing, router, or manifest ops.
#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("HTTP server returned error status {status}: {body}")]
    HttpStatus { status: u16, body: String },

    #[error("invalid native messaging frame size {size} (min: 1, max: {max})")]
    InvalidMessageSize { size: u32, max: usize },

    #[error("message size {size} exceeds host-to-browser limit {max}")]
    MessageTooLarge { size: usize, max: usize },

    #[error("unexpected EOF while reading native messaging {context} (expected {expected} bytes, got {got})")]
    UnexpectedEof {
        context: &'static str,
        expected: usize,
        got: usize,
    },

    #[error("invalid UTF-8 payload in native messaging frame: {0}")]
    InvalidUtf8(#[from] std::string::FromUtf8Error),

    #[error("handler for native messaging action '{0}' not found")]
    HandlerNotFound(String),

    #[error("unauthorized: missing or invalid API key")]
    Unauthorized,

    #[error("invalid request: {0}")]
    BadRequest(String),

    #[error("backend error: {0}")]
    Backend(String),

    #[error("invalid configuration: {0}")]
    Config(String),

    #[cfg(windows)]
    #[error("Windows registry error at '{path}': {source}")]
    Registry {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[cfg(not(windows))]
    #[error("registry operations are only supported on Windows")]
    UnsupportedPlatform,
}
