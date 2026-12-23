use super::json_store::JsonFileStore;
use super::{StoragePaths, TransactionalFileSaver};
use crate::category::Category;
use crate::error::Result;
use crate::proxy::ProxyData;
use crate::settings::{AppSettings, PerHostSettingsItem};
use async_trait::async_trait;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Category storage
// ---------------------------------------------------------------------------

#[async_trait]
pub trait CategoryStorage: Send + Sync {
    async fn get_categories(&self) -> Result<Vec<Category>>;
    async fn set_categories(&self, categories: &[Category]) -> Result<()>;
    async fn is_categories_set(&self) -> bool;
}

pub struct FileCategoryStorage {
    store: JsonFileStore,
}

impl FileCategoryStorage {
    pub fn new(file: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            store: JsonFileStore::new(file, saver),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().categories_file(),
            TransactionalFileSaver::new(),
        )
    }
}

#[async_trait]
impl CategoryStorage for FileCategoryStorage {
    async fn get_categories(&self) -> Result<Vec<Category>> {
        self.store.read_or_default().await
    }

    async fn set_categories(&self, categories: &[Category]) -> Result<()> {
        self.store.write(&categories.to_vec()).await
    }

    async fn is_categories_set(&self) -> bool {
        self.store.exists()
    }
}

// ---------------------------------------------------------------------------
// Per-host settings storage
// ---------------------------------------------------------------------------

#[async_trait]
pub trait PerHostSettingsStorage: Send + Sync {
    async fn get_all(&self) -> Result<Vec<PerHostSettingsItem>>;
    async fn set_all(&self, items: &[PerHostSettingsItem]) -> Result<()>;
}

pub struct FilePerHostSettingsStorage {
    store: JsonFileStore,
}

impl FilePerHostSettingsStorage {
    pub fn new(file: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            store: JsonFileStore::new(file, saver),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().per_host_settings_file(),
            TransactionalFileSaver::new(),
        )
    }
}

#[async_trait]
impl PerHostSettingsStorage for FilePerHostSettingsStorage {
    async fn get_all(&self) -> Result<Vec<PerHostSettingsItem>> {
        self.store.read_or_default().await
    }

    async fn set_all(&self, items: &[PerHostSettingsItem]) -> Result<()> {
        self.store.write(&items.to_vec()).await
    }
}

// ---------------------------------------------------------------------------
// App settings storage
// ---------------------------------------------------------------------------

#[async_trait]
pub trait AppSettingsStorage: Send + Sync {
    async fn load(&self) -> Result<AppSettings>;
    async fn save(&self, settings: &AppSettings) -> Result<()>;
}

pub struct FileAppSettingsStorage {
    store: JsonFileStore,
}

impl FileAppSettingsStorage {
    pub fn new(file: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            store: JsonFileStore::new(file, saver),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().app_settings_file(),
            TransactionalFileSaver::new(),
        )
    }
}

#[async_trait]
impl AppSettingsStorage for FileAppSettingsStorage {
    async fn load(&self) -> Result<AppSettings> {
        // Tolerate malformed/partially-invalid files: a broken syntax falls
        // back to defaults, while a valid JSON object recovers field by field.
        let Some(text) = self.store.read_text_opt().await? else {
            return Ok(AppSettings::default());
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(e) => {
                tracing::warn!("Failed to parse settings file, using defaults: {e}");
                return Ok(AppSettings::default());
            }
        };
        Ok(serde_json::from_value::<AppSettings>(value).unwrap_or_default())
    }

    async fn save(&self, settings: &AppSettings) -> Result<()> {
        self.store.write(settings).await
    }
}

// ---------------------------------------------------------------------------
// Proxy storage
// ---------------------------------------------------------------------------

#[async_trait]
pub trait ProxyStorage: Send + Sync {
    async fn load(&self) -> Result<ProxyData>;
    async fn save(&self, data: &ProxyData) -> Result<()>;
}

pub struct FileProxyStorage {
    store: JsonFileStore,
}

impl FileProxyStorage {
    pub fn new(file: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            store: JsonFileStore::new(file, saver),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().proxy_file(),
            TransactionalFileSaver::new(),
        )
    }
}

#[async_trait]
impl ProxyStorage for FileProxyStorage {
    async fn load(&self) -> Result<ProxyData> {
        Ok(self
            .store
            .read_opt()
            .await?
            .unwrap_or_else(ProxyData::install_default))
    }

    async fn save(&self, data: &ProxyData) -> Result<()> {
        self.store.write(data).await
    }
}
