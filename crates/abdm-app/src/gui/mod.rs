mod add_download_dialog;
mod category_dialog;
mod checksum_dialog;
mod delete_confirm;
mod download_table;
mod edit_download_dialog;
mod notifications;
mod per_host_rules_dialog;
mod power_countdown_dialog;
mod progress_dialog;
mod queue_dialog;
mod selection;
mod settings_dialog;
mod sidebar;
mod state;
mod status_bar;
mod toolbar;
mod tray;
mod update_banner;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use abdm_bridge::http_server::{IntegrationServer, IntegrationServerHandle, IntegrationSettings};
use abdm_core::{
    default_categories, normalize_portable_path, rebase_legacy_category_paths, AppSettings,
    AppSettingsStorage, Category, CategoryStorage, DownloadId, FileAppSettingsStorage,
    FileCategoryStorage, FilePerHostSettingsStorage, FileProxyStorage, ProxyData, ProxyStorage,
    StoragePaths, TransactionalFileSaver,
};
use abdm_engine::{
    DownloadManager, DownloadManagerConfig, DownloadManagerEvent, DownloadMonitor, MonitorSnapshot,
};
use abdm_win::appearance::{is_system_dark_mode, system_locale};
use abdm_win::keep_awake::KeepAwakeGuard;
use abdm_win::single_instance::{SingleInstanceGuard, WakeEvent, WakeListener};
use abdm_win::tray::{TrayCommand, TrayIcon, TrayMenuState};
use eframe::egui;
use parking_lot::{Mutex, RwLock};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::backend::{AddDownloadPrefill, AppIntegrationBackend, UiEventQueue};
use crate::i18n::{LanguagePref, Locale, Strings};
use crate::power::PowerActionCoordinator;
use crate::theme::{
    apply_theme, configure_windows_fonts, AppThemeKind, ThemePalette, ThemePreference,
};
use crate::updater;
use crate::view_model::{SidebarFilter, SortColumn, SortOrder};
use add_download_dialog::{AddDialogState, AddDialogWindowMeta, BatchAddResult};
use category_dialog::CategoryDialogState;
use checksum_dialog::{ChecksumDialogState, ChecksumWindowMeta};
use delete_confirm::{ConfirmActionState, DeleteConfirmState};
use edit_download_dialog::{EditDialogState, EditDialogWindowMeta};
use notifications::NotificationDispatcher;
use per_host_rules_dialog::PerHostRulesDialogState;
use power_countdown_dialog::PowerCountdownWindowMeta;
use progress_dialog::ProgressWindowMeta;
use queue_dialog::QueueDialogState;
use selection::SelectionState;
use settings_dialog::{SettingsDraft, SettingsTab};
use state::{DeleteBatchResult, RowsCache};
use widgets::build_http_config;

const MUTEX_NAME: &str = "ABDM-rs-SingleInstance";
const WAKE_EVENT_NAME: &str = "ABDM-rs-Wake";
const DEFAULT_WINDOW_SIZE: [f32; 2] = [1160.0, 700.0];
const MIN_WINDOW_SIZE: [f32; 2] = [820.0, 500.0];

fn normalized_instance_path(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    abs.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Data directories isolate independent app profiles (e.g. portable builds or
/// tests using `--data-dir`); the default data directory keeps the historical
/// un-suffixed names so an older running build still blocks a duplicate launch.
fn instance_scope_suffix(data_dir: Option<&Path>) -> String {
    let base = data_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(abdm_core::default_app_data_dir);
    let default_dir = abdm_core::default_app_data_dir();
    if normalized_instance_path(&base) == normalized_instance_path(&default_dir) {
        return String::new();
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    normalized_instance_path(&base).hash(&mut hasher);
    format!("-{:016x}", hasher.finish())
}

fn instance_mutex_name(data_dir: Option<&Path>) -> String {
    format!("{MUTEX_NAME}{}", instance_scope_suffix(data_dir))
}

fn instance_wake_name(data_dir: Option<&Path>) -> String {
    format!("{WAKE_EVENT_NAME}{}", instance_scope_suffix(data_dir))
}

fn map_manager_event(ev: DownloadManagerEvent) -> Option<crate::backend::UiIncomingEvent> {
    match ev {
        DownloadManagerEvent::JobCompleted { item, .. } => {
            Some(crate::backend::UiIncomingEvent::DownloadCompleted {
                id: item.id(),
                name: item.name().to_string(),
                folder: item.folder().to_string(),
            })
        }
        DownloadManagerEvent::JobError { item, reason, .. } => {
            Some(crate::backend::UiIncomingEvent::DownloadError {
                name: item.name().to_string(),
                reason,
            })
        }
        DownloadManagerEvent::JobRemoved { item, .. } => {
            Some(crate::backend::UiIncomingEvent::DownloadRemoved { id: item.id() })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastKind {
    Info,
    Success,
    Error,
}

pub(super) fn has_open_in_window_modal(
    has_settings_dialog: bool,
    has_per_host_rules_dialog: bool,
    has_queue_dialog: bool,
    has_category_dialog: bool,
    has_delete_confirm: bool,
    has_confirm_action: bool,
) -> bool {
    has_settings_dialog
        || has_per_host_rules_dialog
        || has_queue_dialog
        || has_category_dialog
        || has_delete_confirm
        || has_confirm_action
}

#[derive(Debug, Clone)]
pub(super) struct StartToastMessages {
    pub started: String,
    pub waiting: String,
}

pub struct GuiLaunchOptions {
    pub minimized: bool,
    pub background: bool,
    pub initial_add_url: Option<String>,
    pub port_override: Option<u16>,
    pub data_dir: Option<PathBuf>,
}

pub struct AbdmApp {
    rt: Arc<Runtime>,
    manager: Arc<DownloadManager>,
    monitor: Option<DownloadMonitor>,
    settings_storage: Arc<FileAppSettingsStorage>,
    category_storage: Arc<FileCategoryStorage>,
    per_host_settings_storage: Arc<FilePerHostSettingsStorage>,
    proxy_storage: Arc<FileProxyStorage>,
    logs_dir: PathBuf,
    settings: AppSettings,
    proxy_data: ProxyData,
    categories: Arc<RwLock<Vec<Category>>>,
    item_categories: Arc<RwLock<HashMap<DownloadId, i64>>>,
    default_folder_shared: Arc<RwLock<String>>,
    ui_events: UiEventQueue,
    active_bridge_port: Arc<AtomicU16>,
    bridge_handle: Option<IntegrationServerHandle>,
    backend: Arc<AppIntegrationBackend>,
    queue_event_task: Option<tokio::task::JoinHandle<()>>,
    delete_result_tx: mpsc::UnboundedSender<DeleteBatchResult>,
    delete_result_rx: mpsc::UnboundedReceiver<DeleteBatchResult>,
    batch_add_result_tx: mpsc::UnboundedSender<BatchAddResult>,
    batch_add_result_rx: mpsc::UnboundedReceiver<BatchAddResult>,
    // Drop order matters: close the wake channel before releasing the mutex
    // so a new primary can never inherit an event still watched by this app.
    _wake_listener: Option<WakeListener>,
    wake_pending: Arc<AtomicBool>,
    _single_instance: Option<SingleInstanceGuard>,
    keep_awake: Option<KeepAwakeGuard>,

    palette: ThemePalette,
    about_icon: egui::TextureHandle,
    theme_pref: ThemePreference,
    current_theme: AppThemeKind,
    lang_pref: LanguagePref,
    locale: Locale,
    strings: &'static Strings,
    filter: SidebarFilter,
    search: String,
    focus_search_requested: bool,
    sort_col: SortColumn,
    sort_order: SortOrder,
    explicit_sort: bool,
    selection: SelectionState,
    scroll_to_selected: bool,
    snapshot: MonitorSnapshot,
    rows_cache: RowsCache,
    open_progress_windows: HashSet<DownloadId>,
    pending_progress_opens: HashMap<DownloadId, std::time::Instant>,
    progress_window_meta: ProgressWindowMeta,
    updater: Arc<updater::UpdateService>,
    update_startup_due_at: Option<std::time::Instant>,
    auto_restart_launched: bool,
    add_dialog: Option<AddDialogState>,
    add_dialog_window: AddDialogWindowMeta,
    focus_add_dialog_frames: u8,
    edit_dialog: Option<EditDialogState>,
    edit_dialog_window: EditDialogWindowMeta,
    focus_edit_dialog_frames: u8,
    checksum_dialog: Option<ChecksumDialogState>,
    checksum_dialog_window: ChecksumWindowMeta,
    focus_checksum_dialog_frames: u8,
    settings_dialog: Option<SettingsDraft>,
    per_host_rules_dialog: Option<PerHostRulesDialogState>,
    queue_dialog: Option<QueueDialogState>,
    category_dialog: Option<CategoryDialogState>,
    delete_confirm: Option<DeleteConfirmState>,
    confirm_action: Option<ConfirmActionState>,
    modal_focus: widgets::ModalFocusHost,
    focused_sidebar_popup: Option<egui::Id>,
    power: PowerActionCoordinator,
    power_countdown_window: PowerCountdownWindowMeta,
    focus_power_countdown_frames: u8,
    toast: Option<(ToastKind, String, std::time::Instant)>,
    port_override: Option<u16>,
    shutdown_done: bool,
    tray_icon: Option<TrayIcon>,
    tray_init_attempted: bool,
    tray_commands: Arc<Mutex<Vec<TrayCommand>>>,
    last_tray_menu_state: TrayMenuState,
    notifications: NotificationDispatcher,
    tray_hidden: bool,
    pending_hide_to_tray: bool,
    tray_balloon_pending: bool,
    tray_hint_shown: bool,
    allow_close: bool,
    root_hwnd: Option<isize>,
}

impl AbdmApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        opts: GuiLaunchOptions,
        rt: Arc<Runtime>,
        single_instance: Option<SingleInstanceGuard>,
        wake_event: Option<WakeEvent>,
    ) -> anyhow::Result<Self> {
        configure_windows_fonts(&cc.egui_ctx);

        let wake_pending = Arc::new(AtomicBool::new(false));
        let wake_listener = wake_event.and_then(|event| {
            let pending = Arc::clone(&wake_pending);
            let egui_ctx = cc.egui_ctx.clone();
            match event.start_listener(move || {
                pending.store(true, Ordering::Release);
                egui_ctx.request_repaint();
            }) {
                Ok(listener) => Some(listener),
                Err(e) => {
                    tracing::warn!("Failed to start single-instance wake listener: {e}");
                    None
                }
            }
        });

        let storage_paths = match &opts.data_dir {
            Some(d) => StoragePaths::new(d),
            None => StoragePaths::default_paths(),
        };
        storage_paths.ensure_dirs()?;
        let logs_dir = storage_paths.logs_dir();
        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            data_dir = %storage_paths.base_dir.display(),
            log_file = %storage_paths.log_file().display(),
            "Starting abdm-rs"
        );

        let saver = TransactionalFileSaver::new();
        let settings_storage = Arc::new(FileAppSettingsStorage::new(
            storage_paths.app_settings_file(),
            saver.clone(),
        ));
        let category_storage = Arc::new(FileCategoryStorage::new(
            storage_paths.categories_file(),
            saver.clone(),
        ));
        let per_host_settings_storage = Arc::new(FilePerHostSettingsStorage::new(
            storage_paths.per_host_settings_file(),
            saver.clone(),
        ));
        let proxy_storage = Arc::new(FileProxyStorage::new(storage_paths.proxy_file(), saver));

        let mut settings = rt.block_on(settings_storage.load()).unwrap_or_else(|e| {
            tracing::warn!("Failed to load settings, using defaults: {e}");
            AppSettings::default()
        });
        if let Some(p) = opts.port_override {
            settings.api_port = p;
        }
        let portable_default_folder = normalize_portable_path(&settings.default_download_folder);
        if portable_default_folder != settings.default_download_folder {
            settings.default_download_folder = portable_default_folder;
            if let Err(e) = rt.block_on(settings_storage.save(&settings)) {
                tracing::warn!("Failed to persist portable default save location: {e}");
            }
        }
        // Keep the Windows "Run" entry aligned with the saved preference
        // (repairs a moved portable exe / drops stale entries on upgrades).
        crate::autostart::reconcile(settings.auto_start_on_boot);
        let proxy_data = rt.block_on(proxy_storage.load()).unwrap_or_else(|e| {
            tracing::warn!("Failed to load proxy settings, using install defaults: {e}");
            ProxyData::install_default()
        });
        let mut categories_vec = rt.block_on(async {
            if category_storage.is_categories_set().await {
                match category_storage.get_categories().await {
                    Ok(categories) => categories,
                    Err(e) => {
                        tracing::warn!("Failed to load categories, using defaults: {e}");
                        default_categories(Path::new(&settings.default_download_folder))
                    }
                }
            } else {
                let defaults = default_categories(Path::new(&settings.default_download_folder));
                if let Err(e) = category_storage.set_categories(&defaults).await {
                    tracing::warn!("Failed to write default categories: {e}");
                }
                defaults
            }
        });
        // Store home-relative folders as `$HOME/...` so configs stay portable across
        // users, then infer any legacy root from built-in category folder names
        // rather than assuming a fixed Downloads/ABDM location.
        let mut normalized_categories = 0;
        for category in &mut categories_vec {
            let portable = normalize_portable_path(&category.path);
            if portable != category.path {
                category.path = portable;
                normalized_categories += 1;
            }
        }
        let rebased =
            rebase_legacy_category_paths(&mut categories_vec, &settings.default_download_folder);
        if normalized_categories > 0 || rebased > 0 {
            tracing::info!(
                normalized = normalized_categories,
                categories = rebased,
                folder = %settings.default_download_folder,
                "Normalized portable category folders and rebased legacy paths"
            );
            if let Err(e) = rt.block_on(category_storage.set_categories(&categories_vec)) {
                tracing::warn!("Failed to persist normalized category folders: {e}");
            }
        }

        let mut item_cats_map = HashMap::new();
        for cat in &categories_vec {
            for &id in &cat.items {
                item_cats_map.insert(id, cat.id);
            }
        }

        let categories = Arc::new(RwLock::new(categories_vec));
        let item_categories = Arc::new(RwLock::new(item_cats_map));
        let default_folder_shared = Arc::new(RwLock::new(settings.default_download_folder.clone()));

        let (manager, monitor) = init_engine(&rt, storage_paths, &settings, &proxy_data)?;

        let ui_events = UiEventQueue::new();
        let egui_ctx = cc.egui_ctx.clone();
        ui_events.set_repaint_callback(move || {
            egui_ctx.request_repaint();
        });

        let (delete_result_tx, delete_result_rx) = mpsc::unbounded_channel();
        let (batch_add_result_tx, batch_add_result_rx) = mpsc::unbounded_channel();
        let active_bridge_port = Arc::new(AtomicU16::new(0));
        let backend = Arc::new(
            AppIntegrationBackend::new(
                Arc::clone(&manager),
                Arc::clone(&categories),
                Arc::clone(&default_folder_shared),
                ui_events.clone(),
                Arc::clone(&active_bridge_port),
            )
            .with_item_categories(Arc::clone(&item_categories))
            .with_category_storage(Arc::clone(&category_storage) as Arc<dyn CategoryStorage>),
        );

        let mut queue_rx = manager.subscribe_queue_events();
        let mut manager_rx = manager.subscribe_events();
        let queue_ui_events = ui_events.clone();
        let queue_event_task = Some(rt.spawn(async move {
            let mut queue_open = true;
            let mut manager_open = true;
            while queue_open || manager_open {
                tokio::select! {
                    ev = queue_rx.recv(), if queue_open => match ev {
                        Ok(ev) => queue_ui_events.push(crate::backend::UiIncomingEvent::QueueEvent(ev)),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => queue_open = false,
                    },
                    ev = manager_rx.recv(), if manager_open => match ev {
                        Ok(ev) => {
                            if let Some(ui_ev) = map_manager_event(ev) {
                                queue_ui_events.push(ui_ev);
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => manager_open = false,
                    },
                }
            }
        }));

        let theme_pref = ThemePreference::from_id(&settings.theme);
        let current_theme = theme_pref.resolve(is_system_dark_mode());
        let palette = apply_theme(&cc.egui_ctx, current_theme);

        let lang_pref = LanguagePref::from_option(settings.language.as_deref());
        let locale = lang_pref.resolve(system_locale().as_deref());
        let strings = locale.strings();

        let tray_commands: Arc<Mutex<Vec<TrayCommand>>> = Arc::new(Mutex::new(Vec::new()));
        let update_service = updater::UpdateService::new(
            manager.http_client().clone(),
            settings.to_download_settings(),
            updater::UpdateSchedule::from_settings(&settings),
        );
        let icon = app_icon();
        let about_icon = cc.egui_ctx.load_texture(
            "about_app_icon",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );

        let mut app = Self {
            rt,
            manager,
            monitor: Some(monitor),
            settings_storage,
            category_storage,
            per_host_settings_storage,
            proxy_storage,
            logs_dir,
            settings,
            proxy_data,
            categories,
            item_categories,
            default_folder_shared,
            ui_events,
            active_bridge_port,
            bridge_handle: None,
            backend,
            queue_event_task,
            delete_result_tx,
            delete_result_rx,
            batch_add_result_tx,
            batch_add_result_rx,
            _wake_listener: wake_listener,
            wake_pending,
            _single_instance: single_instance,
            keep_awake: None,
            palette,
            about_icon,
            theme_pref,
            current_theme,
            lang_pref,
            locale,
            strings,
            filter: SidebarFilter::All,
            search: String::new(),
            focus_search_requested: false,
            sort_col: SortColumn::DateAdded,
            sort_order: SortOrder::Desc,
            explicit_sort: false,
            selection: SelectionState::default(),
            scroll_to_selected: false,
            snapshot: MonitorSnapshot::default(),
            rows_cache: RowsCache::default(),
            open_progress_windows: HashSet::new(),
            pending_progress_opens: HashMap::new(),
            progress_window_meta: ProgressWindowMeta::default(),
            updater: Arc::new(update_service),
            update_startup_due_at: None,
            auto_restart_launched: false,
            add_dialog: None,
            add_dialog_window: AddDialogWindowMeta::default(),
            focus_add_dialog_frames: 0,
            edit_dialog: None,
            edit_dialog_window: EditDialogWindowMeta::default(),
            focus_edit_dialog_frames: 0,
            checksum_dialog: None,
            checksum_dialog_window: ChecksumWindowMeta::default(),
            focus_checksum_dialog_frames: 0,
            settings_dialog: None,
            per_host_rules_dialog: None,
            queue_dialog: None,
            category_dialog: None,
            delete_confirm: None,
            confirm_action: None,
            modal_focus: widgets::ModalFocusHost::default(),
            focused_sidebar_popup: None,
            power: PowerActionCoordinator::default(),
            power_countdown_window: PowerCountdownWindowMeta::default(),
            focus_power_countdown_frames: 0,
            toast: None,
            port_override: opts.port_override,
            shutdown_done: false,
            tray_icon: None,
            tray_init_attempted: false,
            tray_commands,
            last_tray_menu_state: TrayMenuState::default(),
            notifications: NotificationDispatcher::new(),
            tray_hidden: false,
            pending_hide_to_tray: false,
            tray_balloon_pending: false,
            tray_hint_shown: false,
            allow_close: false,
            root_hwnd: None,
        };

        if app.settings.api_enabled {
            let _ = app.start_bridge_server();
        }
        app.updater
            .cleanup_old_installers(updater::current_version(), None);
        if app.settings.check_updates_on_startup {
            app.update_startup_due_at =
                Some(std::time::Instant::now() + updater::STARTUP_CHECK_DELAY);
        }
        if let Some(url) = opts.initial_add_url {
            app.open_add_dialog_with_prefills(vec![AddDownloadPrefill::from_url(url)]);
        }
        if opts.minimized || opts.background {
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            app.pending_hide_to_tray = true;
        }
        Ok(app)
    }

    pub(super) fn set_toast(&mut self, kind: ToastKind, msg: impl Into<String>) {
        self.toast = Some((kind, msg.into(), std::time::Instant::now()));
    }

    pub(super) fn refresh_snapshot_now(&mut self) {
        if let Some(mon) = &self.monitor {
            self.snapshot = self.rt.block_on(mon.refresh_now());
        }
    }

    pub(super) fn persist_settings(&self) {
        let store = Arc::clone(&self.settings_storage);
        let sc = self.settings.clone();
        self.rt.spawn(async move {
            if let Err(e) = store.save(&sc).await {
                tracing::warn!("Failed to save settings: {e}");
            }
        });
    }

    pub(super) fn persist_categories(&self) {
        let storage = Arc::clone(&self.category_storage);
        let cats = self.categories.read().clone();
        self.rt.spawn(async move {
            if let Err(e) = storage.set_categories(&cats).await {
                tracing::warn!("Failed to save categories: {e}");
            }
        });
    }

    pub(super) fn apply_theme_pref(
        &mut self,
        ctx: &egui::Context,
        pref: ThemePreference,
        persist: bool,
    ) {
        self.theme_pref = pref;
        self.settings.theme = pref.id().to_string();
        let resolved = pref.resolve(is_system_dark_mode());
        if resolved != self.current_theme {
            self.current_theme = resolved;
            self.palette = apply_theme(ctx, resolved);
        }
        if persist {
            self.persist_settings();
        }
    }

    pub(super) fn apply_language_pref(&mut self, pref: LanguagePref, persist: bool) {
        self.lang_pref = pref;
        self.settings.language = pref.to_option();
        self.locale = pref.resolve(system_locale().as_deref());
        self.strings = self.locale.strings();
        self.refresh_tray_labels();
        if persist {
            self.persist_settings();
        }
    }

    pub(in crate::gui) fn open_settings_at_tab(&mut self, tab: SettingsTab) {
        self.open_settings_dialog();
        if let Some(d) = &mut self.settings_dialog {
            d.tab = tab;
        }
    }

    pub(super) fn spawn_start(&self, id: DownloadId, completion_toast: Option<StartToastMessages>) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            match mgr.start(id).await {
                Ok(()) => {
                    if let Some(toast) = completion_toast {
                        if mgr.is_waiting(id) {
                            ui_events.push(crate::backend::UiIncomingEvent::InfoToast {
                                message: toast.waiting,
                                refresh_snapshot: true,
                            });
                        } else {
                            ui_events.push(crate::backend::UiIncomingEvent::SuccessToast {
                                message: toast.started,
                                refresh_snapshot: true,
                            });
                        }
                    }
                }
                Err(e) => {
                    ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                        message: format!("{e}"),
                        refresh_snapshot: true,
                    });
                }
            }
        });
    }

    pub(super) fn spawn_resume(
        &self,
        id: DownloadId,
        completion_toast: Option<StartToastMessages>,
    ) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            match mgr.resume(id).await {
                Ok(()) => {
                    if let Some(toast) = completion_toast {
                        if mgr.is_waiting(id) {
                            ui_events.push(crate::backend::UiIncomingEvent::InfoToast {
                                message: toast.waiting,
                                refresh_snapshot: true,
                            });
                        } else {
                            ui_events.push(crate::backend::UiIncomingEvent::SuccessToast {
                                message: toast.started,
                                refresh_snapshot: true,
                            });
                        }
                    }
                }
                Err(e) => {
                    ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                        message: format!("{e}"),
                        refresh_snapshot: true,
                    });
                }
            }
        });
    }

    pub(super) fn spawn_pause(&self, id: DownloadId) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            if let Err(e) = mgr.pause(id).await {
                ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                    message: format!("{e}"),
                    refresh_snapshot: true,
                });
            }
        });
    }

    pub(super) fn spawn_pause_all(&self) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            match mgr.pause_all().await {
                Ok(()) => ui_events.push(crate::backend::UiIncomingEvent::RefreshSnapshot),
                Err(e) => ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                    message: format!("{e}"),
                    refresh_snapshot: true,
                }),
            }
        });
    }

    pub(super) fn spawn_resume_all(&self) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            match mgr.resume_all().await {
                Ok(()) => ui_events.push(crate::backend::UiIncomingEvent::RefreshSnapshot),
                Err(e) => ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                    message: format!("{e}"),
                    refresh_snapshot: true,
                }),
            }
        });
    }

    pub(super) fn toggle_speed_limit(&mut self) {
        let limited = self.settings.use_speed_limit != abdm_core::SpeedLimitMode::Disabled;
        self.settings.use_speed_limit = if limited {
            abdm_core::SpeedLimitMode::Disabled
        } else {
            abdm_core::SpeedLimitMode::Enabled
        };
        self.manager
            .limit_global_speed(self.settings.effective_global_speed_limit());
        self.persist_settings();
    }

    pub(super) fn spawn_start_queue(&self, queue_id: i64) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        let started_msg = self.strings.toast.queue_started.to_string();
        self.rt.spawn(async move {
            match mgr.start_queue(queue_id).await {
                Ok(()) => {
                    ui_events.push(crate::backend::UiIncomingEvent::SuccessToast {
                        message: started_msg,
                        refresh_snapshot: true,
                    });
                }
                Err(e) => {
                    ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                        message: format!("{e}"),
                        refresh_snapshot: true,
                    });
                }
            }
        });
    }

    pub(super) fn spawn_stop_queue(&self, queue_id: i64) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        let stopped_msg = self.strings.toast.queue_stopped.to_string();
        self.rt.spawn(async move {
            match mgr.stop_queue(queue_id).await {
                Ok(()) => {
                    ui_events.push(crate::backend::UiIncomingEvent::InfoToast {
                        message: stopped_msg,
                        refresh_snapshot: true,
                    });
                }
                Err(e) => {
                    ui_events.push(crate::backend::UiIncomingEvent::ErrorToast {
                        message: format!("{e}"),
                        refresh_snapshot: true,
                    });
                }
            }
        });
    }

    pub(super) fn start_bridge_server(&mut self) -> Option<String> {
        self.stop_bridge_server();
        let port = self.port_override.unwrap_or(self.settings.api_port);
        let api_settings = IntegrationSettings::new(port);
        let backend = Arc::clone(&self.backend);
        let res = self
            .rt
            .block_on(async move { IntegrationServer::new(backend, api_settings).start().await });
        match res {
            Ok(handle) => {
                let bound = handle.port();
                self.active_bridge_port.store(bound, Ordering::Relaxed);
                self.bridge_handle = Some(handle);
                tracing::info!(port = bound, "Browser integration HTTP server listening");
                None
            }
            Err(e) => {
                self.active_bridge_port.store(0, Ordering::Relaxed);
                tracing::error!("Failed to start browser bridge on port {port}: {e}");
                self.set_toast(ToastKind::Error, format!(":{port} - {e}"));
                Some(e.to_string())
            }
        }
    }

    pub(super) fn stop_bridge_server(&mut self) {
        if let Some(handle) = self.bridge_handle.take() {
            self.active_bridge_port.store(0, Ordering::Relaxed);
            if let Err(e) = self.rt.block_on(handle.shutdown()) {
                tracing::warn!("Error shutting down browser integration server: {e}");
            }
            tracing::info!("Browser integration HTTP server stopped");
        }
    }

    pub(super) fn has_open_in_window_modal(&self) -> bool {
        has_open_in_window_modal(
            self.settings_dialog.is_some(),
            self.per_host_rules_dialog.is_some(),
            self.queue_dialog.is_some(),
            self.category_dialog.is_some(),
            self.delete_confirm.is_some(),
            self.confirm_action.is_some(),
        )
    }

    pub(super) fn open_in_window_modal_ids(&self) -> Vec<egui::Id> {
        let mut ids = Vec::with_capacity(6);
        if self.settings_dialog.is_some() {
            ids.push(egui::Id::new(settings_dialog::SETTINGS_MODAL_ID));
        }
        if self.per_host_rules_dialog.is_some() {
            ids.push(egui::Id::new(
                per_host_rules_dialog::PER_HOST_RULES_MODAL_ID,
            ));
        }
        if self.queue_dialog.is_some() {
            ids.push(egui::Id::new(queue_dialog::QUEUE_MODAL_ID));
        }
        if self.category_dialog.is_some() {
            ids.push(egui::Id::new(category_dialog::CATEGORY_MODAL_ID));
        }
        if self.delete_confirm.is_some() {
            ids.push(egui::Id::new(delete_confirm::DELETE_CONFIRM_MODAL_ID));
        }
        if self.confirm_action.is_some() {
            ids.push(egui::Id::new(delete_confirm::CONFIRM_ACTION_MODAL_ID));
        }
        ids
    }

    fn perform_shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        tracing::info!("Shutting down abdm-rs");
        if let Some(dialog) = self.checksum_dialog.as_mut() {
            dialog.cancel_running();
        }
        if let Some(task) = self.queue_event_task.take() {
            task.abort();
        }
        drop(self.tray_icon.take());
        self.stop_bridge_server();
        if let Some(monitor) = self.monitor.take() {
            monitor.stop();
        }
        if let Err(e) = self.rt.block_on(self.manager.shutdown()) {
            tracing::warn!("Failed to shut down download manager cleanly: {e}");
        }
        if let Some(guard) = self.keep_awake.take() {
            guard.release();
        }
    }
}

impl eframe::App for AbdmApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(hwnd) = tray::root_window_hwnd(frame) {
            self.root_hwnd = Some(hwnd);
        }
        self.ensure_tray_icon(ctx);
        if self.wake_pending.swap(false, Ordering::AcqRel) {
            tracing::info!("Second launch woke existing instance");
            self.restore_main_window(ctx);
        }
        if let Some(hwnd) = self.root_hwnd {
            // eframe only decorates the root window with the app icon; copy it
            // onto standalone dialog windows so every title bar matches.
            abdm_win::window_icon::apply_icon_to_process_windows(hwnd);
        }
        self.handle_tray_commands(ctx);
        self.handle_close_request(ctx);
        self.sync_tray_state(ctx);

        if let Some(mon) = &self.monitor {
            self.snapshot = mon.snapshot();
        }
        self.handle_incoming_events(ctx);
        self.flush_pending_notifications();
        self.handle_delete_results(ctx);
        self.handle_batch_add_results(ctx);
        self.update_keep_awake();
        self.tick_update_scheduler(ctx);

        let (rows, filtered_indices) = self.get_or_rebuild_rows();
        let can_pause_all = rows.iter().any(|row| row.status.can_be_paused());
        let can_resume_all = rows.iter().any(|row| row.status.can_be_resumed());
        self.sync_tray_menu_state(can_pause_all, can_resume_all);

        let filtered: Vec<&crate::view_model::RowSummary> =
            filtered_indices.iter().map(|&idx| &rows[idx]).collect();
        let visible_ids: Vec<DownloadId> = filtered.iter().map(|row| row.id).collect();
        self.selection.retain_visible(&visible_ids);

        self.handle_shortcuts(ctx, &filtered);
        self.modal_focus.record_background_focus(ctx);
        let interactive = !self.has_open_in_window_modal();
        let selected_rows: Vec<&crate::view_model::RowSummary> = filtered
            .iter()
            .copied()
            .filter(|row| self.selection.contains(row.id))
            .collect();
        self.render_toolbar(
            ctx,
            &selected_rows,
            can_pause_all,
            can_resume_all,
            interactive,
        );
        self.render_status_bar(ctx, rows.len(), interactive);
        self.render_sidebar(ctx, &rows, interactive);
        self.render_table(ctx, &rows, &filtered, interactive);

        self.render_add_download_dialog(ctx);
        self.render_edit_download_dialog(ctx);
        self.render_checksum_dialog(ctx);
        self.render_progress_windows(ctx);
        self.render_settings_window(ctx);
        self.render_per_host_rules_dialog(ctx);
        self.render_queue_dialog(ctx);
        self.render_category_dialog(ctx);
        self.render_delete_confirm(ctx);
        self.render_confirm_action(ctx);
        let open_modal_ids = self.open_in_window_modal_ids();
        self.modal_focus.sync_open_modals(ctx, &open_modal_ids);
        self.render_power_countdown_window(ctx);
        self.maybe_auto_restart_update(ctx);

        let add_needs_fast_repaint = self
            .add_dialog
            .as_ref()
            .is_some_and(|d| d.needs_fast_repaint());
        let edit_needs_fast_repaint = self
            .edit_dialog
            .as_ref()
            .is_some_and(|d| d.needs_fast_repaint());
        let checksum_needs_fast_repaint = self
            .checksum_dialog
            .as_ref()
            .is_some_and(|d| d.needs_fast_repaint());
        let mut repaint_interval = if self.snapshot.active_count > 0
            || add_needs_fast_repaint
            || edit_needs_fast_repaint
            || checksum_needs_fast_repaint
            || !self.pending_progress_opens.is_empty()
            || self.power.has_active_countdown()
        {
            Duration::from_millis(120)
        } else {
            Duration::from_millis(750)
        };
        if let Some(delay) = self
            .notifications
            .next_flush_delay(std::time::Instant::now())
        {
            repaint_interval = repaint_interval.min(delay);
        }
        ctx.request_repaint_after(repaint_interval);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.perform_shutdown();
    }
}

impl Drop for AbdmApp {
    fn drop(&mut self) {
        self.perform_shutdown();
    }
}

fn init_engine(
    rt: &Runtime,
    storage_paths: StoragePaths,
    settings: &AppSettings,
    proxy_data: &ProxyData,
) -> anyhow::Result<(Arc<DownloadManager>, DownloadMonitor)> {
    let http_config = build_http_config(settings, proxy_data);
    let download_settings = settings.to_download_settings();
    let (manager, monitor) = rt.block_on(async move {
        let manager = DownloadManager::from_config(DownloadManagerConfig {
            storage_paths,
            settings: download_settings,
            http_config,
            retry_base_delay: Duration::from_millis(500),
        })?;
        manager.boot().await?;
        let monitor = DownloadMonitor::start(Arc::clone(&manager), Duration::from_millis(350));
        anyhow::Ok((manager, monitor))
    })?;
    monitor.set_use_average_speed(settings.use_average_speed);
    tracing::info!(
        download_folder = %settings.default_download_folder,
        "Download engine initialized"
    );
    Ok((manager, monitor))
}

/// Application icon bundled into the binary. The same artwork is embedded as
/// the executable's icon resource by `build.rs` (so Explorer and Windows toast
/// notifications show it too).
fn app_icon() -> Arc<egui::IconData> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../resources/icon.png"))
        .expect("bundled app icon must be a valid PNG");
    Arc::new(icon)
}

pub fn run_gui(opts: GuiLaunchOptions) -> anyhow::Result<()> {
    let mutex_name = instance_mutex_name(opts.data_dir.as_deref());
    let wake_name = instance_wake_name(opts.data_dir.as_deref());

    // Single-instance check happens before creating the Tokio runtime or the
    // eframe window so a second launch exits immediately without flashing a
    // window or starting another engine/bridge server.
    let single_instance = match SingleInstanceGuard::try_acquire(&mutex_name) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            if opts.background || opts.minimized {
                tracing::info!(
                    "Another instance is already running; ignoring background/minimized launch"
                );
                return Ok(());
            }
            // Normal launch while already running: wake the existing window
            // instead of creating a duplicate process.
            abdm_win::taskbar::allow_foreground();
            match abdm_win::single_instance::signal_wake(&wake_name, Duration::from_millis(1500)) {
                Ok(true) => tracing::info!("Another instance is already running; woke it"),
                Ok(false) => tracing::warn!(
                    "Another instance is already running but did not answer the wake signal"
                ),
                Err(e) => tracing::warn!(
                    "Another instance is already running; failed to signal wake: {e}"
                ),
            }
            return Ok(());
        }
        Err(e) => {
            tracing::warn!("Failed to acquire single-instance mutex: {e}");
            None
        }
    };
    let wake_event = match WakeEvent::create(&wake_name) {
        Ok(event) => Some(event),
        Err(e) => {
            tracing::warn!("Failed to create single-instance wake event: {e}");
            None
        }
    };

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?,
    );
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ABDM-rs")
            .with_inner_size(DEFAULT_WINDOW_SIZE)
            .with_min_inner_size(MIN_WINDOW_SIZE)
            // Branded app icon (tray, taskbar, title bars and dialogs all
            // inherit it from the root window). Without this eframe falls back
            // to the default egui "e" icon.
            .with_icon(app_icon()),
        // Never persist the OS window geometry: while the app lives in the
        // tray the window is minimized and reports a 0x0 inner size, which
        // eframe used to save and then restore as a tiny 64x64 window.
        persist_window: false,
        // Ignore any stale "window" entry saved by older builds (eframe still
        // loads it even when persist_window is off) and always start with a
        // sane size and OS-chosen position.
        window_builder: Some(Box::new(|mut builder| {
            builder.position = None;
            builder.inner_size = Some(egui::vec2(DEFAULT_WINDOW_SIZE[0], DEFAULT_WINDOW_SIZE[1]));
            builder.min_inner_size = Some(egui::vec2(MIN_WINDOW_SIZE[0], MIN_WINDOW_SIZE[1]));
            builder.maximized = None;
            builder.fullscreen = None;
            builder
        })),
        ..Default::default()
    };
    eframe::run_native(
        "abdm-rs",
        native_options,
        Box::new(move |cc| {
            let app = AbdmApp::new(cc, opts, rt, single_instance, wake_event)
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_engine_runs_without_ambient_tokio_reactor() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let paths = StoragePaths::new(tmp.path().join("data"));
        paths.ensure_dirs().unwrap();
        let settings = AppSettings::default();
        let proxy = ProxyData::default();

        let (manager, monitor) = init_engine(&rt, paths, &settings, &proxy).unwrap();
        assert_eq!(manager.queue_manager().get_all().len(), 1);
        monitor.stop();
        rt.block_on(manager.shutdown()).unwrap();
    }

    #[test]
    fn bundled_app_icon_decodes_as_square_256_png() {
        let icon = app_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        // Top-left corner of the rounded tile is transparent, the centre is opaque.
        assert_eq!(icon.rgba[3], 0);
        let centre = (128 * 256 + 128) * 4 + 3;
        assert_eq!(icon.rgba[centre], 255);
    }

    #[test]
    fn theme_and_language_preference_resolution() {
        assert_eq!(
            ThemePreference::from_id("system").resolve(Some(false)),
            AppThemeKind::Light
        );
        assert_eq!(
            ThemePreference::from_id("system").resolve(Some(true)),
            AppThemeKind::Dark
        );
        assert_eq!(
            LanguagePref::from_option(None).resolve(Some("zh-CN")),
            Locale::ZhCn
        );
        assert_eq!(
            LanguagePref::from_option(Some("en")).resolve(Some("zh-CN")),
            Locale::En
        );
    }

    #[test]
    fn single_instance_names_scope_per_data_dir() {
        let default_dir = abdm_core::default_app_data_dir();
        assert_eq!(instance_mutex_name(None), MUTEX_NAME);
        assert_eq!(instance_wake_name(None), WAKE_EVENT_NAME);
        assert_eq!(
            instance_mutex_name(Some(&default_dir)),
            MUTEX_NAME,
            "explicit default data dir must share the default instance lock"
        );
        assert_eq!(instance_wake_name(Some(&default_dir)), WAKE_EVENT_NAME);

        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let mutex_a = instance_mutex_name(Some(a.path()));
        let mutex_b = instance_mutex_name(Some(b.path()));
        assert_ne!(mutex_a, MUTEX_NAME);
        assert_ne!(mutex_a, mutex_b);
        assert_eq!(mutex_a, instance_mutex_name(Some(a.path())));
        assert_ne!(
            instance_wake_name(Some(a.path())),
            instance_wake_name(Some(b.path()))
        );
    }

    #[test]
    fn map_manager_event_forwards_completed_error_and_removed() {
        use abdm_core::{
            DownloadItem, DownloadItemContext, HttpDownloadCredentials, HttpDownloadItem,
        };
        let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new("https://example.com/file.zip"),
            42,
            "C:\\Downloads",
            "file.zip",
        ));
        let ctx = DownloadItemContext::default();

        match map_manager_event(DownloadManagerEvent::JobCompleted {
            item: item.clone(),
            context: ctx.clone(),
        }) {
            Some(crate::backend::UiIncomingEvent::DownloadCompleted { id, name, folder }) => {
                assert_eq!(id, 42);
                assert_eq!(name, "file.zip");
                assert_eq!(folder, "C:\\Downloads");
            }
            other => panic!("expected DownloadCompleted, got {other:?}"),
        }

        match map_manager_event(DownloadManagerEvent::JobError {
            item: item.clone(),
            context: ctx.clone(),
            reason: "connection reset".into(),
        }) {
            Some(crate::backend::UiIncomingEvent::DownloadError { name, reason }) => {
                assert_eq!(name, "file.zip");
                assert_eq!(reason, "connection reset");
            }
            other => panic!("expected DownloadError, got {other:?}"),
        }

        assert!(matches!(
            map_manager_event(DownloadManagerEvent::JobRemoved { item, context: ctx }),
            Some(crate::backend::UiIncomingEvent::DownloadRemoved { id: 42 })
        ));
    }
}
