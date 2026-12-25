use super::{DownloadItem, DownloadItemContext, DownloadJobExtraConfig};
use crate::utils::OnDuplicateStrategy;
use serde::{Deserialize, Serialize};

fn default_max_concurrent_downloads() -> u32 {
    DownloadSettings::DEFAULT_MAX_CONCURRENT_DOWNLOADS
}

/// Core downloader runtime settings matching Kotlin `DownloadSettings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadSettings {
    pub default_thread_count: u32,
    /// Maximum number of simultaneously active downloads; `0` means unlimited.
    #[serde(default = "default_max_concurrent_downloads")]
    pub max_concurrent_downloads: u32,
    pub dynamic_part_creation_mode: bool,
    pub use_server_last_modified_time: bool,
    /// Bytes per second; `0` means unlimited.
    pub global_speed_limit: u64,
    pub use_sparse_file_allocation: bool,
    pub min_part_size: u64,
    pub max_download_retry_count: u32,
    pub append_extension_to_incomplete_downloads: bool,
}

impl DownloadSettings {
    pub const DEFAULT_THREAD_COUNT: u32 = 8;
    pub const DEFAULT_MAX_CONCURRENT_DOWNLOADS: u32 = 3;
    pub const DEFAULT_MIN_PART_SIZE: u64 = 512 * 1024;
    pub const MIN_ALLOWED_MIN_PART_SIZE: u64 = 1024;
    pub const MAX_ALLOWED_MIN_PART_SIZE: u64 = 2 * 1024 * 1024 * 1024;
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            default_thread_count: Self::DEFAULT_THREAD_COUNT,
            max_concurrent_downloads: Self::DEFAULT_MAX_CONCURRENT_DOWNLOADS,
            dynamic_part_creation_mode: true,
            use_server_last_modified_time: false,
            global_speed_limit: 0,
            use_sparse_file_allocation: true,
            min_part_size: Self::DEFAULT_MIN_PART_SIZE,
            max_download_retry_count: 0,
            append_extension_to_incomplete_downloads: false,
        }
    }
}

/// Properties passed when adding a new download item to the manager.
#[derive(Debug, Clone)]
pub struct NewDownloadItemProps {
    pub download_item: DownloadItem,
    pub extra_config: Option<DownloadJobExtraConfig>,
    pub on_duplicate_strategy: OnDuplicateStrategy,
    pub context: DownloadItemContext,
}

impl NewDownloadItemProps {
    pub fn new(download_item: DownloadItem) -> Self {
        Self {
            download_item,
            extra_config: None,
            on_duplicate_strategy: OnDuplicateStrategy::default(),
            context: DownloadItemContext::default(),
        }
    }
}
