use super::json_store::{list_numeric_json_ids, remove_file_if_exists, spawn_storage_io};
use super::{StoragePaths, TransactionalFileSaver};
use crate::download_item::{DownloadId, DownloadItem};
use crate::error::Result;
use async_trait::async_trait;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

#[async_trait]
pub trait DownloadListStorage: Send + Sync {
    async fn get_all(&self) -> Result<Vec<DownloadItem>>;
    async fn get_by_id(&self, id: DownloadId) -> Result<Option<DownloadItem>>;
    async fn add(&self, item: &DownloadItem) -> Result<()>;
    async fn update(&self, item: &DownloadItem) -> Result<()>;
    async fn remove_by_id(&self, id: DownloadId) -> Result<()>;
    async fn get_last_id(&self) -> Result<DownloadId>;
    async fn next_id(&self) -> Result<DownloadId>;

    async fn reserve_id_range(&self, count: usize) -> Result<Vec<DownloadId>> {
        let mut ids = Vec::with_capacity(count);
        for _ in 0..count {
            ids.push(self.next_id().await?);
        }
        Ok(ids)
    }

    async fn add_batch(&self, items: &[DownloadItem]) -> Result<()> {
        for item in items {
            self.add(item).await?;
        }
        Ok(())
    }
}

pub struct FileDownloadListStorage {
    folder: PathBuf,
    saver: TransactionalFileSaver,
    add_lock: Mutex<()>,
    item_locks: parking_lot::Mutex<HashMap<DownloadId, Arc<Mutex<()>>>>,
}

impl FileDownloadListStorage {
    pub fn new(folder: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            folder: folder.into(),
            saver,
            add_lock: Mutex::new(()),
            item_locks: parking_lot::Mutex::new(HashMap::new()),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().downloads_dir(),
            TransactionalFileSaver::new(),
        )
    }

    pub fn item_file(&self, id: DownloadId) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }

    fn last_id_file(&self) -> PathBuf {
        self.folder.join("last_id.txt")
    }

    fn item_lock(&self, id: DownloadId) -> Arc<Mutex<()>> {
        let mut map = self.item_locks.lock();
        map.entry(id)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn read_last_id_in(folder: &PathBuf, saver: &TransactionalFileSaver) -> Result<DownloadId> {
        let last_id_file = folder.join("last_id.txt");
        match saver.read_object::<DownloadId>(&last_id_file) {
            Ok(Some(id)) => return Ok(id),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(
                    "Failed to read {} ({e}); recomputing last download id",
                    last_id_file.display()
                );
            }
        }
        let max = list_numeric_json_ids(folder)?
            .into_iter()
            .max()
            .unwrap_or(-1);
        fs::create_dir_all(folder)?;
        saver.write_object(&last_id_file, &max)?;
        Ok(max)
    }
}

#[async_trait]
impl DownloadListStorage for FileDownloadListStorage {
    async fn get_all(&self) -> Result<Vec<DownloadItem>> {
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || {
            let ids = list_numeric_json_ids(&folder)?;
            let mut items = Vec::with_capacity(ids.len());
            for id in ids {
                let path = folder.join(format!("{id}.json"));
                match saver.read_object::<DownloadItem>(&path) {
                    Ok(Some(item)) => items.push(item),
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("Skipping corrupt download item {}: {e}", path.display());
                    }
                }
            }
            items.sort_by_key(DownloadItem::id);
            Ok(items)
        })
        .await
    }

    async fn get_by_id(&self, id: DownloadId) -> Result<Option<DownloadItem>> {
        let lock = self.item_lock(id);
        let _guard = lock.lock().await;
        let path = self.item_file(id);
        let saver = self.saver.clone();
        spawn_storage_io(move || saver.read_object::<DownloadItem>(&path)).await
    }

    async fn add(&self, item: &DownloadItem) -> Result<()> {
        let _add_guard = self.add_lock.lock().await;
        let lock = self.item_lock(item.id());
        let _item_guard = lock.lock().await;
        let path = self.item_file(item.id());
        let item_clone = item.clone();
        let saver = self.saver.clone();
        let folder = self.folder.clone();
        let last_id_file = self.last_id_file();
        spawn_storage_io(move || {
            fs::create_dir_all(&folder)?;
            saver.write_object(&path, &item_clone)?;
            let current_last = match saver.read_object::<DownloadId>(&last_id_file) {
                Ok(Some(id)) => id,
                Ok(None) => -1,
                Err(e) => {
                    tracing::warn!(
                        "Failed to read {} while updating last download id ({e}); treating as unset",
                        last_id_file.display()
                    );
                    -1
                }
            };
            if current_last < item_clone.id() {
                saver.write_object(&last_id_file, &item_clone.id())?;
            }
            Ok(())
        })
        .await
    }

    async fn update(&self, item: &DownloadItem) -> Result<()> {
        let lock = self.item_lock(item.id());
        let _guard = lock.lock().await;
        let path = self.item_file(item.id());
        let item_clone = item.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || saver.write_object(&path, &item_clone)).await
    }

    async fn remove_by_id(&self, id: DownloadId) -> Result<()> {
        let lock = self.item_lock(id);
        let _guard = lock.lock().await;
        let path = self.item_file(id);
        spawn_storage_io(move || remove_file_if_exists(&path)).await
    }

    async fn get_last_id(&self) -> Result<DownloadId> {
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || Self::read_last_id_in(&folder, &saver)).await
    }

    async fn next_id(&self) -> Result<DownloadId> {
        let _add_guard = self.add_lock.lock().await;
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        let last_id_file = self.last_id_file();
        spawn_storage_io(move || {
            let next = Self::read_last_id_in(&folder, &saver)? + 1;
            saver.write_object(&last_id_file, &next)?;
            Ok(next)
        })
        .await
    }

    async fn reserve_id_range(&self, count: usize) -> Result<Vec<DownloadId>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let _add_guard = self.add_lock.lock().await;
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        let last_id_file = self.last_id_file();
        spawn_storage_io(move || {
            let last = Self::read_last_id_in(&folder, &saver)?;
            let first = last + 1;
            let new_last = last + count as DownloadId;
            saver.write_object(&last_id_file, &new_last)?;
            Ok((first..=new_last).collect())
        })
        .await
    }

    async fn add_batch(&self, items: &[DownloadItem]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let _add_guard = self.add_lock.lock().await;
        let items_clone = items.to_vec();
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        spawn_storage_io(move || {
            fs::create_dir_all(&folder)?;
            for item in &items_clone {
                let path = folder.join(format!("{}.json", item.id()));
                saver.write_object_unsynced(&path, item)?;
            }
            saver.sync_dir(&folder)?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download_item::{HttpDownloadCredentials, HttpDownloadItem};

    #[tokio::test]
    async fn reserve_id_range_and_add_batch_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let storage =
            FileDownloadListStorage::new(dir.path().to_path_buf(), TransactionalFileSaver::new());

        let ids = storage.reserve_id_range(5).await.unwrap();
        assert_eq!(ids, vec![0, 1, 2, 3, 4]);
        assert_eq!(storage.get_last_id().await.unwrap(), 4);

        let items: Vec<DownloadItem> = ids
            .iter()
            .map(|&id| {
                DownloadItem::Http(HttpDownloadItem::from_credentials(
                    HttpDownloadCredentials::new(format!("https://example.com/f{id}.bin")),
                    id,
                    dir.path().to_string_lossy().into_owned(),
                    format!("f{id}.bin"),
                ))
            })
            .collect();

        storage.add_batch(&items).await.unwrap();

        let loaded = storage.get_all().await.unwrap();
        assert_eq!(loaded.len(), 5);
        for (idx, item) in loaded.iter().enumerate() {
            assert_eq!(item.id(), idx as DownloadId);
            assert_eq!(item.name(), format!("f{idx}.bin"));
        }

        // Next reservation continues seamlessly from last_id.
        let next_ids = storage.reserve_id_range(2).await.unwrap();
        assert_eq!(next_ids, vec![5, 6]);
    }
}
