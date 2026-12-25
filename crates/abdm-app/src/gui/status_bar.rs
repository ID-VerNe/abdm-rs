use std::sync::atomic::Ordering;
use std::time::Duration;

use abdm_core::{PowerAction, SpeedLimitMode};
use egui::{RichText, Stroke};

use super::settings_dialog::SettingsTab;
use super::widgets::{optical_button_text, status_badge_button, status_chip_button};
use super::{AbdmApp, ToastKind};
use crate::view_model::{format_bytes, format_speed};

pub(super) const fn toast_duration(kind: ToastKind) -> Duration {
    match kind {
        ToastKind::Error => Duration::from_secs(10),
        ToastKind::Info | ToastKind::Success => Duration::from_secs(4),
    }
}

pub(super) fn is_toast_visible(kind: ToastKind, elapsed: Duration) -> bool {
    elapsed < toast_duration(kind)
}

impl AbdmApp {
    pub(super) fn render_status_bar(&mut self, ctx: &egui::Context, total_items: usize) {
        let p = self.palette;
        let s = self.strings;

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(32.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .inner_margin(egui::Margin::symmetric(12, 4))
                    .stroke(Stroke::new(1.0_f32, p.divider)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let stat = |ui: &mut egui::Ui,
                                label: &str,
                                value: &str,
                                value_color: egui::Color32| {
                        ui.label(
                            RichText::new(s.fmt_status_bar_label(label))
                                .small()
                                .color(p.muted),
                        );
                        ui.label(RichText::new(value).small().monospace().color(value_color));
                    };

                    stat(
                        ui,
                        s.status_bar.speed,
                        &format_speed(self.snapshot.total_speed),
                        p.on_surface,
                    );
                    ui.separator();
                    stat(
                        ui,
                        s.status_bar.active,
                        &self.snapshot.active_count.to_string(),
                        if self.snapshot.active_count > 0 {
                            p.success
                        } else {
                            p.muted
                        },
                    );
                    ui.separator();
                    stat(ui, s.status_bar.items, &total_items.to_string(), p.muted);

                    let mut clear_toast = false;
                    if let Some((kind, msg, at)) = &self.toast {
                        if is_toast_visible(*kind, at.elapsed()) {
                            ui.separator();
                            let col = match kind {
                                ToastKind::Success => p.success,
                                ToastKind::Error => p.error,
                                ToastKind::Info => p.info,
                            };
                            ui.label(RichText::new(msg).small().color(col));
                            if *kind == ToastKind::Error
                                && status_chip_button(ui, "×", false, s.status_bar.dismiss_toast, p)
                                    .clicked()
                            {
                                clear_toast = true;
                            }
                        } else {
                            clear_toast = true;
                        }
                    }
                    if clear_toast {
                        self.toast = None;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let limited = self.settings.use_speed_limit != SpeedLimitMode::Disabled;
                        let rate_str = limited.then(|| format_bytes(self.settings.speed_limit));
                        let label = s.fmt_speed_limit_badge(rate_str.as_deref());
                        if status_chip_button(ui, &label, limited, s.status_bar.limit_tooltip, p)
                            .clicked()
                        {
                            self.settings.use_speed_limit = if limited {
                                SpeedLimitMode::Disabled
                            } else {
                                SpeedLimitMode::Enabled
                            };
                            self.manager
                                .limit_global_speed(self.settings.effective_global_speed_limit());
                            self.persist_settings();
                        }

                        // Browser bridge pill: sits left of the speed-limit chip with
                        // matching geometry; clicking jumps to Browser Integration.
                        let port = self.active_bridge_port.load(Ordering::Relaxed);
                        let (fg, bg, pill_text, tip) = if port > 0 {
                            (
                                p.success,
                                p.success_bg,
                                s.fmt_bridge_pill_online(port),
                                s.toolbar.bridge_tooltip_online,
                            )
                        } else {
                            (
                                p.error,
                                p.error_bg,
                                s.fmt_bridge_pill_offline(),
                                s.toolbar.bridge_tooltip_offline,
                            )
                        };
                        if status_badge_button(ui, &pill_text, fg, bg, tip, p).clicked() {
                            self.open_settings_at_tab(SettingsTab::Browser);
                        }

                        // Global one-shot power action chip (non-persisted): opens a
                        // compact popup menu to select None / Shutdown / Sleep / Hibernate.
                        let global_power = self.power.global_action();
                        let power_label = s.fmt_power_status_chip(global_power);
                        let power_popup_id = ui.make_persistent_id("status_bar_power_popup");
                        let power_resp = status_chip_button(
                            ui,
                            &power_label,
                            global_power.is_active(),
                            s.power.status_chip_tooltip,
                            p,
                        );
                        if power_resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(power_popup_id));
                        }
                        egui::popup_above_or_below_widget(
                            ui,
                            power_popup_id,
                            &power_resp,
                            egui::AboveOrBelow::Above,
                            egui::PopupCloseBehavior::CloseOnClick,
                            |ui| {
                                ui.set_min_width(130.0);
                                for action in PowerAction::ALL {
                                    if ui
                                        .selectable_label(
                                            global_power == action,
                                            optical_button_text(ui, s.power_action_label(action)),
                                        )
                                        .clicked()
                                    {
                                        self.power.set_global_action(action);
                                    }
                                }
                            },
                        );
                    });
                });
            });
    }
}
