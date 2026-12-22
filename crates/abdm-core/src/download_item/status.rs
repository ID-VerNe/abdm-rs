use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Persistent lifecycle status of a download item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum DownloadStatus {
    Error,
    #[default]
    Added,
    Paused,
    Downloading,
    Completed,
}

/// Runtime job state matching Kotlin `DownloadJobStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadJobStatus {
    Downloading,
    Retrying { time_until_retry_ms: i64 },
    Resuming,
    PreparingFile { percent: Option<i32> },
    Canceled { reason: String, is_normal: bool },
    Idle,
    Finished,
}

impl DownloadJobStatus {
    pub fn order(&self) -> u8 {
        match self {
            Self::Downloading | Self::Retrying { .. } | Self::Resuming => 0,
            Self::PreparingFile { .. } => 1,
            Self::Canceled { .. } | Self::Idle => 2,
            Self::Finished => 3,
        }
    }

    pub fn as_download_status(&self) -> DownloadStatus {
        match self {
            Self::Downloading | Self::Resuming | Self::PreparingFile { .. } => {
                DownloadStatus::Downloading
            }
            Self::Retrying { .. } => DownloadStatus::Paused,
            Self::Canceled { is_normal, .. } => {
                if *is_normal {
                    DownloadStatus::Paused
                } else {
                    DownloadStatus::Error
                }
            }
            Self::Idle => DownloadStatus::Added,
            Self::Finished => DownloadStatus::Completed,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Downloading
                | Self::Retrying { .. }
                | Self::Resuming
                | Self::PreparingFile { .. }
        )
    }

    pub fn can_be_resumed(&self) -> bool {
        matches!(self, Self::Canceled { .. } | Self::Idle)
    }
}

/// Optional downloader-specific job configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "type")]
pub enum DownloadJobExtraConfig {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "hls")]
    Hls {
        #[serde(default)]
        variant_url: Option<String>,
        #[serde(default)]
        duration: Option<f64>,
    },
}

/// Arbitrary per-item creation context flags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadItemContext {
    #[serde(default)]
    pub added_by: Option<String>,
    #[serde(default)]
    pub resumed_by: Option<String>,
    #[serde(default)]
    pub stopped_by: Option<String>,
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub extra: HashMap<String, String>,
}
