use abdm_bridge::native_messaging::manifest::Browser;
use abdm_core::{ProxyConfig, ProxyMode, ProxyType, SpeedLimitMode};
use egui::RichText;

use super::{SettingsDraft, DEEPLINK_SCHEME, STARTUP_APP_NAME};
use crate::gui::widgets::{
    danger_outline_button, folder_picker_row_labeled, form_error_label, inline_banner,
    secondary_button, section_heading, status_badge,
};
use crate::i18n::{LanguagePref, Strings};
use crate::native_host::{
    install_native_messaging, query_all_manifest_statuses, uninstall_native_messaging,
};
use crate::theme::{ThemePalette, ThemePreference};

fn theme_pref_label(pref: ThemePreference, s: &Strings) -> &'static str {
    match pref {
        ThemePreference::System => s.common.theme_system,
        ThemePreference::Dark => s.common.theme_dark,
        ThemePreference::Light => s.common.theme_light,
        ThemePreference::Obsidian => s.common.theme_obsidian,
        ThemePreference::DeepOcean => s.common.theme_deep_ocean,
    }
}

pub(super) fn render_general_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    update_status: &str,
    update_busy: bool,
    s: &Strings,
    p: ThemePalette,
) {
    egui::Grid::new("set_gen_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .show(ui, |ui| {
            ui.label(s.settings.language);
            ui.vertical(|ui| {
                let current_lang = LanguagePref::from_option(draft.settings.language.as_deref());
                egui::ComboBox::from_id_salt("lang_combo")
                    .selected_text(current_lang.label(s))
                    .show_ui(ui, |ui| {
                        for pref in LanguagePref::ALL {
                            if ui
                                .selectable_label(current_lang == pref, pref.label(s))
                                .clicked()
                            {
                                draft.settings.language = pref.to_option();
                            }
                        }
                    });
                ui.label(RichText::new(s.settings.language_hint).small().color(p.muted));
            });
            ui.end_row();

            ui.label(s.settings.theme);
            ui.vertical(|ui| {
                let current_pref = ThemePreference::from_id(&draft.settings.theme);
                egui::ComboBox::from_id_salt("theme_combo")
                    .selected_text(theme_pref_label(current_pref, s))
                    .show_ui(ui, |ui| {
                        for pref in ThemePreference::ALL {
                            if ui
                                .selectable_label(current_pref == pref, theme_pref_label(pref, s))
                                .clicked()
                            {
                                draft.settings.theme = pref.id().to_string();
                            }
                        }
                    });
                ui.label(RichText::new(s.settings.theme_hint).small().color(p.muted));
            });
            ui.end_row();

            ui.label(s.settings.default_folder);
            ui.vertical(|ui| {
                folder_picker_row_labeled(
                    ui,
                    &mut draft.settings.default_download_folder,
                    310.0,
                    s.common.browse,
                    p,
                );
                ui.label(
                    RichText::new(s.settings.default_folder_hint)
                        .small()
                        .color(p.muted),
                );
            });
            ui.end_row();
        });

    ui.add_space(10.0);
    ui.checkbox(
        &mut draft.settings.show_download_progress_dialog,
        s.settings.show_progress_dialog,
    );
    ui.label(
        RichText::new(s.settings.show_progress_dialog_hint)
            .small()
            .color(p.muted),
    );
    ui.add_space(6.0);
    ui.checkbox(
        &mut draft.settings.use_average_speed,
        s.settings.use_average_speed,
    );
    ui.label(
        RichText::new(s.settings.use_average_speed_hint)
            .small()
            .color(p.muted),
    );

    ui.add_space(10.0);
    section_heading(ui, s.update.section_title, p);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(s.fmt_current_version(crate::updater::current_version()))
                .small()
                .color(p.on_surface),
        );
        let check_label = if update_busy {
            s.update.checking
        } else {
            s.update.check
        };
        if crate::gui::widgets::secondary_button_enabled(ui, check_label, !update_busy, p)
            .clicked()
        {
            draft.check_update_requested = true;
        }
    });
    ui.label(RichText::new(update_status).small().color(p.muted));
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.check_updates_on_startup,
        s.update.startup_check,
    );
    ui.label(
        RichText::new(s.update.startup_check_hint)
            .small()
            .color(p.muted),
    );
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.auto_download_updates,
        s.update.auto_download,
    );
    ui.label(
        RichText::new(s.update.auto_download_hint)
            .small()
            .color(p.muted),
    );
}

pub(super) fn render_download_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    egui::Grid::new("set_dl_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .show(ui, |ui| {
            ui.label(s.settings.max_concurrent);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.max_concurrent_downloads).range(1..=32),
            );
            ui.end_row();

            ui.label(s.settings.default_threads);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.thread_count).range(1..=32),
            );
            ui.end_row();
        });
    ui.add_space(10.0);
    ui.checkbox(
        &mut draft.settings.use_sparse_file_allocation,
        s.settings.sparse_file,
    );
    ui.label(RichText::new(s.settings.sparse_file_hint).small().color(p.muted));
    ui.add_space(6.0);
    ui.checkbox(
        &mut draft.settings.append_extension_to_incomplete_downloads,
        s.settings.incomplete_suffix,
    );
    ui.label(
        RichText::new(s.settings.incomplete_suffix_hint)
            .small()
            .color(p.muted),
    );
    ui.add_space(6.0);
    ui.checkbox(
        &mut draft.settings.dynamic_part_creation,
        s.settings.dynamic_part_split,
    );
    ui.label(
        RichText::new(s.settings.dynamic_part_split_hint)
            .small()
            .color(p.muted),
    );
    ui.add_space(6.0);
    ui.checkbox(
        &mut draft.settings.delete_local_file_by_default,
        s.settings.delete_file_by_default,
    );
    ui.label(
        RichText::new(s.settings.delete_file_by_default_hint)
            .small()
            .color(p.muted),
    );
}

pub(super) fn render_network_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    net_errors: &[&'static str],
    s: &Strings,
    p: ThemePalette,
) {
    egui::Grid::new("set_net_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .show(ui, |ui| {
            ui.label(s.settings.proxy_strategy);
            let mode = &mut draft.proxy.proxy_mode;
            egui::ComboBox::from_id_salt("proxy_mode_combo")
                .selected_text(match mode {
                    ProxyMode::Direct => s.settings.proxy_direct,
                    ProxyMode::UseSystem => s.settings.proxy_system,
                    ProxyMode::Manual => s.settings.proxy_manual,
                    ProxyMode::Pac => s.settings.proxy_pac,
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(mode, ProxyMode::Direct, s.settings.proxy_direct);
                    ui.selectable_value(mode, ProxyMode::UseSystem, s.settings.proxy_system);
                    ui.selectable_value(mode, ProxyMode::Manual, s.settings.proxy_manual);
                });
            ui.end_row();

            if draft.proxy.proxy_mode == ProxyMode::Manual {
                let cfg: &mut ProxyConfig = &mut draft.proxy.proxy_with_rules.proxy;
                ui.label(s.settings.proxy_type);
                egui::ComboBox::from_id_salt("proxy_type_combo")
                    .selected_text(match cfg.proxy_type {
                        ProxyType::Http => s.settings.proxy_http,
                        ProxyType::Socks => s.settings.proxy_socks5,
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut cfg.proxy_type, ProxyType::Http, s.settings.proxy_http);
                        ui.selectable_value(
                            &mut cfg.proxy_type,
                            ProxyType::Socks,
                            s.settings.proxy_socks5,
                        );
                    });
                ui.end_row();

                ui.label(s.settings.proxy_host_port);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut cfg.host).desired_width(220.0));
                    ui.label(":");
                    ui.add(egui::TextEdit::singleline(&mut draft.proxy_port_str).desired_width(70.0));
                });
                ui.end_row();
            }

            ui.label(s.settings.global_speed_limit);
            ui.horizontal(|ui| {
                let mut enabled = draft.settings.use_speed_limit != SpeedLimitMode::Disabled;
                if ui.checkbox(&mut enabled, s.settings.speed_limit_enable).changed() {
                    draft.settings.use_speed_limit = if enabled {
                        SpeedLimitMode::Enabled
                    } else {
                        SpeedLimitMode::Disabled
                    };
                }
                ui.add_sized(
                    [90.0, 24.0],
                    egui::DragValue::new(&mut draft.speed_limit_kbps).range(0..=1_000_000),
                );
                ui.label(s.settings.speed_limit_unit);
            });
            ui.end_row();

            ui.label(s.settings.max_retries);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.max_download_retry_count).range(0..=50),
            );
            ui.end_row();

            ui.label(s.settings.timeout_secs);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.request_timeout_secs).range(5..=600),
            );
            ui.end_row();

            ui.label(s.settings.user_agent);
            ui.add(
                egui::TextEdit::singleline(&mut draft.settings.user_agent)
                    .desired_width(320.0)
                    .hint_text(s.settings.user_agent_placeholder),
            );
            ui.end_row();
        });

    for err in net_errors {
        ui.add_space(4.0);
        form_error_label(ui, err, p);
    }

    ui.add_space(6.0);
    ui.checkbox(&mut draft.settings.ignore_ssl_certificates, s.settings.ignore_ssl);
    ui.label(RichText::new(s.settings.ignore_ssl_hint).small().color(p.muted));
}

pub(super) fn render_browser_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    live_port: u16,
    s: &Strings,
    p: ThemePalette,
) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut draft.settings.api_enabled, s.settings.browser_enable_bridge);
        if live_port > 0 {
            let txt = s.fmt_bridge_listening(live_port);
            status_badge(ui, true, &txt, &txt, p);
        } else {
            status_badge(
                ui,
                false,
                s.settings.browser_status_stopped,
                s.settings.browser_status_stopped,
                p,
            );
        }
    });

    ui.add_space(4.0);
    egui::Grid::new("set_br_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .show(ui, |ui| {
            ui.label(s.settings.browser_http_port);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.api_port).range(1024..=65535),
            );
            ui.end_row();

            ui.label(s.settings.browser_api_auth);
            ui.horizontal(|ui| {
                ui.checkbox(&mut draft.settings.api_auth_enabled, s.settings.browser_require_key);
                ui.add(
                    egui::TextEdit::singleline(&mut draft.settings.api_auth_key)
                        .password(true)
                        .desired_width(180.0),
                );
            });
            ui.end_row();

            ui.label(s.settings.browser_extra_ext_id);
            ui.add(
                egui::TextEdit::singleline(&mut draft.custom_extension_id)
                    .desired_width(280.0)
                    .hint_text(s.settings.browser_extra_ext_id_placeholder),
            );
            ui.end_row();
        });

    ui.add_space(10.0);
    section_heading(ui, s.settings.browser_native_heading, p);
    ui.label(RichText::new(s.settings.browser_native_hint).small().color(p.muted));
    ui.add_space(4.0);

    ui.horizontal(|ui| {
        let ext_id = (!draft.custom_extension_id.trim().is_empty())
            .then_some(draft.custom_extension_id.trim());
        let targets: [(&str, Vec<Browser>, &str); 3] = [
            (s.settings.browser_install_chrome, vec![Browser::Chrome], "Chrome"),
            (s.settings.browser_install_edge, vec![Browser::Edge], "Edge"),
            (
                s.settings.browser_install_all,
                Browser::ALL.to_vec(),
                s.fmt_browser_all_target(),
            ),
        ];
        for (btn_lbl, browsers, msg_lbl) in targets {
            if secondary_button(ui, btn_lbl, p).clicked() {
                draft.feedback = Some(match install_native_messaging(browsers, ext_id) {
                    Ok(_) => (true, s.fmt_native_host_installed(msg_lbl)),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
            }
        }
        if danger_outline_button(ui, s.settings.browser_uninstall_all, p).clicked() {
            draft.feedback = Some(match uninstall_native_messaging(Browser::ALL.to_vec()) {
                Ok(()) => (true, s.settings.browser_uninstalled_ok.to_string()),
                Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
            });
            draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
        }
    });

    if let Some((ok, msg)) = &draft.feedback {
        ui.add_space(6.0);
        let (fg, bg) = if *ok {
            (p.success, p.success_bg)
        } else {
            (p.error, p.error_bg)
        };
        inline_banner(ui, msg, fg, bg, fg.linear_multiply(0.45));
    }

    ui.add_space(6.0);
    for st in &draft.manifest_statuses {
        let ok = st.is_installed();
        let line = s.fmt_native_host_status(st.browser.display_name(), ok);
        let tip = format!("{}\n{}", st.registry_key, st.manifest_path.display());
        ui.horizontal(|ui| {
            status_badge(ui, ok, &line, &line, p);
        })
        .response
        .on_hover_text(tip);
    }
}

pub(super) fn render_windows_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    section_heading(ui, s.settings.windows_heading, p);
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.label(s.settings.windows_autostart);
        status_badge(
            ui,
            draft.auto_start_registered,
            s.settings.windows_autostart_enabled,
            s.settings.windows_autostart_disabled,
            p,
        );
        if draft.auto_start_registered {
            if danger_outline_button(ui, s.common.disable, p).clicked() {
                draft.feedback = Some(match abdm_win::startup::unregister(STARTUP_APP_NAME) {
                    Ok(_) => {
                        draft.auto_start_registered = false;
                        draft.settings.auto_start_on_boot = false;
                        (true, s.settings.windows_autostart_removed.to_string())
                    }
                    Err(e) => (false, e.to_string()),
                });
            }
        } else if secondary_button(ui, s.common.enable, p).clicked() {
            if let Ok(exe) = std::env::current_exe() {
                draft.feedback = Some(
                    match abdm_win::startup::register(STARTUP_APP_NAME, &exe, &["--background"]) {
                        Ok(()) => {
                            draft.auto_start_registered = true;
                            draft.settings.auto_start_on_boot = true;
                            (true, s.settings.windows_autostart_enabled.to_string())
                        }
                        Err(e) => (false, e.to_string()),
                    },
                );
            }
        }
    });
    ui.label(RichText::new(s.settings.windows_autostart_hint).small().color(p.muted));

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(s.settings.windows_deeplink);
        status_badge(
            ui,
            draft.deeplink_registered,
            s.settings.windows_deeplink_registered,
            s.settings.windows_deeplink_unregistered,
            p,
        );
        if draft.deeplink_registered {
            if danger_outline_button(ui, s.common.unregister, p).clicked() {
                draft.feedback = Some(match abdm_win::deeplink::unregister(DEEPLINK_SCHEME) {
                    Ok(_) => {
                        draft.deeplink_registered = false;
                        (true, s.settings.windows_deeplink_removed.to_string())
                    }
                    Err(e) => (false, e.to_string()),
                });
            }
        } else if secondary_button(ui, s.common.register, p).clicked() {
            if let Ok(exe) = std::env::current_exe() {
                draft.feedback = Some(
                    match abdm_win::deeplink::register(DEEPLINK_SCHEME, s.common.app_title, &exe) {
                        Ok(()) => {
                            draft.deeplink_registered = true;
                            (true, s.settings.windows_deeplink_installed.to_string())
                        }
                        Err(e) => (false, e.to_string()),
                    },
                );
            }
        }
    });
    ui.label(RichText::new(s.settings.windows_deeplink_hint).small().color(p.muted));
}
