use std::sync::atomic::Ordering;

use egui::{RichText, Stroke};

use super::download_table::DeleteConfirmState;
use super::settings_dialog::SettingsTab;
use super::widgets::{
    danger_outline_button_enabled, icon_button, pill_button, primary_button, secondary_button,
    secondary_button_enabled,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::LanguagePref;
use crate::theme::ThemePreference;
use crate::view_model::RowSummary;

impl AbdmApp {
    pub(super) fn render_toolbar(&mut self, ctx: &egui::Context, selected_row: Option<&RowSummary>) {
        let p = self.palette;
        let s = self.strings;

        egui::TopBottomPanel::top("top_toolbar")
            .exact_height(50.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0_f32, p.divider)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // Orientation: clear app brand top-left (Trunk Test)
                    ui.label(
                        RichText::new(s.common.app_title)
                            .strong()
                            .size(15.0)
                            .color(p.on_surface),
                    );
                    ui.separator();

                    if primary_button(ui, s.toolbar.add_url, true, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.add_url, "Ctrl+N"))
                        .clicked()
                    {
                        self.open_add_dialog_with_prefills(vec![]);
                    }

                    let can_resume = selected_row
                        .is_some_and(|r| !r.status.is_finished() && !r.status.is_active());
                    if secondary_button_enabled(ui, s.toolbar.resume, can_resume, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.resume, "Space"))
                        .clicked()
                    {
                        if let Some(id) = self.selected_id {
                            self.spawn_resume(id);
                        }
                    }

                    let can_pause = selected_row.is_some_and(|r| r.status.is_active());
                    if secondary_button_enabled(ui, s.toolbar.pause, can_pause, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.pause, "Space"))
                        .clicked()
                    {
                        if let Some(id) = self.selected_id {
                            self.spawn_pause(id);
                        }
                    }

                    let has_sel = selected_row.is_some();
                    if danger_outline_button_enabled(ui, s.toolbar.delete, has_sel, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.delete, "Delete"))
                        .clicked()
                    {
                        if let Some(r) = selected_row {
                            self.delete_confirm = Some(DeleteConfirmState::for_row(
                                r,
                                self.settings.delete_local_file_by_default,
                            ));
                        }
                    }

                    ui.add_enabled_ui(has_sel, |ui| {
                        ui.menu_button(s.toolbar.move_to_queue, |ui| {
                            let queues = self.manager.queue_manager().get_all();
                            for q in queues {
                                if ui.button(&q.name).clicked() {
                                    if let Some(id) = self.selected_id {
                                        let qm = self.manager.queue_manager();
                                        let qid = q.id;
                                        let qname = q.name.clone();
                                        self.rt.spawn(async move {
                                            let _ = qm.add_to_queue(qid, id).await;
                                        });
                                        self.set_toast(
                                            ToastKind::Success,
                                            s.fmt_moved_to_queue(&qname),
                                        );
                                    }
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button(s.toolbar.remove_from_queue).clicked() {
                                if let Some(id) = self.selected_id {
                                    let qm = self.manager.queue_manager();
                                    self.rt.spawn(async move {
                                        let _ = qm.remove_item_from_all_queues(id).await;
                                    });
                                }
                                ui.close_menu();
                            }
                        });
                    });

                    if secondary_button(ui, s.toolbar.settings, p).clicked() {
                        self.open_settings_dialog();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Browser Bridge pill: click jumps straight to Browser Integration settings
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
                        if pill_button(ui, &pill_text, fg, bg, tip, p).clicked() {
                            self.open_settings_at_tab(SettingsTab::Browser);
                        }

                        // One-click Language switcher (EN / 中文)
                        let next_locale = self.locale.toggled();
                        let lang_btn_text = next_locale.short_label();
                        if pill_button(
                            ui,
                            lang_btn_text,
                            p.on_surface,
                            p.neutral_bg,
                            s.toolbar.lang_toggle_tooltip,
                            p,
                        )
                        .clicked()
                        {
                            let pref = match next_locale {
                                crate::i18n::Locale::En => LanguagePref::En,
                                crate::i18n::Locale::ZhCn => LanguagePref::ZhCn,
                            };
                            self.apply_language_pref(pref, true);
                        }

                        // One-click Light/Dark theme toggle
                        let (theme_lbl, next_theme) = if p.is_light {
                            (s.common.theme_dark, ThemePreference::Dark)
                        } else {
                            (s.common.theme_light, ThemePreference::Light)
                        };
                        let glyph = if p.is_light { "🌙" } else { "☀" };
                        if pill_button(
                            ui,
                            &format!("{glyph} {theme_lbl}"),
                            p.on_surface,
                            p.neutral_bg,
                            s.toolbar.theme_toggle_tooltip,
                            p,
                        )
                        .clicked()
                        {
                            self.apply_theme_pref(ctx, next_theme, true);
                        }

                        // Clear button when search is non-empty
                        if !self.search.is_empty()
                            && icon_button(ui, "×", s.toolbar.clear_search, p).clicked()
                        {
                            self.search.clear();
                        }

                        let search_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.search)
                                .hint_text(s.toolbar.search_placeholder)
                                .desired_width(190.0),
                        );
                        if self.focus_search_requested {
                            search_resp.request_focus();
                            self.focus_search_requested = false;
                        }
                    });
                });
            });
    }
}
