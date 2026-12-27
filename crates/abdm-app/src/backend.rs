use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

use abdm_bridge::backend::{IntegrationBackend, RequestDeduplicator};
use abdm_bridge::error::{BridgeError, Result as BridgeResult};
use abdm_bridge::models::{
    AddDownloadsFromIntegration, ApiQueueModel, DownloadCredentialsFromIntegration, NewDownloadTask,
};
use abdm_core::{
    auto_categorize, expand_path_vars, extract_file_name_from_url, sanitize_windows_filename,
    validate_http_url, Category, CategoryStorage, DownloadCredentials, DownloadId, DownloadItem,
    DownloadItemContext, HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, QueueEvent,
};
use abdm_engine::DownloadManager;
use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};

fn sanitize_download_page(page: Option<&str>) -> Option<String> {
    let trimmed = page?.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    validate_http_url(trimmed).ok()?;
    Some(trimmed.to_string())
}

/// Pre-filled download entry sent from the browser extension or CLI `--add` flag.
#[derive(Debug, Clone)]
pub struct AddDownloadPrefill {
    pub url: String,
    pub suggested_name: Option<String>,
    pub download_page: Option<String>,
    pub headers: HashMap<String, String>,
    pub is_hls: bool,
    pub folder: Option<String>,
    pub queue_id: Option<i64>,
    pub category_id: Option<i64>,
}

impl AddDownloadPrefill {
    pub fn from_bridge_cred(cred: &DownloadCredentialsFromIntegration) -> Self {
        let headers = cred
            .headers()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        Self {
            url: cred.link().to_string(),
            suggested_name: cred.suggested_name().map(ToString::to_string),
            download_page: sanitize_download_page(cred.download_page()),
            headers,
            is_hls: matches!(cred, DownloadCredentialsFromIntegration::Hls(_)),
            folder: None,
            queue_id: None,
            category_id: None,
        }
    }

    pub fn from_url(url: impl Into<String>) -> Self {
        let url = url.into();
        let is_hls = url.to_ascii_lowercase().contains(".m3u8");
        Self {
            url,
            suggested_name: None,
            download_page: None,
            headers: HashMap::new(),
            is_hls,
            folder: None,
            queue_id: None,
            category_id: None,
        }
    }

    pub fn to_credentials(&self) -> DownloadCredentials {
        let headers = if self.headers.is_empty() {
            None
        } else {
            Some(self.headers.clone())
        };
        let user_agent = self
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            .map(|(_, v)| v.clone());
        let download_page = sanitize_download_page(self.download_page.as_deref());
        if self.is_hls {
            DownloadCredentials::Hls(HlsDownloadCredentials {
                link: self.url.clone(),
                headers,
                username: None,
                password: None,
                download_page,
                user_agent,
            })
        } else {
            DownloadCredentials::Http(HttpDownloadCredentials {
                link: self.url.clone(),
                headers,
                username: None,
                password: None,
                download_page,
                user_agent,
            })
        }
    }
}

/// Events delivered from the integration HTTP bridge, engine scheduler, or async UI tasks to the GUI thread.
#[derive(Debug, Clone)]
pub enum UiIncomingEvent {
    OpenAddDialog(Vec<AddDownloadPrefill>),
    FocusWindow,
    InfoToast {
        message: String,
        refresh_snapshot: bool,
    },
    SuccessToast {
        message: String,
        refresh_snapshot: bool,
    },
    ErrorToast {
        message: String,
        refresh_snapshot: bool,
    },
    SilentBrowserDownloadAdded {
        id: DownloadId,
    },
    QueueEvent(QueueEvent),
    DownloadCompleted {
        id: DownloadId,
        name: String,
        folder: String,
    },
    DownloadError {
        name: String,
        reason: String,
    },
    DownloadRemoved {
        id: DownloadId,
    },
    RefreshSnapshot,
}

type RepaintCallback = Box<dyn Fn() + Send + Sync>;

/// Shared queue of pending UI events drained each frame by `AbdmApp`.
#[derive(Clone, Default)]
pub struct UiEventQueue {
    inner: Arc<Mutex<VecDeque<UiIncomingEvent>>>,
    repaint_cb: Arc<Mutex<Option<RepaintCallback>>>,
}

impl UiEventQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_repaint_callback(&self, cb: impl Fn() + Send + Sync + 'static) {
        *self.repaint_cb.lock() = Some(Box::new(cb));
    }

    pub fn push(&self, ev: UiIncomingEvent) {
        self.inner.lock().push_back(ev);
        if let Some(cb) = self.repaint_cb.lock().as_ref() {
            cb();
        }
    }

    pub fn drain(&self) -> Vec<UiIncomingEvent> {
        self.inner.lock().drain(..).collect()
    }
}

/// Bridges `abdm-bridge`'s HTTP server & Native Messaging host directly to
/// `DownloadManager`, `QueueManager`, categories, and the GUI event queue.
pub struct AppIntegrationBackend {
    manager: Arc<DownloadManager>,
    categories: Arc<RwLock<Vec<Category>>>,
    default_folder: Arc<RwLock<String>>,
    ui_events: UiEventQueue,
    active_port: Arc<AtomicU16>,
    dedup: RequestDeduplicator,
    /// Map from `download_id` to `category_id` synced with the GUI.
    item_categories: Arc<RwLock<HashMap<DownloadId, i64>>>,
    /// Optional persistent category storage for saving `Category::items` updates.
    category_storage: Option<Arc<dyn CategoryStorage>>,
}

impl AppIntegrationBackend {
    pub fn new(
        manager: Arc<DownloadManager>,
        categories: Arc<RwLock<Vec<Category>>>,
        default_folder: Arc<RwLock<String>>,
        ui_events: UiEventQueue,
        active_port: Arc<AtomicU16>,
    ) -> Self {
        Self {
            manager,
            categories,
            default_folder,
            ui_events,
            active_port,
            dedup: RequestDeduplicator::default(),
            item_categories: Arc::new(RwLock::new(HashMap::new())),
            category_storage: None,
        }
    }

    pub fn with_item_categories(mut self, map: Arc<RwLock<HashMap<DownloadId, i64>>>) -> Self {
        self.item_categories = map;
        self
    }

    pub fn with_category_storage(mut self, storage: Arc<dyn CategoryStorage>) -> Self {
        self.category_storage = Some(storage);
        self
    }

    fn resolve_name_and_folder(
        &self,
        url: &str,
        suggested_name: Option<&str>,
        explicit_folder: Option<&str>,
        explicit_category: Option<i64>,
    ) -> (String, String, Option<i64>) {
        let raw_name = suggested_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| extract_file_name_from_url(url))
            .unwrap_or_else(|| "download.bin".to_string());
        let name = sanitize_windows_filename(&raw_name);

        let cats = self.categories.read();
        let matched_cat = if let Some(cid) = explicit_category {
            cats.iter().find(|c| c.id == cid)
        } else {
            auto_categorize(&cats, &name, Some(url))
        };
        let cat_id = matched_cat.map(|c| c.id);
        let folder = explicit_folder
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                matched_cat
                    .and_then(|c| c.get_download_path())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| self.default_folder.read().clone());
        let folder = expand_path_vars(&folder);

        (name, folder, cat_id)
    }

    fn resolve_canonical_with_missing_tail(path: &std::path::Path) -> std::path::PathBuf {
        let mut current = path.to_path_buf();
        let mut tail = Vec::new();
        while !current.exists() {
            let Some(name) = current.file_name() else {
                break;
            };
            tail.push(name.to_os_string());
            if !current.pop() {
                break;
            }
        }
        let mut resolved = std::fs::canonicalize(&current).unwrap_or(current);
        for part in tail.into_iter().rev() {
            resolved.push(part);
        }
        resolved
    }

    fn validate_headless_folder(&self, raw_folder: &str) -> BridgeResult<()> {
        let expanded = expand_path_vars(raw_folder);
        let candidate_path = std::path::Path::new(&expanded);
        if !candidate_path.is_absolute() {
            return Err(BridgeError::Backend(format!(
                "headless download folder must be an absolute path: '{raw_folder}'"
            )));
        }
        if candidate_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(BridgeError::Backend(format!(
                "headless download folder must not contain parent traversal ('..'): '{raw_folder}'"
            )));
        }

        let canonical_candidate = Self::resolve_canonical_with_missing_tail(candidate_path);

        let mut allowed_roots = vec![expand_path_vars(&self.default_folder.read())];
        for cat in self.categories.read().iter() {
            if let Some(p) = cat.get_download_path() {
                let expanded_root = expand_path_vars(p);
                if !expanded_root.is_empty() {
                    allowed_roots.push(expanded_root);
                }
            }
        }

        let allowed = allowed_roots.iter().any(|root_str| {
            let root_path = std::path::Path::new(root_str);
            if !root_path.is_absolute() {
                return false;
            }
            let canonical_root = Self::resolve_canonical_with_missing_tail(root_path);
            canonical_candidate.starts_with(&canonical_root)
        });

        if !allowed {
            return Err(BridgeError::Backend(format!(
                "headless download folder '{raw_folder}' is outside allowed download directories"
            )));
        }

        Ok(())
    }

    async fn create_download_from_prefill(
        &self,
        prefill: &AddDownloadPrefill,
        start_download: bool,
        start_queue: bool,
    ) -> BridgeResult<i64> {
        let (name, folder, cat_id) = self.resolve_name_and_folder(
            &prefill.url,
            prefill.suggested_name.as_deref(),
            prefill.folder.as_deref(),
            prefill.category_id,
        );

        if let Err(e) = std::fs::create_dir_all(&folder) {
            tracing::warn!(folder = %folder, "Failed to create download destination folder: {e}");
        }

        let download_item = match prefill.to_credentials() {
            DownloadCredentials::Http(c) => {
                DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, &folder, &name))
            }
            DownloadCredentials::Hls(c) => {
                DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, &folder, &name))
            }
        };

        let context = DownloadItemContext {
            added_by: Some("browser_bridge".to_string()),
            queue_id: prefill.queue_id,
            ..Default::default()
        };

        let id = self
            .manager
            .add_download(NewDownloadItemProps {
                download_item,
                on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
                extra_config: None,
                context,
            })
            .await
            .map_err(|e| BridgeError::Backend(e.to_string()))?;

        if let Some(cid) = cat_id {
            self.item_categories.write().insert(id, cid);
            let cats_snapshot = {
                let mut cats = self.categories.write();
                if let Some(cat) = cats.iter_mut().find(|c| c.id == cid) {
                    cat.add_item(id);
                    Some(cats.clone())
                } else {
                    None
                }
            };
            if let (Some(storage), Some(snapshot)) = (&self.category_storage, cats_snapshot) {
                if let Err(e) = storage.set_categories(&snapshot).await {
                    tracing::warn!(
                        category_id = cid,
                        download_id = id,
                        "Failed to persist category assignment: {e}"
                    );
                }
            }
        }

        if start_queue {
            if let Some(qid) = prefill.queue_id {
                self.manager
                    .start_queue(qid)
                    .await
                    .map_err(|e| BridgeError::Backend(e.to_string()))?;
            }
        } else if start_download {
            self.manager
                .start(id)
                .await
                .map_err(|e| BridgeError::Backend(e.to_string()))?;
        }

        Ok(id)
    }
}

#[async_trait]
impl IntegrationBackend for AppIntegrationBackend {
    async fn add_download_ui(&self, request: AddDownloadsFromIntegration) -> BridgeResult<()> {
        if self.dedup.is_duplicate(request.request_id.as_deref()) {
            tracing::debug!(request_id = ?request.request_id, "Ignoring duplicate integration add request");
            return Ok(());
        }

        if request.items.is_empty() {
            return Ok(());
        }

        if request.options.silent_add {
            let mut props_list = Vec::with_capacity(request.items.len());
            let mut cat_ids = Vec::with_capacity(request.items.len());

            for item in &request.items {
                let prefill = AddDownloadPrefill::from_bridge_cred(item);
                let (name, folder, cat_id) = self.resolve_name_and_folder(
                    &prefill.url,
                    prefill.suggested_name.as_deref(),
                    prefill.folder.as_deref(),
                    prefill.category_id,
                );
                let download_item = match prefill.to_credentials() {
                    DownloadCredentials::Http(c) => {
                        DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, &folder, &name))
                    }
                    DownloadCredentials::Hls(c) => {
                        DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, &folder, &name))
                    }
                };
                let context = DownloadItemContext {
                    added_by: Some("browser_bridge".to_string()),
                    queue_id: prefill.queue_id,
                    ..Default::default()
                };
                props_list.push(NewDownloadItemProps {
                    download_item,
                    on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
                    extra_config: None,
                    context,
                });
                cat_ids.push(cat_id);
            }

            let results = self.manager.add_downloads_batch(props_list).await;
            let mut accepted: Vec<(DownloadId, Option<i64>)> = Vec::with_capacity(results.len());
            let mut first_err: Option<BridgeError> = None;

            for (res, cat_id) in results.into_iter().zip(cat_ids) {
                match res {
                    Ok(id) => accepted.push((id, cat_id)),
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(BridgeError::Backend(e.to_string()));
                        }
                    }
                }
            }

            let cats_snapshot = {
                let mut item_cats = self.item_categories.write();
                let mut cats = self.categories.write();
                let mut changed = false;
                for &(id, cat_id) in &accepted {
                    if let Some(cid) = cat_id {
                        item_cats.insert(id, cid);
                        if let Some(cat) = cats.iter_mut().find(|c| c.id == cid) {
                            cat.add_item(id);
                            changed = true;
                        }
                    }
                }
                changed.then(|| cats.clone())
            };

            if let (Some(storage), Some(snapshot)) = (&self.category_storage, cats_snapshot) {
                if let Err(e) = storage.set_categories(&snapshot).await {
                    tracing::warn!(
                        count = accepted.len(),
                        "Failed to persist batch category assignments: {e}"
                    );
                }
            }

            for (id, _) in accepted {
                if request.options.silent_start {
                    if let Err(e) = self.manager.start(id).await {
                        if first_err.is_none() {
                            first_err = Some(BridgeError::Backend(e.to_string()));
                        }
                    }
                }
                self.ui_events
                    .push(UiIncomingEvent::SilentBrowserDownloadAdded { id });
            }

            if let Some(err) = first_err {
                return Err(err);
            }
        } else {
            let prefills: Vec<AddDownloadPrefill> = request
                .items
                .iter()
                .map(AddDownloadPrefill::from_bridge_cred)
                .collect();
            self.ui_events
                .push(UiIncomingEvent::OpenAddDialog(prefills));
            self.ui_events.push(UiIncomingEvent::FocusWindow);
        }

        Ok(())
    }

    async fn add_download_headless(&self, task: NewDownloadTask) -> BridgeResult<i64> {
        if let Some(folder) = task
            .folder
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.validate_headless_folder(folder)?;
        }

        let mut prefill = AddDownloadPrefill::from_bridge_cred(&task.download_source);
        prefill.folder = task.folder;
        prefill.suggested_name = task.name.or(prefill.suggested_name);
        prefill.queue_id = task.queue_id;
        prefill.category_id = task.category_id;

        self.create_download_from_prefill(&prefill, task.start_download, task.start_queue)
            .await
    }

    async fn list_queues(&self) -> BridgeResult<Vec<ApiQueueModel>> {
        let queues = self
            .manager
            .queue_manager()
            .get_all()
            .into_iter()
            .map(|q| ApiQueueModel {
                id: q.id,
                name: q.name,
            })
            .collect();
        Ok(queues)
    }

    async fn ping(&self) -> BridgeResult<()> {
        Ok(())
    }

    async fn focus_window(&self) -> BridgeResult<()> {
        self.ui_events.push(UiIncomingEvent::FocusWindow);
        Ok(())
    }

    async fn get_integration_port(&self) -> BridgeResult<Option<u16>> {
        let port = self.active_port.load(Ordering::Relaxed);
        Ok(if port == 0 { None } else { Some(port) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_bridge::models::{
        AddDownloadOptionsFromIntegration, HttpDownloadCredentialsFromIntegration,
    };
    use abdm_core::{default_categories, rebase_category_paths, DownloadSettings, StoragePaths};
    use abdm_engine::{DownloadManagerConfig, HttpClientConfig};
    use std::collections::BTreeMap;
    use std::time::Duration;

    async fn make_test_backend() -> (tempfile::TempDir, AppIntegrationBackend, UiEventQueue) {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let dl_dir = tmp.path().join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();

        let cfg = DownloadManagerConfig {
            storage_paths: StoragePaths::new(&data_dir),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(20),
        };
        let manager = DownloadManager::from_config(cfg).unwrap();
        manager.boot().await.unwrap();

        let cats = Arc::new(RwLock::new(default_categories(&dl_dir)));
        let default_folder = Arc::new(RwLock::new(dl_dir.to_string_lossy().into_owned()));
        let ui_events = UiEventQueue::new();
        let active_port = Arc::new(AtomicU16::new(15151));

        let backend = AppIntegrationBackend::new(
            manager,
            cats,
            default_folder,
            ui_events.clone(),
            active_port,
        );
        (tmp, backend, ui_events)
    }

    #[tokio::test]
    async fn backend_ui_add_and_dedup() {
        let (_tmp, backend, ui_events) = make_test_backend().await;

        let mut headers = BTreeMap::new();
        headers.insert("Referer".into(), "https://example.com/page".into());

        let req = AddDownloadsFromIntegration {
            items: vec![DownloadCredentialsFromIntegration::Http(
                HttpDownloadCredentialsFromIntegration {
                    link: "https://example.com/test.zip".into(),
                    headers: Some(headers),
                    download_page: Some("https://example.com/page".into()),
                    suggested_name: Some("custom.zip".into()),
                },
            )],
            options: AddDownloadOptionsFromIntegration {
                silent_add: false,
                silent_start: false,
            },
            request_id: Some("dup-1".into()),
        };

        backend.add_download_ui(req.clone()).await.unwrap();
        backend.add_download_ui(req).await.unwrap(); // duplicate ignored

        let drained = ui_events.drain();
        assert_eq!(drained.len(), 2); // OpenAddDialog + FocusWindow
        match &drained[0] {
            UiIncomingEvent::OpenAddDialog(items) => {
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].url, "https://example.com/test.zip");
                assert_eq!(items[0].suggested_name.as_deref(), Some("custom.zip"));
                assert_eq!(
                    items[0].headers.get("Referer").map(String::as_str),
                    Some("https://example.com/page")
                );
            }
            other => panic!("expected OpenAddDialog, got {other:?}"),
        }
        assert!(matches!(drained[1], UiIncomingEvent::FocusWindow));
    }

    #[tokio::test]
    async fn backend_headless_add_silent_add_and_queues() {
        let (tmp, backend, ui_events) = make_test_backend().await;

        let queues = backend.list_queues().await.unwrap();
        assert!(!queues.is_empty());
        assert_eq!(queues[0].name, "Main");
        assert_eq!(backend.get_integration_port().await.unwrap(), Some(15151));

        let id = backend
            .add_download_headless(NewDownloadTask {
                download_source: DownloadCredentialsFromIntegration::http(
                    "https://example.com/movie.mp4",
                ),
                folder: Some(
                    tmp.path()
                        .join("downloads")
                        .join("custom")
                        .to_string_lossy()
                        .into_owned(),
                ),
                name: Some("movie.mp4".into()),
                queue_id: Some(queues[0].id),
                category_id: None,
                start_download: false,
                start_queue: false,
            })
            .await
            .unwrap();
        assert!(id >= 0);

        // Reject relative, parent-traversal, and out-of-root folders in headless endpoint.
        for bad_folder in [
            "relative/path".to_string(),
            tmp.path()
                .join("downloads")
                .join("..")
                .join("escape")
                .to_string_lossy()
                .into_owned(),
            tmp.path().join("outside").to_string_lossy().into_owned(),
        ] {
            let err = backend
                .add_download_headless(NewDownloadTask {
                    download_source: DownloadCredentialsFromIntegration::http(
                        "https://example.com/evil.bin",
                    ),
                    folder: Some(bad_folder.clone()),
                    name: Some("evil.bin".into()),
                    queue_id: None,
                    category_id: None,
                    start_download: false,
                    start_queue: false,
                })
                .await
                .unwrap_err();
            assert!(
                matches!(err, BridgeError::Backend(_)),
                "expected rejection for '{bad_folder}', got {err:?}"
            );
        }

        let silent_req = AddDownloadsFromIntegration {
            items: vec![DownloadCredentialsFromIntegration::hls(
                "https://example.com/live.m3u8",
            )],
            options: AddDownloadOptionsFromIntegration {
                silent_add: true,
                silent_start: false,
            },
            request_id: Some("silent-1".into()),
        };
        backend.add_download_ui(silent_req).await.unwrap();
        let events = ui_events.drain();
        assert!(matches!(
            events[0],
            UiIncomingEvent::SilentBrowserDownloadAdded { id } if id >= 0
        ));
    }

    #[tokio::test]
    async fn backend_persists_category_items_on_add() {
        use abdm_core::{FileCategoryStorage, TransactionalFileSaver};

        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let dl_dir = tmp.path().join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();

        let paths = StoragePaths::new(&data_dir);
        paths.ensure_dirs().unwrap();
        let cat_storage: Arc<dyn CategoryStorage> = Arc::new(FileCategoryStorage::new(
            paths.categories_file(),
            TransactionalFileSaver::new(),
        ));
        let initial_cats = default_categories(&dl_dir);
        cat_storage.set_categories(&initial_cats).await.unwrap();

        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(20),
        })
        .unwrap();
        manager.boot().await.unwrap();

        let cats = Arc::new(RwLock::new(initial_cats));
        let item_cats = Arc::new(RwLock::new(HashMap::new()));
        let backend = AppIntegrationBackend::new(
            manager,
            Arc::clone(&cats),
            Arc::new(RwLock::new(dl_dir.to_string_lossy().into_owned())),
            UiEventQueue::new(),
            Arc::new(AtomicU16::new(15151)),
        )
        .with_item_categories(Arc::clone(&item_cats))
        .with_category_storage(Arc::clone(&cat_storage));

        let id = backend
            .add_download_headless(NewDownloadTask {
                download_source: DownloadCredentialsFromIntegration::http(
                    "https://example.com/archive.zip",
                ),
                folder: None,
                name: Some("archive.zip".into()),
                queue_id: None,
                category_id: None,
                start_download: false,
                start_queue: false,
            })
            .await
            .unwrap();

        assert_eq!(item_cats.read().get(&id).copied(), Some(0)); // Compressed
        let persisted = cat_storage.get_categories().await.unwrap();
        let compressed = persisted.iter().find(|c| c.id == 0).unwrap();
        assert!(compressed.items.contains(&id));
    }

    #[tokio::test]
    async fn backend_resolves_rebased_category_and_fallback_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let old_root = base.join("Downloads").join("ABDM");
        let new_root = base.join("Downloads");
        let old_root = old_root.to_string_lossy().into_owned();
        let new_root = new_root.to_string_lossy().into_owned();

        let mut categories = default_categories(std::path::Path::new(&old_root));
        assert_eq!(
            rebase_category_paths(&mut categories, &old_root, &new_root),
            6
        );
        let cats = Arc::new(RwLock::new(categories));
        let default_folder = Arc::new(RwLock::new(new_root.clone()));
        let data_dir = base.join("data");
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(&data_dir),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(20),
        })
        .unwrap();
        manager.boot().await.unwrap();
        let backend = AppIntegrationBackend::new(
            manager,
            cats,
            default_folder,
            UiEventQueue::new(),
            Arc::new(AtomicU16::new(15151)),
        );

        let (name, folder, category_id) =
            backend.resolve_name_and_folder("https://example.com/setup.exe", None, None, None);
        assert_eq!(name, "setup.exe");
        assert_eq!(category_id, Some(1));
        assert_eq!(
            folder,
            std::path::Path::new(&new_root)
                .join("Programs")
                .to_string_lossy()
                .into_owned()
        );

        let (_, fallback, category_id) =
            backend.resolve_name_and_folder("https://example.com/blob.unknown", None, None, None);
        assert_eq!(category_id, None);
        assert_eq!(fallback, new_root);
    }

    #[tokio::test]
    async fn backend_expands_portable_home_tokens_in_default_and_category_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let template_root = "$DOWNLOAD/ABDM";
        let cats = Arc::new(RwLock::new(default_categories(std::path::Path::new(
            template_root,
        ))));
        let default_folder = Arc::new(RwLock::new(template_root.to_string()));
        let data_dir = tmp.path().join("data");
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: StoragePaths::new(&data_dir),
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(20),
        })
        .unwrap();
        manager.boot().await.unwrap();
        let backend = AppIntegrationBackend::new(
            manager,
            cats,
            default_folder,
            UiEventQueue::new(),
            Arc::new(AtomicU16::new(15151)),
        );

        let downloads_root = abdm_core::default_download_dir().join("ABDM");
        let (_, category_folder, category_id) =
            backend.resolve_name_and_folder("https://example.com/setup.exe", None, None, None);
        assert_eq!(category_id, Some(1));
        assert_eq!(
            category_folder,
            downloads_root
                .join("Programs")
                .to_string_lossy()
                .into_owned()
        );

        let (_, fallback_folder, category_id) =
            backend.resolve_name_and_folder("https://example.com/blob.unknown", None, None, None);
        assert_eq!(category_id, None);
        assert_eq!(
            fallback_folder,
            downloads_root.to_string_lossy().into_owned()
        );
    }

    #[tokio::test]
    async fn backend_headless_start_queue_starts_engine_queue() {
        let (_tmp, backend, _ui_events) = make_test_backend().await;
        let main_id = backend.list_queues().await.unwrap()[0].id;
        assert!(!backend.manager.is_queue_running(main_id));

        let id = backend
            .add_download_headless(NewDownloadTask {
                download_source: DownloadCredentialsFromIntegration::http(
                    "https://example.com/queued.bin",
                ),
                folder: None,
                name: Some("queued.bin".into()),
                queue_id: Some(main_id),
                category_id: None,
                start_download: false,
                start_queue: true,
            })
            .await
            .unwrap();
        assert!(id >= 0);
        assert!(backend.manager.is_queue_running(main_id));

        backend.manager.stop_queue(main_id).await.unwrap();
        assert!(!backend.manager.is_queue_running(main_id));
        backend.manager.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn backend_silent_batch_add_coalesces_category_persistence_and_emits_events() {
        use std::sync::atomic::AtomicUsize;

        use abdm_core::{FileCategoryStorage, TransactionalFileSaver};

        struct SpyCategoryStorage {
            inner: FileCategoryStorage,
            set_calls: AtomicUsize,
        }

        #[async_trait]
        impl CategoryStorage for SpyCategoryStorage {
            async fn get_categories(&self) -> abdm_core::Result<Vec<Category>> {
                self.inner.get_categories().await
            }
            async fn set_categories(&self, categories: &[Category]) -> abdm_core::Result<()> {
                self.set_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.set_categories(categories).await
            }
            async fn is_categories_set(&self) -> bool {
                self.inner.is_categories_set().await
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let dl_dir = tmp.path().join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();

        let paths = StoragePaths::new(&data_dir);
        paths.ensure_dirs().unwrap();
        let spy_cats = Arc::new(SpyCategoryStorage {
            inner: FileCategoryStorage::new(paths.categories_file(), TransactionalFileSaver::new()),
            set_calls: AtomicUsize::new(0),
        });
        let initial_cats = default_categories(&dl_dir);
        spy_cats.inner.set_categories(&initial_cats).await.unwrap();

        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths: paths,
            settings: DownloadSettings::default(),
            http_config: HttpClientConfig::default(),
            retry_base_delay: Duration::from_millis(20),
        })
        .unwrap();
        manager.boot().await.unwrap();

        let ui_events = UiEventQueue::new();
        let item_cats = Arc::new(RwLock::new(HashMap::new()));
        let backend = AppIntegrationBackend::new(
            Arc::clone(&manager),
            Arc::new(RwLock::new(initial_cats)),
            Arc::new(RwLock::new(dl_dir.to_string_lossy().into_owned())),
            ui_events.clone(),
            Arc::new(AtomicU16::new(15151)),
        )
        .with_item_categories(Arc::clone(&item_cats))
        .with_category_storage(spy_cats.clone());

        backend
            .add_download_ui(AddDownloadsFromIntegration {
                request_id: Some("batch-req-1".into()),
                items: vec![
                    DownloadCredentialsFromIntegration::http("https://example.com/a.zip"),
                    DownloadCredentialsFromIntegration::http("https://example.com/b.zip"),
                    DownloadCredentialsFromIntegration::http("https://example.com/c.zip"),
                ],
                options: AddDownloadOptionsFromIntegration {
                    silent_add: true,
                    silent_start: false,
                },
            })
            .await
            .unwrap();

        assert_eq!(
            spy_cats.set_calls.load(Ordering::SeqCst),
            1,
            "category_storage.set_categories must be called once for the whole batch"
        );
        let drained = ui_events.drain();
        assert_eq!(drained.len(), 3);
        assert!(drained
            .iter()
            .all(|e| matches!(e, UiIncomingEvent::SilentBrowserDownloadAdded { .. })));
        assert_eq!(item_cats.read().len(), 3);
        assert_eq!(manager.list_downloads().await.unwrap().len(), 3);

        manager.shutdown().await.unwrap();
    }

    #[test]
    fn backend_strips_non_http_download_page_on_ingestion() {
        for bad in [
            "file:///C:/inert/marker.txt",
            r"\\127.0.0.1\share\marker.txt",
            r"C:\Windows\System32\notepad.exe",
            "javascript:void(0)",
            "ms-msdt:inert-marker",
            "https://example.com/page\r\ninjected",
        ] {
            let cred =
                DownloadCredentialsFromIntegration::Http(HttpDownloadCredentialsFromIntegration {
                    link: "https://example.com/file.bin".into(),
                    headers: None,
                    download_page: Some(bad.into()),
                    suggested_name: None,
                });
            let prefill = AddDownloadPrefill::from_bridge_cred(&cred);
            assert_eq!(
                prefill.download_page, None,
                "expected unsafe download_page {bad:?} to be dropped"
            );
            assert_eq!(prefill.to_credentials().download_page(), None);
        }

        let valid =
            DownloadCredentialsFromIntegration::Http(HttpDownloadCredentialsFromIntegration {
                link: "https://example.com/file.bin".into(),
                headers: None,
                download_page: Some("  https://example.com/source  ".into()),
                suggested_name: None,
            });
        let prefill = AddDownloadPrefill::from_bridge_cred(&valid);
        assert_eq!(
            prefill.download_page.as_deref(),
            Some("https://example.com/source")
        );
        assert_eq!(
            prefill.to_credentials().download_page(),
            Some("https://example.com/source")
        );
    }
}
