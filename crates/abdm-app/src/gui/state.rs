use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use abdm_core::{DownloadId, DownloadJobStatus};
use abdm_engine::ProcessingDownloadItemState;
use abdm_win::keep_awake::KeepAwakeGuard;

use super::download_table::DeleteConfirmState;
use super::widgets::{map_job_status, RowAction};
use super::{AbdmApp, ToastKind};
use crate::backend::UiIncomingEvent;
use crate::view_model::{RowStatusKind, RowSummary};

impl AbdmApp {
    pub(super) fn build_rows(&self) -> Vec<RowSummary> {
        let cats = self.categories.read();
        let cat_names: HashMap<i64, String> =
            cats.iter().map(|c| (c.id, c.name.clone())).collect();
        let item_cats = self.item_categories.read();
        let qm = self.manager.queue_manager();

        let mut rows = Vec::with_capacity(self.snapshot.active.len() + self.snapshot.completed.len());

        for a in &self.snapshot.active {
            let cat_id = item_cats.get(&a.id).copied();
            let category_name = cat_id
                .and_then(|cid| cat_names.get(&cid))
                .cloned()
                .unwrap_or_else(|| self.strings.common.none.to_string());
            let error_message = match &a.status {
                DownloadJobStatus::Canceled {
                    reason,
                    is_normal: false,
                } => Some(reason.clone()),
                _ => None,
            };
            let speed = if a.status.is_active() {
                if self.settings.use_average_speed {
                    a.average_speed
                } else {
                    a.speed
                }
            } else {
                0
            };
            rows.push(RowSummary {
                id: a.id,
                name: a.name.clone(),
                link: a.download_link.clone(),
                folder: a.folder.clone(),
                size: (a.content_length > 0).then_some(a.content_length as u64),
                percent: a.percent.map(|p| p as f32),
                speed,
                eta_secs: a.status.is_active().then_some(a.remaining_time).flatten(),
                status: map_job_status(&a.status, a.is_waiting, a.progress > 0),
                date_added_ms: a.date_added,
                category_id: cat_id,
                category_name,
                queue_id: qm.find_item_in_queue(a.id),
                error_message,
            });
        }

        for c in &self.snapshot.completed {
            let cat_id = item_cats.get(&c.id).copied();
            let category_name = cat_id
                .and_then(|cid| cat_names.get(&cid))
                .cloned()
                .unwrap_or_else(|| self.strings.common.none.to_string());
            let size = (c.content_length > 0).then_some(c.content_length as u64);
            rows.push(RowSummary {
                id: c.id,
                name: c.name.clone(),
                link: c.download_link.clone(),
                folder: c.folder.clone(),
                size,
                percent: Some(100.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Finished,
                date_added_ms: c.date_added,
                category_id: cat_id,
                category_name,
                queue_id: qm.find_item_in_queue(c.id),
                error_message: None,
            });
        }
        rows
    }

    pub(super) fn tick_queues(&mut self) {
        while let Ok(qid) = self.queue_start_rx.try_recv() {
            self.running_queues.insert(qid);
        }
        if self.running_queues.is_empty() {
            return;
        }
        let qm = self.manager.queue_manager();
        let active_ids: HashSet<DownloadId> = self
            .snapshot
            .active
            .iter()
            .filter(|a| a.status.is_active())
            .map(|a| a.id)
            .collect();
        let unfinished_ids: HashMap<DownloadId, &ProcessingDownloadItemState> =
            self.snapshot.active.iter().map(|a| (a.id, a)).collect();

        let mut to_stop = Vec::new();
        for &qid in &self.running_queues.clone() {
            let Some(q) = qm.get_queue(qid) else {
                to_stop.push(qid);
                continue;
            };
            let current_in_q = q
                .queue_items
                .iter()
                .filter(|id| active_ids.contains(id))
                .count();
            let mut remaining_unfinished = 0usize;
            let limit = q.max_concurrent.max(1) as usize;

            for &item_id in &q.queue_items {
                if let Some(state) = unfinished_ids.get(&item_id) {
                    remaining_unfinished += 1;
                    if current_in_q < limit && state.can_be_resumed() {
                        self.spawn_start(item_id);
                        break;
                    }
                }
            }
            if q.stop_queue_on_empty && remaining_unfinished == 0 {
                to_stop.push(qid);
            }
        }
        for qid in to_stop {
            self.running_queues.remove(&qid);
        }
    }

    pub(super) fn update_keep_awake(&mut self) {
        let active = self.snapshot.active_count > 0;
        if active && self.keep_awake.is_none() {
            self.keep_awake = KeepAwakeGuard::new().ok();
        } else if !active {
            if let Some(g) = self.keep_awake.take() {
                g.release();
            }
        }
    }

    pub(super) fn handle_incoming_events(&mut self, ctx: &egui::Context) {
        for ev in self.ui_events.drain() {
            match ev {
                UiIncomingEvent::OpenAddDialog(prefills) => {
                    self.open_add_dialog_with_prefills(prefills);
                }
                UiIncomingEvent::FocusWindow => {
                    if self.add_dialog.is_some() {
                        // Browser wake-ups must only surface the standalone
                        // add-download window; leave the main window minimized.
                        self.request_add_dialog_focus();
                        ctx.request_repaint();
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
                UiIncomingEvent::StatusMessage(msg) => self.set_toast(ToastKind::Info, msg),
            }
        }
    }

    pub(super) fn handle_shortcuts(
        &mut self,
        ctx: &egui::Context,
        rows: &[RowSummary],
        selected_row: Option<&RowSummary>,
    ) {
        let ctrl_n = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N));
        let ctrl_f = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));

        if ctrl_n {
            self.open_add_dialog_with_prefills(vec![]);
            return;
        }
        if ctrl_f {
            self.focus_search_requested = true;
            return;
        }
        if esc {
            if self.delete_confirm.is_some() {
                self.delete_confirm = None;
            } else if self.category_dialog.is_some() {
                self.category_dialog = None;
            } else if self.queue_dialog.is_some() {
                self.queue_dialog = None;
            } else if self.settings_dialog.is_some() {
                self.settings_dialog = None;
            } else if !self.search.is_empty() {
                self.search.clear();
            }
            return;
        }

        let any_dialog_open = self.delete_confirm.is_some()
            || self.category_dialog.is_some()
            || self.queue_dialog.is_some()
            || self.settings_dialog.is_some();
        if any_dialog_open || ctx.wants_keyboard_input() {
            return;
        }

        let space = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        let del = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        let up = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
        let down = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));

        if (up || down) && !rows.is_empty() {
            let cur = self
                .selected_id
                .and_then(|id| rows.iter().position(|r| r.id == id));
            let next = match (cur, up) {
                (Some(i), true) => i.saturating_sub(1),
                (None, true) => 0,
                (Some(i), false) => (i + 1).min(rows.len() - 1),
                (None, false) => 0,
            };
            self.selected_id = Some(rows[next].id);
            self.scroll_to_selected = true;
            ctx.request_repaint();
            return;
        }

        if space {
            if let Some(row) = selected_row {
                if row.status.is_active() {
                    self.spawn_pause(row.id);
                } else if !row.status.is_finished() {
                    self.spawn_resume(row.id);
                }
            }
        } else if del {
            if let Some(row) = selected_row {
                self.delete_confirm = Some(DeleteConfirmState::for_row(
                    row,
                    self.settings.delete_local_file_by_default,
                ));
            }
        }
    }

    pub(super) fn execute_row_action(&mut self, ctx: &egui::Context, action: RowAction) {
        let s = self.strings;
        match action {
            RowAction::Select(id) => {
                self.selected_id = Some(id);
                self.scroll_to_selected = true;
            }
            RowAction::OpenProgress(id) => {
                self.selected_id = Some(id);
                self.scroll_to_selected = true;
                self.open_progress_windows.insert(id);
            }
            RowAction::Resume(id) => self.spawn_resume(id),
            RowAction::Pause(id) => self.spawn_pause(id),
            RowAction::OpenFile(path) => {
                if let Err(e) = abdm_win::shell::open_path(&path) {
                    self.set_toast(ToastKind::Error, format!("{e}"));
                }
            }
            RowAction::OpenFolder(path) => {
                let res = if path.exists() {
                    abdm_win::shell::reveal_in_explorer(&path)
                } else if let Some(parent) = path.parent() {
                    abdm_win::shell::open_folder(parent)
                } else {
                    abdm_win::shell::open_folder(&path)
                };
                if let Err(e) = res {
                    self.set_toast(ToastKind::Error, format!("{e}"));
                }
            }
            RowAction::CopyLink(link) => {
                ctx.copy_text(link);
                self.set_toast(ToastKind::Success, s.toast.link_copied);
            }
            RowAction::Reset(id) => {
                let mgr = Arc::clone(&self.manager);
                let ui_events = self.ui_events.clone();
                self.rt.spawn(async move {
                    if let Err(e) = mgr.reset(id).await {
                        ui_events.push(UiIncomingEvent::StatusMessage(format!("{e}")));
                    }
                });
                self.refresh_snapshot_now();
                ctx.request_repaint();
                self.set_toast(ToastKind::Info, s.common.reset);
            }
            RowAction::AskDelete(id, name, is_finished) => {
                self.delete_confirm = Some(DeleteConfirmState {
                    id,
                    name,
                    is_finished,
                    also_delete_file: is_finished && self.settings.delete_local_file_by_default,
                });
            }
        }
    }

    pub(super) fn delete_download(
        &mut self,
        ctx: &egui::Context,
        id: DownloadId,
        name: &str,
        also_delete_file: bool,
    ) {
        let s = self.strings;
        self.remove_item_from_local_state(id);
        let res = self.rt.block_on(self.manager.remove(id, also_delete_file));
        self.refresh_snapshot_now();
        ctx.request_repaint();
        match res {
            Ok(()) => self.set_toast(ToastKind::Success, s.fmt_removed_item(name)),
            Err(e) => self.set_toast(ToastKind::Error, format!("{e}")),
        }
    }

    fn remove_item_from_local_state(&mut self, id: DownloadId) {
        self.snapshot.active.retain(|a| a.id != id);
        self.snapshot.completed.retain(|c| c.id != id);
        self.snapshot.active_count = self
            .snapshot
            .active
            .iter()
            .filter(|a| a.status.is_active())
            .count();
        self.open_progress_windows.remove(&id);
        self.pending_progress_opens.remove(&id);
        if self.selected_id == Some(id) {
            self.selected_id = None;
        }
        self.item_categories.write().remove(&id);
        let mut cat_changed = false;
        {
            let mut cats = self.categories.write();
            for cat in cats.iter_mut() {
                let before = cat.items.len();
                cat.remove_item(id);
                if cat.items.len() != before {
                    cat_changed = true;
                }
            }
        }
        if cat_changed {
            self.persist_categories();
        }
    }
}
