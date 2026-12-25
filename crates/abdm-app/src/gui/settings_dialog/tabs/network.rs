use abdm_core::{ProxyConfig, ProxyMode, ProxyType, SpeedLimitMode};
use egui::RichText;

use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::{
    form_error_label, optical_button_text, secondary_button, section_heading,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(in crate::gui::settings_dialog) fn render_network_tab(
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
                .selected_text(optical_button_text(
                    ui,
                    match mode {
                        ProxyMode::Direct => s.settings.proxy_direct,
                        ProxyMode::UseSystem => s.settings.proxy_system,
                        ProxyMode::Manual => s.settings.proxy_manual,
                        ProxyMode::Pac => s.settings.proxy_pac,
                    },
                ))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        mode,
                        ProxyMode::Direct,
                        optical_button_text(ui, s.settings.proxy_direct),
                    );
                    ui.selectable_value(
                        mode,
                        ProxyMode::UseSystem,
                        optical_button_text(ui, s.settings.proxy_system),
                    );
                    ui.selectable_value(
                        mode,
                        ProxyMode::Manual,
                        optical_button_text(ui, s.settings.proxy_manual),
                    );
                    ui.selectable_value(
                        mode,
                        ProxyMode::Pac,
                        optical_button_text(ui, s.settings.proxy_pac),
                    );
                });
            ui.end_row();

            if draft.proxy.proxy_mode == ProxyMode::Manual {
                let cfg: &mut ProxyConfig = &mut draft.proxy.proxy_with_rules.proxy;
                ui.label(s.settings.proxy_type);
                egui::ComboBox::from_id_salt("proxy_type_combo")
                    .selected_text(optical_button_text(
                        ui,
                        match cfg.proxy_type {
                            ProxyType::Http => s.settings.proxy_http,
                            ProxyType::Socks => s.settings.proxy_socks5,
                        },
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut cfg.proxy_type,
                            ProxyType::Http,
                            optical_button_text(ui, s.settings.proxy_http),
                        );
                        ui.selectable_value(
                            &mut cfg.proxy_type,
                            ProxyType::Socks,
                            optical_button_text(ui, s.settings.proxy_socks5),
                        );
                    });
                ui.end_row();

                ui.label(s.settings.proxy_host_port);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut cfg.host).desired_width(220.0));
                    ui.label(":");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.proxy_port_str).desired_width(70.0),
                    );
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
                    egui::TextEdit::singleline(&mut draft.proxy_exclude_text).desired_width(320.0),
                );
                ui.end_row();
            } else if draft.proxy.proxy_mode == ProxyMode::Pac {
                ui.label(s.settings.proxy_pac_url);
                ui.add(egui::TextEdit::singleline(&mut draft.proxy.pac.uri).desired_width(320.0));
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

    // Per-host rules live in their own dedicated modal window to keep Settings uncluttered.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_per_host_rules, p);
    hint_label(ui, s.settings.per_host_rules_hint, p);
    ui.add_space(ITEM_GAP);
    if secondary_button(ui, s.settings.manage_per_host_rules, p).clicked() {
        draft.open_per_host_rules_requested = true;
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
            RichText::new(s.settings.ignore_ssl_hint)
                .small()
                .color(p.warning),
        )
        .wrap(),
    );
}
