use crate::error::Result;
use crate::settings::default_app_data_dir;
use std::fs;
use std::path::PathBuf;

/// Directory & file layout for persistent application state.
#[derive(Debug, Clone)]
pub struct StoragePaths {
    pub base_dir: PathBuf,
}

impl StoragePaths {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
        }
    }

    pub fn default_paths() -> Self {
        Self::new(default_app_data_dir())
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.base_dir.join("downloads")
    }

    pub fn parts_dir(&self) -> PathBuf {
        self.base_dir.join("parts")
    }

    pub fn queues_dir(&self) -> PathBuf {
        self.base_dir.join("queues")
    }

    pub fn categories_file(&self) -> PathBuf {
        self.base_dir.join("categories.json")
    }

    pub fn per_host_settings_file(&self) -> PathBuf {
        self.base_dir.join("per_host_settings.json")
    }

    pub fn app_settings_file(&self) -> PathBuf {
        self.base_dir.join("settings.json")
    }

    pub fn proxy_file(&self) -> PathBuf {
        self.base_dir.join("proxy.json")
    }

    /// Directory holding GUI diagnostic logs (`<base_dir>\logs`).
    pub fn logs_dir(&self) -> PathBuf {
        self.base_dir.join("logs")
    }

    /// GUI log file path (`<base_dir>\logs\abdm-rs.log`).
    pub fn log_file(&self) -> PathBuf {
        self.logs_dir().join("abdm-rs.log")
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.base_dir)?;
        fs::create_dir_all(self.downloads_dir())?;
        fs::create_dir_all(self.parts_dir())?;
        fs::create_dir_all(self.queues_dir())?;
        Ok(())
    }
}
