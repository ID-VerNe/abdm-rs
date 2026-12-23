use super::json_store::{list_numeric_json_ids, remove_file_if_exists, spawn_storage_io};
use super::{StoragePaths, TransactionalFileSaver};
use crate::error::{CoreError, Result};
use crate::queue::QueueModel;
use async_trait::async_trait;
use std::fs;
use std::path::PathBuf;
use tokio::sync::Mutex;

#[async_trait]
pub trait QueueStorage: Send + Sync {
    async fn get_all_queue_ids(&self) -> Result<Vec<i64>>;
    async fn get_all_queues(&self) -> Result<Vec<QueueModel>>;
    async fn set_all_queues(&self, queues: &[QueueModel]) -> Result<()>;
    async fn delete_all_queues(&self) -> Result<()>;
    async fn get_queue(&self, queue_id: i64) -> Result<QueueModel>;
    async fn delete_queue(&self, queue_id: i64) -> Result<()>;
    async fn update_queue(&self, queue: &QueueModel) -> Result<()>;
    async fn add_queue(&self, queue: &QueueModel) -> Result<()>;
}

pub struct FileQueueStorage {
    folder: PathBuf,
    saver: TransactionalFileSaver,
    lock: Mutex<()>,
}

impl FileQueueStorage {
    pub fn new(folder: impl Into<PathBuf>, saver: TransactionalFileSaver) -> Self {
        Self {
            folder: folder.into(),
            saver,
            lock: Mutex::new(()),
        }
    }

    pub fn default_storage() -> Self {
        Self::new(
            StoragePaths::default_paths().queues_dir(),
            TransactionalFileSaver::new(),
        )
    }

    pub fn queue_file(&self, id: i64) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }
}

fn delete_all_json_files(folder: &PathBuf) -> Result<()> {
    let entries = match fs::read_dir(folder) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(CoreError::Io(e)),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Err(e) = fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("Failed to remove queue file {}: {e}", path.display());
                }
            }
        }
    }
    Ok(())
}

#[async_trait]
impl QueueStorage for FileQueueStorage {
    async fn get_all_queue_ids(&self) -> Result<Vec<i64>> {
        let folder = self.folder.clone();
        spawn_storage_io(move || list_numeric_json_ids(&folder)).await
    }

    async fn get_all_queues(&self) -> Result<Vec<QueueModel>> {
        let ids = self.get_all_queue_ids().await?;
        let mut queues = Vec::with_capacity(ids.len());
        for id in ids {
            match self.get_queue(id).await {
                Ok(q) => queues.push(q),
                Err(e) => tracing::warn!("Skipping unreadable queue {id}: {e}"),
            }
        }
        Ok(queues)
    }

    async fn set_all_queues(&self, queues: &[QueueModel]) -> Result<()> {
        let _guard = self.lock.lock().await;
        let folder = self.folder.clone();
        let saver = self.saver.clone();
        let queues = queues.to_vec();
        spawn_storage_io(move || {
            fs::create_dir_all(&folder)?;
            delete_all_json_files(&folder)?;
            for q in &queues {
                saver.write_object(&folder.join(format!("{}.json", q.id)), q)?;
            }
            Ok(())
        })
        .await
    }

    async fn delete_all_queues(&self) -> Result<()> {
        let _guard = self.lock.lock().await;
        let folder = self.folder.clone();
        spawn_storage_io(move || delete_all_json_files(&folder)).await
    }

    async fn get_queue(&self, queue_id: i64) -> Result<QueueModel> {
        let path = self.queue_file(queue_id);
        let saver = self.saver.clone();
        spawn_storage_io(move || {
            saver
                .read_object::<QueueModel>(&path)?
                .ok_or_else(|| CoreError::NotFound(format!("queue {queue_id}")))
        })
        .await
    }

    async fn delete_queue(&self, queue_id: i64) -> Result<()> {
        let _guard = self.lock.lock().await;
        let path = self.queue_file(queue_id);
        spawn_storage_io(move || remove_file_if_exists(&path)).await
    }

    async fn update_queue(&self, queue: &QueueModel) -> Result<()> {
        let _guard = self.lock.lock().await;
        let path = self.queue_file(queue.id);
        let saver = self.saver.clone();
        let queue = queue.clone();
        spawn_storage_io(move || saver.write_object(&path, &queue)).await
    }

    async fn add_queue(&self, queue: &QueueModel) -> Result<()> {
        self.update_queue(queue).await
    }
}
