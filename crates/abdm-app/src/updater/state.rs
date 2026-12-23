//! Persistent update scheduling state and staged-installer cleanup.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::types::parse_version;

/// Minimum time between automatic update downloads.
pub const DOWNLOAD_THROTTLE_SECS: u64 = 24 * 60 * 60;
/// Delay before the single automatic retry of a failed update download.
pub const RETRY_DELAY_SECS: u64 = 30 * 60;
/// How long a dismissed update banner stays hidden.
pub const DISMISS_SECS: u64 = 72 * 60 * 60;
/// Interval between automatic background checks.
pub const CHECK_INTERVAL_SECS: u64 = 6 * 60 * 60;
/// Seconds per hour for schedule configuration.
pub const SECS_PER_HOUR: u64 = 60 * 60;

/// Effective update scheduling intervals derived from app settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateSchedule {
    pub check_interval_secs: u64,
    pub download_throttle_secs: u64,
}

impl Default for UpdateSchedule {
    fn default() -> Self {
        Self {
            check_interval_secs: CHECK_INTERVAL_SECS,
            download_throttle_secs: DOWNLOAD_THROTTLE_SECS,
        }
    }
}

impl UpdateSchedule {
    pub fn from_settings(settings: &abdm_core::AppSettings) -> Self {
        Self {
            check_interval_secs: u64::from(settings.update_check_interval_hours)
                .saturating_mul(SECS_PER_HOUR),
            download_throttle_secs: u64::from(settings.update_download_throttle_hours)
                .saturating_mul(SECS_PER_HOUR),
        }
    }
}

/// Current Unix time in seconds (saturating on pre-epoch clocks).
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetryState {
    pub version: String,
    pub due_at: u64,
    #[serde(default)]
    pub attempted: bool,
}

/// Contents of `%LOCALAPPDATA%\ABDM-rs\update-state.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PersistedUpdateState {
    pub last_checked_at: Option<u64>,
    pub last_download_at: Option<u64>,
    pub dismissed_version: Option<String>,
    pub dismissed_at: Option<u64>,
    pub retry: Option<RetryState>,
}

impl PersistedUpdateState {
    /// Loads persisted state; missing or corrupt files fall back to defaults.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!("Ignoring corrupt update-state file: {err}");
                    Self::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                tracing::warn!("Failed to read update-state file: {err}");
                Self::default()
            }
        }
    }

    /// Atomically writes the state file (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }

    pub fn record_check(&mut self, now: u64) {
        self.last_checked_at = Some(now);
    }

    #[cfg(test)]
    pub fn download_allowed(&self, now: u64) -> bool {
        self.download_allowed_with(now, DOWNLOAD_THROTTLE_SECS)
    }

    pub fn download_allowed_with(&self, now: u64, throttle_secs: u64) -> bool {
        self.last_download_at.is_none_or(|last| {
            now.saturating_sub(last) >= throttle_secs.max(1)
        })
    }

    pub fn record_download(&mut self, now: u64) {
        self.last_download_at = Some(now);
    }

    pub fn dismiss(&mut self, version: &str, now: u64) {
        self.dismissed_version = Some(version.to_string());
        self.dismissed_at = Some(now);
    }

    pub fn is_dismissed(&self, version: &str, now: u64) -> bool {
        self.dismissed_version.as_deref() == Some(version)
            && self
                .dismissed_at
                .is_some_and(|at| now.saturating_sub(at) < DISMISS_SECS)
    }

    /// Schedules one automatic download retry 30 minutes after a failure.
    pub fn schedule_retry(&mut self, version: &str, now: u64) {
        if let Some(existing) = &self.retry {
            if existing.version == version && existing.attempted {
                return;
            }
        }
        self.retry = Some(RetryState {
            version: version.to_string(),
            due_at: now.saturating_add(RETRY_DELAY_SECS),
            attempted: false,
        });
    }

    pub fn clear_retry(&mut self) {
        self.retry = None;
    }

    /// Returns the retry version when due, marking it attempted so it runs at most once.
    pub fn take_due_retry(&mut self, now: u64) -> Option<String> {
        let retry = self.retry.as_mut()?;
        if retry.attempted || now < retry.due_at {
            return None;
        }
        retry.attempted = true;
        Some(retry.version.clone())
    }

    #[cfg(test)]
    pub fn periodic_check_due(&self, now: u64) -> bool {
        self.periodic_check_due_with(now, CHECK_INTERVAL_SECS)
    }

    pub fn periodic_check_due_with(&self, now: u64, interval_secs: u64) -> bool {
        self.last_checked_at.is_some_and(|last| {
            now.saturating_sub(last) >= interval_secs.max(1)
        })
    }
}

/// Removes stale `.part` files and installers no newer than `current_version`.
///
/// `keep` protects an installer that was just staged. Returns the number of removed files.
pub fn cleanup_old_installers(dir: &Path, current_version: &str, keep: Option<&Path>) -> usize {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(
                    dir = %dir.display(),
                    "Failed to read updates directory during cleanup: {e}"
                );
            }
            return 0;
        }
    };
    let current = parse_version(current_version);
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || keep.is_some_and(|k| k == path) {
            continue;
        }
        let is_part = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("part"));
        let stale_installer = if is_part {
            true
        } else {
            path.file_name()
                .and_then(|n| n.to_str())
                .and_then(|name| name.strip_prefix("abdm-rs-"))
                .and_then(|rest| rest.strip_suffix("-setup.exe"))
                .and_then(parse_version)
                .zip(current)
                .is_some_and(|(candidate, current)| candidate <= current)
        };
        if stale_installer {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(
                    path = %path.display(),
                    "Failed to remove stale updater file: {e}"
                ),
            }
        }
    }
    let engine_dir = dir.join(".engine");
    if let Err(e) = std::fs::remove_dir_all(&engine_dir) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(
                path = %engine_dir.display(),
                "Failed to remove updater engine cache: {e}"
            );
        }
    }
    removed
}

/// Default path of the persisted updater state file.
pub fn default_state_path() -> PathBuf {
    abdm_core::default_app_data_dir().join("update-state.json")
}