//! Error types for `abdm-engine`.

use abdm_core::DownloadId;
use thiserror::Error;

pub type EngineResult<T> = std::result::Result<T, EngineError>;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("core error: {0}")]
    Core(#[from] abdm_core::CoreError),

    #[error("windows platform error: {0}")]
    Win(#[from] abdm_win::WinError),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("url parse error: {0}")]
    Url(#[from] url::ParseError),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("http status {status_code}: {message}")]
    HttpStatus { status_code: u16, message: String },

    #[error("too many errors: {message}")]
    TooManyError { message: String },

    #[error("file length changed on server (expected {expected}, got {actual})")]
    LengthChanged { expected: i64, actual: i64 },

    #[error("file ETag changed on server (expected {expected}, got {actual})")]
    EtagChanged { expected: String, actual: String },

    #[error("server returned a webpage instead of the expected file")]
    GotWebPage,

    #[error("server resume support changed unexpectedly (no longer supports ranged requests)")]
    ServerResumeSupportChange,

    #[error("not enough disk space (available: {available} bytes, required: {required} bytes)")]
    NoSpaceInStorage { available: u64, required: u64 },

    #[error("failed to prepare destination: {0}")]
    PrepareDestinationFailed(String),

    #[error("server returned unexpected part range (start={start}, end={end:?}, expected={expected:?}, actual={actual:?})")]
    ServerPartMismatch {
        start: i64,
        end: Option<i64>,
        expected: Option<i64>,
        actual: Option<i64>,
    },

    #[error("bad HLS response: {0}")]
    BadHlsResponse(String),

    #[error("unsupported HLS stream: {0}")]
    UnsupportedHls(String),

    #[error("duplicate download target aborted: {0}")]
    DuplicateAbort(String),

    #[error("invalid download path: {0}")]
    InvalidPath(String),

    #[error("invalid download filename: {0}")]
    InvalidFileName(String),

    #[error("download {0} not found")]
    NotFound(DownloadId),

    #[error("operation cancelled")]
    Cancelled,

    #[error("engine error: {0}")]
    Other(String),
}

impl EngineError {
    /// Returns `true` for normal user-initiated cancellations / pauses.
    pub fn is_normal_cancellation(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    /// Returns `true` when validation failed critically and retrying should NOT proceed.
    pub fn is_critical_validation(&self) -> bool {
        matches!(
            self,
            Self::LengthChanged { .. }
                | Self::EtagChanged { .. }
                | Self::GotWebPage
                | Self::ServerResumeSupportChange
                | Self::NoSpaceInStorage { .. }
                | Self::UnsupportedHls(_)
        )
    }

    /// Returns `true` for transient errors where retry with backoff makes sense.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Http(e) => {
                e.is_timeout() || e.is_connect() || e.is_body() || e.is_decode() || e.is_request()
            }
            Self::HttpStatus { status_code, .. } => {
                matches!(*status_code, 408 | 429 | 500 | 502 | 503 | 504)
            }
            Self::Io(_) => true,
            Self::ServerPartMismatch { .. } => true,
            _ => false,
        }
    }

    /// Human-readable short reason suitable for UI / `DownloadJobStatus::Canceled`.
    pub fn reason(&self) -> String {
        self.to_string()
    }
}
