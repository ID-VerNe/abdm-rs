mod add_download_dialog;
mod category_dialog;
mod download_table;
mod progress_dialog;
mod queue_dialog;
mod settings_dialog;
mod sidebar;
mod state;
mod status_bar;
mod toolbar;
mod tray;
mod update_banner;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

use abdm_bridge::http_server::{IntegrationServer, IntegrationServerHandle, IntegrationSettings};
use abdm_core::{
    default_categories, AppSettings, AppSettingsStorage, Category, CategoryStorage, DownloadId,
    FileAppSettingsStorage, FileCategoryStorage, FileProxyStorage, ProxyData, ProxyStorage,
    StoragePaths, TransactionalFileSaver,
};
use abdm_engine::{DownloadManager, DownloadManagerConfig, DownloadMonitor, MonitorSnapshot};
use abdm_win::appearance::{is_system_dark_mode, system_locale};
use abdm_win::keep_awake::KeepAwakeGuard;
use abdm_win::single_instance::SingleInstanceGuard;
use abdm_win::tray::{TrayCommand, TrayIcon};
use eframe::egui;
use parking_lot::{Mutex, RwLock};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::backend::{AddDownloadPrefill, AppIntegrationBackend, UiEventQueue};
use crate::i18n::{LanguagePref, Locale, Strings};
use crate::theme::{
    apply_theme, configure_windows_fonts, AppThemeKind, ThemePalette, ThemePreference,
};
use crate::updater;
use crate::view_model::{SidebarFilter, SortColumn, SortOrder};
use add_download_dialog::{AddDialogState, AddDialogWindowMeta};
use category_dialog::CategoryDialogState;
use download_table::DeleteConfirmState;
use progress_dialog::ProgressWindowMeta;
use queue_dialog::QueueDialogState;
use settings_dialog::{SettingsDraft, SettingsTab};
use widgets::build_http_config;

const MUTEX_NAME: &str = "ABDM-rs-SingleInstance";
const DEFAULT_WINDOW_SIZE: [f32; 2] = [1160.0, 700.0];
const MIN_WINDOW_SIZE: [f32; 2] = [820.0, 500.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastKind {
    Info,
    Success,
    Error,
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
    proxy_storage: Arc<FileProxyStorage>,
    settings: AppSettings,
    proxy_data: ProxyData,
    categories: Arc<RwLock<Vec<Category>>>,
    item_categories: Arc<RwLock<HashMap<DownloadId, i64>>>,
    default_folder_shared: Arc<RwLock<String>>,
    ui_events: UiEventQueue,
    active_bridge_port: Arc<AtomicU16>,
    bridge_handle: Option<IntegrationServerHandle>,
    backend: Arc<AppIntegrationBackend>,
    running_queues: HashSet<i64>,
    queue_start_rx: mpsc::UnboundedReceiver<i64>,
    _single_instance: Option<SingleInstanceGuard>,
    keep_awake: Option<KeepAwakeGuard>,

    palette: ThemePalette,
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
    selected_id: Option<DownloadId>,
    scroll_to_selected: bool,
    snapshot: MonitorSnapshot,
    open_progress_windows: HashSet<DownloadId>,
    pending_progress_opens: HashMap<DownloadId, std::time::Instant>,
    progress_window_meta: ProgressWindowMeta,
    update_state: updater::SharedUpdateState,
    update_dismissed_version: Option<String>,
    add_dialog: Option<AddDialogState>,
    add_dialog_window: AddDialogWindowMeta,
    focus_add_dialog_frames: u8,
    settings_dialog: Option<SettingsDraft>,
    queue_dialog: Option<QueueDialogState>,
    category_dialog: Option<CategoryDialogState>,
    delete_confirm: Option<DeleteConfirmState>,
    toast: Option<(ToastKind, String, std::time::Instant)>,
    port_override: Option<u16>,
    shutdown_done: bool,
    tray_icon: Option<TrayIcon>,
    tray_init_attempted: bool,
    tray_commands: Arc<Mutex<Vec<TrayCommand>>>,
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
    ) -> anyhow::Result<Self> {
        configure_windows_fonts(&cc.egui_ctx);

        let single_instance = match SingleInstanceGuard::try_acquire(MUTEX_NAME) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                tracing::warn!("Another abdm-rs instance appears to be running");
                None
            }
            Err(e) => {
                tracing::warn!("Failed to acquire single-instance mutex: {e}");
                None
            }
        };

        let storage_paths = match &opts.data_dir {
            Some(d) => StoragePaths::new(d),
            None => StoragePaths::default_paths(),
        };
        storage_paths.ensure_dirs()?;

        let saver = TransactionalFileSaver::new();
        let settings_storage = Arc::new(FileAppSettingsStorage::new(
            storage_paths.app_settings_file(),
            saver.clone(),
        ));
        let category_storage = Arc::new(FileCategoryStorage::new(
            storage_paths.categories_file(),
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
        // Keep the Windows "Run" entry aligned with the saved preference
        // (repairs a moved portable exe / drops stale entries on upgrades).
        crate::autostart::reconcile(settings.auto_start_on_boot);
        let proxy_data = rt.block_on(proxy_storage.load()).unwrap_or_else(|e| {
            tracing::warn!("Failed to load proxy settings, using defaults: {e}");
            ProxyData::default()
        });

        let categories_vec = rt.block_on(async {
            if category_storage.is_categories_set().await {
                category_storage.get_categories().await.unwrap_or_default()
            } else {
                let defaults = default_categories(Path::new(&settings.default_download_folder));
                let _ = category_storage.set_categories(&defaults).await;
                defaults
            }
        });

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

        let (queue_start_tx, queue_start_rx) = mpsc::unbounded_channel();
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
            .with_category_storage(Arc::clone(&category_storage) as Arc<dyn CategoryStorage>)
            .with_queue_start_sender(queue_start_tx),
        );

        let theme_pref = ThemePreference::from_id(&settings.theme);
        let current_theme = theme_pref.resolve(is_system_dark_mode());
        let palette = apply_theme(&cc.egui_ctx, current_theme);

        let lang_pref = LanguagePref::from_option(settings.language.as_deref());
        let locale = lang_pref.resolve(system_locale().as_deref());
        let strings = locale.strings();

        let tray_commands: Arc<Mutex<Vec<TrayCommand>>> = Arc::new(Mutex::new(Vec::new()));

        let mut app = Self {
            rt,
            manager,
            monitor: Some(monitor),
            settings_storage,
            category_storage,
            proxy_storage,
            settings,
            proxy_data,
            categories,
            item_categories,
            default_folder_shared,
            ui_events,
            active_bridge_port,
            bridge_handle: None,
            backend,
            running_queues: HashSet::new(),
            queue_start_rx,
            _single_instance: single_instance,
            keep_awake: None,
            palette,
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
            selected_id: None,
            scroll_to_selected: false,
            snapshot: MonitorSnapshot::default(),
            open_progress_windows: HashSet::new(),
            pending_progress_opens: HashMap::new(),
            progress_window_meta: ProgressWindowMeta::default(),
            update_state: Arc::new(Mutex::new(updater::UpdateState::Idle)),
            update_dismissed_version: None,
            add_dialog: None,
            add_dialog_window: AddDialogWindowMeta::default(),
            focus_add_dialog_frames: 0,
            settings_dialog: None,
            queue_dialog: None,
            category_dialog: None,
            delete_confirm: None,
            toast: None,
            port_override: opts.port_override,
            shutdown_done: false,
            tray_icon: None,
            tray_init_attempted: false,
            tray_commands,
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
        if app.settings.check_updates_on_startup {
            app.spawn_update_check(&cc.egui_ctx);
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
            let _ = storage.set_categories(&cats).await;
        });
    }

    pub(super) fn apply_theme_pref(&mut self, ctx: &egui::Context, pref: ThemePreference, persist: bool) {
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

    pub(super) fn spawn_start(&self, id: DownloadId) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            if let Err(e) = mgr.start(id).await {
                ui_events.push(crate::backend::UiIncomingEvent::StatusMessage(format!("{e}")));
            }
        });
    }

    pub(super) fn spawn_resume(&self, id: DownloadId) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            if let Err(e) = mgr.resume(id).await {
                ui_events.push(crate::backend::UiIncomingEvent::StatusMessage(format!("{e}")));
            }
        });
    }

    pub(super) fn spawn_pause(&self, id: DownloadId) {
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            if let Err(e) = mgr.pause(id).await {
                ui_events.push(crate::backend::UiIncomingEvent::StatusMessage(format!("{e}")));
            }
        });
    }

    pub(super) fn start_bridge_server(&mut self) -> Option<String> {
        self.stop_bridge_server();
        let port = self.port_override.unwrap_or(self.settings.api_port);
        let api_settings =
            if self.settings.api_auth_enabled && !self.settings.api_auth_key.trim().is_empty() {
                IntegrationSettings::with_api_key(port, self.settings.api_auth_key.clone(), true)
            } else {
                if self.settings.api_auth_enabled {
                    tracing::warn!("API key auth requested but key is blank; starting bridge without auth");
                }
                IntegrationSettings::new(port)
            };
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
                self.set_toast(ToastKind::Error, format!(":{port} — {e}"));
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

    fn perform_shutdown(&mut self) {
        if self.shutdown_done {
            return;
        }
        self.shutdown_done = true;
        drop(self.tray_icon.take());
        self.stop_bridge_server();
        if let Some(monitor) = self.monitor.take() {
            monitor.stop();
        }
        let _ = self.rt.block_on(self.manager.shutdown());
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
        self.tick_queues();
        self.update_keep_awake();

        let rows = self.build_rows();
        let selected_row = self
            .selected_id
            .and_then(|id| rows.iter().find(|r| r.id == id))
            .cloned();

        self.handle_shortcuts(ctx, &rows, selected_row.as_ref());

        self.render_toolbar(ctx, selected_row.as_ref());
        self.render_status_bar(ctx, rows.len());
        self.render_sidebar(ctx, &rows);
        self.render_table(ctx, &rows);

        self.render_add_download_dialog(ctx);
        self.render_progress_windows(ctx);
        self.render_settings_window(ctx);
        self.render_queue_dialog(ctx);
        self.render_category_dialog(ctx);
        self.render_delete_confirm(ctx);

        let add_needs_fast_repaint = self
            .add_dialog
            .as_ref()
            .is_some_and(|d| d.needs_fast_repaint());
        let repaint_interval = if self.snapshot.active_count > 0
            || add_needs_fast_repaint
            || !self.pending_progress_opens.is_empty()
        {
            Duration::from_millis(120)
        } else {
            Duration::from_millis(750)
        };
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
            builder.inner_size = Some(egui::vec2(
                DEFAULT_WINDOW_SIZE[0],
                DEFAULT_WINDOW_SIZE[1],
            ));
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
            let app = AbdmApp::new(cc, opts, rt)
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
}
