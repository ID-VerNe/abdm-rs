mod tabs;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use abdm_bridge::native_messaging::manifest::ManifestStatus;
use abdm_core::{AppSettings, ProxyData, ProxyMode, ProxyStorage};
use egui::{RichText, Vec2};

use super::widgets::{
    build_http_config, dialog_screen_limit, inline_banner, modal_scrim, primary_button,
    secondary_button, secondary_button_enabled, tab_button,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::{LanguagePref, Strings};
use crate::native_host::query_all_manifest_statuses;
use crate::theme::ThemePreference;

pub(super) const STARTUP_APP_NAME: &str = "ABDM-rs";
pub(super) const DEEPLINK_SCHEME: &str = "abdm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gui) enum SettingsTab {
    General,
    Download,
    Network,
    Browser,
    Windows,
}

pub(super) struct SettingsDraft {
    pub tab: SettingsTab,
    pub settings: AppSettings,
    pub proxy: ProxyData,
    pub proxy_port_str: String,
    pub speed_limit_kbps: u64,
    pub custom_extension_id: String,
    pub manifest_statuses: Vec<ManifestStatus>,
    pub auto_start_registered: bool,
    pub deeplink_registered: bool,
    pub feedback: Option<(bool, String)>,
    pub check_update_requested: bool,
}

impl SettingsDraft {
    pub fn is_dirty(&self, live_settings: &AppSettings, live_proxy: &ProxyData) -> bool {
        let mut s_cmp = self.settings.clone();
        s_cmp.speed_limit = self.speed_limit_kbps.saturating_mul(1024);
        let port_dirty = self.proxy_port_str.trim()
            != live_proxy.proxy_with_rules.proxy.port.to_string();
        s_cmp != *live_settings || self.proxy != *live_proxy || port_dirty
    }

    pub fn validate_network(&self, s: &Strings) -> Vec<&'static str> {
        let mut errs = Vec::new();
        if self.proxy.proxy_mode == ProxyMode::Manual {
            if self.proxy.proxy_with_rules.proxy.host.trim().is_empty() {
                errs.push(s.settings.proxy_host_empty);
            }
            match self.proxy_port_str.trim().parse::<u16>() {
                Ok(p) if p > 0 => {}
                _ => errs.push(s.settings.proxy_port_invalid),
            }
        }
        errs
    }
}

impl AbdmApp {
    pub(super) fn open_settings_dialog(&mut self) {
        let manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
        let auto_start_registered = abdm_win::startup::is_enabled(STARTUP_APP_NAME).unwrap_or(false);
        let deeplink_registered =
            abdm_win::deeplink::is_registered(DEEPLINK_SCHEME).unwrap_or(false);
        let speed_limit_kbps = self.settings.speed_limit / 1024;
        self.settings_dialog = Some(SettingsDraft {
            tab: SettingsTab::General,
            settings: self.settings.clone(),
            proxy: self.proxy_data.clone(),
            proxy_port_str: self.proxy_data.proxy_with_rules.proxy.port.to_string(),
            speed_limit_kbps,
            custom_extension_id: String::new(),
            manifest_statuses,
            auto_start_registered,
            deeplink_registered,
            feedback: None,
            check_update_requested: false,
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
        let net_errors = draft.validate_network(s);
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut save_clicked = false;
        let mut apply_clicked = false;
        let update_state = self.update_state.lock().clone();
        let update_status = self.update_status_text(&update_state);
        let update_busy = update_state.is_busy();

        let limit = dialog_screen_limit(ctx);
        let dialog_w = 700.0_f32.min(limit.x);
        let dialog_h = 560.0_f32.min(limit.y);
        modal_scrim(ctx, p);

        egui::Window::new(s.settings.title)
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(true)
            .default_width(dialog_w)
            .default_height(dialog_h)
            .max_width(limit.x)
            .max_height(limit.y)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let tabs = [
                        (SettingsTab::General, s.settings.tab_general),
                        (SettingsTab::Download, s.settings.tab_download),
                        (SettingsTab::Network, s.settings.tab_network),
                        (SettingsTab::Browser, s.settings.tab_browser),
                        (SettingsTab::Windows, s.settings.tab_windows),
                    ];
                    for (tab, label) in tabs {
                        if tab_button(ui, label, draft.tab == tab, p).clicked() {
                            draft.tab = tab;
                        }
                    }
                });
                ui.separator();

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

                let scroll_max_h = (dialog_h - 140.0).max(140.0);
                egui::ScrollArea::vertical()
                    .max_height(scroll_max_h)
                    .show(ui, |ui| match draft.tab {
                        SettingsTab::General => tabs::render_general_tab(
                            ui,
                            &mut draft,
                            &update_status,
                            update_busy,
                            s,
                            p,
                        ),
                        SettingsTab::Download => tabs::render_download_tab(ui, &mut draft, s, p),
                        SettingsTab::Network => {
                            tabs::render_network_tab(ui, &mut draft, &net_errors, s, p);
                        }
                        SettingsTab::Browser => {
                            tabs::render_browser_tab(ui, &mut draft, live_port, s, p);
                        }
                        SettingsTab::Windows => tabs::render_windows_tab(ui, &mut draft, s, p),
                    });

                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    if let Some((ok, msg)) = &draft.feedback {
                        ui.label(
                            RichText::new(msg)
                                .small()
                                .color(if *ok { p.success } else { p.error }),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, s.settings.save, net_errors.is_empty(), p).clicked() {
                            save_clicked = true;
                        }
                        if secondary_button_enabled(
                            ui,
                            s.settings.apply,
                            net_errors.is_empty(),
                            p,
                        )
                        .clicked()
                        {
                            apply_clicked = true;
                        }
                        if secondary_button(ui, s.settings.cancel, p).clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            });

        let check_requested = draft.check_update_requested;
        draft.check_update_requested = false;

        // Cancel / window close discards the draft; Apply keeps editing; Save closes.
        let mut close_now = !keep_open || cancel_clicked;
        if !close_now && (save_clicked || apply_clicked) {
            let applied = self.apply_settings_draft(ctx, &mut draft, save_clicked);
            if applied && save_clicked {
                close_now = true;
            }
        }
        if check_requested {
            self.spawn_update_check(ctx);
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
        if !draft.validate_network(s).is_empty() {
            return false;
        }
        if draft.proxy.proxy_mode == ProxyMode::Manual {
            draft.proxy.proxy_with_rules.proxy.port =
                draft.proxy_port_str.trim().parse::<u16>().unwrap_or(2080);
        }
        draft.settings.speed_limit = draft.speed_limit_kbps.saturating_mul(1024);

        // Validate the HTTP client config before mutating any live state.
        let http_cfg = build_http_config(&draft.settings, &draft.proxy);
        if let Err(e) = self.manager.http_client().update_config(http_cfg) {
            draft.feedback = Some((false, s.fmt_invalid_proxy_config(&e.to_string())));
            return false;
        }

        let port_changed = draft.settings.api_port != self.settings.api_port
            || draft.settings.api_auth_enabled != self.settings.api_auth_enabled
            || draft.settings.api_auth_key != self.settings.api_auth_key;
        let enabled_changed = draft.settings.api_enabled != self.settings.api_enabled;

        self.settings = draft.settings.clone();
        self.proxy_data = draft.proxy.clone();
        *self.default_folder_shared.write() = self.settings.default_download_folder.clone();

        let new_theme_pref = ThemePreference::from_id(&self.settings.theme);
        self.apply_theme_pref(ctx, new_theme_pref, false);
        let new_lang_pref = LanguagePref::from_option(self.settings.language.as_deref());
        self.apply_language_pref(new_lang_pref, false);

        self.manager
            .update_settings(self.settings.to_download_settings());
        if let Some(mon) = &self.monitor {
            mon.set_use_average_speed(self.settings.use_average_speed);
        }
        if enabled_changed || port_changed {
            if self.settings.api_enabled {
                self.start_bridge_server();
            } else {
                self.stop_bridge_server();
            }
        }

        self.persist_settings();
        self.maybe_auto_download_update(ctx);
        let p_store = Arc::clone(&self.proxy_storage);
        let p_clone = self.proxy_data.clone();
        self.rt.spawn(async move {
            let _ = p_store.save(&p_clone).await;
        });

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
