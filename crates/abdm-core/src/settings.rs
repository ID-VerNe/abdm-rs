use crate::download_item::DownloadSettings;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_API_PORT: u16 = 15151;
pub const APP_DATA_FOLDER_NAME: &str = "ABDM-rs";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SpeedLimitMode {
    #[default]
    Disabled,
    Enabled,
    EnabledWhenBusy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SupportedSizeUnits {
    BinaryBits,
    #[default]
    BinaryBytes,
    DecimalBits,
    DecimalBytes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerHostSettingsItem {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "userAgent")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "threadCount")]
    pub thread_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "speedLimit")]
    pub speed_limit: Option<u64>,
}

/// Application settings mirroring Kotlin `IAppSettingsModel` & `DefaultAppSettings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    pub default_dark_theme: String,
    pub default_light_theme: String,
    pub language: Option<String>,
    pub font: Option<String>,
    pub ui_scale: Option<f32>,
    pub show_icon_labels: bool,
    pub use_relative_date_time: bool,
    pub thread_count: u32,
    pub max_concurrent_downloads: u32,
    pub max_download_retry_count: u32,
    pub dynamic_part_creation: bool,
    pub use_server_last_modified_time: bool,
    pub append_extension_to_incomplete_downloads: bool,
    pub use_sparse_file_allocation: bool,
    pub use_average_speed: bool,
    pub show_download_progress_dialog: bool,
    pub show_download_completion_dialog: bool,
    pub use_speed_limit: SpeedLimitMode,
    pub speed_limit: u64,
    pub min_part_size: u64,
    pub auto_start_on_boot: bool,
    pub notification_sound: bool,
    pub general_notification_sound: String,
    pub success_notification_sound: String,
    pub error_notification_sound: String,
    pub default_download_folder: String,
    pub api_enabled: bool,
    pub api_port: u16,
    pub api_auth_enabled: bool,
    pub api_auth_key: String,
    pub track_deleted_files_on_disk: bool,
    pub delete_partial_file_on_download_cancellation: bool,
    /// Pre-check "also delete local file" in the delete confirmation dialog.
    pub delete_local_file_by_default: bool,
    pub size_unit: SupportedSizeUnits,
    pub speed_unit: SupportedSizeUnits,
    pub ignore_ssl_certificates: bool,
    pub use_category_by_default: bool,
    pub user_agent: String,
    pub block_add_when_loading: bool,
    pub request_timeout_secs: u64,
    /// Check GitHub Releases for a newer version on startup.
    pub check_updates_on_startup: bool,
    /// Automatically download a newer release installer once detected.
    pub auto_download_updates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_download_folder = default_download_dir()
            .join("ABDM")
            .to_string_lossy()
            .into_owned();
        Self {
            theme: "dark".to_string(),
            default_dark_theme: "dark".to_string(),
            default_light_theme: "light".to_string(),
            language: None,
            font: None,
            ui_scale: None,
            show_icon_labels: true,
            use_relative_date_time: true,
            thread_count: DownloadSettings::DEFAULT_THREAD_COUNT,
            max_concurrent_downloads: 3,
            max_download_retry_count: 3,
            dynamic_part_creation: true,
            use_server_last_modified_time: false,
            append_extension_to_incomplete_downloads: false,
            use_sparse_file_allocation: true,
            use_average_speed: true,
            show_download_progress_dialog: true,
            show_download_completion_dialog: true,
            use_speed_limit: SpeedLimitMode::Disabled,
            speed_limit: 256 * 1024,
            min_part_size: DownloadSettings::DEFAULT_MIN_PART_SIZE,
            auto_start_on_boot: false,
            notification_sound: true,
            general_notification_sound: String::new(),
            success_notification_sound: String::new(),
            error_notification_sound: String::new(),
            default_download_folder,
            api_enabled: true,
            api_port: DEFAULT_API_PORT,
            api_auth_enabled: false,
            api_auth_key: String::new(),
            track_deleted_files_on_disk: false,
            delete_partial_file_on_download_cancellation: false,
            delete_local_file_by_default: false,
            size_unit: SupportedSizeUnits::BinaryBytes,
            speed_unit: SupportedSizeUnits::BinaryBytes,
            ignore_ssl_certificates: false,
            use_category_by_default: true,
            user_agent: String::new(),
            block_add_when_loading: true,
            request_timeout_secs: 30,
            check_updates_on_startup: true,
            auto_download_updates: true,
        }
    }
}

impl AppSettings {
    pub fn effective_global_speed_limit(&self) -> u64 {
        match self.use_speed_limit {
            SpeedLimitMode::Disabled => 0,
            SpeedLimitMode::Enabled | SpeedLimitMode::EnabledWhenBusy => self.speed_limit,
        }
    }

    pub fn to_download_settings(&self) -> DownloadSettings {
        DownloadSettings {
            default_thread_count: self.thread_count.max(1),
            dynamic_part_creation_mode: self.dynamic_part_creation,
            use_server_last_modified_time: self.use_server_last_modified_time,
            global_speed_limit: self.effective_global_speed_limit(),
            use_sparse_file_allocation: self.use_sparse_file_allocation,
            min_part_size: self.min_part_size.clamp(
                DownloadSettings::MIN_ALLOWED_MIN_PART_SIZE,
                DownloadSettings::MAX_ALLOWED_MIN_PART_SIZE,
            ),
            max_download_retry_count: self.max_download_retry_count,
            append_extension_to_incomplete_downloads: self.append_extension_to_incomplete_downloads,
        }
    }
}

/// Returns `%LOCALAPPDATA%\ABDM-rs` on Windows (or platform local data dir fallback).
pub fn default_app_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DATA_FOLDER_NAME)
}

/// Returns the user's Downloads directory fallback.
pub fn default_download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .map(|h| h.join("Downloads"))
            .unwrap_or_else(|| PathBuf::from("Downloads"))
    })
}
