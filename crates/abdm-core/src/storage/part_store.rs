use super::json_store::{remove_file_if_exists, spawn_storage_io};
use super::{StoragePaths, TransactionalFileSaver};
use crate::download_item::DownloadId;
use crate::error::{CoreError, Result};
use crate::part::Parts;
use async_trait::async_trait;
use std::fs;
use std::path::PathBuf;

#[async_trait]
pub trait PartListStorage: Send + Sync {
    async fn get_parts(&self, id: DownloadId) -> Result<Option<Parts>>;
    async fn set_parts(&self, id: DownloadId, parts: &Parts) -> Result<()>;
    async fn remove_parts(&self, id: DownloadId) -> Result<()>;
    async fn clear(&self) -> Result<()>;
}

pub struct FilePartListStorage {
    folder: PathBuf,
    saver: TransactionalFileSaver,
}

impl FilePartListStorage {
    pub fn new(folder: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            folder: folder.into(),
            saver,
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().parts_dir(),
            TransactionalFileSaver::new(),
        )
    }

    pub fn file_for_id(&self, id: DownloadId) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }
}

#[async_trait]
impl PartListStorage for FilePartListStorage {
    async fn get_parts(&self, id: DownloadId) -> Result<Option<Parts>> {
        let path = self.file_for_id(id);
        let saver = self.saver.clone();
        spawn_storage_io(move || saver.read_object::<Parts>(&path)).await
    }

    async fn set_parts(&self, id: DownloadId, parts: &Parts) -> Result<()> {
        let path = self.file_for_id(id);
        let saver = self.saver.clone();
        let parts_clone = parts.clone();
        spawn_storage_io(move || saver.write_object(&path, &parts_clone)).await
    }

    async fn remove_parts(&self, id: DownloadId) -> Result<()> {
        let path = self.file_for_id(id);
        spawn_storage_io(move || remove_file_if_exists(&path)).await
    }

    async fn clear(&self) -> Result<()> {
        let folder = self.folder.clone();
        spawn_storage_io(move || {
            let entries = match fs::read_dir(&folder) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(CoreError::Io(e)),
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Err(e) = fs::remove_file(&path) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(
                                "Failed to remove part state file {}: {e}",
                                path.display()
                            );
                        }
                    }
                }
            }
            Ok(())
        })
        .await
    }
}
