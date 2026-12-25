use crate::download_item::DownloadSettings;
use crate::path_vars::normalize_portable_path;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_API_PORT: u16 = 15151;
pub const APP_DATA_FOLDER_NAME: &str = "ABDM-rs";

/// Default interval between background update checks (hours).
pub const DEFAULT_UPDATE_CHECK_INTERVAL_HOURS: u32 = 6;
pub const UPDATE_CHECK_INTERVAL_HOURS_MIN: u32 = 1;
pub const UPDATE_CHECK_INTERVAL_HOURS_MAX: u32 = 168;
/// Default minimum interval between automatic background update downloads (hours).
pub const DEFAULT_UPDATE_DOWNLOAD_THROTTLE_HOURS: u32 = 24;
pub const UPDATE_DOWNLOAD_THROTTLE_HOURS_MIN: u32 = 1;
pub const UPDATE_DOWNLOAD_THROTTLE_HOURS_MAX: u32 = 720;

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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "threadCount"
    )]
    pub thread_count: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "speedLimit"
    )]
    pub speed_limit: Option<u64>,
}

/// Application settings mirroring Kotlin `IAppSettingsModel` & `DefaultAppSettings`.
#[derive(Debug, Clone, PartialEq, Serialize)]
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
    /// Automatically restart and install a staged update when no downloads are active.
    pub auto_restart_after_update: bool,
    /// Hours between automatic background update checks after the startup check.
    pub update_check_interval_hours: u32,
    /// Minimum hours between automatic background update downloads.
    pub update_download_throttle_hours: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_download_folder =
            normalize_portable_path(&default_download_dir().join("ABDM").to_string_lossy());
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
            max_concurrent_downloads: DownloadSettings::DEFAULT_MAX_CONCURRENT_DOWNLOADS,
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
            auto_start_on_boot: true,
            notification_sound: true,
            general_notification_sound: String::new(),
            success_notification_sound: String::new(),
            error_notification_sound: String::new(),
            default_download_folder,
            api_enabled: true,
            api_port: DEFAULT_API_PORT,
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
            auto_restart_after_update: false,
            update_check_interval_hours: DEFAULT_UPDATE_CHECK_INTERVAL_HOURS,
            update_download_throttle_hours: DEFAULT_UPDATE_DOWNLOAD_THROTTLE_HOURS,
        }
    }
}

impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::from_json_value_lenient(&value))
    }
}

impl AppSettings {
    /// Recover settings field by field: a missing, wrong-typed or out-of-range
    /// value falls back to that field's default while every other valid field
    /// is preserved. Mirrors the Kotlin schema's per-property
    /// `catch(default)` behavior instead of discarding the whole file.
    pub fn from_json_value_lenient(value: &serde_json::Value) -> Self {
        let defaults = Self::default();
        let Some(obj) = value.as_object() else {
            return defaults;
        };
        macro_rules! field {
            ($name:ident) => {
                obj.get(stringify!($name))
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_else(|| defaults.$name.clone())
            };
        }
        Self {
            theme: field!(theme),
            default_dark_theme: field!(default_dark_theme),
            default_light_theme: field!(default_light_theme),
            language: field!(language),
            font: field!(font),
            ui_scale: field!(ui_scale),
            show_icon_labels: field!(show_icon_labels),
            use_relative_date_time: field!(use_relative_date_time),
            thread_count: field!(thread_count),
            max_concurrent_downloads: field!(max_concurrent_downloads),
            max_download_retry_count: field!(max_download_retry_count),
            dynamic_part_creation: field!(dynamic_part_creation),
            use_server_last_modified_time: field!(use_server_last_modified_time),
            append_extension_to_incomplete_downloads: field!(
                append_extension_to_incomplete_downloads
            ),
            use_sparse_file_allocation: field!(use_sparse_file_allocation),
            use_average_speed: field!(use_average_speed),
            show_download_progress_dialog: field!(show_download_progress_dialog),
            show_download_completion_dialog: field!(show_download_completion_dialog),
            use_speed_limit: field!(use_speed_limit),
            speed_limit: field!(speed_limit),
            min_part_size: field!(min_part_size),
            auto_start_on_boot: field!(auto_start_on_boot),
            notification_sound: field!(notification_sound),
            general_notification_sound: field!(general_notification_sound),
            success_notification_sound: field!(success_notification_sound),
            error_notification_sound: field!(error_notification_sound),
            default_download_folder: field!(default_download_folder),
            api_enabled: field!(api_enabled),
            api_port: field!(api_port),
            track_deleted_files_on_disk: field!(track_deleted_files_on_disk),
            delete_partial_file_on_download_cancellation: field!(
                delete_partial_file_on_download_cancellation
            ),
            delete_local_file_by_default: field!(delete_local_file_by_default),
            size_unit: field!(size_unit),
            speed_unit: field!(speed_unit),
            ignore_ssl_certificates: field!(ignore_ssl_certificates),
            use_category_by_default: field!(use_category_by_default),
            user_agent: field!(user_agent),
            block_add_when_loading: field!(block_add_when_loading),
            request_timeout_secs: field!(request_timeout_secs),
            check_updates_on_startup: field!(check_updates_on_startup),
            auto_download_updates: field!(auto_download_updates),
            auto_restart_after_update: field!(auto_restart_after_update),
            update_check_interval_hours: field!(update_check_interval_hours),
            update_download_throttle_hours: field!(update_download_throttle_hours),
        }
        .sanitized()
    }

    /// Range checks matching the Kotlin schema limits and defensive fallbacks
    /// for values that could break the engine (0 threads, 0-byte limiter,
    /// out-of-range port/part size).
    pub fn sanitized(mut self) -> Self {
        let defaults = Self::default();
        if self.thread_count == 0 || self.thread_count > 256 {
            self.thread_count = defaults.thread_count;
        }
        if self.max_concurrent_downloads > 1024 {
            self.max_concurrent_downloads = defaults.max_concurrent_downloads;
        }
        if self.max_download_retry_count > 1024 {
            self.max_download_retry_count = defaults.max_download_retry_count;
        }
        if self.speed_limit == 0 {
            self.speed_limit = defaults.speed_limit;
        }
        if self.min_part_size < DownloadSettings::MIN_ALLOWED_MIN_PART_SIZE
            || self.min_part_size > DownloadSettings::MAX_ALLOWED_MIN_PART_SIZE
        {
            self.min_part_size = defaults.min_part_size;
        }
        // Kotlin schema allows 0..65000 for the integration port.
        if self.api_port > 65000 {
            self.api_port = defaults.api_port;
        }
        if self.ui_scale.is_some_and(|s| !s.is_finite() || s <= 0.0) {
            self.ui_scale = None;
        }
        if !(UPDATE_CHECK_INTERVAL_HOURS_MIN..=UPDATE_CHECK_INTERVAL_HOURS_MAX)
            .contains(&self.update_check_interval_hours)
        {
            self.update_check_interval_hours = defaults.update_check_interval_hours;
        }
        if !(UPDATE_DOWNLOAD_THROTTLE_HOURS_MIN..=UPDATE_DOWNLOAD_THROTTLE_HOURS_MAX)
            .contains(&self.update_download_throttle_hours)
        {
            self.update_download_throttle_hours = defaults.update_download_throttle_hours;
        }
        self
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
            max_concurrent_downloads: self.max_concurrent_downloads,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_save_folder_uses_the_platform_downloads_directory() {
        let defaults = AppSettings::default();
        assert_eq!(
            defaults.default_download_folder,
            normalize_portable_path(&default_download_dir().join("ABDM").to_string_lossy())
        );
        let expanded =
            std::path::PathBuf::from(crate::expand_path_vars(&defaults.default_download_folder));
        assert_eq!(expanded, default_download_dir().join("ABDM"));
    }

    #[test]
    fn update_intervals_are_lenient_and_clamped_to_supported_ranges() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.update_check_interval_hours, 6);
        assert_eq!(defaults.update_download_throttle_hours, 24);

        let parsed = AppSettings::from_json_value_lenient(&serde_json::json!({
            "update_check_interval_hours": 12,
            "update_download_throttle_hours": 48
        }));
        assert_eq!(parsed.update_check_interval_hours, 12);
        assert_eq!(parsed.update_download_throttle_hours, 48);

        let legacy = AppSettings::from_json_value_lenient(&serde_json::json!({}));
        assert_eq!(legacy.update_check_interval_hours, 6);
        assert_eq!(legacy.update_download_throttle_hours, 24);

        let invalid = AppSettings::from_json_value_lenient(&serde_json::json!({
            "update_check_interval_hours": 0,
            "update_download_throttle_hours": 9999
        }));
        assert_eq!(invalid.update_check_interval_hours, 6);
        assert_eq!(invalid.update_download_throttle_hours, 24);
    }

    #[test]
    fn to_download_settings_maps_max_concurrent_downloads_and_serde_defaults() {
        let mut settings = AppSettings::default();
        assert_eq!(
            settings.to_download_settings().max_concurrent_downloads,
            DownloadSettings::DEFAULT_MAX_CONCURRENT_DOWNLOADS
        );

        settings.max_concurrent_downloads = 7;
        assert_eq!(settings.to_download_settings().max_concurrent_downloads, 7);

        settings.max_concurrent_downloads = 0;
        assert_eq!(settings.to_download_settings().max_concurrent_downloads, 0);

        let legacy_json = serde_json::json!({
            "default_thread_count": 8,
            "dynamic_part_creation_mode": true,
            "use_server_last_modified_time": false,
            "global_speed_limit": 0,
            "use_sparse_file_allocation": true,
            "min_part_size": 524288,
            "max_download_retry_count": 0,
            "append_extension_to_incomplete_downloads": false
        });
        let deserialized: DownloadSettings = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(
            deserialized.max_concurrent_downloads,
            DownloadSettings::DEFAULT_MAX_CONCURRENT_DOWNLOADS
        );
    }
}
