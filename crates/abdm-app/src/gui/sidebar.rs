use egui::{RichText, Stroke};

use super::delete_confirm::ConfirmActionState;
use super::widgets::{mini_button, optical_button_text, sidebar_item};
use super::AbdmApp;
use crate::view_model::{RowSummary, SidebarFilter};

impl AbdmApp {
    pub(super) fn render_sidebar(&mut self, ctx: &egui::Context, rows: &[RowSummary]) {
        let p = self.palette;
        let s = self.strings;

        let all_count = rows.len();
        let dl_count = rows.iter().filter(|r| !r.status.is_finished()).count();
        let fin_count = rows.iter().filter(|r| r.status.is_finished()).count();
        let paused_count = rows.iter().filter(|r| r.status.is_paused_or_idle()).count();
        let err_count = rows.iter().filter(|r| r.status.is_error()).count();

        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(220.0)
            .min_width(175.0)
            .max_width(320.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.panel_alt)
                    .inner_margin(egui::Margin::symmetric(10, 12))
                    .stroke(Stroke::new(1.0_f32, p.divider)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let heading = |ui: &mut egui::Ui, label: &str| {
                        ui.label(
                            RichText::new(label.to_uppercase())
                                .strong()
                                .small()
                                .color(p.muted),
                        );
                    };
                    heading(ui, s.sidebar.section_downloads);
                    ui.add_space(4.0);
                    sidebar_item(
                        ui,
                        &mut self.filter,
                        SidebarFilter::All,
                        &s.fmt_sidebar_count(s.sidebar.all, all_count),
                        p,
                    );
                    sidebar_item(
                        ui,
                        &mut self.filter,
                        SidebarFilter::Downloading,
                        &s.fmt_sidebar_count(s.sidebar.downloading, dl_count),
                        p,
                    );
                    sidebar_item(
                        ui,
                        &mut self.filter,
                        SidebarFilter::Finished,
                        &s.fmt_sidebar_count(s.sidebar.finished, fin_count),
                        p,
                    );
                    sidebar_item(
                        ui,
                        &mut self.filter,
                        SidebarFilter::Paused,
                        &s.fmt_sidebar_count(s.sidebar.paused, paused_count),
                        p,
                    );
                    sidebar_item(
                        ui,
                        &mut self.filter,
                        SidebarFilter::Error,
                        &s.fmt_sidebar_count(s.sidebar.error, err_count),
                        p,
                    );

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        heading(ui, s.sidebar.section_queues);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(
                                ui,
                                s.sidebar.new_item,
                                s.sidebar.manage_queue_tooltip,
                                p,
                            )
                            .clicked()
                            {
                                self.open_queue_dialog(None);
                            }
                        });
                    });
                    ui.add_space(4.0);

                    let queues = self.manager.queue_manager().get_all();
                    for q in queues {
                        let count = q.queue_items.len();
                        let running = self.manager.is_queue_running(q.id);
                        let label = s.fmt_sidebar_queue(&q.name, running, count);
                        let resp = sidebar_item(
                            ui,
                            &mut self.filter,
                            SidebarFilter::Queue(q.id),
                            &label,
                            p,
                        );
                        resp.context_menu(|ui| {
                            if running {
                                if ui
                                    .button(optical_button_text(ui, s.sidebar.stop_queue))
                                    .clicked()
                                {
                                    self.spawn_stop_queue(q.id);
                                    self.set_toast(super::ToastKind::Info, s.toast.queue_stopped);
                                    ctx.request_repaint();
                                    ui.close_menu();
                                }
                            } else if ui
                                .button(optical_button_text(ui, s.sidebar.start_queue))
                                .clicked()
                            {
                                self.spawn_start_queue(q.id);
                                self.set_toast(super::ToastKind::Success, s.toast.queue_started);
                                ctx.request_repaint();
                                ui.close_menu();
                            }
                            if ui
                                .button(optical_button_text(ui, s.sidebar.manage_queue))
                                .clicked()
                            {
                                self.open_queue_dialog(Some(q.id));
                                ui.close_menu();
                            }
                        });
                    }

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        heading(ui, s.sidebar.section_categories);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if mini_button(
                                ui,
                                s.sidebar.new_item,
                                s.sidebar.new_category_tooltip,
                                p,
                            )
                            .clicked()
                            {
                                self.open_category_dialog(None);
                            }
                        });
                    });
                    ui.add_space(4.0);

                    let cats = self.categories.read().clone();
                    for c in cats {
                        let count = rows.iter().filter(|r| r.category_id == Some(c.id)).count();
                        let resp = sidebar_item(
                            ui,
                            &mut self.filter,
                            SidebarFilter::Category(c.id),
                            &s.fmt_sidebar_count(&c.name, count),
                            p,
                        );
                        resp.context_menu(|ui| {
                            if ui
                                .button(optical_button_text(ui, s.sidebar.edit_category))
                                .clicked()
                            {
                                self.open_category_dialog(Some(c.id));
                                ui.close_menu();
                            }
                            if ui
                                .button(optical_button_text(
                                    ui,
                                    RichText::new(s.sidebar.delete_category).color(p.error),
                                ))
                                .clicked()
                            {
                                self.confirm_action = Some(ConfirmActionState::DeleteCategory {
                                    id: c.id,
                                    name: c.name.clone(),
                                    item_count: count,
                                });
                                ui.close_menu();
                            }
                        });
                    }
                });
            });
    }

    pub(super) fn confirm_delete_category(&mut self, ctx: &egui::Context, category_id: i64) {
        let existed = {
            let mut cats = self.categories.write();
            let before = cats.len();
            cats.retain(|x| x.id != category_id);
            cats.len() != before
        };
        if !existed {
            return;
        }
        self.item_categories
            .write()
            .retain(|_, v| *v != category_id);
        if self.filter == SidebarFilter::Category(category_id) {
            self.filter = SidebarFilter::All;
        }
        if self
            .category_dialog
            .as_ref()
            .is_some_and(|d| d.selected_id() == Some(category_id))
        {
            self.category_dialog = None;
        }
        self.persist_categories();
        self.rows_cache.mark_dirty();
        ctx.request_repaint();
    }
}
