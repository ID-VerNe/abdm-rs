use abdm_core::{DayOfWeek, DownloadId, DownloadStatus, PowerAction, QueueModel};
use abdm_engine::MonitorSnapshot;
use chrono::NaiveTime;
use egui::RichText;

use super::delete_confirm::ConfirmActionState;
use super::widgets::{
    danger_outline_button, form_error_label, map_job_status, optical_button_text, primary_button,
    secondary_button, secondary_button_enabled, section_heading, show_modal_window, status_pill,
    tab_button, ModalWindowConfig,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::Strings;
use crate::view_model::{RowStatusKind, SidebarFilter};

pub(super) const QUEUE_MODAL_ID: &str = "abdm_queue_modal";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueDialogTab {
    Settings,
    Items,
}

fn queue_item_move_bounds(index: usize, len: usize) -> (bool, bool) {
    (index > 0, index + 1 < len)
}

fn resolve_queue_item_label(
    snapshot: &MonitorSnapshot,
    id: DownloadId,
    s: &Strings,
) -> (String, Option<RowStatusKind>) {
    if let Some(active) = snapshot.active.iter().find(|a| a.id == id) {
        let status = map_job_status(
            &active.status,
            active.is_waiting,
            active.progress > 0 || active.download_status == DownloadStatus::Paused,
        );
        return (active.name.clone(), Some(status));
    }
    if let Some(completed) = snapshot.completed.iter().find(|c| c.id == id) {
        return (completed.name.clone(), Some(RowStatusKind::Finished));
    }
    (s.fmt_queue_stale_item(id), None)
}

pub(super) struct QueueDialogState {
    selected_id: i64,
    active_tab: QueueDialogTab,
    new_queue_name: String,
    edit_name: String,
    edit_max_concurrent: u32,
    edit_stop_on_empty: bool,
    edit_power_action: PowerAction,
    edit_sched_start_enabled: bool,
    edit_sched_end_enabled: bool,
    edit_start_time: String,
    edit_end_time: String,
    edit_days: [bool; 7],
    feedback: Option<(bool, String)>,
}

impl QueueDialogState {
    fn from_model(q: &QueueModel) -> Self {
        let mut days = [false; 7];
        for (i, d) in DayOfWeek::ALL.iter().enumerate() {
            days[i] = q.scheduled_times.contains_day(*d);
        }
        Self {
            selected_id: q.id,
            active_tab: QueueDialogTab::Settings,
            new_queue_name: String::new(),
            edit_name: q.name.clone(),
            edit_max_concurrent: q.max_concurrent,
            edit_stop_on_empty: q.stop_queue_on_empty,
            edit_power_action: q.power_action,
            edit_sched_start_enabled: q.scheduled_times.enabled_start_time,
            edit_sched_end_enabled: q.scheduled_times.enabled_end_time,
            edit_start_time: q.scheduled_times.start_time.format("%H:%M").to_string(),
            edit_end_time: q.scheduled_times.end_time.format("%H:%M").to_string(),
            edit_days: days,
            feedback: None,
        }
    }

    fn validate_edits(&self, s: &Strings) -> Vec<&'static str> {
        let mut errs = Vec::new();
        if self.edit_name.trim().is_empty() {
            errs.push(s.queue.err_name_empty);
        }
        let start_bad = self.edit_sched_start_enabled
            && NaiveTime::parse_from_str(self.edit_start_time.trim(), "%H:%M").is_err();
        let end_bad = self.edit_sched_end_enabled
            && NaiveTime::parse_from_str(self.edit_end_time.trim(), "%H:%M").is_err();
        if start_bad || end_bad {
            errs.push(s.queue.err_time_invalid);
        }
        if (self.edit_sched_start_enabled || self.edit_sched_end_enabled)
            && !self.edit_days.iter().any(|&d| d)
        {
            errs.push(s.queue.err_days_empty);
        }
        errs
    }
}

impl AbdmApp {
    pub(super) fn open_queue_dialog(&mut self, initial_id: Option<i64>) {
        let queues = self.manager.queue_manager().get_all();
        let target = initial_id
            .and_then(|id| queues.iter().find(|q| q.id == id))
            .or_else(|| queues.first());
        if let Some(q) = target {
            self.queue_dialog = Some(QueueDialogState::from_model(q));
        }
    }

    pub(super) fn render_queue_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.queue_dialog.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let qm = self.manager.queue_manager();
        let queues = qm.get_all();
        let mut keep_open = true;
        let mut close_clicked = false;

        let has_confirm_overlay = self.confirm_action.is_some();
        let mut focus_host = std::mem::take(&mut self.modal_focus);
        show_modal_window(
            ctx,
            &mut focus_host,
            ModalWindowConfig {
                id: egui::Id::new(QUEUE_MODAL_ID),
                title: s.queue.title,
                default_width: 540.0,
                default_height: Some(460.0),
                resizable: true,
                order: egui::Order::Middle,
                render_scrim: !has_confirm_overlay,
                interactive: !has_confirm_overlay,
            },
            &mut keep_open,
            p,
            |ui, focus| {
                let content_w = ui.available_width();
                let input_w = (content_w - 130.0).max(160.0);
                ui.horizontal(|ui| {
                    ui.label(s.queue.new_queue);
                    let new_w = (ui.available_width() - 90.0).max(140.0);
                    let new_q_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.new_queue_name)
                            .hint_text(s.queue.new_queue_placeholder)
                            .desired_width(new_w),
                    );
                    focus.set_initial_focus_response(&new_q_resp);
                    if secondary_button(ui, s.queue.create, p).clicked() {
                        let name = state.new_queue_name.trim().to_string();
                        if name.is_empty() {
                            state.feedback = Some((false, s.queue.err_name_empty.to_string()));
                        } else {
                            match self.rt.block_on(qm.add_queue(name)) {
                                Ok(q) => {
                                    state = QueueDialogState::from_model(&q);
                                    state.feedback = Some((true, s.queue.created.to_string()));
                                }
                                Err(e) => {
                                    tracing::warn!("Failed to create queue: {e}");
                                    state.feedback = Some((false, e.to_string()));
                                }
                            }
                        }
                    }
                });
                ui.separator();

                ui.horizontal(|ui| {
                    ui.label(s.queue.select_queue);
                    egui::ComboBox::from_id_salt("manage_q_select")
                        .selected_text(optical_button_text(
                            ui,
                            queues
                                .iter()
                                .find(|q| q.id == state.selected_id)
                                .map(|q| q.name.as_str())
                                .unwrap_or(s.queue.default_name),
                        ))
                        .show_ui(ui, |ui| {
                            for q in &queues {
                                if ui
                                    .selectable_label(
                                        state.selected_id == q.id,
                                        optical_button_text(ui, &q.name),
                                    )
                                    .clicked()
                                {
                                    let prev_tab = state.active_tab;
                                    state = QueueDialogState::from_model(q);
                                    state.active_tab = prev_tab;
                                }
                            }
                        });

                    let is_running = self.manager.is_queue_running(state.selected_id);
                    if is_running {
                        if secondary_button(ui, s.queue.stop, p).clicked() {
                            self.spawn_stop_queue(state.selected_id);
                            ctx.request_repaint();
                        }
                    } else if secondary_button(ui, s.queue.start, p).clicked() {
                        self.spawn_start_queue(state.selected_id);
                        ctx.request_repaint();
                    }

                    if qm.can_delete(state.selected_id) {
                        if danger_outline_button(ui, s.queue.delete, p).clicked() {
                            let (name, item_count) = queues
                                .iter()
                                .find(|q| q.id == state.selected_id)
                                .map(|q| (q.name.clone(), q.queue_items.len()))
                                .unwrap_or_else(|| (state.edit_name.clone(), 0));
                            self.confirm_action = Some(ConfirmActionState::DeleteQueue {
                                id: state.selected_id,
                                name,
                                item_count,
                                is_running,
                            });
                        }
                    } else {
                        ui.label(
                            RichText::new(s.queue.err_cannot_delete_main)
                                .small()
                                .color(p.muted),
                        );
                    }
                });

                let current_items: Vec<DownloadId> = queues
                    .iter()
                    .find(|q| q.id == state.selected_id)
                    .map(|q| q.queue_items.clone())
                    .unwrap_or_default();

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if tab_button(
                        ui,
                        s.queue.tab_settings,
                        state.active_tab == QueueDialogTab::Settings,
                        p,
                    )
                    .clicked()
                    {
                        state.active_tab = QueueDialogTab::Settings;
                    }
                    let items_label = s.fmt_queue_items_tab(current_items.len());
                    if tab_button(
                        ui,
                        &items_label,
                        state.active_tab == QueueDialogTab::Items,
                        p,
                    )
                    .clicked()
                    {
                        state.active_tab = QueueDialogTab::Items;
                    }
                });
                ui.separator();
                ui.add_space(4.0);

                match state.active_tab {
                    QueueDialogTab::Settings => {
                        egui::Grid::new("q_edit_grid")
                            .num_columns(2)
                            .spacing([12.0, 10.0])
                            .show(ui, |ui| {
                                ui.label(s.queue.name);
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.edit_name)
                                        .desired_width(input_w),
                                );
                                ui.end_row();
                                ui.label(s.queue.max_concurrent);
                                ui.add_sized(
                                    [90.0, 24.0],
                                    egui::DragValue::new(&mut state.edit_max_concurrent)
                                        .range(1..=16),
                                );
                                ui.end_row();
                                ui.label(s.power.after_completion);
                                egui::ComboBox::from_id_salt("queue_power_action")
                                    .selected_text(optical_button_text(
                                        ui,
                                        s.power_action_label(state.edit_power_action),
                                    ))
                                    .show_ui(ui, |ui| {
                                        for action in PowerAction::ALL {
                                            ui.selectable_value(
                                                &mut state.edit_power_action,
                                                action,
                                                optical_button_text(
                                                    ui,
                                                    s.power_action_label(action),
                                                ),
                                            );
                                        }
                                    });
                                ui.end_row();
                            });
                        ui.checkbox(&mut state.edit_stop_on_empty, s.queue.stop_on_empty);
                        ui.add_space(6.0);
                        section_heading(ui, s.queue.schedule_heading, p);
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut state.edit_sched_start_enabled, s.queue.auto_start);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.edit_start_time)
                                    .hint_text(s.queue.time_placeholder)
                                    .desired_width(64.0),
                            );
                            ui.checkbox(&mut state.edit_sched_end_enabled, s.queue.auto_stop);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.edit_end_time)
                                    .hint_text(s.queue.time_placeholder)
                                    .desired_width(64.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label(s.queue.days_label);
                            for (i, lbl) in s.common.days_short.iter().enumerate() {
                                ui.checkbox(&mut state.edit_days[i], *lbl);
                            }
                        });

                        let errs = state.validate_edits(s);
                        if !errs.is_empty() {
                            ui.add_space(4.0);
                            for err in &errs {
                                form_error_label(ui, err, p);
                            }
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if let Some((ok, msg)) = &state.feedback {
                                ui.label(RichText::new(msg).small().color(if *ok {
                                    p.success
                                } else {
                                    p.error
                                }));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if primary_button(ui, s.queue.save, errs.is_empty(), p)
                                        .clicked()
                                    {
                                        self.save_queue_edits(&mut state);
                                    }
                                    if secondary_button(ui, s.queue.close, p).clicked() {
                                        close_clicked = true;
                                    }
                                },
                            );
                        });
                    }
                    QueueDialogTab::Items => {
                        let mut pending_op: Option<(&'static str, DownloadId)> = None;
                        if current_items.is_empty() {
                            ui.add_space(16.0);
                            ui.label(RichText::new(s.queue.items_empty).color(p.muted));
                            ui.add_space(16.0);
                        } else {
                            let item_count = current_items.len();
                            egui::ScrollArea::vertical()
                                .id_salt("queue_dialog_items_scroll")
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    for (idx, &item_id) in current_items.iter().enumerate() {
                                        let (label, status) =
                                            resolve_queue_item_label(&self.snapshot, item_id, s);
                                        let (can_up, can_down) =
                                            queue_item_move_bounds(idx, item_count);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("#{}", idx + 1))
                                                    .monospace()
                                                    .small()
                                                    .color(p.muted),
                                            );
                                            if let Some(kind) = status {
                                                status_pill(ui, kind.localized_label(s), kind, p);
                                            }
                                            ui.add(
                                                egui::Label::new(RichText::new(&label).color(
                                                    if status.is_some() {
                                                        p.on_surface
                                                    } else {
                                                        p.muted
                                                    },
                                                ))
                                                .truncate(),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if danger_outline_button(
                                                        ui,
                                                        s.queue.remove_item,
                                                        p,
                                                    )
                                                    .clicked()
                                                    {
                                                        pending_op = Some(("remove", item_id));
                                                    }
                                                    if secondary_button_enabled(
                                                        ui,
                                                        s.queue.move_down,
                                                        can_down,
                                                        p,
                                                    )
                                                    .clicked()
                                                    {
                                                        pending_op = Some(("down", item_id));
                                                    }
                                                    if secondary_button_enabled(
                                                        ui,
                                                        s.queue.move_up,
                                                        can_up,
                                                        p,
                                                    )
                                                    .clicked()
                                                    {
                                                        pending_op = Some(("up", item_id));
                                                    }
                                                },
                                            );
                                        });
                                        ui.separator();
                                    }
                                });
                        }

                        if let Some((op, item_id)) = pending_op {
                            let qid = state.selected_id;
                            let res = match op {
                                "up" => self.rt.block_on(qm.move_up(qid, &[item_id])),
                                "down" => self.rt.block_on(qm.move_down(qid, &[item_id])),
                                _ => self.rt.block_on(qm.remove_from_queue(qid, item_id)),
                            };
                            match res {
                                Ok(()) => {
                                    self.rows_cache.mark_dirty();
                                    ctx.request_repaint();
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        queue_id = qid,
                                        download_id = item_id,
                                        op,
                                        "Failed to update queue items: {e}"
                                    );
                                    state.feedback = Some((false, e.to_string()));
                                }
                            }
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if let Some((ok, msg)) = &state.feedback {
                                ui.label(RichText::new(msg).small().color(if *ok {
                                    p.success
                                } else {
                                    p.error
                                }));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if secondary_button(ui, s.queue.close, p).clicked() {
                                        close_clicked = true;
                                    }
                                },
                            );
                        });
                    }
                }
            },
        );
        self.modal_focus = focus_host;

        if keep_open && !close_clicked {
            self.queue_dialog = Some(state);
        }
    }

    pub(super) fn confirm_delete_queue(&mut self, ctx: &egui::Context, queue_id: i64) {
        let s = self.strings;
        let qm = self.manager.queue_manager();
        if !qm.can_delete(queue_id) || qm.get_queue(queue_id).is_none() {
            return;
        }
        match self.rt.block_on(qm.delete_queue(queue_id)) {
            Ok(true) => {
                if self.filter == SidebarFilter::Queue(queue_id) {
                    self.filter = SidebarFilter::All;
                }
                if let Some(dialog) = self.queue_dialog.as_mut() {
                    if dialog.selected_id == queue_id {
                        if let Ok(main) = qm.get_main_queue() {
                            *dialog = QueueDialogState::from_model(&main);
                        }
                    }
                    dialog.feedback = Some((true, s.queue.deleted.to_string()));
                } else {
                    self.set_toast(ToastKind::Success, s.queue.deleted);
                }
                self.rows_cache.mark_dirty();
                ctx.request_repaint();
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(queue_id, "Failed to delete queue: {e}");
                if let Some(dialog) = self.queue_dialog.as_mut() {
                    dialog.feedback = Some((false, e.to_string()));
                } else {
                    self.set_toast(ToastKind::Error, e.to_string());
                }
                ctx.request_repaint();
            }
        }
    }

    fn save_queue_edits(&self, state: &mut QueueDialogState) {
        let s = self.strings;
        if !state.validate_edits(s).is_empty() {
            return;
        }
        let qm = self.manager.queue_manager();
        let qid = state.selected_id;
        let name = state.edit_name.trim().to_string();
        let max_c = state.edit_max_concurrent.max(1);
        let stop_empty = state.edit_stop_on_empty;
        let power_action = state.edit_power_action;
        let st_en = state.edit_sched_start_enabled;
        let en_en = state.edit_sched_end_enabled;
        let st = NaiveTime::parse_from_str(state.edit_start_time.trim(), "%H:%M").ok();
        let en = NaiveTime::parse_from_str(state.edit_end_time.trim(), "%H:%M").ok();
        let days = state.edit_days;
        match self.rt.block_on(qm.update_queue(qid, |q| {
            q.name = name;
            q.max_concurrent = max_c;
            q.stop_queue_on_empty = stop_empty;
            q.power_action = power_action;
            q.scheduled_times.enabled_start_time = st_en;
            q.scheduled_times.enabled_end_time = en_en;
            if let Some(t) = st {
                q.scheduled_times.start_time = t;
            }
            if let Some(t) = en {
                q.scheduled_times.end_time = t;
            }
            q.scheduled_times.days_of_week.clear();
            for (i, d) in DayOfWeek::ALL.iter().enumerate() {
                if days[i] {
                    q.scheduled_times.days_of_week.insert(*d);
                }
            }
        })) {
            Ok(_) => state.feedback = Some((true, s.queue.updated.to_string())),
            Err(e) => {
                tracing::warn!(queue_id = qid, "Failed to update queue: {e}");
                state.feedback = Some((false, e.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get, Locale};

    #[test]
    fn from_model_maps_all_fields_and_selected_days() {
        let mut q = QueueModel::new(7, "Night");
        q.max_concurrent = 3;
        q.stop_queue_on_empty = true;
        q.power_action = PowerAction::Hibernate;
        q.scheduled_times.start_time = NaiveTime::from_hms_opt(22, 30, 0).unwrap();
        q.scheduled_times.end_time = NaiveTime::from_hms_opt(6, 0, 0).unwrap();
        q.scheduled_times.enabled_start_time = true;
        q.scheduled_times.enabled_end_time = false;
        q.scheduled_times.days_of_week.clear();
        q.scheduled_times.days_of_week.insert(DayOfWeek::Monday);
        q.scheduled_times.days_of_week.insert(DayOfWeek::Sunday);

        let state = QueueDialogState::from_model(&q);
        assert_eq!(state.selected_id, 7);
        assert_eq!(state.edit_name, "Night");
        assert_eq!(state.edit_max_concurrent, 3);
        assert!(state.edit_stop_on_empty);
        assert_eq!(state.edit_power_action, PowerAction::Hibernate);
        assert!(state.edit_sched_start_enabled);
        assert!(!state.edit_sched_end_enabled);
        assert_eq!(state.edit_start_time, "22:30");
        assert_eq!(state.edit_end_time, "06:00");
        assert!(state.edit_days[0]);
        assert!(state.edit_days[6]);
        assert!(!state.edit_days[1]);
        assert!(state.new_queue_name.is_empty());
        assert!(state.feedback.is_none());
    }

    #[test]
    fn validate_edits_collects_name_time_and_days_errors_and_accepts_valid_input() {
        let s = get(Locale::En);
        let mut state = QueueDialogState::from_model(&QueueModel::new(1, "Main"));
        state.edit_name = "   ".to_string();
        state.edit_sched_start_enabled = true;
        state.edit_start_time = "25:00".to_string();
        state.edit_sched_end_enabled = true;
        state.edit_end_time = "not-a-time".to_string();
        state.edit_days = [false; 7];
        assert_eq!(
            state.validate_edits(s),
            vec![
                s.queue.err_name_empty,
                s.queue.err_time_invalid,
                s.queue.err_days_empty
            ]
        );

        state.edit_name = "Main".to_string();
        state.edit_start_time = " 22:15 ".to_string();
        state.edit_end_time = "06:00".to_string();
        state.edit_days[2] = true;
        assert!(state.validate_edits(s).is_empty());

        state.edit_sched_end_enabled = false;
        state.edit_end_time = "garbage".to_string();
        assert!(state.validate_edits(s).is_empty());
        state.edit_sched_start_enabled = false;
        state.edit_days = [false; 7];
        assert!(state.validate_edits(s).is_empty());
    }

    #[test]
    fn queue_item_move_bounds_disable_at_list_edges() {
        assert_eq!(queue_item_move_bounds(0, 1), (false, false));
        assert_eq!(queue_item_move_bounds(0, 3), (false, true));
        assert_eq!(queue_item_move_bounds(1, 3), (true, true));
        assert_eq!(queue_item_move_bounds(2, 3), (true, false));
    }

    #[test]
    fn resolve_queue_item_label_falls_back_to_localized_stale_id() {
        let snapshot = MonitorSnapshot::default();
        let en = get(Locale::En);
        let zh = get(Locale::ZhCn);
        assert_eq!(
            resolve_queue_item_label(&snapshot, 77, en),
            (en.fmt_queue_stale_item(77), None)
        );
        assert_eq!(
            resolve_queue_item_label(&snapshot, 77, zh),
            (zh.fmt_queue_stale_item(77), None)
        );
    }
}
