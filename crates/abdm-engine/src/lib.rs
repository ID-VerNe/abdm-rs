//! `abdm-engine`: async HTTP & HLS download engine, destinations, manager, and monitor.

pub mod destination;
pub mod error;
pub mod hls_downloader;
pub mod hls_parser;
pub mod http_client;
pub mod http_downloader;
pub mod job;
mod job_common;
pub mod manager;
pub mod monitor;
pub mod proxy_resolver;
pub mod queue_scheduler;

pub use destination::{
    atomic_replace, check_disk_space, incomplete_file_path, SegmentedDownloadDestination,
    SimpleDownloadDestination,
};
pub use error::{EngineError, EngineResult};
pub use hls_downloader::HlsDownloadJob;
pub use hls_parser::{
    is_hls_content_type, parse_m3u8, resolve_hls_url, ByteRange, EncryptionKey, HlsPlaylist,
    InitMap, M3u8ParseError, MasterPlaylist, MediaPlaylist, PlaylistSegment, VariantStream,
};
pub use http_client::{
    parse_last_modified_ms, HttpClientConfig, HttpDownloaderClient, HttpResponseInfo,
    RequestCredentials, DEFAULT_USER_AGENT,
};
pub use http_downloader::HttpDownloadJob;
pub use job::{DownloadJob, DownloadManagerEvent, JobContext, JobEvent};
pub use manager::{DownloadManager, DownloadManagerConfig, DownloaderRegistry};
pub use monitor::{
    build_processing_state, compute_eta_seconds, compute_percent, CompletedDownloadItemState,
    DownloadMonitor, JobProgressSnapshot, MonitorSnapshot, ProcessingDownloadItemState,
    SpeedTracker, UiPart,
};
pub use queue_scheduler::{
    plan_queue_starts, QueueTickPlan, SchedulerClock, SchedulerConfig, SystemClock,
};
