use egui::{RichText, Stroke, Vec2};

use super::delete_confirm::ConfirmActionState;
use super::widgets::{
    icon_button, mini_button, render_category_action_menu, render_queue_action_menu, sidebar_item,
    CategoryMenuAction, QueueMenuAction,
};
use super::AbdmApp;
use crate::view_model::{RowSummary, SidebarFilter};

impl AbdmApp {
    pub(super) fn render_sidebar(
        &mut self,
        ctx: &egui::Context,
        rows: &[RowSummary],
        interactive: bool,
    ) {
        let p = self.palette;
        let s = self.strings;
        self.focused_sidebar_popup = None;
        let mut queue_actions: Vec<QueueMenuAction> = Vec::new();
        let mut category_actions: Vec<CategoryMenuAction> = Vec::new();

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
                if !interactive {
                    ui.disable();
                }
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
                        let popup_id = ui.make_persistent_id(("sidebar_queue_menu", q.id));
                        let row_w = ui.available_width();
                        let item_w = (row_w - 28.0).max(80.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let resp = ui
                                .allocate_ui(Vec2::new(item_w, 30.0), |ui| {
                                    sidebar_item(
                                        ui,
                                        &mut self.filter,
                                        SidebarFilter::Queue(q.id),
                                        &label,
                                        p,
                                    )
                                })
                                .inner;
                            if resp.clicked() {
                                self.explicit_sort = false;
                            }
                            if resp.has_focus() {
                                self.focused_sidebar_popup = Some(popup_id);
                            }
                            resp.context_menu(|ui| {
                                render_queue_action_menu(ui, q.id, running, s, &mut queue_actions);
                            });

                            let menu_btn = icon_button(ui, "⋯", s.sidebar.queue_actions_tooltip, p);
                            if menu_btn.has_focus() {
                                self.focused_sidebar_popup = Some(popup_id);
                            }
                            if menu_btn.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(popup_id));
                            }
                            egui::popup_above_or_below_widget(
                                ui,
                                popup_id,
                                &menu_btn,
                                egui::AboveOrBelow::Below,
                                egui::PopupCloseBehavior::CloseOnClick,
                                |ui| {
                                    ui.set_min_width(150.0);
                                    render_queue_action_menu(
                                        ui,
                                        q.id,
                                        running,
                                        s,
                                        &mut queue_actions,
                                    );
                                },
                            );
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
                        let popup_id = ui.make_persistent_id(("sidebar_category_menu", c.id));
                        let row_w = ui.available_width();
                        let item_w = (row_w - 28.0).max(80.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let resp = ui
                                .allocate_ui(Vec2::new(item_w, 30.0), |ui| {
                                    sidebar_item(
                                        ui,
                                        &mut self.filter,
                                        SidebarFilter::Category(c.id),
                                        &s.fmt_sidebar_count(&c.name, count),
                                        p,
                                    )
                                })
                                .inner;
                            if resp.has_focus() {
                                self.focused_sidebar_popup = Some(popup_id);
                            }
                            resp.context_menu(|ui| {
                                render_category_action_menu(
                                    ui,
                                    c.id,
                                    &c.name,
                                    count,
                                    s,
                                    p,
                                    &mut category_actions,
                                );
                            });

                            let menu_btn =
                                icon_button(ui, "⋯", s.sidebar.category_actions_tooltip, p);
                            if menu_btn.has_focus() {
                                self.focused_sidebar_popup = Some(popup_id);
                            }
                            if menu_btn.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(popup_id));
                            }
                            egui::popup_above_or_below_widget(
                                ui,
                                popup_id,
                                &menu_btn,
                                egui::AboveOrBelow::Below,
                                egui::PopupCloseBehavior::CloseOnClick,
                                |ui| {
                                    ui.set_min_width(150.0);
                                    render_category_action_menu(
                                        ui,
                                        c.id,
                                        &c.name,
                                        count,
                                        s,
                                        p,
                                        &mut category_actions,
                                    );
                                },
                            );
                        });
                    }
                });
            });

        for action in queue_actions {
            match action {
                QueueMenuAction::Start(id) => {
                    self.spawn_start_queue(id);
                    ctx.request_repaint();
                }
                QueueMenuAction::Stop(id) => {
                    self.spawn_stop_queue(id);
                    ctx.request_repaint();
                }
                QueueMenuAction::Manage(id) => {
                    self.open_queue_dialog(Some(id));
                }
            }
        }
        for action in category_actions {
            match action {
                CategoryMenuAction::Edit(id) => {
                    self.open_category_dialog(Some(id));
                }
                CategoryMenuAction::Delete {
                    id,
                    name,
                    item_count,
                } => {
                    self.confirm_action = Some(ConfirmActionState::DeleteCategory {
                        id,
                        name,
                        item_count,
                    });
                }
            }
        }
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
