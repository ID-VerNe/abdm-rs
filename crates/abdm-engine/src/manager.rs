//! `DownloadManager` coordinating downloader registry, persistence, queues,
//! duplicate resolution, speed limiting, and lifecycle events.
//!
//! Mirrors Kotlin `DownloadManager.kt` and `DownloaderRegistry.kt`.

use crate::error::{EngineError, EngineResult};
use crate::hls_downloader::HlsDownloadJob;
use crate::http_client::{
    HttpClientConfig, HttpDownloaderClient, HttpResponseInfo, RequestCredentials,
};
use crate::http_downloader::HttpDownloadJob;
use crate::job::{
    new_event_channel, validate_folder_path, DownloadJob, DownloadManagerEvent, JobContext,
    JobEvent,
};
use crate::monitor::JobProgressSnapshot;
use crate::queue_scheduler::{QueueScheduler, SchedulerConfig};
use abdm_core::{
    apply_host_rule_to_download_item, has_header_case_insensitive, is_valid_windows_filename,
    match_host_rule, numbered_path, sanitize_windows_filename, DownloadCredentials, DownloadId,
    DownloadItem, DownloadItemContext, DownloadJobExtraConfig, DownloadJobStatus,
    DownloadListStorage, DownloadSettings, DownloadStatus, DuplicateDownloadFilter,
    DuplicateFilterByPath, FileDownloadListStorage, FilePartListStorage,
    FilePerHostSettingsStorage, FileQueueStorage, NewDownloadItemProps, OnDuplicateStrategy,
    PartListStorage, PerHostSettingsItem, PerHostSettingsStorage, QueueEvent, QueueManager,
    QueueStorage, SpeedLimiter, StoragePaths, TransactionalFileSaver,
};
use parking_lot::RwLock;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, Mutex as AsyncMutex, Notify};

/// Registry creating the appropriate [`DownloadJob`] for each [`DownloadItem`] variant.
#[derive(Clone)]
pub struct DownloaderRegistry {
    client: HttpDownloaderClient,
}

impl DownloaderRegistry {
    pub fn new(client: HttpDownloaderClient) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &HttpDownloaderClient {
        &self.client
    }

    pub fn create_job(&self, item: DownloadItem, ctx: JobContext) -> Arc<dyn DownloadJob> {
        match item {
            DownloadItem::Http(http_item) => {
                Arc::new(HttpDownloadJob::new(http_item, ctx, self.client.clone()))
            }
            DownloadItem::Hls(hls_item) => {
                Arc::new(HlsDownloadJob::new(hls_item, ctx, self.client.clone()))
            }
        }
    }
}

/// Configuration for creating a [`DownloadManager`].
pub struct DownloadManagerConfig {
    pub storage_paths: StoragePaths,
    pub settings: DownloadSettings,
    pub http_config: HttpClientConfig,
    pub retry_base_delay: Duration,
}

impl Default for DownloadManagerConfig {
    fn default() -> Self {
        Self {
            storage_paths: StoragePaths::default_paths(),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(250),
        }
    }
}

#[derive(Default)]
struct DownloadIndex {
    loaded: bool,
    version: u64,
    items: BTreeMap<DownloadId, DownloadItem>,
}

fn upsert_download_index(index: &RwLock<DownloadIndex>, item: DownloadItem) {
    let mut guard = index.write();
    guard.version = guard.version.wrapping_add(1);
    if guard.loaded {
        guard.items.insert(item.id(), item);
    }
}

fn upsert_download_index_batch(index: &RwLock<DownloadIndex>, items: &[DownloadItem]) {
    if items.is_empty() {
        return;
    }
    let mut guard = index.write();
    guard.version = guard.version.wrapping_add(1);
    if guard.loaded {
        for item in items {
            guard.items.insert(item.id(), item.clone());
        }
    }
}

fn remove_download_index(index: &RwLock<DownloadIndex>, id: DownloadId) {
    let mut guard = index.write();
    guard.version = guard.version.wrapping_add(1);
    if guard.loaded {
        guard.items.remove(&id);
    }
}

fn apply_host_rule_to_request_credentials(
    creds: &RequestCredentials,
    rule: &PerHostSettingsItem,
) -> RequestCredentials {
    let mut out = creds.clone();
    let has_auth_header = has_header_case_insensitive(out.headers.as_ref(), "authorization");
    let has_ua_header = has_header_case_insensitive(out.headers.as_ref(), "user-agent");
    let has_explicit_auth = has_auth_header
        || out
            .username
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || out
            .password
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
    let has_explicit_ua = has_ua_header
        || out
            .user_agent
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());

    if !has_explicit_auth {
        if let Some(u) = rule
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.username = Some(u.to_string());
        }
        if let Some(p) = rule
            .password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.password = Some(p.to_string());
        }
    }
    if !has_explicit_ua {
        if let Some(ua) = rule
            .user_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.user_agent = Some(ua.to_string());
        }
    }
    out
}

/// Central coordinator for download jobs, storage, queues, speed limits, and events.
pub struct DownloadManager {
    download_storage: Arc<dyn DownloadListStorage>,
    part_storage: Arc<dyn PartListStorage>,
    queue_manager: Arc<QueueManager>,
    per_host_settings_storage: Option<Arc<dyn PerHostSettingsStorage>>,
    per_host_settings: Arc<RwLock<Vec<PerHostSettingsItem>>>,
    settings: Arc<RwLock<DownloadSettings>>,
    global_speed_limiter: SpeedLimiter,
    registry: DownloaderRegistry,
    download_data_folder: PathBuf,
    retry_base_delay: Duration,
    jobs: Arc<RwLock<HashMap<DownloadId, Arc<dyn DownloadJob>>>>,
    contexts: Arc<RwLock<HashMap<DownloadId, DownloadItemContext>>>,
    download_index: Arc<RwLock<DownloadIndex>>,
    index_init_lock: AsyncMutex<()>,
    waiting_queue: Arc<RwLock<VecDeque<DownloadId>>>,
    add_lock: AsyncMutex<()>,
    start_lock: Arc<AsyncMutex<()>>,
    promote_notify: Arc<Notify>,
    event_tx: broadcast::Sender<DownloadManagerEvent>,
    job_event_tx: mpsc::UnboundedSender<JobEvent>,
    event_pump_handle: RwLock<Option<tokio::task::JoinHandle<()>>>,
    queue_scheduler: QueueScheduler,
    self_weak: RwLock<Weak<Self>>,
}

impl DownloadManager {
    /// Construct a manager using file-backed storages under `config.storage_paths`.
    pub fn from_config(config: DownloadManagerConfig) -> EngineResult<Arc<Self>> {
        config.storage_paths.ensure_dirs()?;
        let saver = TransactionalFileSaver::new();
        let download_storage: Arc<dyn DownloadListStorage> = Arc::new(
            FileDownloadListStorage::new(config.storage_paths.downloads_dir(), saver.clone()),
        );
        let part_storage: Arc<dyn PartListStorage> = Arc::new(FilePartListStorage::new(
            config.storage_paths.parts_dir(),
            saver.clone(),
        ));
        let queue_storage: Arc<dyn QueueStorage> = Arc::new(FileQueueStorage::new(
            config.storage_paths.queues_dir(),
            saver.clone(),
        ));
        let per_host_storage: Arc<dyn PerHostSettingsStorage> = Arc::new(
            FilePerHostSettingsStorage::new(config.storage_paths.per_host_settings_file(), saver),
        );
        let download_data_folder = config.storage_paths.base_dir.join("data");
        std::fs::create_dir_all(&download_data_folder)?;
        let client = HttpDownloaderClient::new(config.http_config)?;

        Ok(Self::new_inner(
            download_storage,
            part_storage,
            queue_storage,
            Some(per_host_storage),
            config.settings,
            client,
            download_data_folder,
            config.retry_base_delay,
            SchedulerConfig::default(),
        ))
    }

    /// Construct a manager with injected storages and HTTP client (great for tests).
    pub fn new(
        download_storage: Arc<dyn DownloadListStorage>,
        part_storage: Arc<dyn PartListStorage>,
        queue_storage: Arc<dyn QueueStorage>,
        settings: DownloadSettings,
        client: HttpDownloaderClient,
        download_data_folder: PathBuf,
        retry_base_delay: Duration,
    ) -> Arc<Self> {
        Self::new_with_scheduler_config(
            download_storage,
            part_storage,
            queue_storage,
            settings,
            client,
            download_data_folder,
            retry_base_delay,
            SchedulerConfig::default(),
        )
    }

    /// Construct a manager with injected storages, HTTP client, and custom queue scheduler config.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_scheduler_config(
        download_storage: Arc<dyn DownloadListStorage>,
        part_storage: Arc<dyn PartListStorage>,
        queue_storage: Arc<dyn QueueStorage>,
        settings: DownloadSettings,
        client: HttpDownloaderClient,
        download_data_folder: PathBuf,
        retry_base_delay: Duration,
        scheduler_config: SchedulerConfig,
    ) -> Arc<Self> {
        Self::new_inner(
            download_storage,
            part_storage,
            queue_storage,
            None,
            settings,
            client,
            download_data_folder,
            retry_base_delay,
            scheduler_config,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_inner(
        download_storage: Arc<dyn DownloadListStorage>,
        part_storage: Arc<dyn PartListStorage>,
        queue_storage: Arc<dyn QueueStorage>,
        per_host_settings_storage: Option<Arc<dyn PerHostSettingsStorage>>,
        settings: DownloadSettings,
        client: HttpDownloaderClient,
        download_data_folder: PathBuf,
        retry_base_delay: Duration,
        scheduler_config: SchedulerConfig,
    ) -> Arc<Self> {
        let global_speed_limiter = SpeedLimiter::new(settings.global_speed_limit);
        let (event_tx, _event_rx) = new_event_channel();
        let (job_event_tx, mut job_event_rx) = mpsc::unbounded_channel::<JobEvent>();
        let jobs: Arc<RwLock<HashMap<DownloadId, Arc<dyn DownloadJob>>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let contexts: Arc<RwLock<HashMap<DownloadId, DownloadItemContext>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let download_index: Arc<RwLock<DownloadIndex>> =
            Arc::new(RwLock::new(DownloadIndex::default()));
        let waiting_queue: Arc<RwLock<VecDeque<DownloadId>>> =
            Arc::new(RwLock::new(VecDeque::new()));
        let start_lock = Arc::new(AsyncMutex::new(()));
        let promote_notify = Arc::new(Notify::new());

        let manager = Arc::new(Self {
            download_storage,
            part_storage,
            queue_manager: Arc::new(QueueManager::new(queue_storage)),
            per_host_settings_storage,
            per_host_settings: Arc::new(RwLock::new(Vec::new())),
            settings: Arc::new(RwLock::new(settings)),
            global_speed_limiter,
            registry: DownloaderRegistry::new(client),
            download_data_folder,
            retry_base_delay,
            jobs: Arc::clone(&jobs),
            contexts: Arc::clone(&contexts),
            download_index: Arc::clone(&download_index),
            index_init_lock: AsyncMutex::new(()),
            waiting_queue,
            add_lock: AsyncMutex::new(()),
            start_lock,
            promote_notify: Arc::clone(&promote_notify),
            event_tx: event_tx.clone(),
            job_event_tx,
            event_pump_handle: RwLock::new(None),
            queue_scheduler: QueueScheduler::new(scheduler_config),
            self_weak: RwLock::new(Weak::new()),
        });
        *manager.self_weak.write() = Arc::downgrade(&manager);

        let pump_tx = event_tx;
        let pump_jobs = Arc::clone(&jobs);
        let pump_contexts = Arc::clone(&contexts);
        let pump_manager: Weak<Self> = Arc::downgrade(&manager);
        let pump_index = Arc::clone(&download_index);
        let pump_promote_notify = Arc::clone(&promote_notify);
        let pump_handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    ev = job_event_rx.recv() => {
                        let Some(ev) = ev else {
                            break;
                        };
                        let id = match &ev {
                            JobEvent::Starting(i)
                            | JobEvent::Started(i)
                            | JobEvent::Paused(i)
                            | JobEvent::Completed(i)
                            | JobEvent::Changed(i) => i.id(),
                            JobEvent::Failed { item, .. } => item.id(),
                        };
                        let should_promote = matches!(
                            ev,
                            JobEvent::Completed(_) | JobEvent::Paused(_) | JobEvent::Failed { .. }
                        );
                        let context = pump_contexts.read().get(&id).cloned().unwrap_or_default();
                        let out = match ev {
                            JobEvent::Starting(item) => {
                                tracing::info!(download_id = id, name = %item.name(), "Download starting");
                                if pump_jobs.read().contains_key(&id) {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobStarting { item, context }
                            }
                            JobEvent::Started(item) => {
                                tracing::info!(download_id = id, name = %item.name(), "Download started");
                                if pump_jobs.read().contains_key(&id) {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobStarted { item, context }
                            }
                            JobEvent::Paused(item) => {
                                tracing::info!(download_id = id, name = %item.name(), "Download paused");
                                if pump_jobs.read().contains_key(&id) {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobPaused { item, context }
                            }
                            JobEvent::Failed { item, reason } => {
                                tracing::warn!(
                                    download_id = id,
                                    name = %item.name(),
                                    reason = %reason,
                                    "Download failed"
                                );
                                if pump_jobs.read().contains_key(&id) {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobError {
                                    item,
                                    context,
                                    reason,
                                }
                            }
                            JobEvent::Completed(item) => {
                                tracing::info!(
                                    download_id = id,
                                    name = %item.name(),
                                    "Download completed"
                                );
                                // Drop finished job handle from active map (item remains in storage).
                                if pump_jobs.write().remove(&id).is_some() {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobCompleted { item, context }
                            }
                            JobEvent::Changed(item) => {
                                tracing::debug!(download_id = id, status = ?item.status(), "Download state changed");
                                if pump_jobs.read().contains_key(&id) {
                                    upsert_download_index(&pump_index, item.clone());
                                }
                                DownloadManagerEvent::JobChanged { item, context }
                            }
                        };
                        let _ = pump_tx.send(out);
                        if should_promote {
                            if let Some(mgr) = pump_manager.upgrade() {
                                mgr.promote_waiting().await;
                            } else {
                                break;
                            }
                        }
                    }
                    () = pump_promote_notify.notified() => {
                        if let Some(mgr) = pump_manager.upgrade() {
                            mgr.promote_waiting().await;
                        } else {
                            break;
                        }
                    }
                }
            }
        });
        *manager.event_pump_handle.write() = Some(pump_handle);

        manager
    }

    fn job_context(&self) -> JobContext {
        JobContext {
            download_storage: Arc::clone(&self.download_storage),
            part_storage: Arc::clone(&self.part_storage),
            global_speed_limiter: self.global_speed_limiter.clone(),
            download_data_folder: self.download_data_folder.clone(),
            settings: Arc::clone(&self.settings),
            retry_base_delay: self.retry_base_delay,
            event_tx: self.job_event_tx.clone(),
        }
    }

    pub fn http_client(&self) -> &HttpDownloaderClient {
        self.registry.client()
    }

    pub fn queue_manager(&self) -> Arc<QueueManager> {
        Arc::clone(&self.queue_manager)
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<DownloadManagerEvent> {
        self.event_tx.subscribe()
    }

    #[cfg(test)]
    pub(crate) fn broadcast_event_for_test(&self, ev: DownloadManagerEvent) {
        let _ = self.event_tx.send(ev);
    }

    #[cfg(test)]
    pub(crate) fn upsert_index_for_test(&self, item: DownloadItem) {
        upsert_download_index(&self.download_index, item);
    }

    pub fn subscribe_queue_events(&self) -> broadcast::Receiver<QueueEvent> {
        self.queue_scheduler.subscribe_events()
    }

    pub async fn start_queue(&self, queue_id: i64) -> EngineResult<()> {
        self.queue_scheduler.start_queue(self, queue_id).await
    }

    pub async fn stop_queue(&self, queue_id: i64) -> EngineResult<()> {
        self.queue_scheduler.stop_queue(self, queue_id).await
    }

    pub fn is_queue_running(&self, queue_id: i64) -> bool {
        self.queue_scheduler.is_running(queue_id)
    }

    pub fn running_queues(&self) -> HashSet<i64> {
        self.queue_scheduler.running_queues()
    }

    pub fn settings(&self) -> DownloadSettings {
        self.settings.read().clone()
    }

    pub fn update_settings(&self, new_settings: DownloadSettings) {
        self.global_speed_limiter
            .set_bytes_per_second(new_settings.global_speed_limit);
        *self.settings.write() = new_settings;
        self.reload_settings();
        self.promote_notify.notify_one();
    }

    pub fn limit_global_speed(&self, bytes_per_second: u64) {
        self.settings.write().global_speed_limit = bytes_per_second;
        self.global_speed_limiter
            .set_bytes_per_second(bytes_per_second);
    }

    pub fn reload_settings(&self) {
        let jobs: Vec<Arc<dyn DownloadJob>> = self.jobs.read().values().cloned().collect();
        for job in jobs {
            job.reload_settings();
        }
    }

    /// Return a snapshot of the currently loaded per-host rules.
    pub fn per_host_settings(&self) -> Vec<PerHostSettingsItem> {
        self.per_host_settings.read().clone()
    }

    /// Replace the in-memory per-host rules immediately (without restart).
    pub fn set_per_host_settings(&self, items: Vec<PerHostSettingsItem>) {
        *self.per_host_settings.write() = items;
    }

    /// Reload per-host rules from the configured storage backend, if any.
    pub async fn reload_per_host_settings(&self) -> EngineResult<()> {
        if let Some(storage) = &self.per_host_settings_storage {
            let items = storage.get_all().await?;
            *self.per_host_settings.write() = items;
        }
        Ok(())
    }

    /// Resolve the best matching per-host rule for `url` (exact before wildcard).
    pub fn match_per_host_settings(&self, url: &str) -> Option<PerHostSettingsItem> {
        let guard = self.per_host_settings.read();
        match_host_rule(&guard, url).cloned()
    }

    async fn load_download_index(&self, force_reload: bool) -> EngineResult<Vec<DownloadItem>> {
        if !force_reload {
            let guard = self.download_index.read();
            if guard.loaded {
                return Ok(guard.items.values().cloned().collect());
            }
        }

        let _init_guard = self.index_init_lock.lock().await;
        loop {
            let start_version = {
                let guard = self.download_index.read();
                if !force_reload && guard.loaded {
                    return Ok(guard.items.values().cloned().collect());
                }
                guard.version
            };

            let items = self.download_storage.get_all().await?;
            let mut guard = self.download_index.write();
            if guard.version == start_version {
                guard.items.clear();
                for item in &items {
                    guard.items.insert(item.id(), item.clone());
                }
                guard.loaded = true;
                return Ok(guard.items.values().cloned().collect());
            }
        }
    }

    async fn ensure_download_index_loaded(&self) -> EngineResult<()> {
        if self.download_index.read().loaded {
            return Ok(());
        }

        let _init_guard = self.index_init_lock.lock().await;
        loop {
            let start_version = {
                let guard = self.download_index.read();
                if guard.loaded {
                    return Ok(());
                }
                guard.version
            };

            let items = self.download_storage.get_all().await?;
            let mut guard = self.download_index.write();
            if guard.version == start_version {
                guard.items.clear();
                for item in items {
                    guard.items.insert(item.id(), item);
                }
                guard.loaded = true;
                return Ok(());
            }
        }
    }

    /// Boot manager: load queues, per-host rules, and restore non-completed download jobs from disk.
    pub async fn boot(&self) -> EngineResult<()> {
        self.queue_manager.boot().await?;
        if let Err(e) = self.reload_per_host_settings().await {
            tracing::warn!("Failed to load per-host rules on boot: {e}");
        }
        let items = self.load_download_index(true).await?;
        let mut restored = 0usize;
        for item in items {
            if item.status() != DownloadStatus::Completed {
                let job = self.registry.create_job(item, self.job_context());
                job.boot().await?;
                self.jobs.write().insert(job.id(), job);
                restored += 1;
            }
        }
        let weak = self.self_weak.read().clone();
        self.queue_scheduler.start(weak).await;
        tracing::info!(restored_jobs = restored, "Download manager booted");
        Ok(())
    }

    /// Probe a URL using the manager's configured HTTP client, applying any
    /// matching per-host rule to unset credential/User-Agent fields.
    pub async fn probe_url(&self, creds: &RequestCredentials) -> EngineResult<HttpResponseInfo> {
        let effective = match self.match_per_host_settings(&creds.link) {
            Some(rule) => apply_host_rule_to_request_credentials(creds, &rule),
            None => creds.clone(),
        };
        let result = self.registry.client().probe(&effective).await;
        if let Err(e) = &result {
            tracing::warn!("URL probe failed: {e}");
        }
        result
    }

    /// Add a new download item, honoring `OnDuplicateStrategy` (`AddNumber`, `Override`, `Abort`).
    pub async fn add_download(&self, props: NewDownloadItemProps) -> EngineResult<DownloadId> {
        let mut item = props.download_item;
        item.validate()?;
        if let Some(rule) = self.match_per_host_settings(item.link()) {
            apply_host_rule_to_download_item(&mut item, &rule);
        }

        let folder = Path::new(item.folder());
        validate_folder_path(folder)?;

        if item.name().trim().is_empty() {
            return Err(EngineError::InvalidFileName(
                "filename is empty".to_string(),
            ));
        }
        let clean_name = if is_valid_windows_filename(item.name()) {
            item.name().to_string()
        } else {
            sanitize_windows_filename(item.name())
        };
        item.set_name(clean_name);

        let _guard = self.add_lock.lock().await;
        let all_downloads = self.list_downloads().await?;
        let target_path = item.file_path();
        let dup_filter = DuplicateFilterByPath::new(&target_path);
        let duplicates: Vec<DownloadItem> = all_downloads
            .iter()
            .filter(|existing| dup_filter.is_duplicate(existing))
            .cloned()
            .collect();

        let mut removed_ids = std::collections::HashSet::new();
        let file_exists_on_disk = target_path.exists();

        if !duplicates.is_empty() || file_exists_on_disk {
            match props.on_duplicate_strategy {
                OnDuplicateStrategy::AddNumber => {
                    let chosen = pick_unique_name(&target_path, &all_downloads, &removed_ids);
                    item.set_name(chosen);
                }
                OnDuplicateStrategy::Override => {
                    for dup in duplicates {
                        let dup_id = dup.id();
                        self.remove_inner(dup_id, true).await?;
                        removed_ids.insert(dup_id);
                    }
                    if file_exists_on_disk {
                        if let Err(e) = std::fs::remove_file(&target_path) {
                            if e.kind() != std::io::ErrorKind::NotFound {
                                tracing::warn!(
                                    path = %target_path.display(),
                                    "Failed to remove existing file during override: {e}"
                                );
                            }
                        }
                    }
                }
                OnDuplicateStrategy::Abort => {
                    return Err(EngineError::DuplicateAbort(
                        target_path.display().to_string(),
                    ));
                }
            }
        }

        let id = self.download_storage.next_id().await?;
        item.set_id(id);
        item.set_start_time(None);
        item.set_complete_time(None);
        item.set_status(DownloadStatus::Added);

        self.download_storage.add(&item).await?;
        upsert_download_index(&self.download_index, item.clone());
        let job = self.registry.create_job(item.clone(), self.job_context());
        job.boot().await?;
        if let Some(extra) = props.extra_config {
            job.apply_extra_config(extra).await?;
        }
        self.jobs.write().insert(id, job);

        if !props.context.extra.is_empty()
            || props.context.added_by.is_some()
            || props.context.queue_id.is_some()
        {
            self.contexts.write().insert(id, props.context.clone());
        }

        if let Some(qid) = props.context.queue_id {
            if let Err(e) = self.queue_manager.add_to_queue(qid, id).await {
                tracing::warn!(
                    queue_id = qid,
                    download_id = id,
                    "Failed to add download to queue: {e}"
                );
            }
        }
        tracing::info!(
            download_id = id,
            name = %item.name(),
            folder = %item.folder(),
            "Download added"
        );

        let _ = self.event_tx.send(DownloadManagerEvent::JobAdded {
            item,
            context: props.context,
        });

        Ok(id)
    }

    /// Add a batch of download items with a single ID range reservation, directory-synced
    /// storage write, in-memory duplicate resolution (including intra-batch collisions),
    /// lightweight `boot_new()`, and batched queue updates.
    pub async fn add_downloads_batch(
        &self,
        items: Vec<NewDownloadItemProps>,
    ) -> Vec<EngineResult<DownloadId>> {
        if items.is_empty() {
            return Vec::new();
        }

        let total = items.len();
        let mut results: Vec<Option<EngineResult<DownloadId>>> = (0..total).map(|_| None).collect();

        struct ValidatedItem {
            orig_idx: usize,
            item: DownloadItem,
            on_duplicate_strategy: OnDuplicateStrategy,
            extra_config: Option<DownloadJobExtraConfig>,
            context: DownloadItemContext,
        }

        let mut validated = Vec::with_capacity(total);
        let mut unique_folders: HashSet<PathBuf> = HashSet::new();

        for (orig_idx, props) in items.into_iter().enumerate() {
            let mut item = props.download_item;
            if let Err(e) = item.validate() {
                results[orig_idx] = Some(Err(e.into()));
                continue;
            }
            if let Some(rule) = self.match_per_host_settings(item.link()) {
                apply_host_rule_to_download_item(&mut item, &rule);
            }

            let folder_str = item.folder().trim();
            if folder_str.is_empty() {
                results[orig_idx] = Some(Err(EngineError::InvalidPath(
                    "folder path is empty".to_string(),
                )));
                continue;
            }

            if item.name().trim().is_empty() {
                results[orig_idx] = Some(Err(EngineError::InvalidFileName(
                    "filename is empty".to_string(),
                )));
                continue;
            }
            let clean_name = if is_valid_windows_filename(item.name()) {
                item.name().to_string()
            } else {
                sanitize_windows_filename(item.name())
            };
            item.set_name(clean_name);

            unique_folders.insert(PathBuf::from(item.folder()));
            validated.push(ValidatedItem {
                orig_idx,
                item,
                on_duplicate_strategy: props.on_duplicate_strategy,
                extra_config: props.extra_config,
                context: props.context,
            });
        }

        if validated.is_empty() {
            return results
                .into_iter()
                .map(|r| r.expect("every slot filled"))
                .collect();
        }

        // Create unique destination folders and snapshot existing filenames on disk in one blocking task.
        let folders_vec: Vec<PathBuf> = unique_folders.into_iter().collect();
        let fs_prep = tokio::task::spawn_blocking(move || {
            let mut folder_errors: HashMap<PathBuf, String> = HashMap::new();
            let mut disk_entries: HashMap<PathBuf, HashSet<String>> = HashMap::new();
            for folder in folders_vec {
                if let Err(e) = validate_folder_path(&folder) {
                    folder_errors.insert(folder, e.to_string());
                    continue;
                }
                let mut names = HashSet::new();
                if let Ok(read_dir) = std::fs::read_dir(&folder) {
                    for entry in read_dir.flatten() {
                        if let Some(name) = entry.file_name().to_str() {
                            names.insert(normalized_disk_name(name));
                        }
                    }
                }
                disk_entries.insert(folder, names);
            }
            (folder_errors, disk_entries)
        })
        .await;

        let (folder_errors, mut disk_entries) = match fs_prep {
            Ok(pair) => pair,
            Err(e) => {
                let msg = format!("batch folder preparation task failed: {e}");
                for v in validated {
                    results[v.orig_idx] = Some(Err(EngineError::Other(msg.clone())));
                }
                return results
                    .into_iter()
                    .map(|r| r.expect("every slot filled"))
                    .collect();
            }
        };

        let _guard = self.add_lock.lock().await;
        if let Err(e) = self.ensure_download_index_loaded().await {
            let msg = e.to_string();
            for v in validated {
                results[v.orig_idx] = Some(Err(EngineError::Other(msg.clone())));
            }
            return results
                .into_iter()
                .map(|r| r.expect("every slot filled"))
                .collect();
        }

        // Build lightweight in-memory lookup maps directly from download_index without cloning DownloadItems.
        let mut path_to_existing_ids: HashMap<String, Vec<DownloadId>> = HashMap::new();
        let mut existing_id_info: HashMap<DownloadId, (PathBuf, String)> = HashMap::new();
        let mut folder_names: HashMap<PathBuf, HashMap<String, usize>> = HashMap::new();
        {
            let index = self.download_index.read();
            for item in index.items.values() {
                let path_key = normalized_path_key(&item.file_path());
                path_to_existing_ids
                    .entry(path_key)
                    .or_default()
                    .push(item.id());
                let folder = PathBuf::from(item.folder());
                let lower_name = item.name().to_ascii_lowercase();
                *folder_names
                    .entry(folder.clone())
                    .or_default()
                    .entry(lower_name.clone())
                    .or_insert(0) += 1;
                existing_id_info.insert(item.id(), (folder, lower_name));
            }
        }

        struct AcceptedItem {
            orig_idx: usize,
            item: DownloadItem,
            extra_config: Option<DownloadJobExtraConfig>,
            context: DownloadItemContext,
            superseded: bool,
        }

        let mut accepted: Vec<AcceptedItem> = Vec::with_capacity(validated.len());
        let mut batch_path_to_indices: HashMap<String, Vec<usize>> = HashMap::new();

        for mut entry in validated {
            let folder_path = PathBuf::from(entry.item.folder());
            if let Some(err_msg) = folder_errors.get(&folder_path) {
                results[entry.orig_idx] = Some(Err(EngineError::InvalidPath(err_msg.clone())));
                continue;
            }

            let target_path = entry.item.file_path();
            let path_key = normalized_path_key(&target_path);
            let existing_dups = path_to_existing_ids
                .get(&path_key)
                .cloned()
                .unwrap_or_default();
            let batch_dups = batch_path_to_indices
                .get(&path_key)
                .cloned()
                .unwrap_or_default();
            let disk_name_key = normalized_disk_name(entry.item.name());
            let file_exists_on_disk = disk_entries
                .get(&folder_path)
                .is_some_and(|set| set.contains(&disk_name_key));

            if !existing_dups.is_empty() || !batch_dups.is_empty() || file_exists_on_disk {
                match entry.on_duplicate_strategy {
                    OnDuplicateStrategy::AddNumber => {
                        let chosen =
                            pick_unique_name_indexed(&target_path, &folder_names, &disk_entries);
                        entry.item.set_name(chosen);
                    }
                    OnDuplicateStrategy::Override => {
                        let mut override_failed = None;
                        for dup_id in existing_dups {
                            if let Err(e) = self.remove_inner(dup_id, true).await {
                                override_failed = Some(e);
                                break;
                            }
                            if let Some((dup_folder, dup_lower_name)) =
                                existing_id_info.remove(&dup_id)
                            {
                                decrement_folder_name(
                                    &mut folder_names,
                                    &dup_folder,
                                    &dup_lower_name,
                                );
                            }
                        }
                        if let Some(e) = override_failed {
                            results[entry.orig_idx] = Some(Err(e));
                            continue;
                        }
                        path_to_existing_ids.remove(&path_key);

                        for prev_idx in batch_dups {
                            let prev = &mut accepted[prev_idx];
                            if !prev.superseded {
                                prev.superseded = true;
                                decrement_folder_name(
                                    &mut folder_names,
                                    &PathBuf::from(prev.item.folder()),
                                    &prev.item.name().to_ascii_lowercase(),
                                );
                            }
                        }
                        batch_path_to_indices.remove(&path_key);

                        if file_exists_on_disk {
                            if let Err(e) = tokio::fs::remove_file(&target_path).await {
                                if e.kind() != std::io::ErrorKind::NotFound {
                                    tracing::warn!(
                                        path = %target_path.display(),
                                        "Failed to remove existing file during override: {e}"
                                    );
                                }
                            }
                            if let Some(set) = disk_entries.get_mut(&folder_path) {
                                set.remove(&disk_name_key);
                            }
                        }
                    }
                    OnDuplicateStrategy::Abort => {
                        results[entry.orig_idx] = Some(Err(EngineError::DuplicateAbort(
                            target_path.display().to_string(),
                        )));
                        continue;
                    }
                }
            }

            let final_path_key = normalized_path_key(&entry.item.file_path());
            let final_lower_name = entry.item.name().to_ascii_lowercase();
            let accepted_idx = accepted.len();
            batch_path_to_indices
                .entry(final_path_key)
                .or_default()
                .push(accepted_idx);
            *folder_names
                .entry(folder_path)
                .or_default()
                .entry(final_lower_name)
                .or_insert(0) += 1;

            accepted.push(AcceptedItem {
                orig_idx: entry.orig_idx,
                item: entry.item,
                extra_config: entry.extra_config,
                context: entry.context,
                superseded: false,
            });
        }

        if accepted.is_empty() {
            return results
                .into_iter()
                .map(|r| r.expect("every slot filled"))
                .collect();
        }

        let reserved_ids = match self.download_storage.reserve_id_range(accepted.len()).await {
            Ok(ids) => ids,
            Err(e) => {
                let msg = e.to_string();
                for entry in accepted {
                    results[entry.orig_idx] = Some(Err(EngineError::Other(msg.clone())));
                }
                return results
                    .into_iter()
                    .map(|r| r.expect("every slot filled"))
                    .collect();
            }
        };

        let mut persisted_indices: Vec<usize> = Vec::with_capacity(accepted.len());
        let mut persisted_items: Vec<DownloadItem> = Vec::with_capacity(accepted.len());

        for (idx, (entry, id)) in accepted.iter_mut().zip(reserved_ids).enumerate() {
            entry.item.set_id(id);
            entry.item.set_start_time(None);
            entry.item.set_complete_time(None);
            entry.item.set_status(DownloadStatus::Added);
            if !entry.superseded {
                persisted_indices.push(idx);
                persisted_items.push(entry.item.clone());
            } else {
                results[entry.orig_idx] = Some(Ok(id));
            }
        }

        if let Err(e) = self.download_storage.add_batch(&persisted_items).await {
            let msg = e.to_string();
            for idx in persisted_indices {
                results[accepted[idx].orig_idx] = Some(Err(EngineError::Other(msg.clone())));
            }
            return results
                .into_iter()
                .map(|r| r.expect("every slot filled"))
                .collect();
        }

        upsert_download_index_batch(&self.download_index, &persisted_items);

        let mut queue_order: Vec<i64> = Vec::new();
        let mut queue_groups: HashMap<i64, Vec<DownloadId>> = HashMap::new();
        let mut booted_jobs: Vec<(DownloadId, Arc<dyn DownloadJob>)> =
            Vec::with_capacity(persisted_indices.len());
        let mut pending_contexts: Vec<(DownloadId, DownloadItemContext)> = Vec::new();
        let mut pending_events: Vec<DownloadManagerEvent> =
            Vec::with_capacity(persisted_indices.len());

        for idx in persisted_indices {
            let entry = &mut accepted[idx];
            let id = entry.item.id();
            let job = self
                .registry
                .create_job(entry.item.clone(), self.job_context());
            if let Err(e) = job.boot_new().await {
                results[entry.orig_idx] = Some(Err(e));
                continue;
            }
            if let Some(extra) = entry.extra_config.take() {
                if let Err(e) = job.apply_extra_config(extra).await {
                    results[entry.orig_idx] = Some(Err(e));
                    continue;
                }
            }
            booted_jobs.push((id, job));

            if !entry.context.extra.is_empty()
                || entry.context.added_by.is_some()
                || entry.context.queue_id.is_some()
            {
                pending_contexts.push((id, entry.context.clone()));
            }
            if let Some(qid) = entry.context.queue_id {
                if !queue_groups.contains_key(&qid) {
                    queue_order.push(qid);
                }
                queue_groups.entry(qid).or_default().push(id);
            }

            tracing::info!(
                download_id = id,
                name = %entry.item.name(),
                folder = %entry.item.folder(),
                "Download added"
            );
            pending_events.push(DownloadManagerEvent::JobAdded {
                item: entry.item.clone(),
                context: entry.context.clone(),
            });
            results[entry.orig_idx] = Some(Ok(id));
        }

        if !booted_jobs.is_empty() {
            let mut jobs_guard = self.jobs.write();
            for (id, job) in booted_jobs {
                jobs_guard.insert(id, job);
            }
        }
        if !pending_contexts.is_empty() {
            let mut ctx_guard = self.contexts.write();
            for (id, ctx) in pending_contexts {
                ctx_guard.insert(id, ctx);
            }
        }

        for qid in queue_order {
            if let Some(ids) = queue_groups.get(&qid) {
                if let Err(e) = self.queue_manager.add_batch_to_queue(qid, ids).await {
                    tracing::warn!(
                        queue_id = qid,
                        count = ids.len(),
                        "Failed to add download batch to queue: {e}"
                    );
                }
            }
        }

        for event in pending_events {
            let _ = self.event_tx.send(event);
        }

        results
            .into_iter()
            .map(|r| r.expect("every slot filled"))
            .collect()
    }

    /// Start (alias for `resume`) a download by ID.
    pub async fn start(&self, id: DownloadId) -> EngineResult<()> {
        self.resume(id).await
    }

    /// Resume a download by ID (lazily recreating its job if needed).
    ///
    /// When `max_concurrent_downloads > 0` and active downloads are already at
    /// or above the limit, the download is placed in the FIFO waiting queue
    /// instead of starting immediately.
    pub async fn resume(&self, id: DownloadId) -> EngineResult<()> {
        let _guard = self.start_lock.lock().await;
        self.queue_scheduler.clear_item_skipped(id);
        let job = match self.get_or_create_job(id).await {
            Ok(job) => job,
            Err(e) => {
                tracing::warn!(download_id = id, "Failed to start/resume download: {e}");
                return Err(e);
            }
        };

        if job.status().is_active() {
            self.remove_from_waiting(id);
            return Ok(());
        }

        let limit = self.settings.read().max_concurrent_downloads as usize;
        if limit > 0 && self.get_active_count() >= limit {
            let newly_enqueued = {
                let mut waiting = self.waiting_queue.write();
                if waiting.contains(&id) {
                    false
                } else {
                    waiting.push_back(id);
                    true
                }
            };
            if newly_enqueued {
                tracing::info!(
                    download_id = id,
                    limit = limit,
                    "Concurrency limit reached; download queued as waiting"
                );
                let context = self.contexts.read().get(&id).cloned().unwrap_or_default();
                let _ = self.event_tx.send(DownloadManagerEvent::JobChanged {
                    item: job.download_item(),
                    context,
                });
            }
            return Ok(());
        }

        self.remove_from_waiting(id);
        let result = job.resume().await;
        if let Err(e) = &result {
            tracing::warn!(download_id = id, "Failed to start/resume download: {e}");
        }
        result
    }

    /// Pause a download by ID and persist its state.
    pub async fn pause(&self, id: DownloadId) -> EngineResult<()> {
        self.pause_internal(id, true).await
    }

    pub(crate) async fn pause_internal(
        &self,
        id: DownloadId,
        mark_skipped: bool,
    ) -> EngineResult<()> {
        if mark_skipped {
            if let Some(qid) = self.queue_manager.find_item_in_queue(id) {
                self.queue_scheduler.mark_item_skipped(qid, id);
            }
        }
        let was_waiting = self.remove_from_waiting(id);
        let job = self.jobs.read().get(&id).cloned();
        let was_active = job.as_ref().is_some_and(|j| j.status().is_active());
        if let Some(j) = job {
            if let Err(e) = j.pause().await {
                tracing::warn!(download_id = id, "Failed to pause download: {e}");
                return Err(e);
            }
            if self.jobs.read().contains_key(&id) {
                upsert_download_index(&self.download_index, j.download_item());
            }
            if was_waiting && !was_active {
                let context = self.contexts.read().get(&id).cloned().unwrap_or_default();
                let _ = self.event_tx.send(DownloadManagerEvent::JobPaused {
                    item: j.download_item(),
                    context,
                });
            }
        }
        self.promote_waiting().await;
        Ok(())
    }

    /// Pause all active and waiting downloads concurrently.
    pub async fn pause_all(&self) -> EngineResult<()> {
        let drained_waiting: Vec<DownloadId> = self.waiting_queue.write().drain(..).collect();
        let active_jobs: Vec<Arc<dyn DownloadJob>> = self
            .jobs
            .read()
            .values()
            .filter(|j| j.status().is_active())
            .cloned()
            .collect();
        let waiting_jobs: Vec<Arc<dyn DownloadJob>> = {
            let jobs = self.jobs.read();
            drained_waiting
                .iter()
                .filter_map(|id| jobs.get(id).cloned())
                .filter(|j| !j.status().is_active())
                .collect()
        };
        futures_util::future::join_all(active_jobs.into_iter().map(|job| async move {
            if let Err(e) = job.pause().await {
                tracing::warn!(download_id = job.id(), "Failed to pause download: {e}");
            } else if self.jobs.read().contains_key(&job.id()) {
                upsert_download_index(&self.download_index, job.download_item());
            }
        }))
        .await;
        for job in waiting_jobs {
            if let Err(e) = job.pause().await {
                tracing::warn!(
                    download_id = job.id(),
                    "Failed to pause waiting download: {e}"
                );
                continue;
            }
            let id = job.id();
            let context = self.contexts.read().get(&id).cloned().unwrap_or_default();
            let _ = self.event_tx.send(DownloadManagerEvent::JobPaused {
                item: job.download_item(),
                context,
            });
        }
        self.promote_waiting().await;
        Ok(())
    }

    /// Resume all non-completed, resumable downloads while honoring
    /// `max_concurrent_downloads` and `waiting_queue` ordering.
    pub async fn resume_all(&self) -> EngineResult<()> {
        let mut items = self.load_download_index(false).await?;
        items.sort_by_key(DownloadItem::id);

        let candidate_ids: Vec<DownloadId> = {
            let jobs = self.jobs.read();
            items
                .into_iter()
                .filter(|item| item.status() != DownloadStatus::Completed)
                .map(|item| item.id())
                .filter(|id| {
                    if self.is_waiting(*id) {
                        return false;
                    }
                    !jobs.get(id).is_some_and(|job| {
                        job.status().is_active() || job.status() == DownloadJobStatus::Finished
                    })
                })
                .collect()
        };

        let mut first_err: Option<EngineError> = None;
        for id in candidate_ids {
            if let Err(e) = self.resume(id).await {
                tracing::warn!(
                    download_id = id,
                    "Failed to resume download in resume_all: {e}"
                );
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    /// Remove a download item, its part state, temp files, and optionally the final file.
    pub async fn remove(&self, id: DownloadId, also_remove_file: bool) -> EngineResult<()> {
        self.remove_inner(id, also_remove_file).await
    }

    async fn remove_inner(&self, id: DownloadId, also_remove_file: bool) -> EngineResult<()> {
        self.remove_from_waiting(id);
        let item_opt = self.download_storage.get_by_id(id).await?;
        let Some(item) = item_opt else {
            return Ok(());
        };

        let existing_job = self.jobs.read().get(&id).cloned();
        if !also_remove_file {
            if let Some(j) = existing_job.as_ref() {
                // Ensure any in-flight completion finishes transitioning to `Finished`
                // before we decide whether to delete the output file.
                let _ = j.pause().await;
            }
        }
        let mem_completed = existing_job
            .as_ref()
            .map(|j| {
                j.status() == DownloadJobStatus::Finished
                    || j.download_item().status() == DownloadStatus::Completed
            })
            .unwrap_or(false);

        let remove_output =
            should_remove_output_file(item.status(), mem_completed, also_remove_file);
        let job = match existing_job {
            Some(j) => j,
            None => {
                let j = self.registry.create_job(item.clone(), self.job_context());
                j.boot().await?;
                j
            }
        };

        job.on_removed(remove_output).await;
        self.jobs.write().remove(&id);
        if let Err(e) = self.queue_manager.remove_item_from_all_queues(id).await {
            tracing::warn!(
                download_id = id,
                "Failed to remove download from queues: {e}"
            );
        }
        self.download_storage.remove_by_id(id).await?;
        remove_download_index(&self.download_index, id);
        self.part_storage.remove_parts(id).await?;
        let context = self.contexts.write().remove(&id).unwrap_or_default();
        tracing::info!(
            download_id = id,
            name = %item.name(),
            remove_output = remove_output,
            "Download removed"
        );

        let _ = self
            .event_tx
            .send(DownloadManagerEvent::JobRemoved { item, context });
        self.promote_waiting().await;
        Ok(())
    }

    /// Reset a download back to `Added` with cleared parts.
    pub async fn reset(&self, id: DownloadId) -> EngineResult<()> {
        self.remove_from_waiting(id);
        let result = match self.get_or_create_job(id).await {
            Ok(job) => job.reset().await,
            Err(e) => Err(e),
        };
        if let Err(e) = &result {
            tracing::warn!(download_id = id, "Failed to reset download: {e}");
        }
        self.promote_waiting().await;
        result
    }

    /// Update credentials (URL, headers, user-agent, auth) for an existing download.
    pub async fn update_credentials(
        &self,
        id: DownloadId,
        credentials: DownloadCredentials,
    ) -> EngineResult<DownloadItem> {
        credentials.validate()?;
        self.change_config(
            id,
            None,
            Box::new(move |item| item.apply_credentials(credentials)),
        )
        .await
    }

    /// Update credentials and optional normalized `file_checksum` atomically.
    pub async fn update_credentials_and_checksum(
        &self,
        id: DownloadId,
        credentials: DownloadCredentials,
        file_checksum: Option<String>,
    ) -> EngineResult<DownloadItem> {
        credentials.validate()?;
        self.change_config(
            id,
            None,
            Box::new(move |item| {
                item.apply_credentials(credentials);
                item.set_file_checksum(file_checksum);
            }),
        )
        .await
    }

    /// Update the persisted expected `file_checksum` for an existing download
    /// (active or completed) through `change_config`.
    pub async fn update_file_checksum(
        &self,
        id: DownloadId,
        file_checksum: Option<String>,
    ) -> EngineResult<DownloadItem> {
        self.change_config(
            id,
            None,
            Box::new(move |item| item.set_file_checksum(file_checksum)),
        )
        .await
    }

    /// Update arbitrary configuration fields of a download item.
    pub async fn change_config(
        &self,
        id: DownloadId,
        extra_config: Option<DownloadJobExtraConfig>,
        updater: Box<dyn for<'a> FnOnce(&'a mut DownloadItem) + Send>,
    ) -> EngineResult<DownloadItem> {
        let was_missing = !self.jobs.read().contains_key(&id);
        let job = self.get_or_create_job(id).await?;
        let updated = job.update_item(updater, extra_config).await?;
        upsert_download_index(&self.download_index, updated.clone());
        if was_missing && updated.status() == DownloadStatus::Completed {
            self.jobs.write().remove(&id);
        }
        let context = self.contexts.read().get(&id).cloned().unwrap_or_default();
        let _ = self.event_tx.send(DownloadManagerEvent::JobChanged {
            item: updated.clone(),
            context,
        });
        Ok(updated)
    }

    pub async fn list_downloads(&self) -> EngineResult<Vec<DownloadItem>> {
        self.load_download_index(false).await
    }

    pub async fn get_download(&self, id: DownloadId) -> EngineResult<Option<DownloadItem>> {
        Ok(self.download_storage.get_by_id(id).await?)
    }

    pub fn get_job(&self, id: DownloadId) -> Option<Arc<dyn DownloadJob>> {
        self.jobs.read().get(&id).cloned()
    }

    pub fn get_job_status(&self, id: DownloadId) -> Option<DownloadJobStatus> {
        self.jobs.read().get(&id).map(|j| j.status())
    }

    pub fn get_active_count(&self) -> usize {
        self.jobs
            .read()
            .values()
            .filter(|j| j.status().is_active())
            .count()
    }

    /// Returns the number of unique downloads currently active or waiting for a concurrency slot.
    pub fn active_or_waiting_count(&self) -> usize {
        let mut ids: HashSet<DownloadId> = self
            .jobs
            .read()
            .iter()
            .filter_map(|(&id, j)| j.status().is_active().then_some(id))
            .collect();
        ids.extend(self.waiting_queue.read().iter().copied());
        ids.len()
    }

    /// Returns `true` if any currently running queue still contains an unfinished download.
    pub fn has_unfinished_work_in_running_queues(&self) -> bool {
        let running = self.queue_scheduler.running_queues();
        if running.is_empty() {
            return false;
        }
        let jobs = self.jobs.read();
        let waiting = self.waiting_queue.read();
        for queue_id in running {
            let Some(queue) = self.queue_manager.get_queue(queue_id) else {
                continue;
            };
            for &item_id in &queue.queue_items {
                if waiting.contains(&item_id) {
                    return true;
                }
                if let Some(job) = jobs.get(&item_id) {
                    let status = job.status();
                    let finished = status == DownloadJobStatus::Finished
                        || job.download_item().status() == DownloadStatus::Completed;
                    if !finished {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Returns `true` if download `id` is currently queued in the concurrency waiting queue.
    pub fn is_waiting(&self, id: DownloadId) -> bool {
        self.waiting_queue.read().contains(&id)
    }

    /// Returns a FIFO snapshot of download IDs currently waiting for a concurrency slot.
    pub fn waiting_ids(&self) -> Vec<DownloadId> {
        self.waiting_queue.read().iter().copied().collect()
    }

    fn remove_from_waiting(&self, id: DownloadId) -> bool {
        let mut waiting = self.waiting_queue.write();
        let before = waiting.len();
        waiting.retain(|&wid| wid != id);
        waiting.len() != before
    }

    async fn promote_waiting(&self) {
        let _guard = self.start_lock.lock().await;
        loop {
            let limit = self.settings.read().max_concurrent_downloads as usize;
            if limit > 0 && self.get_active_count() >= limit {
                break;
            }
            let next_id = self.waiting_queue.write().pop_front();
            let Some(id) = next_id else {
                break;
            };
            let job = match self.get_or_create_job(id).await {
                Ok(job) => job,
                Err(e) => {
                    tracing::warn!(
                        download_id = id,
                        "Skipping waiting download during promotion: {e}"
                    );
                    continue;
                }
            };
            if job.status().is_active() || job.status() == DownloadJobStatus::Finished {
                continue;
            }
            if let Err(e) = job.resume().await {
                tracing::warn!(download_id = id, "Failed to promote waiting download: {e}");
            }
        }
    }

    pub fn active_job_snapshots(&self) -> Vec<JobProgressSnapshot> {
        self.jobs
            .read()
            .values()
            .map(|j| j.progress_snapshot())
            .collect()
    }

    /// Wait until download `id` reaches `Completed`, `Paused`, `Error`, or `Removed`.
    pub async fn wait_for_download(&self, id: DownloadId) -> EngineResult<DownloadManagerEvent> {
        let mut rx = self.subscribe_events();

        // Check current state AFTER subscribing to avoid missing terminal transitions
        // that occurred before `subscribe_events()` was called.
        let existing_job_status = self.get_job_status(id);
        let item_opt = self.download_storage.get_by_id(id).await?;
        let context = self.contexts.read().get(&id).cloned().unwrap_or_default();
        match (item_opt, existing_job_status) {
            (None, _) => return Err(EngineError::NotFound(id)),
            (Some(item), Some(DownloadJobStatus::Finished)) | (Some(item), None)
                if item.status() == DownloadStatus::Completed =>
            {
                return Ok(DownloadManagerEvent::JobCompleted { item, context });
            }
            (
                Some(item),
                Some(DownloadJobStatus::Canceled {
                    reason,
                    is_normal: false,
                }),
            ) if !self.is_waiting(id) => {
                return Ok(DownloadManagerEvent::JobError {
                    item,
                    context,
                    reason,
                });
            }
            (
                Some(item),
                Some(DownloadJobStatus::Canceled {
                    is_normal: true, ..
                }),
            ) if !self.is_waiting(id) => {
                return Ok(DownloadManagerEvent::JobPaused { item, context });
            }
            _ => {}
        }

        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let matches = match &ev {
                        DownloadManagerEvent::JobCompleted { item, .. }
                        | DownloadManagerEvent::JobPaused { item, .. }
                        | DownloadManagerEvent::JobError { item, .. }
                        | DownloadManagerEvent::JobRemoved { item, .. } => item.id() == id,
                        _ => false,
                    };
                    if matches {
                        return Ok(ev);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => {
                    return Err(EngineError::Other("event channel closed".into()));
                }
            }
        }
    }

    /// Releases scheduler sleep-inhibition guards and flushes all loaded download
    /// metadata to disk before putting the OS to sleep or hibernation.
    pub async fn prepare_for_sleep(&self) -> EngineResult<()> {
        self.queue_scheduler.release_keep_awake().await;
        let jobs: Vec<Arc<dyn DownloadJob>> = self.jobs.read().values().cloned().collect();
        tracing::info!(
            jobs = jobs.len(),
            "Flushing download state and releasing sleep locks before power transition"
        );
        for job in jobs {
            if let Err(e) = job.save_state().await {
                tracing::warn!(
                    download_id = job.id(),
                    "Failed to save download state before sleep/hibernate: {e}"
                );
            }
        }
        Ok(())
    }

    /// Gracefully stop scheduler tasks, then pause and persist all active jobs.
    pub async fn shutdown(&self) -> EngineResult<()> {
        self.queue_scheduler.shutdown().await;
        self.waiting_queue.write().clear();
        let jobs: Vec<Arc<dyn DownloadJob>> = self.jobs.read().values().cloned().collect();
        tracing::info!(jobs = jobs.len(), "Shutting down download manager");
        for job in jobs {
            if let Err(e) = job.pause().await {
                tracing::warn!(
                    download_id = job.id(),
                    "Failed to pause download during shutdown: {e}"
                );
            }
            if let Err(e) = job.save_state().await {
                tracing::warn!(
                    download_id = job.id(),
                    "Failed to save download state during shutdown: {e}"
                );
            }
        }
        Ok(())
    }

    async fn get_or_create_job(&self, id: DownloadId) -> EngineResult<Arc<dyn DownloadJob>> {
        if let Some(existing) = self.jobs.read().get(&id).cloned() {
            return Ok(existing);
        }
        let item = self
            .download_storage
            .get_by_id(id)
            .await?
            .ok_or(EngineError::NotFound(id))?;
        let job = self.registry.create_job(item, self.job_context());
        job.boot().await?;
        self.jobs.write().insert(id, Arc::clone(&job));
        Ok(job)
    }
}

impl Drop for DownloadManager {
    fn drop(&mut self) {
        self.queue_scheduler.abort_sync();
        if let Some(h) = self.event_pump_handle.write().take() {
            h.abort();
        }
    }
}

fn normalized_path_key(path: &Path) -> String {
    if cfg!(windows) {
        path.to_string_lossy().replace('/', "\\").to_lowercase()
    } else {
        path.to_string_lossy().into_owned()
    }
}

fn normalized_disk_name(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

fn decrement_folder_name(
    folder_names: &mut HashMap<PathBuf, HashMap<String, usize>>,
    folder: &Path,
    lower_name: &str,
) {
    if let Some(names) = folder_names.get_mut(folder) {
        if let Some(count) = names.get_mut(lower_name) {
            if *count <= 1 {
                names.remove(lower_name);
            } else {
                *count -= 1;
            }
        }
    }
}

fn pick_unique_name_indexed(
    target_path: &Path,
    folder_names: &HashMap<PathBuf, HashMap<String, usize>>,
    disk_entries: &HashMap<PathBuf, HashSet<String>>,
) -> String {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());

    let folder_map = folder_names.get(parent);
    let disk_set = disk_entries.get(parent);

    let collides = |candidate_name: &str| {
        if disk_set.is_some_and(|s| s.contains(&normalized_disk_name(candidate_name))) {
            return true;
        }
        folder_map.is_some_and(|m| m.contains_key(&candidate_name.to_ascii_lowercase()))
    };

    let base_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download");
    if !collides(base_name) {
        return base_name.to_string();
    }

    let mut counter = 1u64;
    loop {
        let candidate = match ext {
            Some(e) => format!("{stem}_{counter}.{e}"),
            None => format!("{stem}_{counter}"),
        };
        if !collides(&candidate) {
            return candidate;
        }
        counter += 1;
        if counter > 10_000 {
            return numbered_path(target_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("download")
                .to_string();
        }
    }
}

fn pick_unique_name(
    target_path: &Path,
    all_downloads: &[DownloadItem],
    removed_ids: &std::collections::HashSet<DownloadId>,
) -> String {
    let parent = target_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = target_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = target_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());

    let collides = |candidate_name: &str| {
        let candidate_path = parent.join(candidate_name);
        if candidate_path.exists() {
            return true;
        }
        all_downloads.iter().any(|it| {
            !removed_ids.contains(&it.id())
                && it.name().eq_ignore_ascii_case(candidate_name)
                && Path::new(it.folder()) == parent
        })
    };

    let base_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download");
    if !collides(base_name) {
        return base_name.to_string();
    }

    // Fallback to numbered_path when disk already has file; also ensure DB doesn't collide.
    let mut counter = 1u64;
    loop {
        let candidate = match ext {
            Some(e) => format!("{stem}_{counter}.{e}"),
            None => format!("{stem}_{counter}"),
        };
        if !collides(&candidate) {
            return candidate;
        }
        counter += 1;
        if counter > 10_000 {
            return numbered_path(target_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("download")
                .to_string();
        }
    }
}

fn should_remove_output_file(
    persisted_status: DownloadStatus,
    mem_completed: bool,
    also_remove_file: bool,
) -> bool {
    if mem_completed || persisted_status == DownloadStatus::Completed {
        also_remove_file
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::{HttpDownloadCredentials, HttpDownloadItem};
    use std::collections::HashSet;

    fn http_item(id: DownloadId, folder: &Path, name: &str) -> DownloadItem {
        let mut item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new("https://example.test/file.bin"),
            0,
            folder.to_string_lossy().into_owned(),
            name,
        ));
        item.set_id(id);
        item
    }

    #[test]
    fn pick_unique_name_returns_base_when_no_collision() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("unique.bin");
        let name = pick_unique_name(&target, &[], &HashSet::new());
        assert_eq!(name, "unique.bin");
    }

    #[test]
    fn pick_unique_name_numbers_past_existing_files_with_and_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("movie.mkv");
        std::fs::write(&target, b"a").unwrap();
        assert_eq!(
            pick_unique_name(&target, &[], &HashSet::new()),
            "movie_1.mkv"
        );
        std::fs::write(dir.path().join("movie_1.mkv"), b"b").unwrap();
        assert_eq!(
            pick_unique_name(&target, &[], &HashSet::new()),
            "movie_2.mkv"
        );

        let no_ext = dir.path().join("README");
        std::fs::write(&no_ext, b"a").unwrap();
        assert_eq!(pick_unique_name(&no_ext, &[], &HashSet::new()), "README_1");
    }

    #[test]
    fn pick_unique_name_avoids_case_insensitive_db_collision_in_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let other_dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Report.PDF");
        let same_folder = http_item(1, dir.path(), "report.pdf");
        let other_folder = http_item(2, other_dir.path(), "Report.PDF");

        // Different folder does not collide.
        assert_eq!(
            pick_unique_name(
                &target,
                std::slice::from_ref(&other_folder),
                &HashSet::new()
            ),
            "Report.PDF"
        );
        // Same folder + case-insensitive name collides -> numbered.
        assert_eq!(
            pick_unique_name(&target, std::slice::from_ref(&same_folder), &HashSet::new()),
            "Report_1.PDF"
        );
        // A removed ID is ignored when checking DB collisions.
        let removed = HashSet::from([same_folder.id()]);
        assert_eq!(
            pick_unique_name(&target, &[same_folder], &removed),
            "Report.PDF"
        );
    }

    #[test]
    fn numbered_path_fallback_yields_next_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("overflow.bin");
        std::fs::write(&target, b"existing").unwrap();
        let numbered = numbered_path(&target);
        assert_eq!(
            numbered.file_name().unwrap().to_str().unwrap(),
            "overflow_1.bin"
        );
    }

    struct StubJob {
        item: DownloadItem,
        status: DownloadJobStatus,
        pause_barrier: Option<Arc<tokio::sync::Barrier>>,
        removed_with_file: Arc<std::sync::Mutex<Option<bool>>>,
    }

    #[async_trait::async_trait]
    impl DownloadJob for StubJob {
        fn id(&self) -> DownloadId {
            self.item.id()
        }
        fn download_item(&self) -> DownloadItem {
            self.item.clone()
        }
        fn status(&self) -> DownloadJobStatus {
            self.status.clone()
        }
        fn downloaded_bytes(&self) -> i64 {
            0
        }
        fn progress_snapshot(&self) -> JobProgressSnapshot {
            JobProgressSnapshot {
                item: self.item.clone(),
                status: self.status.clone(),
                downloaded_bytes: 0,
                support_resume: None,
                parts: Vec::new(),
                is_hls: false,
                duration: None,
                total_segments: 0,
                completed_segments: 0,
            }
        }
        fn output_file(&self) -> PathBuf {
            self.item.file_path()
        }
        async fn boot(&self) -> EngineResult<()> {
            Ok(())
        }
        async fn resume(&self) -> EngineResult<()> {
            Ok(())
        }
        async fn pause(&self) -> EngineResult<()> {
            if let Some(ref barrier) = self.pause_barrier {
                barrier.wait().await;
            }
            Ok(())
        }
        async fn reset(&self) -> EngineResult<()> {
            Ok(())
        }
        async fn on_removed(&self, remove_output_file: bool) {
            *self.removed_with_file.lock().unwrap() = Some(remove_output_file);
        }
        fn reload_settings(&self) {}
        async fn update_item(
            &self,
            _updater: Box<dyn for<'a> FnOnce(&'a mut DownloadItem) + Send>,
            _extra_config: Option<DownloadJobExtraConfig>,
        ) -> EngineResult<DownloadItem> {
            Ok(self.item.clone())
        }
        async fn apply_extra_config(
            &self,
            _extra_config: DownloadJobExtraConfig,
        ) -> EngineResult<()> {
            Ok(())
        }
        fn current_parts(&self) -> abdm_core::Parts {
            abdm_core::Parts::Ranged { list: Vec::new() }
        }
        async fn save_state(&self) -> EngineResult<()> {
            Ok(())
        }
    }

    #[test]
    fn should_remove_output_file_respects_mem_completed_over_stale_persisted_status() {
        assert!(!should_remove_output_file(
            DownloadStatus::Downloading,
            true,
            false
        ));
        assert!(should_remove_output_file(
            DownloadStatus::Downloading,
            true,
            true
        ));
        assert!(should_remove_output_file(
            DownloadStatus::Downloading,
            false,
            false
        ));
        assert!(!should_remove_output_file(
            DownloadStatus::Completed,
            false,
            false
        ));
    }

    #[tokio::test]
    async fn remove_inner_preserves_file_when_job_is_finished_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(dir.path().join("store")),
            ..Default::default()
        })
        .unwrap();

        let mut item = http_item(1, dir.path(), "done.bin");
        item.set_status(DownloadStatus::Downloading); // stale persisted status
        manager.download_storage.add(&item).await.unwrap();

        let removed_with_file = Arc::new(std::sync::Mutex::new(None));
        let stub = Arc::new(StubJob {
            item: item.clone(),
            status: DownloadJobStatus::Finished,
            pause_barrier: None,
            removed_with_file: Arc::clone(&removed_with_file),
        });
        manager.jobs.write().insert(1, stub);

        manager.remove(1, false).await.unwrap();
        assert_eq!(*removed_with_file.lock().unwrap(), Some(false));
    }

    #[tokio::test]
    async fn pause_all_runs_jobs_concurrently() {
        let dir = tempfile::tempdir().unwrap();
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(dir.path().join("store")),
            ..Default::default()
        })
        .unwrap();

        // A barrier of 2 will deadlock/timeout if pause_all runs sequentially.
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        for id in [1, 2] {
            let item = http_item(id, dir.path(), &format!("f{id}.bin"));
            let stub = Arc::new(StubJob {
                item,
                status: DownloadJobStatus::Downloading,
                pause_barrier: Some(Arc::clone(&barrier)),
                removed_with_file: Arc::new(std::sync::Mutex::new(None)),
            });
            manager.jobs.write().insert(id, stub);
        }

        let res = tokio::time::timeout(Duration::from_secs(2), manager.pause_all()).await;
        assert!(res.is_ok(), "pause_all must pause active jobs concurrently");
        assert!(res.unwrap().is_ok());
    }

    #[tokio::test]
    async fn list_downloads_lazily_populates_index_without_boot() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SpyStorage {
            inner: FileDownloadListStorage,
            get_all_calls: Arc<AtomicUsize>,
        }

        #[async_trait::async_trait]
        impl DownloadListStorage for SpyStorage {
            async fn get_all(&self) -> abdm_core::Result<Vec<DownloadItem>> {
                self.get_all_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.get_all().await
            }
            async fn get_by_id(&self, id: DownloadId) -> abdm_core::Result<Option<DownloadItem>> {
                self.inner.get_by_id(id).await
            }
            async fn add(&self, item: &DownloadItem) -> abdm_core::Result<()> {
                self.inner.add(item).await
            }
            async fn update(&self, item: &DownloadItem) -> abdm_core::Result<()> {
                self.inner.update(item).await
            }
            async fn remove_by_id(&self, id: DownloadId) -> abdm_core::Result<()> {
                self.inner.remove_by_id(id).await
            }
            async fn get_last_id(&self) -> abdm_core::Result<DownloadId> {
                self.inner.get_last_id().await
            }
            async fn next_id(&self) -> abdm_core::Result<DownloadId> {
                self.inner.next_id().await
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(dir.path().join("store"));
        paths.ensure_dirs().unwrap();
        let saver = TransactionalFileSaver::new();
        let inner = FileDownloadListStorage::new(paths.downloads_dir(), saver.clone());
        let mut seeded = http_item(10, dir.path(), "seeded.bin");
        seeded.set_status(DownloadStatus::Completed);
        inner.add(&seeded).await.unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let storage: Arc<dyn DownloadListStorage> = Arc::new(SpyStorage {
            inner,
            get_all_calls: Arc::clone(&calls),
        });
        let part_storage = Arc::new(FilePartListStorage::new(paths.parts_dir(), saver.clone()));
        let queue_storage = Arc::new(FileQueueStorage::new(paths.queues_dir(), saver));
        let data_dir = paths.base_dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let mgr = DownloadManager::new(
            storage,
            part_storage,
            queue_storage,
            DownloadSettings::default(),
            client,
            data_dir,
            Duration::from_millis(50),
        );

        // Without calling boot(), first list_downloads populates index lazily.
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let first = mgr.list_downloads().await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id(), 10);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Subsequent list_downloads and add_download duplicate checks reuse cached index.
        let second = mgr.list_downloads().await.unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let added_id = mgr
            .add_download(NewDownloadItemProps::new(http_item(
                0,
                dir.path(),
                "new.bin",
            )))
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let third = mgr.list_downloads().await.unwrap();
        assert_eq!(third.len(), 2);
        assert!(third.iter().any(|it| it.id() == added_id));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn prepare_for_sleep_and_active_helpers_work_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(dir.path().join("store")),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(50),
        })
        .unwrap();
        mgr.boot().await.unwrap();

        assert_eq!(mgr.active_or_waiting_count(), 0);
        assert!(!mgr.has_unfinished_work_in_running_queues());

        let id = mgr
            .add_download(NewDownloadItemProps::new(http_item(
                0,
                dir.path(),
                "sleep.bin",
            )))
            .await
            .unwrap();
        mgr.waiting_queue.write().push_back(id);
        assert_eq!(mgr.active_or_waiting_count(), 1);
        mgr.waiting_queue.write().clear();
        assert_eq!(mgr.active_or_waiting_count(), 0);

        mgr.prepare_for_sleep().await.unwrap();
        mgr.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn update_file_checksum_and_credentials_persist_through_change_config() {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(dir.path().join("store"));
        paths.ensure_dirs().unwrap();
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(50),
        })
        .unwrap();
        manager.boot().await.unwrap();

        let id = manager
            .add_download(NewDownloadItemProps::new(http_item(
                0,
                dir.path(),
                "iso.bin",
            )))
            .await
            .unwrap();

        let expected =
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string();
        let updated = manager
            .update_file_checksum(id, Some(expected.clone()))
            .await
            .unwrap();
        assert_eq!(updated.file_checksum(), Some(expected.as_str()));

        let reloaded = manager.get_download(id).await.unwrap().unwrap();
        assert_eq!(reloaded.file_checksum(), Some(expected.as_str()));

        let new_creds = DownloadCredentials::Http(HttpDownloadCredentials {
            link: "https://example.com/updated.bin".into(),
            headers: None,
            username: None,
            password: None,
            download_page: None,
            user_agent: None,
        });
        let updated2 = manager
            .update_credentials_and_checksum(id, new_creds, None)
            .await
            .unwrap();
        assert_eq!(updated2.link(), "https://example.com/updated.bin");
        assert_eq!(updated2.file_checksum(), None);

        let reloaded2 = manager.get_download(id).await.unwrap().unwrap();
        assert_eq!(reloaded2.file_checksum(), None);
        manager.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn add_download_applies_per_host_rules_without_overwriting_explicit_fields() {
        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(dir.path().join("store"));
        paths.ensure_dirs().unwrap();
        let saver = TransactionalFileSaver::new();
        let host_store = FilePerHostSettingsStorage::new(paths.per_host_settings_file(), saver);
        host_store
            .set_all(&[
                PerHostSettingsItem {
                    host: "*.mirror.example.com".to_string(),
                    username: Some("wild_user".to_string()),
                    password: Some("wild_pass".to_string()),
                    user_agent: Some("WildUA/1.0".to_string()),
                    thread_count: Some(2),
                    speed_limit: Some(500 * 1024),
                },
                PerHostSettingsItem {
                    host: "cdn.mirror.example.com".to_string(),
                    username: Some("exact_user".to_string()),
                    password: Some("exact_pass".to_string()),
                    user_agent: Some("ExactUA/2.0".to_string()),
                    thread_count: Some(3),
                    speed_limit: Some(800 * 1024),
                },
            ])
            .await
            .unwrap();

        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(50),
        })
        .unwrap();
        mgr.boot().await.unwrap();

        // 1. Exact rule wins over wildcard rule for unset fields.
        let mut exact_req = HttpDownloadItem::from_credentials(
            abdm_core::HttpDownloadCredentials::new("https://cdn.mirror.example.com/a.bin"),
            0,
            dir.path().to_string_lossy(),
            "a.bin",
        );
        exact_req.preferred_connection_count = None;
        exact_req.speed_limit = 0;
        let id1 = mgr
            .add_download(NewDownloadItemProps::new(DownloadItem::Http(exact_req)))
            .await
            .unwrap();
        let saved1 = mgr.get_download(id1).await.unwrap().unwrap();
        assert_eq!(saved1.username(), Some("exact_user"));
        assert_eq!(saved1.password(), Some("exact_pass"));
        assert_eq!(saved1.user_agent(), Some("ExactUA/2.0"));
        assert_eq!(saved1.preferred_connection_count(), Some(3));
        assert_eq!(saved1.speed_limit(), 800 * 1024);

        // 2. Subdomain falls back to wildcard rule; explicit threads & speed override rule.
        let mut wild_req = HttpDownloadItem::from_credentials(
            abdm_core::HttpDownloadCredentials::new("https://files.mirror.example.com/b.bin"),
            0,
            dir.path().to_string_lossy(),
            "b.bin",
        );
        wild_req.preferred_connection_count = Some(6);
        wild_req.speed_limit = 2_000_000;
        let id2 = mgr
            .add_download(NewDownloadItemProps::new(DownloadItem::Http(wild_req)))
            .await
            .unwrap();
        let saved2 = mgr.get_download(id2).await.unwrap().unwrap();
        assert_eq!(saved2.username(), Some("wild_user"));
        assert_eq!(saved2.password(), Some("wild_pass"));
        assert_eq!(saved2.user_agent(), Some("WildUA/1.0"));
        assert_eq!(saved2.preferred_connection_count(), Some(6));
        assert_eq!(saved2.speed_limit(), 2_000_000);

        // 3. Live in-memory reload takes effect immediately without restart.
        mgr.set_per_host_settings(vec![PerHostSettingsItem {
            host: "live.example.org".to_string(),
            username: None,
            password: None,
            user_agent: Some("LiveUA/3.0".to_string()),
            thread_count: Some(5),
            speed_limit: None,
        }]);
        let live_req = HttpDownloadItem::from_credentials(
            abdm_core::HttpDownloadCredentials::new("https://live.example.org/c.bin"),
            0,
            dir.path().to_string_lossy(),
            "c.bin",
        );
        let id3 = mgr
            .add_download(NewDownloadItemProps::new(DownloadItem::Http(live_req)))
            .await
            .unwrap();
        let saved3 = mgr.get_download(id3).await.unwrap().unwrap();
        assert_eq!(saved3.user_agent(), Some("LiveUA/3.0"));
        assert_eq!(saved3.preferred_connection_count(), Some(5));

        mgr.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn probe_url_applies_per_host_auth_and_ua_and_respects_explicit_headers() {
        use axum::{http::HeaderMap, http::StatusCode, routing::head, Router};
        use base64::Engine as _;

        let expected_basic = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("alice:s3cr3t")
        );
        let expected_basic_clone = expected_basic.clone();
        let app = Router::new().route(
            "/protected.bin",
            head(move |headers: HeaderMap| {
                let expected = expected_basic_clone.clone();
                async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let ua = headers
                        .get("user-agent")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == expected && ua == "RuleProbeUA/1.0" {
                        (
                            StatusCode::OK,
                            [("content-length", "4096"), ("accept-ranges", "bytes")],
                        )
                    } else if auth == "Bearer explicit-token" && ua == "ExplicitUA/9.0" {
                        (
                            StatusCode::OK,
                            [("content-length", "8192"), ("accept-ranges", "bytes")],
                        )
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            [("content-length", "0"), ("accept-ranges", "none")],
                        )
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(dir.path().join("store"));
        paths.ensure_dirs().unwrap();
        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(50),
        })
        .unwrap();
        mgr.boot().await.unwrap();
        mgr.set_per_host_settings(vec![PerHostSettingsItem {
            host: "127.0.0.1".to_string(),
            username: Some("alice".to_string()),
            password: Some("s3cr3t".to_string()),
            user_agent: Some("RuleProbeUA/1.0".to_string()),
            thread_count: Some(2),
            speed_limit: None,
        }]);

        let url = format!("http://{addr}/protected.bin");

        // 1. Unset creds -> rule supplies Basic auth & UA, probe succeeds with 4096 bytes.
        let info = mgr.probe_url(&RequestCredentials::new(&url)).await.unwrap();
        assert_eq!(info.content_length, Some(4096));

        // 2. Explicit Authorization and User-Agent headers -> preserved over rule, returns 8192.
        let mut explicit_headers = HashMap::new();
        explicit_headers.insert(
            "Authorization".to_string(),
            "Bearer explicit-token".to_string(),
        );
        explicit_headers.insert("User-Agent".to_string(), "ExplicitUA/9.0".to_string());
        let explicit_creds = RequestCredentials {
            link: url,
            headers: Some(explicit_headers),
            username: None,
            password: None,
            download_page: None,
            user_agent: None,
            if_range: None,
        };
        let info2 = mgr.probe_url(&explicit_creds).await.unwrap();
        assert_eq!(info2.content_length, Some(8192));

        mgr.shutdown().await.unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn add_downloads_batch_handles_intra_batch_duplicates_and_error_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let dl_dir = tmp.path().join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();
        std::fs::write(dl_dir.join("on_disk.bin"), b"existing").unwrap();

        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(tmp.path().join("data")),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(10),
        })
        .unwrap();
        mgr.boot().await.unwrap();

        let make_props = |url: &str, name: &str, strategy: OnDuplicateStrategy| {
            let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
                HttpDownloadCredentials::new(url),
                0,
                dl_dir.to_string_lossy().into_owned(),
                name,
            ));
            NewDownloadItemProps {
                download_item: item,
                on_duplicate_strategy: strategy,
                extra_config: None,
                context: DownloadItemContext::default(),
            }
        };

        let results = mgr
            .add_downloads_batch(vec![
                // 0: first dup.bin
                make_props(
                    "https://example.test/a",
                    "dup.bin",
                    OnDuplicateStrategy::AddNumber,
                ),
                // 1: intra-batch collision with AddNumber -> dup_1.bin
                make_props(
                    "https://example.test/b",
                    "dup.bin",
                    OnDuplicateStrategy::AddNumber,
                ),
                // 2: intra-batch collision with Abort -> Err(DuplicateAbort)
                make_props(
                    "https://example.test/c",
                    "dup.bin",
                    OnDuplicateStrategy::Abort,
                ),
                // 3: invalid URL -> Err, must not abort other entries
                make_props("not-a-url", "bad.bin", OnDuplicateStrategy::AddNumber),
                // 4: intra-batch collision with Override -> supersedes #0 ("dup.bin")
                make_props(
                    "https://example.test/override",
                    "dup.bin",
                    OnDuplicateStrategy::Override,
                ),
                // 5: collision with on-disk file under AddNumber -> on_disk_1.bin
                make_props(
                    "https://example.test/disk",
                    "on_disk.bin",
                    OnDuplicateStrategy::AddNumber,
                ),
            ])
            .await;

        assert_eq!(results.len(), 6);
        assert!(results[0].is_ok());
        let id1 = results[1].as_ref().copied().unwrap();
        assert!(matches!(results[2], Err(EngineError::DuplicateAbort(_))));
        assert!(results[3].is_err());
        let id4 = results[4].as_ref().copied().unwrap();
        let id5 = results[5].as_ref().copied().unwrap();

        let all = mgr.list_downloads().await.unwrap();
        // #0 was superseded by #4, #2 aborted, #3 invalid => 3 persisted downloads (#1, #4, #5)
        assert_eq!(all.len(), 3);
        let item1 = all.iter().find(|it| it.id() == id1).unwrap();
        assert_eq!(item1.name(), "dup_1.bin");
        let item4 = all.iter().find(|it| it.id() == id4).unwrap();
        assert_eq!(item4.name(), "dup.bin");
        assert_eq!(item4.link(), "https://example.test/override");
        let item5 = all.iter().find(|it| it.id() == id5).unwrap();
        assert_eq!(item5.name(), "on_disk_1.bin");

        mgr.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn add_downloads_batch_skips_part_storage_reads_via_boot_new() {
        use abdm_core::{HlsDownloadCredentials, HlsDownloadItem, Parts};
        use async_trait::async_trait;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SpyPartStorage {
            inner: FilePartListStorage,
            get_parts_calls: AtomicUsize,
        }

        #[async_trait]
        impl PartListStorage for SpyPartStorage {
            async fn get_parts(&self, id: DownloadId) -> abdm_core::Result<Option<Parts>> {
                self.get_parts_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.get_parts(id).await
            }
            async fn set_parts(&self, id: DownloadId, parts: &Parts) -> abdm_core::Result<()> {
                self.inner.set_parts(id, parts).await
            }
            async fn remove_parts(&self, id: DownloadId) -> abdm_core::Result<()> {
                self.inner.remove_parts(id).await
            }
            async fn clear(&self) -> abdm_core::Result<()> {
                self.inner.clear().await
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(tmp.path().join("data"));
        paths.ensure_dirs().unwrap();
        let saver = TransactionalFileSaver::new();
        let dl_store: Arc<dyn DownloadListStorage> = Arc::new(FileDownloadListStorage::new(
            paths.downloads_dir(),
            saver.clone(),
        ));
        let spy_parts = Arc::new(SpyPartStorage {
            inner: FilePartListStorage::new(paths.parts_dir(), saver.clone()),
            get_parts_calls: AtomicUsize::new(0),
        });
        let queue_store: Arc<dyn QueueStorage> =
            Arc::new(FileQueueStorage::new(paths.queues_dir(), saver));
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let mgr = DownloadManager::new(
            dl_store,
            spy_parts.clone(),
            queue_store,
            DownloadSettings::default(),
            client,
            paths.base_dir.join("data"),
            Duration::from_millis(10),
        );
        mgr.boot().await.unwrap();

        let dl_dir = tmp.path().join("out");
        let props = vec![
            NewDownloadItemProps::new(DownloadItem::Http(HttpDownloadItem::from_credentials(
                HttpDownloadCredentials::new("https://example.test/one.bin"),
                0,
                dl_dir.to_string_lossy().into_owned(),
                "one.bin",
            ))),
            NewDownloadItemProps::new(DownloadItem::Hls(HlsDownloadItem::from_credentials(
                HlsDownloadCredentials::new("https://example.test/live.m3u8"),
                0,
                dl_dir.to_string_lossy().into_owned(),
                "live.ts",
            ))),
        ];
        let results = mgr.add_downloads_batch(props).await;
        assert!(results.iter().all(Result::is_ok));
        assert_eq!(
            spy_parts.get_parts_calls.load(Ordering::SeqCst),
            0,
            "brand-new batch jobs must use boot_new() and never call get_parts"
        );
        mgr.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn add_downloads_batch_100_queued_against_500_existing_is_fast_and_consistent() {
        let tmp = tempfile::tempdir().unwrap();
        let dl_dir = tmp.path().join("out");
        let paths = StoragePaths::new(tmp.path().join("data"));
        paths.ensure_dirs().unwrap();

        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(10),
        })
        .unwrap();
        mgr.boot().await.unwrap();

        // Seed 500 existing downloads via add_downloads_batch.
        let seed_props: Vec<NewDownloadItemProps> = (0..500)
            .map(|i| {
                NewDownloadItemProps::new(DownloadItem::Http(HttpDownloadItem::from_credentials(
                    HttpDownloadCredentials::new(format!("https://example.test/seed_{i}.bin")),
                    0,
                    dl_dir.to_string_lossy().into_owned(),
                    format!("seed_{i}.bin"),
                )))
            })
            .collect();
        let seed_res = mgr.add_downloads_batch(seed_props).await;
        assert_eq!(seed_res.iter().filter(|r| r.is_ok()).count(), 500);

        let batch_props: Vec<NewDownloadItemProps> = (0..100)
            .map(|i| NewDownloadItemProps {
                download_item: DownloadItem::Http(HttpDownloadItem::from_credentials(
                    HttpDownloadCredentials::new(format!("https://example.test/batch_{i}.bin")),
                    0,
                    dl_dir.to_string_lossy().into_owned(),
                    format!("batch_{i}.bin"),
                )),
                on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
                extra_config: None,
                context: DownloadItemContext {
                    added_by: Some("test_batch".to_string()),
                    queue_id: Some(abdm_core::DEFAULT_QUEUE_ID),
                    ..Default::default()
                },
            })
            .collect();

        let results = mgr.add_downloads_batch(batch_props).await;
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 100);
        assert_eq!(mgr.list_downloads().await.unwrap().len(), 600);
        let q = mgr
            .queue_manager()
            .get_queue(abdm_core::DEFAULT_QUEUE_ID)
            .unwrap();
        assert_eq!(q.queue_items.len(), 100);
        mgr.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn resume_all_respects_max_concurrent_downloads_and_skips_completed() {
        use axum::{body::Body, http::StatusCode, routing::get, Router};
        use tokio::sync::Notify;

        let release = Arc::new(Notify::new());
        let release_clone = Arc::clone(&release);
        let app = Router::new()
            .route(
                "/fast",
                get(|| async {
                    (
                        StatusCode::OK,
                        [("content-length", "4"), ("accept-ranges", "none")],
                        "done",
                    )
                }),
            )
            .route(
                "/slow/{name}",
                get(move || {
                    let release = Arc::clone(&release_clone);
                    async move {
                        let stream = futures_util::stream::unfold(
                            (0u8, release),
                            |(step, rel)| async move {
                                match step {
                                    0 => Some((
                                        Ok::<_, std::io::Error>(bytes::Bytes::from_static(
                                            b"hello",
                                        )),
                                        (1, rel),
                                    )),
                                    1 => {
                                        rel.notified().await;
                                        Some((
                                            Ok::<_, std::io::Error>(bytes::Bytes::from_static(
                                                b"world",
                                            )),
                                            (2, rel),
                                        ))
                                    }
                                    _ => None,
                                }
                            },
                        );
                        (
                            StatusCode::OK,
                            [("content-length", "10"), ("accept-ranges", "bytes")],
                            Body::from_stream(stream),
                        )
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let paths = StoragePaths::new(dir.path().join("store"));
        paths.ensure_dirs().unwrap();
        let out_dir = dir.path().join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        let settings = DownloadSettings {
            max_concurrent_downloads: 1,
            default_thread_count: 1,
            ..Default::default()
        };
        let mgr = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings,
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(50),
        })
        .unwrap();
        mgr.boot().await.unwrap();

        let completed_item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            abdm_core::HttpDownloadCredentials::new(format!("http://{addr}/fast")),
            4,
            out_dir.to_string_lossy(),
            "done.bin",
        ));
        let completed_id = mgr
            .add_download(NewDownloadItemProps::new(completed_item))
            .await
            .unwrap();
        let mut events = mgr.subscribe_events();
        mgr.start(completed_id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(ev) = events.recv().await {
                if matches!(
                    ev,
                    DownloadManagerEvent::JobCompleted { ref item, .. } if item.id() == completed_id
                ) {
                    break;
                }
            }
        })
        .await
        .unwrap();

        let make_slow = |name: &str| {
            DownloadItem::Http(HttpDownloadItem::from_credentials(
                abdm_core::HttpDownloadCredentials::new(format!("http://{addr}/slow/{name}")),
                10,
                out_dir.to_string_lossy(),
                name,
            ))
        };

        let id1 = mgr
            .add_download(NewDownloadItemProps::new(make_slow("one.bin")))
            .await
            .unwrap();
        let id2 = mgr
            .add_download(NewDownloadItemProps::new(make_slow("two.bin")))
            .await
            .unwrap();
        let id3 = mgr
            .add_download(NewDownloadItemProps::new(make_slow("three.bin")))
            .await
            .unwrap();

        mgr.resume_all().await.unwrap();

        assert_eq!(mgr.get_active_count(), 1);
        assert!(mgr.get_job_status(id1).is_some_and(|s| s.is_active()));
        assert!(mgr.is_waiting(id2));
        assert!(mgr.is_waiting(id3));
        assert!(!mgr.is_waiting(completed_id));
        assert_eq!(
            mgr.get_download(completed_id)
                .await
                .unwrap()
                .unwrap()
                .status(),
            DownloadStatus::Completed
        );

        // Pause all clears both active and waiting items.
        mgr.pause_all().await.unwrap();
        assert_eq!(mgr.get_active_count(), 0);
        assert!(!mgr.is_waiting(id2));
        assert!(!mgr.is_waiting(id3));

        release.notify_waiters();
        mgr.shutdown().await.unwrap();
        server.abort();
    }
}
