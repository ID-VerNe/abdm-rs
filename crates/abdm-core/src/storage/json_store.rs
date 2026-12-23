use super::TransactionalFileSaver;
use crate::error::{CoreError, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::sync::Mutex;

/// Runs a blocking storage operation and maps task join errors to `CoreError::Storage`.
pub(super) async fn spawn_storage_io<F, R>(f: F) -> Result<R>
where
    F: FnOnce() -> Result<R> + Send + 'static,
    R: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| CoreError::Storage(e.to_string()))?
}

/// Removes a file if present, ignoring `NotFound`.
pub(super) fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(CoreError::Io(e)),
    }
}

/// Lists sorted numeric IDs from `<id>.json` files inside `folder`.
pub(super) fn list_numeric_json_ids(folder: &Path) -> Result<Vec<i64>> {
    let entries = match fs::read_dir(folder) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(CoreError::Io(e)),
    };
    let mut ids = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.parse::<i64>().ok())
        else {
            continue;
        };
        ids.push(id);
    }
    ids.sort_unstable();
    Ok(ids)
}

/// Reusable mutex-guarded atomic JSON file store eliminating boilerplate across
/// single-file config storages (`categories`, `per_host_settings`, `settings`, `proxy`).
pub(super) struct JsonFileStore {
    file: PathBuf,
    saver: TransactionalFileSaver,
    lock: Mutex<()>,
}

impl JsonFileStore {
    pub fn new(file: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            file: file.into(),
            saver,
            lock: Mutex::new(()),
        }
    }

    pub fn exists(&self) -> bool {
        self.file.exists()
    }

    pub async fn read_text_opt(&self) -> Result<Option<String>> {
        let file = self.file.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || saver.read_text(&file)).await
    }

    pub async fn read_opt<T: DeserializeOwned + Send + 'static>(&self) -> Result<Option<T>> {
        let file = self.file.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || saver.read_object::<T>(&file)).await
    }

    pub async fn read_or_default<T: DeserializeOwned + Default + Send + 'static>(
        &self,
    ) -> Result<T> {
        Ok(self.read_opt().await?.unwrap_or_default())
    }

    pub async fn write<T: Serialize + Clone + Send + 'static>(&self, value: &T) -> Result<()> {
        let _guard = self.lock.lock().await;
        let file = self.file.clone();
        let saver = self.saver.clone();
        let cloned = value.clone();
        spawn_storage_io(move || saver.write_object(&file, &cloned)).await
    }
}
