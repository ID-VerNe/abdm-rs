mod about;
mod tabs;
mod transaction;
mod validation;

use std::sync::atomic::Ordering;

use abdm_bridge::native_messaging::manifest::ManifestStatus;
use abdm_core::{
    rebase_category_paths, AppSettings, AppSettingsStorage, ProxyData, ProxyRules, ProxyStorage,
};
use transaction::{ApplyBackend, ApplyFailure, ApplyStage};

use super::widgets::{
    build_http_config, inline_banner, primary_button, secondary_button, secondary_button_enabled,
    show_modal_window, tab_button, ModalWindowConfig,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::LanguagePref;
use crate::native_host::{query_all_extension_statuses, query_all_manifest_statuses};
use crate::theme::ThemePreference;

pub(super) const SETTINGS_MODAL_ID: &str = "abdm_settings_modal";

struct AppApplyBackend<'a> {
    app: &'a mut AbdmApp,
}

impl ApplyBackend for AppApplyBackend<'_> {
    fn sync_autostart(&mut self, enabled: bool) -> Result<(), String> {
        crate::autostart::sync(enabled)
    }

    fn save_settings(&mut self, settings: &AppSettings) -> Result<(), String> {
        self.app
            .rt
            .block_on(self.app.settings_storage.save(settings))
            .map_err(|e| e.to_string())
    }

    fn save_proxy(&mut self, proxy: &ProxyData) -> Result<(), String> {
        self.app
            .rt
            .block_on(self.app.proxy_storage.save(proxy))
            .map_err(|e| e.to_string())
    }

    fn update_http_config(&mut self, config: &abdm_engine::HttpClientConfig) -> Result<(), String> {
        self.app
            .manager
            .http_client()
            .update_config(config.clone())
            .map_err(|e| e.to_string())
    }
}

fn apply_failure_message(s: &crate::i18n::Strings, failure: ApplyFailure) -> String {
    match failure.stage {
        ApplyStage::Autostart => s.fmt_autostart_failed(&failure.detail),
        ApplyStage::SettingsSave | ApplyStage::ProxySave => {
            s.fmt_settings_save_failed(&failure.detail)
        }
        ApplyStage::HttpConfig => s.fmt_invalid_proxy_config(&failure.detail),
    }
}

pub(super) const DEEPLINK_SCHEME: &str = "abdm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gui) enum SettingsTab {
    General,
    Download,
    Network,
    Browser,
    Windows,
    About,
}

pub(super) struct SettingsDraft {
    pub tab: SettingsTab,
    pub settings: AppSettings,
    pub proxy: ProxyData,
    pub proxy_port_str: String,
    pub proxy_exclude_text: String,
    pub system_auto_config_url: Option<String>,
    pub speed_limit_kbps: u64,
    pub custom_extension_id: String,
    pub manifest_statuses: Vec<ManifestStatus>,
    pub extension_statuses: Vec<abdm_bridge::native_messaging::ExtensionRegistrationStatus>,
    pub deeplink_registered: bool,
    pub feedback: Option<(bool, String)>,
    pub check_update_requested: bool,
    pub open_per_host_rules_requested: bool,
}

impl SettingsDraft {
    pub fn is_dirty(&self, live_settings: &AppSettings, live_proxy: &ProxyData) -> bool {
        let mut s_cmp = self.settings.clone();
        s_cmp.speed_limit = self.speed_limit_kbps.saturating_mul(1024);
        let port_dirty =
            self.proxy_port_str.trim() != live_proxy.proxy_with_rules.proxy.port.to_string();
        let exclude_dirty = ProxyRules::from_whitespace_separated(&self.proxy_exclude_text)
            .exclude_url_patterns
            != live_proxy.proxy_with_rules.rules.exclude_url_patterns;
        s_cmp != *live_settings || self.proxy != *live_proxy || port_dirty || exclude_dirty
    }
}

impl AbdmApp {
    pub(super) fn open_settings_dialog(&mut self) {
        let manifest_statuses = match query_all_manifest_statuses() {
            Ok(statuses) => statuses,
            Err(e) => {
                tracing::warn!("Failed to query browser native-messaging manifest status: {e}");
                Vec::new()
            }
        };
        let extension_statuses = match query_all_extension_statuses() {
            Ok(statuses) => statuses,
            Err(e) => {
                tracing::warn!("Failed to query browser extension registration status: {e}");
                Vec::new()
            }
        };
        let deeplink_registered = match abdm_win::deeplink::is_registered(DEEPLINK_SCHEME) {
            Ok(registered) => registered,
            Err(e) => {
                tracing::warn!("Failed to query deeplink registration status: {e}");
                false
            }
        };
        let system_auto_config_url = match abdm_win::proxy::read_system_proxy() {
            Ok(sys) => sys.auto_config_url,
            Err(e) => {
                tracing::warn!("Failed to read Windows system proxy settings: {e}");
                None
            }
        };
        // Sub-KB persisted limits round up to 1 KB/s in the UI so opening the dialog
        // never blocks saving on a value the original app accepted.
        let speed_limit_kbps = if self.settings.speed_limit == 0 {
            0
        } else {
            (self.settings.speed_limit / 1024).max(1)
        };
        self.settings_dialog = Some(SettingsDraft {
            tab: SettingsTab::General,
            settings: self.settings.clone(),
            proxy: self.proxy_data.clone(),
            proxy_port_str: self.proxy_data.proxy_with_rules.proxy.port.to_string(),
            proxy_exclude_text: self
                .proxy_data
                .proxy_with_rules
                .rules
                .to_whitespace_separated(),
            system_auto_config_url,
            speed_limit_kbps,
            custom_extension_id: String::new(),
            manifest_statuses,
            extension_statuses,
            deeplink_registered,
            feedback: None,
            check_update_requested: false,
            open_per_host_rules_requested: false,
        });
    }

    pub(super) fn render_settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.settings_dialog.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let live_port = self.active_bridge_port.load(Ordering::Relaxed);
        let dirty = draft.is_dirty(&self.settings, &self.proxy_data);
        let validation = draft.validate(s);
        let form_valid = validation.is_valid();
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut save_clicked = false;
        let mut apply_clicked = false;
        let mut about_close_clicked = false;
        let update_state = self.updater.current_state();
        let update_status = self.update_status_text(&update_state);
        let update_busy = update_state.is_busy();
        let about_icon = self.about_icon.clone();
        let logs_dir = self.logs_dir.clone();

        let mut focus_host = std::mem::take(&mut self.modal_focus);
        show_modal_window(
            ctx,
            &mut focus_host,
            ModalWindowConfig {
                id: egui::Id::new(SETTINGS_MODAL_ID),
                title: s.settings.title,
                default_width: 700.0,
                default_height: Some(500.0),
                resizable: false,
                order: egui::Order::Middle,
                render_scrim: true,
                interactive: true,
            },
            &mut keep_open,
            p,
            |ui, focus| {
                // Top and bottom panels keep the tab bar and actions anchored while
                // the central scroll viewport fills the remaining space, so switching
                // tabs or showing feedback never resizes/jumps the dialog.
                egui::TopBottomPanel::top("settings_tabs_panel")
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            let tabs = [
                                (SettingsTab::General, s.settings.tab_general),
                                (SettingsTab::Download, s.settings.tab_download),
                                (SettingsTab::Network, s.settings.tab_network),
                                (SettingsTab::Browser, s.settings.tab_browser),
                                (SettingsTab::Windows, s.settings.tab_windows),
                                (SettingsTab::About, s.settings.tab_about),
                            ];
                            for (tab, label) in tabs {
                                let resp = tab_button(ui, label, draft.tab == tab, p);
                                if draft.tab == tab {
                                    focus.set_initial_focus_response(&resp);
                                }
                                if resp.clicked() && draft.tab != tab {
                                    draft.tab = tab;
                                    draft.feedback = None;
                                }
                            }
                        });
                        ui.separator();
                    });

                egui::TopBottomPanel::bottom("settings_footer_panel")
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| {
                        if let Some((ok, msg)) = &draft.feedback {
                            let (fg, bg) = if *ok {
                                (p.success, p.success_bg)
                            } else {
                                (p.error, p.error_bg)
                            };
                            let text = msg.clone();
                            ui.add_space(6.0);
                            inline_banner(ui, &text, fg, bg, fg.linear_multiply(0.45));
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if draft.tab == SettingsTab::About {
                                        if primary_button(ui, s.about.close, true, p).clicked() {
                                            about_close_clicked = true;
                                        }
                                    } else {
                                        if primary_button(ui, s.settings.save, form_valid, p)
                                            .clicked()
                                        {
                                            save_clicked = true;
                                        }
                                        if secondary_button_enabled(
                                            ui,
                                            s.settings.apply,
                                            form_valid,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            apply_clicked = true;
                                        }
                                        if secondary_button(ui, s.settings.cancel, p).clicked() {
                                            cancel_clicked = true;
                                        }
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                    });

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| {
                        if dirty {
                            inline_banner(
                                ui,
                                s.settings.unsaved_banner,
                                p.warning,
                                p.warning_bg,
                                p.warning.linear_multiply(0.45),
                            );
                            ui.add_space(4.0);
                        }

                        egui::ScrollArea::vertical()
                            .id_salt(("settings_tab_scroll", draft.tab as u8))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                match draft.tab {
                                    SettingsTab::General => tabs::render_general_tab(
                                        ui,
                                        &mut draft,
                                        validation.folder_error,
                                        &validation.sound_errors,
                                        &update_status,
                                        update_busy,
                                        s,
                                        p,
                                    ),
                                    SettingsTab::Download => {
                                        tabs::render_download_tab(ui, &mut draft, s, p);
                                    }
                                    SettingsTab::Network => {
                                        tabs::render_network_tab(
                                            ui,
                                            &mut draft,
                                            &validation.proxy_errors,
                                            validation.speed_error,
                                            s,
                                            p,
                                        );
                                    }
                                    SettingsTab::Browser => {
                                        tabs::render_browser_tab(ui, &mut draft, live_port, s, p);
                                    }
                                    SettingsTab::Windows => {
                                        tabs::render_windows_tab(ui, &mut draft, s, p);
                                    }
                                    SettingsTab::About => about::render_about_tab(
                                        ui,
                                        &mut draft,
                                        &about_icon,
                                        &logs_dir,
                                        s,
                                        p,
                                    ),
                                }
                                ui.add_space(8.0);
                            });
                    });
            },
        );
        self.modal_focus = focus_host;

        let check_requested = draft.check_update_requested;
        draft.check_update_requested = false;
        let open_host_rules_requested = draft.open_per_host_rules_requested;
        draft.open_per_host_rules_requested = false;

        // Cancel / window close discards the draft; Apply keeps editing; Save closes.
        // The read-only About tab closes directly via its single Close button.
        let mut close_now = !keep_open || cancel_clicked || about_close_clicked;
        if !close_now && (save_clicked || apply_clicked) {
            let applied = self.apply_settings_draft(ctx, &mut draft, save_clicked);
            if applied && save_clicked {
                close_now = true;
            }
        }
        if check_requested {
            self.spawn_update_check(ctx);
        }
        if open_host_rules_requested {
            self.open_per_host_rules_dialog(None);
        }
        if !close_now {
            self.settings_dialog = Some(draft);
        }
    }

    /// Applies the current draft to the live app. Returns `true` when applied.
    /// Validation or proxy-config errors are surfaced through `draft.feedback`
    /// and leave live state untouched.
    fn apply_settings_draft(
        &mut self,
        ctx: &egui::Context,
        draft: &mut SettingsDraft,
        save: bool,
    ) -> bool {
        let s = self.strings;
        let validation = draft.validate(s);
        if !validation.is_valid() {
            if let Some(err) = validation.first_error() {
                draft.feedback = Some((false, err.to_string()));
            }
            return false;
        }
        draft.normalize();

        // 1. Validate everything that can fail without side effects first.
        let http_cfg = build_http_config(&draft.settings, &draft.proxy);
        if let Err(e) = abdm_engine::HttpDownloaderClient::validate_config(&http_cfg) {
            draft.feedback = Some((false, s.fmt_invalid_proxy_config(&e.to_string())));
            return false;
        }

        // 2. Persist and project side effects. Any failure rolls back earlier
        //    external effects so the dialog never reports success on partial
        //    state (registry entry, settings.json, proxy.json, live client).
        let old_settings = self.settings.clone();
        let old_proxy = self.proxy_data.clone();

        let mut backend = AppApplyBackend { app: self };
        if let Err(failure) = transaction::apply_transaction(
            &mut backend,
            &old_settings,
            &old_proxy,
            &draft.settings,
            &draft.proxy,
            &http_cfg,
        ) {
            tracing::warn!(?failure, "Failed to apply settings changes");
            let msg = apply_failure_message(self.strings, failure);
            draft.feedback = Some((false, msg));
            return false;
        }
        tracing::info!(save = save, "Applied settings changes");

        let port_changed = draft.settings.api_port != old_settings.api_port;
        let enabled_changed = draft.settings.api_enabled != old_settings.api_enabled;

        self.settings = draft.settings.clone();
        self.proxy_data = draft.proxy.clone();
        self.updater.update_proxy(self.proxy_data.to_strategy());
        self.updater
            .update_download_settings(self.settings.to_download_settings());
        self.updater
            .update_schedule(crate::updater::UpdateSchedule::from_settings(
                &self.settings,
            ));
        if !old_settings.check_updates_on_startup && self.settings.check_updates_on_startup {
            self.update_startup_due_at =
                Some(std::time::Instant::now() + crate::updater::STARTUP_CHECK_DELAY);
        }
        *self.default_folder_shared.write() = self.settings.default_download_folder.clone();
        if old_settings.default_download_folder != self.settings.default_download_folder {
            let rebased = {
                let mut cats = self.categories.write();
                rebase_category_paths(
                    &mut cats,
                    &old_settings.default_download_folder,
                    &self.settings.default_download_folder,
                )
            };
            if rebased > 0 {
                tracing::info!(
                    categories = rebased,
                    folder = %self.settings.default_download_folder,
                    "Rebased category folders onto new default save location"
                );
                self.persist_categories();
            }
        }

        let new_theme_pref = ThemePreference::from_id(&self.settings.theme);
        self.apply_theme_pref(ctx, new_theme_pref, false);
        let new_lang_pref = LanguagePref::from_option(self.settings.language.as_deref());
        self.apply_language_pref(new_lang_pref, false);

        self.manager
            .update_settings(self.settings.to_download_settings());
        if let Some(mon) = &self.monitor {
            mon.set_use_average_speed(self.settings.use_average_speed);
        }
        let bridge_error = if enabled_changed
            || port_changed
            || (self.settings.api_enabled && self.active_bridge_port.load(Ordering::Relaxed) == 0)
        {
            if self.settings.api_enabled {
                self.start_bridge_server()
            } else {
                self.stop_bridge_server();
                None
            }
        } else {
            None
        };

        self.maybe_auto_download_update(ctx);

        if let Some(err) = bridge_error {
            // Persisted settings are valid, but the requested port could not
            // be bound; keep the dialog open so the user can pick another one.
            draft.feedback = Some((false, s.fmt_bridge_start_failed(&err)));
            return false;
        }

        let msg = if save {
            s.toast.settings_saved
        } else {
            s.toast.settings_applied
        };
        draft.feedback = Some((true, msg.to_string()));
        self.set_toast(ToastKind::Success, msg);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft_for(
        settings: &AppSettings,
        proxy: &ProxyData,
        speed_limit_kbps: u64,
    ) -> SettingsDraft {
        SettingsDraft {
            tab: SettingsTab::General,
            settings: settings.clone(),
            proxy: proxy.clone(),
            proxy_port_str: proxy.proxy_with_rules.proxy.port.to_string(),
            proxy_exclude_text: proxy.proxy_with_rules.rules.to_whitespace_separated(),
            system_auto_config_url: None,
            speed_limit_kbps,
            custom_extension_id: String::new(),
            manifest_statuses: Vec::new(),
            extension_statuses: Vec::new(),
            deeplink_registered: false,
            feedback: None,
            check_update_requested: false,
            open_per_host_rules_requested: false,
        }
    }

    #[test]
    fn draft_is_clean_for_matching_settings_and_kbps_representation() {
        let settings = AppSettings {
            speed_limit: 2048,
            api_port: 15152,
            ..Default::default()
        };
        let proxy = ProxyData::default();
        let draft = draft_for(&settings, &proxy, 2);
        assert!(!draft.is_dirty(&settings, &proxy));

        // The persisted byte value can differ from the draft's rounding to KB/s
        // as long as the UI value matches after conversion.
        let mut draft = draft_for(&settings, &proxy, 2);
        draft.settings.speed_limit = 1;
        assert!(!draft.is_dirty(&settings, &proxy));

        // Whitespace around the port string is ignored.
        let mut draft = draft_for(&settings, &proxy, 2);
        draft.proxy_port_str = format!("  {}  ", proxy.proxy_with_rules.proxy.port);
        assert!(!draft.is_dirty(&settings, &proxy));

        // Equivalent exclusion-rule whitespace is not considered dirty.
        let mut proxy_with_rules = ProxyData::default();
        proxy_with_rules.proxy_with_rules.rules.exclude_url_patterns =
            vec!["localhost".to_string(), "*.local".to_string()];
        let mut draft = draft_for(&settings, &proxy_with_rules, 2);
        draft.proxy_exclude_text = "  localhost   *.local ".to_string();
        assert!(!draft.is_dirty(&settings, &proxy_with_rules));
        draft.proxy_exclude_text = "localhost".to_string();
        assert!(draft.is_dirty(&settings, &proxy_with_rules));
    }

    #[test]
    fn draft_detects_speed_port_settings_and_proxy_changes() {
        let settings = AppSettings {
            speed_limit: 2048,
            ..Default::default()
        };
        let proxy = ProxyData::default();

        let draft = draft_for(&settings, &proxy, 3);
        assert!(draft.is_dirty(&settings, &proxy));

        let mut draft = draft_for(&settings, &proxy, 2);
        draft.proxy_port_str = "15153".into();
        assert!(draft.is_dirty(&settings, &proxy));

        let mut draft = draft_for(&settings, &proxy, 2);
        draft.settings.max_concurrent_downloads =
            draft.settings.max_concurrent_downloads.max(2) + 1;
        assert!(draft.is_dirty(&settings, &proxy));

        let mut draft = draft_for(&settings, &proxy, 2);
        draft.proxy.proxy_mode = abdm_core::ProxyMode::UseSystem;
        assert!(draft.is_dirty(&settings, &proxy));
    }
}
