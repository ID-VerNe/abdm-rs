use std::time::Duration;

use abdm_core::SpeedLimitMode;
use egui::{RichText, Stroke};

use super::{AbdmApp, ToastKind};
use crate::view_model::{format_bytes, format_speed};

impl AbdmApp {
    pub(super) fn render_status_bar(&mut self, ctx: &egui::Context, total_items: usize) {
        let p = self.palette;
        let s = self.strings;

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(30.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .inner_margin(egui::Margin::symmetric(12, 5))
                    .stroke(Stroke::new(1.0_f32, p.divider)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(
                            s.fmt_status_bar_kv(
                                s.status_bar.speed,
                                &format_speed(self.snapshot.total_speed),
                            ),
                        )
                        .small()
                        .color(p.on_surface),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(s.fmt_status_bar_kv(
                            s.status_bar.active,
                            &self.snapshot.active_count.to_string(),
                        ))
                        .small()
                        .color(if self.snapshot.active_count > 0 {
                            p.success
                        } else {
                            p.muted
                        }),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(
                            s.fmt_status_bar_kv(s.status_bar.items, &total_items.to_string()),
                        )
                        .small()
                        .color(p.muted),
                    );

                    if let Some((kind, msg, at)) = &self.toast {
                        if at.elapsed() < Duration::from_secs(4) {
                            ui.separator();
                            let col = match kind {
                                ToastKind::Success => p.success,
                                ToastKind::Error => p.error,
                                ToastKind::Info => p.info,
                            };
                            ui.label(RichText::new(msg).small().color(col));
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let limited = self.settings.use_speed_limit != SpeedLimitMode::Disabled;
                        let rate_str = limited.then(|| format_bytes(self.settings.speed_limit));
                        let label = s.fmt_speed_limit_badge(rate_str.as_deref());
                        if ui
                            .selectable_label(limited, RichText::new(label).small())
                            .on_hover_text(s.status_bar.limit_tooltip)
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
                    });
                });
            });
    }
}
