//! Settings tab content, ordered by task frequency and cognitive grouping:
//! primary/identity settings first, frequent behavior next, advanced or
//! destructive options last.

use abdm_bridge::native_messaging::manifest::Browser;
use abdm_core::{ProxyConfig, ProxyMode, ProxyType, SpeedLimitMode};
use egui::RichText;

use super::{SettingsDraft, DEEPLINK_SCHEME};
use crate::gui::widgets::{
    card_frame, danger_outline_button, folder_picker_row_labeled, form_error_label, secondary_button,
    section_heading, status_badge,
};
use crate::i18n::{LanguagePref, Strings};
use crate::native_host::{
    install_native_messaging, query_all_manifest_statuses, uninstall_native_messaging,
};
use crate::theme::{ThemePalette, ThemePreference};

/// Vertical breathing room between two section groups.
const SECTION_GAP: f32 = 14.0;
/// Vertical gap between tightly related controls inside one group.
const ITEM_GAP: f32 = 6.0;

fn theme_pref_label(pref: ThemePreference, s: &Strings) -> &'static str {
    match pref {
        ThemePreference::System => s.common.theme_system,
        ThemePreference::Dark => s.common.theme_dark,
        ThemePreference::Light => s.common.theme_light,
        ThemePreference::Obsidian => s.common.theme_obsidian,
        ThemePreference::DeepOcean => s.common.theme_deep_ocean,
    }
}

fn hint_label(ui: &mut egui::Ui, text: &str, p: ThemePalette) {
    ui.add(egui::Label::new(RichText::new(text).small().color(p.muted)).wrap());
}

pub(super) fn render_general_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    folder_error: Option<&str>,
    update_status: &str,
    update_busy: bool,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Identity & visibility: what the app looks like — instant feedback.
    section_heading(ui, s.settings.section_appearance, p);
    egui::Grid::new("set_gen_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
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
                hint_label(ui, s.settings.language_hint, p);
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
                hint_label(ui, s.settings.theme_hint, p);
            });
            ui.end_row();
        });

    // 2. Where downloaded files land.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_location, p);
    folder_picker_row_labeled(
        ui,
        &mut draft.settings.default_download_folder,
        320.0,
        s.common.browse,
        p,
    );
    hint_label(ui, s.settings.default_folder_hint, p);
    if let Some(err) = folder_error {
        ui.add_space(4.0);
        form_error_label(ui, err, p);
    }

    // 3. Startup behavior: follows the same Save/Apply/Cancel contract as
    //    every other preference instead of mutating the registry immediately.
    #[cfg(windows)]
    {
        ui.add_space(SECTION_GAP);
        section_heading(ui, s.settings.section_startup, p);
        ui.checkbox(
            &mut draft.settings.auto_start_on_boot,
            s.settings.windows_autostart,
        );
        hint_label(ui, s.settings.windows_autostart_hint, p);
    }

    // 4. Download-time feedback: windows and ETA display.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_display, p);
    ui.checkbox(
        &mut draft.settings.show_download_progress_dialog,
        s.settings.show_progress_dialog,
    );
    hint_label(ui, s.settings.show_progress_dialog_hint, p);
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.use_average_speed,
        s.settings.use_average_speed,
    );
    hint_label(ui, s.settings.use_average_speed_hint, p);

    // 5. Maintenance: software updates last.
    ui.add_space(SECTION_GAP);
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
    hint_label(ui, update_status, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.check_updates_on_startup,
        s.update.startup_check,
    );
    hint_label(ui, s.update.startup_check_hint, p);
    ui.horizontal(|ui| {
        ui.label(s.update.check_interval);
        ui.add_sized(
            [90.0, 24.0],
            egui::DragValue::new(&mut draft.settings.update_check_interval_hours)
                .range(
                    abdm_core::settings::UPDATE_CHECK_INTERVAL_HOURS_MIN
                        ..=abdm_core::settings::UPDATE_CHECK_INTERVAL_HOURS_MAX,
                )
                .speed(1.0),
        );
    });
    hint_label(ui, s.update.check_interval_hint, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.auto_download_updates,
        s.update.auto_download,
    );
    hint_label(ui, s.update.auto_download_hint, p);
    ui.horizontal(|ui| {
        ui.label(s.update.download_throttle);
        ui.add_sized(
            [90.0, 24.0],
            egui::DragValue::new(&mut draft.settings.update_download_throttle_hours)
                .range(
                    abdm_core::settings::UPDATE_DOWNLOAD_THROTTLE_HOURS_MIN
                        ..=abdm_core::settings::UPDATE_DOWNLOAD_THROTTLE_HOURS_MAX,
                )
                .speed(1.0),
        );
    });
    hint_label(ui, s.update.download_throttle_hint, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.auto_restart_after_update,
        s.update.auto_restart,
    );
    hint_label(ui, s.update.auto_restart_hint, p);
}

pub(super) fn render_download_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Throughput: how many files/connections run in parallel.
    section_heading(ui, s.settings.section_concurrency, p);
    egui::Grid::new("set_dl_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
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
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.dynamic_part_creation,
        s.settings.dynamic_part_split,
    );
    hint_label(ui, s.settings.dynamic_part_split_hint, p);

    // 2. On-disk behavior while a file is being written.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_file_handling, p);
    ui.checkbox(
        &mut draft.settings.use_sparse_file_allocation,
        s.settings.sparse_file,
    );
    hint_label(ui, s.settings.sparse_file_hint, p);
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.append_extension_to_incomplete_downloads,
        s.settings.incomplete_suffix,
    );
    hint_label(ui, s.settings.incomplete_suffix_hint, p);

    // 3. Destructive default last, so it is never mistaken for a safe toggle.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_deletion, p);
    ui.checkbox(
        &mut draft.settings.delete_local_file_by_default,
        s.settings.delete_file_by_default,
    );
    hint_label(ui, s.settings.delete_file_by_default_hint, p);
}

pub(super) fn render_network_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    net_errors: &[&'static str],
    speed_error: Option<&str>,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Connectivity first: without the right proxy nothing else matters.
    section_heading(ui, s.settings.section_proxy, p);
    egui::Grid::new("set_net_proxy_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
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
                    ui.selectable_value(mode, ProxyMode::Pac, s.settings.proxy_pac);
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
                        ui.selectable_value(
                            &mut cfg.proxy_type,
                            ProxyType::Http,
                            s.settings.proxy_http,
                        );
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

                ui.label(s.settings.proxy_auth);
                let mut auth_enabled = cfg.username.is_some() || cfg.password.is_some();
                if ui
                    .checkbox(&mut auth_enabled, s.settings.proxy_use_auth)
                    .changed()
                {
                    if auth_enabled {
                        cfg.username.get_or_insert_with(String::new);
                        cfg.password.get_or_insert_with(String::new);
                    } else {
                        cfg.username = None;
                        cfg.password = None;
                    }
                }
                ui.end_row();
                if auth_enabled {
                    ui.label(s.settings.proxy_username);
                    let username = cfg.username.get_or_insert_with(String::new);
                    ui.add(egui::TextEdit::singleline(username).desired_width(320.0));
                    ui.end_row();

                    ui.label(s.settings.proxy_password);
                    let password = cfg.password.get_or_insert_with(String::new);
                    ui.add(
                        egui::TextEdit::singleline(password)
                            .password(true)
                            .desired_width(320.0),
                    );
                    ui.end_row();
                }

                ui.label(s.settings.proxy_exclude);
                ui.add(
                    egui::TextEdit::singleline(&mut draft.proxy_exclude_text)
                        .desired_width(320.0),
                );
                ui.end_row();
            } else if draft.proxy.proxy_mode == ProxyMode::Pac {
                ui.label(s.settings.proxy_pac_url);
                ui.add(
                    egui::TextEdit::singleline(&mut draft.proxy.pac.uri).desired_width(320.0),
                );
                ui.end_row();
            }
        });
    if draft.proxy.proxy_mode == ProxyMode::Manual {
        ui.add_space(4.0);
        hint_label(ui, s.settings.proxy_exclude_hint, p);
    }
    if draft.proxy.proxy_mode == ProxyMode::Pac {
        ui.add_space(4.0);
        hint_label(ui, s.settings.proxy_pac_hint, p);
    }
    if draft.proxy.proxy_mode == ProxyMode::UseSystem && draft.system_auto_config_url.is_some() {
        ui.add_space(4.0);
        hint_label(ui, s.settings.proxy_system_pac_hint, p);
    }
    // Validation errors sit right under the proxy fields they refer to.
    for err in net_errors.iter().copied() {
        ui.add_space(4.0);
        form_error_label(ui, err, p);
    }

    // Speed and resilience: throttling, retries, timeouts.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_speed_reliability, p);
    egui::Grid::new("set_net_speed_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.global_speed_limit);
            ui.horizontal(|ui| {
                let mut enabled = draft.settings.use_speed_limit != SpeedLimitMode::Disabled;
                if ui
                    .checkbox(&mut enabled, s.settings.speed_limit_enable)
                    .changed()
                {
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
        });
    if let Some(err) = speed_error {
        ui.add_space(4.0);
        form_error_label(ui, err, p);
    }

    // 3. Advanced / risky: identity spoofing and disabled TLS verification last.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_advanced, p);
    egui::Grid::new("set_net_adv_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.user_agent);
            ui.add(
                egui::TextEdit::singleline(&mut draft.settings.user_agent)
                    .desired_width(320.0)
                    .hint_text(s.settings.user_agent_placeholder),
            );
            ui.end_row();
        });
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.ignore_ssl_certificates,
        s.settings.ignore_ssl,
    );
    ui.add(
        egui::Label::new(
            RichText::new(format!("⚠ {}", s.settings.ignore_ssl_hint))
                .small()
                .color(p.warning),
        )
        .wrap(),
    );
}

pub(super) fn render_browser_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    live_port: u16,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Bridge switch and the port it listens on.
    section_heading(ui, s.settings.section_bridge, p);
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

    ui.add_space(ITEM_GAP);
    egui::Grid::new("set_br_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.browser_http_port);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.api_port).range(1024..=65000),
            );
            ui.end_row();
        });
    hint_label(ui, s.settings.browser_local_only_hint, p);

    // 2. Native Messaging host registration. The custom extension ID is an
    //    input to these registration buttons, so it sits right beside them.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.browser_native_heading, p);
    hint_label(ui, s.settings.browser_native_hint, p);
    ui.add_space(ITEM_GAP);
    egui::Grid::new("set_browser_ext_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.browser_extra_ext_id);
            ui.add(
                egui::TextEdit::singleline(&mut draft.custom_extension_id)
                    .desired_width(320.0)
                    .hint_text(s.settings.browser_extra_ext_id_placeholder),
            );
            ui.end_row();
        });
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
        // Keep the destructive bulk action visually separated from the install group.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_outline_button(ui, s.settings.browser_uninstall_all, p).clicked() {
                draft.feedback = Some(match uninstall_native_messaging(Browser::ALL.to_vec()) {
                    Ok(()) => (true, s.settings.browser_uninstalled_ok.to_string()),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
            }
        });
    });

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

/// Rarely needed Windows shell integration (protocol handler). Kept in its own
/// tab so the everyday tabs stay focused on download behavior.
pub(super) fn render_windows_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    section_heading(ui, s.settings.windows_heading, p);

    let registered = draft.deeplink_registered;
    let mut action_clicked = false;
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(s.settings.windows_deeplink)
                        .strong()
                        .color(p.on_surface),
                );
                ui.add_space(2.0);
                hint_label(ui, s.settings.windows_deeplink_hint, p);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if registered {
                    if danger_outline_button(ui, s.common.unregister, p).clicked() {
                        action_clicked = true;
                    }
                } else if secondary_button(ui, s.common.register, p).clicked() {
                    action_clicked = true;
                }
                ui.add_space(4.0);
                status_badge(
                    ui,
                    registered,
                    s.settings.windows_deeplink_registered,
                    s.settings.windows_deeplink_unregistered,
                    p,
                );
            });
        });
    });

    if action_clicked {
        if registered {
            draft.feedback = Some(match abdm_win::deeplink::unregister(DEEPLINK_SCHEME) {
                Ok(_) => {
                    draft.deeplink_registered = false;
                    (true, s.settings.windows_deeplink_removed.to_string())
                }
                Err(e) => (false, e.to_string()),
            });
        } else if let Ok(exe) = std::env::current_exe() {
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
}