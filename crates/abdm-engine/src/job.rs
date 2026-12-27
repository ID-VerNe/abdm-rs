//! Shared `DownloadJob` trait, events, and runtime context used by `DownloadManager`.

use crate::error::EngineResult;
use crate::monitor::JobProgressSnapshot;
use abdm_core::{
    DownloadId, DownloadItem, DownloadItemContext, DownloadJobExtraConfig, DownloadJobStatus,
    DownloadListStorage, DownloadSettings, DownloadStatus, PartListStorage, Parts, SpeedLimiter,
};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// Events emitted by [`crate::manager::DownloadManager`].
#[derive(Debug, Clone)]
pub enum DownloadManagerEvent {
    JobAdded {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobStarting {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobStarted {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobPaused {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobError {
        item: DownloadItem,
        context: DownloadItemContext,
        reason: String,
    },
    JobCompleted {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobRemoved {
        item: DownloadItem,
        context: DownloadItemContext,
    },
    JobChanged {
        item: DownloadItem,
        context: DownloadItemContext,
    },
}

/// Notifications sent from a running job back to `DownloadManager`.
#[derive(Debug, Clone)]
pub enum JobEvent {
    Starting(DownloadItem),
    Started(DownloadItem),
    Paused(DownloadItem),
    Failed { item: DownloadItem, reason: String },
    Completed(DownloadItem),
    Changed(DownloadItem),
}

/// Shared runtime dependencies injected into every `DownloadJob`.
#[derive(Clone)]
pub struct JobContext {
    pub download_storage: Arc<dyn DownloadListStorage>,
    pub part_storage: Arc<dyn PartListStorage>,
    pub global_speed_limiter: SpeedLimiter,
    pub download_data_folder: PathBuf,
    pub settings: Arc<parking_lot::RwLock<DownloadSettings>>,
    pub retry_base_delay: Duration,
    pub event_tx: mpsc::UnboundedSender<JobEvent>,
}

impl JobContext {
    pub fn settings(&self) -> DownloadSettings {
        self.settings.read().clone()
    }

    pub fn output_file_for(item: &DownloadItem) -> PathBuf {
        PathBuf::from(item.folder()).join(item.name())
    }
}

/// Common interface implemented by `HttpDownloadJob` and `HlsDownloadJob`.
#[async_trait]
pub trait DownloadJob: Send + Sync {
    fn id(&self) -> DownloadId;
    fn download_item(&self) -> DownloadItem;
    fn status(&self) -> DownloadJobStatus;
    fn downloaded_bytes(&self) -> i64;
    fn progress_snapshot(&self) -> JobProgressSnapshot;
    fn output_file(&self) -> PathBuf;

    /// Initialize destination handles and restore persisted part state from storage.
    async fn boot(&self) -> EngineResult<()>;

    /// Lightweight boot for brand-new downloads that have no persisted parts on disk yet.
    async fn boot_new(&self) -> EngineResult<()> {
        self.boot().await
    }

    /// Start or resume downloading.
    async fn resume(&self) -> EngineResult<()>;

    /// Pause/cancel downloading and persist current state to storage.
    async fn pause(&self) -> EngineResult<()>;

    /// Reset download progress, metadata, and persisted parts back to `Added`.
    async fn reset(&self) -> EngineResult<()>;

    /// Clean up temp/part files and optionally remove the final output file.
    async fn on_removed(&self, remove_output_file: bool);

    /// Apply live setting changes (thread count, global speed limit, etc.).
    fn reload_settings(&self);

    /// Update the item configuration (folder/name/threads/speed limit/credentials) safely.
    async fn update_item(
        &self,
        updater: Box<dyn for<'a> FnOnce(&'a mut DownloadItem) + Send>,
        extra_config: Option<DownloadJobExtraConfig>,
    ) -> EngineResult<DownloadItem>;

    /// Apply optional downloader-specific extra config.
    async fn apply_extra_config(&self, extra_config: DownloadJobExtraConfig) -> EngineResult<()>;

    /// Return current persisted parts representation for inspection/testing.
    fn current_parts(&self) -> Parts;

    /// Flush and persist current item + parts state immediately.
    async fn save_state(&self) -> EngineResult<()>;
}

/// Helper to create a broadcast channel with sensible buffer capacity.
pub fn new_event_channel() -> (
    broadcast::Sender<DownloadManagerEvent>,
    broadcast::Receiver<DownloadManagerEvent>,
) {
    broadcast::channel(128)
}

/// Helper to check whether a directory path is writable / valid on Windows.
pub fn validate_folder_path(folder: &Path) -> EngineResult<()> {
    let s = folder.to_string_lossy();
    if s.trim().is_empty() {
        return Err(crate::error::EngineError::InvalidPath(
            "folder path is empty".to_string(),
        ));
    }
    std::fs::create_dir_all(folder).map_err(|e| {
        crate::error::EngineError::InvalidPath(format!("cannot create folder '{}': {e}", s))
    })?;
    Ok(())
}

/// Helper to transition a completed item timestamp.
pub fn mark_completed(item: &mut DownloadItem) {
    item.set_status(DownloadStatus::Completed);
    item.set_complete_time(Some(chrono::Utc::now().timestamp_millis()));
}
