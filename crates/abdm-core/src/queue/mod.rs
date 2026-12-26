mod schedule;

pub use schedule::{DayOfWeek, ScheduleTimes};

use crate::download_item::DownloadId;
use crate::error::{CoreError, Result};
use crate::storage::QueueStorage;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use tokio::sync::broadcast;

pub const DEFAULT_QUEUE_ID: i64 = 0;
pub const DEFAULT_QUEUE_NAME: &str = "Main";
pub const RESERVED_UNTIL_QUEUE_ID: i64 = 10;

fn default_max_concurrent() -> u32 {
    2
}

/// System power action triggered when downloads or queues finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerAction {
    #[default]
    None,
    Shutdown,
    Sleep,
    Hibernate,
}

impl PowerAction {
    pub const ALL: [Self; 4] = [Self::None, Self::Shutdown, Self::Sleep, Self::Hibernate];

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Relative severity used when deduplicating concurrent power triggers
    /// (`Shutdown > Hibernate > Sleep > None`).
    pub const fn severity(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Sleep => 1,
            Self::Hibernate => 2,
            Self::Shutdown => 3,
        }
    }
}

/// Persisted queue model matching Kotlin `QueueModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueModel {
    pub id: i64,
    pub name: String,
    #[serde(default = "default_max_concurrent", rename = "maxConcurrent")]
    pub max_concurrent: u32,
    #[serde(default, rename = "queueItems")]
    pub queue_items: Vec<DownloadId>,
    #[serde(default, rename = "scheduledTimes")]
    pub scheduled_times: ScheduleTimes,
    #[serde(default, rename = "stopQueueOnEmpty")]
    pub stop_queue_on_empty: bool,
    #[serde(default, rename = "onCompletionPowerAction")]
    pub power_action: PowerAction,
}

impl QueueModel {
    pub fn new(id: i64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            max_concurrent: default_max_concurrent(),
            queue_items: Vec::new(),
            scheduled_times: ScheduleTimes::default(),
            stop_queue_on_empty: false,
            power_action: PowerAction::None,
        }
    }

    pub fn is_main(&self) -> bool {
        self.id == DEFAULT_QUEUE_ID
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueEvent {
    QueueEndTimeReached { queue_id: i64, was_active: bool },
    OnQueueBecomesEmpty { queue_id: i64 },
    OnQueueStartTimeReached { queue_id: i64, was_active: bool },
}

/// Notifications emitted by [`QueueManager`] whenever persisted queue state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueChange {
    Reloaded,
    Added { queue_id: i64 },
    Updated { queue_id: i64 },
    Deleted { queue_id: i64 },
}

/// Coordinates queue models and persists changes via `QueueStorage`.
pub struct QueueManager {
    storage: Arc<dyn QueueStorage>,
    queues: RwLock<Vec<QueueModel>>,
    change_tx: broadcast::Sender<QueueChange>,
}

impl QueueManager {
    pub fn new(storage: Arc<dyn QueueStorage>) -> Self {
        let (change_tx, _rx) = broadcast::channel(64);
        Self {
            storage,
            queues: RwLock::new(Vec::new()),
            change_tx,
        }
    }

    /// Subscribe to queue CRUD/reload change notifications.
    pub fn subscribe_changes(&self) -> broadcast::Receiver<QueueChange> {
        self.change_tx.subscribe()
    }

    /// Loads queues from storage and ensures the default `Main` queue (id=0) exists.
    pub async fn boot(&self) -> Result<()> {
        let mut loaded = self.storage.get_all_queues().await?;
        loaded.sort_by_key(|q| q.id);
        if !loaded.iter().any(|q| q.id == DEFAULT_QUEUE_ID) {
            let main = QueueModel::new(DEFAULT_QUEUE_ID, DEFAULT_QUEUE_NAME);
            self.storage.add_queue(&main).await?;
            loaded.insert(0, main);
        }
        *self.queues.write() = loaded;
        let _ = self.change_tx.send(QueueChange::Reloaded);
        Ok(())
    }

    pub fn get_all(&self) -> Vec<QueueModel> {
        self.queues.read().clone()
    }

    pub fn get_queue(&self, queue_id: i64) -> Option<QueueModel> {
        self.queues
            .read()
            .iter()
            .find(|q| q.id == queue_id)
            .cloned()
    }

    pub fn get_main_queue(&self) -> Result<QueueModel> {
        self.get_queue(DEFAULT_QUEUE_ID)
            .ok_or_else(|| CoreError::Queue("Main queue not initialized; call boot() first".into()))
    }

    pub fn can_delete(&self, queue_id: i64) -> bool {
        queue_id != DEFAULT_QUEUE_ID
    }

    pub async fn add_queue(&self, name: impl Into<String>) -> Result<QueueModel> {
        let max_id = self
            .storage
            .get_all_queue_ids()
            .await?
            .into_iter()
            .max()
            .unwrap_or(RESERVED_UNTIL_QUEUE_ID)
            .max(RESERVED_UNTIL_QUEUE_ID);
        let model = QueueModel::new(max_id + 1, name);
        self.storage.add_queue(&model).await?;
        self.queues.write().push(model.clone());
        let _ = self
            .change_tx
            .send(QueueChange::Added { queue_id: model.id });
        Ok(model)
    }

    pub async fn delete_queue(&self, queue_id: i64) -> Result<bool> {
        if !self.can_delete(queue_id) {
            return Ok(false);
        }
        let existed = {
            let mut queues = self.queues.write();
            let before = queues.len();
            queues.retain(|q| q.id != queue_id);
            queues.len() != before
        };
        if existed {
            self.storage.delete_queue(queue_id).await?;
            let _ = self.change_tx.send(QueueChange::Deleted { queue_id });
        }
        Ok(existed)
    }

    pub fn find_item_in_queue(&self, download_id: DownloadId) -> Option<i64> {
        self.queues
            .read()
            .iter()
            .find(|q| q.queue_items.contains(&download_id))
            .map(|q| q.id)
    }

    pub fn is_item_in_queue(&self, download_id: DownloadId) -> bool {
        self.find_item_in_queue(download_id).is_some()
    }

    pub async fn update_queue<F>(&self, queue_id: i64, f: F) -> Result<QueueModel>
    where
        F: FnOnce(&mut QueueModel),
    {
        let updated = {
            let mut queues = self.queues.write();
            let q = queues
                .iter_mut()
                .find(|q| q.id == queue_id)
                .ok_or_else(|| CoreError::NotFound(format!("queue {queue_id}")))?;
            f(q);
            q.clone()
        };
        self.storage.update_queue(&updated).await?;
        let _ = self.change_tx.send(QueueChange::Updated { queue_id });
        Ok(updated)
    }

    /// Adds `download_id` to `queue_id`, removing it from any other queue first.
    pub async fn add_to_queue(&self, queue_id: i64, download_id: DownloadId) -> Result<()> {
        if self.get_queue(queue_id).is_none() {
            return Err(CoreError::NotFound(format!("queue {queue_id}")));
        }
        if let Some(existing_q) = self.find_item_in_queue(download_id) {
            if existing_q == queue_id {
                return Ok(());
            }
            self.remove_from_queue(existing_q, download_id).await?;
        }
        self.update_queue(queue_id, |q| {
            if !q.queue_items.contains(&download_id) {
                q.queue_items.push(download_id);
            }
        })
        .await?;
        Ok(())
    }

    /// Adds `download_ids` to `queue_id` in order under a single write lock, persisting once.
    pub async fn add_batch_to_queue(
        &self,
        queue_id: i64,
        download_ids: &[DownloadId],
    ) -> Result<()> {
        if download_ids.is_empty() {
            if self.get_queue(queue_id).is_none() {
                return Err(CoreError::NotFound(format!("queue {queue_id}")));
            }
            return Ok(());
        }

        let (modified_others, updated_target) = {
            let mut queues = self.queues.write();
            if !queues.iter().any(|q| q.id == queue_id) {
                return Err(CoreError::NotFound(format!("queue {queue_id}")));
            }

            let id_set: HashSet<DownloadId> = download_ids.iter().copied().collect();
            let mut modified_others = Vec::new();
            let mut updated_target = None;

            for q in queues.iter_mut() {
                if q.id == queue_id {
                    let mut existing: HashSet<DownloadId> = q.queue_items.iter().copied().collect();
                    let before = q.queue_items.len();
                    for &id in download_ids {
                        if existing.insert(id) {
                            q.queue_items.push(id);
                        }
                    }
                    if q.queue_items.len() != before {
                        updated_target = Some(q.clone());
                    }
                } else {
                    let before = q.queue_items.len();
                    q.queue_items.retain(|id| !id_set.contains(id));
                    if q.queue_items.len() != before {
                        modified_others.push(q.clone());
                    }
                }
            }
            (modified_others, updated_target)
        };

        for other in modified_others {
            self.storage.update_queue(&other).await?;
            let _ = self
                .change_tx
                .send(QueueChange::Updated { queue_id: other.id });
        }
        if let Some(target) = updated_target {
            self.storage.update_queue(&target).await?;
            let _ = self.change_tx.send(QueueChange::Updated { queue_id });
        }
        Ok(())
    }

    pub async fn remove_from_queue(&self, queue_id: i64, download_id: DownloadId) -> Result<()> {
        self.update_queue(queue_id, |q| {
            q.queue_items.retain(|id| *id != download_id);
        })
        .await?;
        Ok(())
    }

    pub async fn remove_item_from_all_queues(&self, download_id: DownloadId) -> Result<()> {
        if let Some(qid) = self.find_item_in_queue(download_id) {
            self.remove_from_queue(qid, download_id).await?;
        }
        Ok(())
    }

    pub async fn clear_queue(&self, queue_id: i64) -> Result<()> {
        self.update_queue(queue_id, |q| {
            q.queue_items.clear();
        })
        .await?;
        Ok(())
    }

    /// Moves `ids` by `diff` slots (-1 = up, +1 = down), mirroring Kotlin `DownloadQueue.move`.
    pub async fn move_items(&self, queue_id: i64, ids: &[DownloadId], diff: isize) -> Result<()> {
        if diff == 0 || ids.is_empty() {
            return Ok(());
        }
        self.update_queue(queue_id, |q| {
            move_queue_items(&mut q.queue_items, ids, diff);
        })
        .await?;
        Ok(())
    }

    pub async fn move_up(&self, queue_id: i64, ids: &[DownloadId]) -> Result<()> {
        self.move_items(queue_id, ids, -1).await
    }

    pub async fn move_down(&self, queue_id: i64, ids: &[DownloadId]) -> Result<()> {
        self.move_items(queue_id, ids, 1).await
    }

    pub async fn swap_items(&self, queue_id: i64, idx_a: usize, idx_b: usize) -> Result<()> {
        self.update_queue(queue_id, |q| {
            if idx_a < q.queue_items.len() && idx_b < q.queue_items.len() {
                q.queue_items.swap(idx_a, idx_b);
            }
        })
        .await?;
        Ok(())
    }

    pub async fn set_name(&self, queue_id: i64, name: impl Into<String>) -> Result<QueueModel> {
        let name = name.into();
        self.update_queue(queue_id, |q| q.name = name).await
    }

    pub async fn set_max_concurrent(
        &self,
        queue_id: i64,
        max_concurrent: u32,
    ) -> Result<QueueModel> {
        let max_concurrent = max_concurrent.max(1);
        self.update_queue(queue_id, |q| q.max_concurrent = max_concurrent)
            .await
    }

    pub async fn set_stop_queue_on_empty(
        &self,
        queue_id: i64,
        enabled: bool,
    ) -> Result<QueueModel> {
        self.update_queue(queue_id, |q| q.stop_queue_on_empty = enabled)
            .await
    }

    pub async fn set_power_action(&self, queue_id: i64, action: PowerAction) -> Result<QueueModel> {
        self.update_queue(queue_id, |q| q.power_action = action)
            .await
    }

    pub async fn set_scheduled_times(
        &self,
        queue_id: i64,
        times: ScheduleTimes,
    ) -> Result<QueueModel> {
        times.validate()?;
        self.update_queue(queue_id, |q| q.scheduled_times = times)
            .await
    }
}

/// Pure helper mirroring Kotlin `DownloadQueue.move`.
pub fn move_queue_items(items: &mut [DownloadId], ids: &[DownloadId], diff: isize) {
    if diff == 0 || items.is_empty() {
        return;
    }
    let mut moving_indexes: Vec<usize> = ids
        .iter()
        .filter_map(|id| items.iter().position(|x| x == id))
        .collect();
    if moving_indexes.is_empty() {
        return;
    }
    moving_indexes.sort_unstable();
    moving_indexes.dedup();
    if diff > 0 {
        moving_indexes.reverse();
    }

    let len = items.len() as isize;
    let mut frozen = BTreeSet::new();
    for index in moving_indexes {
        let new_pos = index as isize + diff;
        if new_pos < 0 || new_pos >= len {
            frozen.insert(index);
            continue;
        }
        let new_pos = new_pos as usize;
        if frozen.contains(&new_pos) {
            frozen.insert(index);
            continue;
        }
        items.swap(index, new_pos);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{FileQueueStorage, TransactionalFileSaver};

    #[test]
    fn queue_model_deserializes_legacy_json_without_power_action() {
        let legacy_json = r#"{
            "id": 11,
            "name": "Overnight",
            "maxConcurrent": 3,
            "queueItems": [1, 2],
            "stopQueueOnEmpty": true
        }"#;
        let model: QueueModel = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(model.id, 11);
        assert_eq!(model.name, "Overnight");
        assert_eq!(model.max_concurrent, 3);
        assert_eq!(model.queue_items, vec![1, 2]);
        assert!(model.stop_queue_on_empty);
        assert_eq!(model.power_action, PowerAction::None);
    }

    #[test]
    fn queue_model_round_trips_all_power_actions() {
        for action in PowerAction::ALL {
            let mut model = QueueModel::new(12, "Batch");
            model.power_action = action;
            let json = serde_json::to_string(&model).unwrap();
            let decoded: QueueModel = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded.power_action, action);
            assert_eq!(decoded, model);
        }
        assert!(!PowerAction::None.is_active());
        assert!(PowerAction::Sleep.is_active());
        assert!(PowerAction::Hibernate.is_active());
        assert!(PowerAction::Shutdown.is_active());
        assert!(PowerAction::Shutdown.severity() > PowerAction::Hibernate.severity());
        assert!(PowerAction::Hibernate.severity() > PowerAction::Sleep.severity());
        assert!(PowerAction::Sleep.severity() > PowerAction::None.severity());
    }

    #[tokio::test]
    async fn queue_manager_persists_power_action_across_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn QueueStorage> = Arc::new(FileQueueStorage::new(
            dir.path().to_path_buf(),
            TransactionalFileSaver::new(),
        ));
        let mgr = QueueManager::new(Arc::clone(&storage));
        mgr.boot().await.unwrap();
        let q = mgr.add_queue("Nightly").await.unwrap();
        assert_eq!(q.power_action, PowerAction::None);

        let updated = mgr
            .set_power_action(q.id, PowerAction::Shutdown)
            .await
            .unwrap();
        assert_eq!(updated.power_action, PowerAction::Shutdown);

        let reloaded = QueueManager::new(storage);
        reloaded.boot().await.unwrap();
        assert_eq!(
            reloaded.get_queue(q.id).unwrap().power_action,
            PowerAction::Shutdown
        );
    }

    #[tokio::test]
    async fn add_batch_to_queue_persists_once_and_emits_single_update() {
        use async_trait::async_trait;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SpyQueueStorage {
            inner: FileQueueStorage,
            update_calls: AtomicUsize,
        }

        #[async_trait]
        impl QueueStorage for SpyQueueStorage {
            async fn get_all_queues(&self) -> Result<Vec<QueueModel>> {
                self.inner.get_all_queues().await
            }
            async fn get_all_queue_ids(&self) -> Result<Vec<i64>> {
                self.inner.get_all_queue_ids().await
            }
            async fn get_queue(&self, id: i64) -> Result<QueueModel> {
                self.inner.get_queue(id).await
            }
            async fn set_all_queues(&self, queues: &[QueueModel]) -> Result<()> {
                self.inner.set_all_queues(queues).await
            }
            async fn delete_all_queues(&self) -> Result<()> {
                self.inner.delete_all_queues().await
            }
            async fn add_queue(&self, queue: &QueueModel) -> Result<()> {
                self.inner.add_queue(queue).await
            }
            async fn update_queue(&self, queue: &QueueModel) -> Result<()> {
                self.update_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.update_queue(queue).await
            }
            async fn delete_queue(&self, id: i64) -> Result<()> {
                self.inner.delete_queue(id).await
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let spy = Arc::new(SpyQueueStorage {
            inner: FileQueueStorage::new(dir.path().to_path_buf(), TransactionalFileSaver::new()),
            update_calls: AtomicUsize::new(0),
        });
        let mgr = QueueManager::new(spy.clone());
        mgr.boot().await.unwrap();

        let mut rx = mgr.subscribe_changes();
        mgr.add_batch_to_queue(DEFAULT_QUEUE_ID, &[10, 20, 30, 20, 40])
            .await
            .unwrap();

        assert_eq!(spy.update_calls.load(Ordering::SeqCst), 1);
        let q = mgr.get_queue(DEFAULT_QUEUE_ID).unwrap();
        assert_eq!(q.queue_items, vec![10, 20, 30, 40]);
        assert_eq!(
            rx.try_recv().unwrap(),
            QueueChange::Updated {
                queue_id: DEFAULT_QUEUE_ID
            }
        );
        assert!(rx.try_recv().is_err());
    }
}
