use egui::{RichText, Stroke};

use super::delete_confirm::DeleteConfirmState;
use super::widgets::{
    danger_outline_button_enabled, icon_button, optical_button_text, primary_button,
    render_download_row_menu, secondary_button, secondary_button_enabled, RowAction,
    RowMenuContext,
};
use super::AbdmApp;
use crate::backend::UiIncomingEvent;
use crate::view_model::RowSummary;

pub(super) const TOOLBAR_ACTIONS_POPUP_ID: &str = "toolbar_row_actions_popup";

impl AbdmApp {
    pub(super) fn render_toolbar(
        &mut self,
        ctx: &egui::Context,
        selected_rows: &[&RowSummary],
        can_pause_all: bool,
        can_resume_all: bool,
        interactive: bool,
    ) {
        let p = self.palette;
        let s = self.strings;
        let selected_ids: Vec<abdm_core::DownloadId> =
            selected_rows.iter().map(|row| row.id).collect();
        let lead_row: Option<&RowSummary> = self
            .selection
            .lead()
            .and_then(|lead_id| selected_rows.iter().copied().find(|r| r.id == lead_id))
            .or_else(|| selected_rows.first().copied());
        let selected_completed_ids: Vec<abdm_core::DownloadId> = selected_rows
            .iter()
            .filter(|row| row.status.is_finished())
            .map(|row| row.id)
            .collect();
        let lead_same_queue_ids: Vec<abdm_core::DownloadId> = lead_row
            .and_then(|row| row.queue_id)
            .map(|qid| {
                selected_rows
                    .iter()
                    .filter(|r| r.queue_id == Some(qid))
                    .map(|r| r.id)
                    .collect()
            })
            .unwrap_or_default();
        let mut pending_row_actions: Vec<RowAction> = Vec::new();

        egui::TopBottomPanel::top("top_toolbar")
            .exact_height(50.0)
            .frame(
                egui::Frame::NONE
                    .fill(p.surface)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0_f32, p.divider)),
            )
            .show(ctx, |ui| {
                if !interactive {
                    ui.disable();
                }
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

                    let resumable: Vec<abdm_core::DownloadId> = selected_rows
                        .iter()
                        .filter(|r| r.status.can_be_resumed())
                        .map(|r| r.id)
                        .collect();
                    let can_resume = !resumable.is_empty();
                    if secondary_button_enabled(ui, s.toolbar.resume, can_resume, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.resume, "Space"))
                        .clicked()
                    {
                        for id in resumable {
                            self.spawn_resume(id, None);
                        }
                    }

                    let pausable: Vec<abdm_core::DownloadId> = selected_rows
                        .iter()
                        .filter(|r| r.status.can_be_paused())
                        .map(|r| r.id)
                        .collect();
                    let can_pause = !pausable.is_empty();
                    if secondary_button_enabled(ui, s.toolbar.pause, can_pause, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.pause, "Space"))
                        .clicked()
                    {
                        for id in pausable {
                            self.spawn_pause(id);
                        }
                    }

                    if secondary_button_enabled(ui, s.toolbar.resume_all, can_resume_all, p)
                        .clicked()
                    {
                        self.spawn_resume_all();
                    }

                    if secondary_button_enabled(ui, s.toolbar.pause_all, can_pause_all, p).clicked()
                    {
                        self.spawn_pause_all();
                    }

                    let has_sel = !selected_rows.is_empty();
                    if danger_outline_button_enabled(ui, s.toolbar.delete, has_sel, p)
                        .on_hover_text(s.fmt_shortcut_hint(s.toolbar.delete, "Delete"))
                        .clicked()
                    {
                        self.delete_confirm = Some(DeleteConfirmState::for_rows(
                            selected_rows,
                            self.settings.delete_local_file_by_default,
                        ));
                    }

                    let actions_popup_id = egui::Id::new(TOOLBAR_ACTIONS_POPUP_ID);
                    let actions_resp =
                        secondary_button_enabled(ui, s.toolbar.actions, lead_row.is_some(), p)
                            .on_hover_text(s.toolbar.actions_tooltip);
                    if actions_resp.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(actions_popup_id));
                    }
                    if let Some(row) = lead_row {
                        egui::popup_above_or_below_widget(
                            ui,
                            actions_popup_id,
                            &actions_resp,
                            egui::AboveOrBelow::Below,
                            egui::PopupCloseBehavior::CloseOnClick,
                            |ui| {
                                ui.set_min_width(170.0);
                                render_download_row_menu(
                                    ui,
                                    RowMenuContext {
                                        row,
                                        is_selected: true,
                                        selected_completed_ids: &selected_completed_ids,
                                        selected_same_queue_ids: &lead_same_queue_ids,
                                        strings: s,
                                        palette: p,
                                    },
                                    &mut pending_row_actions,
                                );
                            },
                        );
                    }

                    ui.add_enabled_ui(has_sel, |ui| {
                        ui.menu_button(optical_button_text(ui, s.toolbar.move_to_queue), |ui| {
                            let queues = self.manager.queue_manager().get_all();
                            for q in queues {
                                if ui.button(optical_button_text(ui, &q.name)).clicked() {
                                    if !selected_ids.is_empty() {
                                        let ids = selected_ids.clone();
                                        let count = ids.len();
                                        let qid = q.id;
                                        let qname = q.name.clone();
                                        let qm = self.manager.queue_manager();
                                        let ui_events = self.ui_events.clone();
                                        self.rt.spawn(async move {
                                            let mut first_error: Option<String> = None;
                                            for id in ids {
                                                if let Err(e) = qm.add_to_queue(qid, id).await {
                                                    tracing::warn!(
                                                        queue_id = qid,
                                                        download_id = id,
                                                        "Failed to move download to queue: {e}"
                                                    );
                                                    if first_error.is_none() {
                                                        first_error = Some(e.to_string());
                                                    }
                                                }
                                            }
                                            if let Some(err) = first_error {
                                                ui_events.push(UiIncomingEvent::ErrorToast {
                                                    message: s
                                                        .fmt_move_to_queue_failed(&qname, &err),
                                                    refresh_snapshot: true,
                                                });
                                            } else {
                                                let msg = if count == 1 {
                                                    s.fmt_moved_to_queue(&qname)
                                                } else {
                                                    s.fmt_moved_to_queue_count(count, &qname)
                                                };
                                                ui_events.push(UiIncomingEvent::SuccessToast {
                                                    message: msg,
                                                    refresh_snapshot: true,
                                                });
                                            }
                                        });
                                    }
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui
                                .button(optical_button_text(ui, s.toolbar.remove_from_queue))
                                .clicked()
                            {
                                if !selected_ids.is_empty() {
                                    let ids = selected_ids.clone();
                                    let count = ids.len();
                                    let qm = self.manager.queue_manager();
                                    let ui_events = self.ui_events.clone();
                                    self.rt.spawn(async move {
                                        let mut first_error: Option<String> = None;
                                        for id in ids {
                                            if let Err(e) = qm.remove_item_from_all_queues(id).await
                                            {
                                                tracing::warn!(
                                                    download_id = id,
                                                    "Failed to remove download from queues: {e}"
                                                );
                                                if first_error.is_none() {
                                                    first_error = Some(e.to_string());
                                                }
                                            }
                                        }
                                        if let Some(err) = first_error {
                                            ui_events.push(UiIncomingEvent::ErrorToast {
                                                message: s.fmt_remove_from_queue_failed(&err),
                                                refresh_snapshot: true,
                                            });
                                        } else {
                                            let msg = if count == 1 {
                                                s.fmt_removed_from_queue()
                                            } else {
                                                s.fmt_removed_from_queue_count(count)
                                            };
                                            ui_events.push(UiIncomingEvent::SuccessToast {
                                                message: msg,
                                                refresh_snapshot: true,
                                            });
                                        }
                                    });
                                }
                                ui.close_menu();
                            }
                        });
                    });

                    if secondary_button(ui, s.toolbar.host_rules, p).clicked() {
                        self.open_per_host_rules_dialog(None);
                    }

                    if secondary_button(ui, s.toolbar.settings, p).clicked() {
                        self.open_settings_dialog();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Clear button when search is non-empty
                        if !self.search.is_empty()
                            && icon_button(ui, s.toolbar.clear, s.toolbar.clear_search, p).clicked()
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

        for action in pending_row_actions {
            self.execute_row_action(ctx, action);
        }
    }
}
