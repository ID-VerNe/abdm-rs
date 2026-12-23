use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use abdm_core::{DownloadId, DownloadJobStatus, QueueModel};
use abdm_engine::MonitorSnapshot;
use abdm_win::keep_awake::KeepAwakeGuard;

use super::delete_confirm::{DeleteConfirmState, DeleteTarget};
use super::widgets::{map_job_status, RowAction};
use super::{AbdmApp, ToastKind};
use crate::backend::UiIncomingEvent;
use crate::view_model::{RowStatusKind, RowSummary};

/// Projects the monitor snapshot into table rows. Pure so ordering, fallback
/// category labels, speed selection and error mapping are unit-testable without
/// constructing the full egui application.
pub(super) fn build_rows_from_snapshot(
    snapshot: &MonitorSnapshot,
    cat_names: &HashMap<i64, String>,
    item_cats: &HashMap<DownloadId, i64>,
    none_label: &str,
    use_average_speed: bool,
    queue_lookup: &dyn Fn(DownloadId) -> Option<i64>,
) -> Vec<RowSummary> {
    let mut rows = Vec::with_capacity(snapshot.active.len() + snapshot.completed.len());

    for a in &snapshot.active {
        let cat_id = item_cats.get(&a.id).copied();
        let category_name = cat_id
            .and_then(|cid| cat_names.get(&cid))
            .cloned()
            .unwrap_or_else(|| none_label.to_string());
        let error_message = match &a.status {
            DownloadJobStatus::Canceled {
                reason,
                is_normal: false,
            } => Some(reason.clone()),
            _ => None,
        };
        let speed = if a.status.is_active() {
            if use_average_speed {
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
            queue_id: queue_lookup(a.id),
            error_message,
        });
    }

    for c in &snapshot.completed {
        let cat_id = item_cats.get(&c.id).copied();
        let category_name = cat_id
            .and_then(|cid| cat_names.get(&cid))
            .cloned()
            .unwrap_or_else(|| none_label.to_string());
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
            queue_id: queue_lookup(c.id),
            error_message: None,
        });
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct QueueTickPlan {
    pub stop_queue: bool,
    pub spawn_item: Option<DownloadId>,
}

/// Decides whether one running queue should start a single item or be removed
/// from the running set this frame.
pub(super) fn plan_queue_tick(
    queue: &QueueModel,
    active_ids: &HashSet<DownloadId>,
    unfinished_can_resume: &HashMap<DownloadId, bool>,
) -> QueueTickPlan {
    let current_in_q = queue
        .queue_items
        .iter()
        .filter(|id| active_ids.contains(id))
        .count();
    let limit = queue.max_concurrent.max(1) as usize;
    let mut remaining_unfinished = 0usize;
    let mut spawn_item = None;

    for &item_id in &queue.queue_items {
        if let Some(&can_resume) = unfinished_can_resume.get(&item_id) {
            remaining_unfinished += 1;
            if current_in_q < limit && can_resume {
                spawn_item = Some(item_id);
                break;
            }
        }
    }
    QueueTickPlan {
        stop_queue: queue.stop_queue_on_empty && remaining_unfinished == 0,
        spawn_item,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EscapeTarget {
    DeleteConfirm,
    CategoryDialog,
    QueueDialog,
    SettingsDialog,
    Search,
    None,
}

pub(super) fn escape_target(
    has_delete_confirm: bool,
    has_category_dialog: bool,
    has_queue_dialog: bool,
    has_settings_dialog: bool,
    search_empty: bool,
) -> EscapeTarget {
    if has_delete_confirm {
        EscapeTarget::DeleteConfirm
    } else if has_category_dialog {
        EscapeTarget::CategoryDialog
    } else if has_queue_dialog {
        EscapeTarget::QueueDialog
    } else if has_settings_dialog {
        EscapeTarget::SettingsDialog
    } else if !search_empty {
        EscapeTarget::Search
    } else {
        EscapeTarget::None
    }
}

pub(super) fn next_row_selection(current: Option<usize>, len: usize, up: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    match (current, up) {
        (Some(i), true) => Some(if i > last { last } else { i.saturating_sub(1) }),
        (Some(i), false) => Some(if i >= last { last } else { i + 1 }),
        (None, _) => Some(0),
    }
}

impl AbdmApp {
    pub(super) fn build_rows(&self) -> Vec<RowSummary> {
        let cats = self.categories.read();
        let cat_names: HashMap<i64, String> = cats.iter().map(|c| (c.id, c.name.clone())).collect();
        let item_cats = self.item_categories.read();
        let qm = self.manager.queue_manager();

        build_rows_from_snapshot(
            &self.snapshot,
            &cat_names,
            &item_cats,
            self.strings.common.none,
            self.settings.use_average_speed,
            &|id| qm.find_item_in_queue(id),
        )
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
        let unfinished_can_resume: HashMap<DownloadId, bool> = self
            .snapshot
            .active
            .iter()
            .map(|a| (a.id, a.can_be_resumed()))
            .collect();

        let mut to_stop = Vec::new();
        let mut to_spawn = Vec::new();
        for &qid in &self.running_queues.clone() {
            let Some(q) = qm.get_queue(qid) else {
                to_stop.push(qid);
                continue;
            };
            let plan = plan_queue_tick(&q, &active_ids, &unfinished_can_resume);
            if let Some(item_id) = plan.spawn_item {
                to_spawn.push(item_id);
            }
            if plan.stop_queue {
                to_stop.push(qid);
            }
        }
        for item_id in to_spawn {
            self.spawn_start(item_id);
        }
        for qid in to_stop {
            self.running_queues.remove(&qid);
        }
    }

    pub(super) fn update_keep_awake(&mut self) {
        let active = self.snapshot.active_count > 0;
        if active && self.keep_awake.is_none() {
            self.keep_awake = KeepAwakeGuard::new()
                .map_err(|e| tracing::debug!("Failed to acquire keep-awake guard: {e}"))
                .ok();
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
                        self.restore_main_window(ctx);
                    }
                }
                UiIncomingEvent::StatusMessage(msg) => self.set_toast(ToastKind::Info, msg),
            }
        }
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context, rows: &[&RowSummary]) {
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
            match escape_target(
                self.delete_confirm.is_some(),
                self.category_dialog.is_some(),
                self.queue_dialog.is_some(),
                self.settings_dialog.is_some(),
                self.search.is_empty(),
            ) {
                EscapeTarget::DeleteConfirm => self.delete_confirm = None,
                EscapeTarget::CategoryDialog => self.category_dialog = None,
                EscapeTarget::QueueDialog => self.queue_dialog = None,
                EscapeTarget::SettingsDialog => self.settings_dialog = None,
                EscapeTarget::Search => self.search.clear(),
                EscapeTarget::None => {
                    if !self.selection.is_empty() {
                        self.selection.clear();
                    }
                }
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

        let visible_ids: Vec<DownloadId> = rows.iter().map(|row| row.id).collect();
        let ctrl_a = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A));
        if ctrl_a {
            if !visible_ids.is_empty() {
                self.selection.select_all_visible(&visible_ids);
                ctx.request_repaint();
            }
            return;
        }

        let shift = ctx.input(|i| i.modifiers.shift);
        let arrow_modifiers = if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        let space = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        let del = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        let up = ctx.input_mut(|i| i.consume_key(arrow_modifiers, egui::Key::ArrowUp));
        let down = ctx.input_mut(|i| i.consume_key(arrow_modifiers, egui::Key::ArrowDown));

        if (up || down) && !visible_ids.is_empty() {
            if self
                .selection
                .move_cursor(&visible_ids, up, shift)
                .is_some()
            {
                self.scroll_to_selected = true;
                ctx.request_repaint();
            }
            return;
        }

        let selected_rows: Vec<&RowSummary> = rows
            .iter()
            .copied()
            .filter(|row| self.selection.contains(row.id))
            .collect();
        if selected_rows.is_empty() {
            return;
        }

        if space {
            let any_active = selected_rows.iter().any(|r| r.status.is_active());
            if any_active {
                for row in selected_rows
                    .iter()
                    .filter(|r| r.status.is_active())
                {
                    self.spawn_pause(row.id);
                }
            } else {
                for row in selected_rows
                    .iter()
                    .filter(|r| !r.status.is_finished())
                {
                    self.spawn_resume(row.id);
                }
            }
        } else if del {
            self.delete_confirm = Some(DeleteConfirmState::for_rows(
                &selected_rows,
                self.settings.delete_local_file_by_default,
            ));
        }
    }

    pub(super) fn execute_row_action(&mut self, ctx: &egui::Context, action: RowAction) {
        let s = self.strings;
        match action {
            RowAction::Select(id, _gesture) => {
                // Table clicks carry a SelectGesture and are applied in render_table
                // against the visible row order; this fallback covers other callers.
                self.selection.select_single(id);
            }
            RowAction::OpenProgress(id) => {
                self.selection.select_single(id);
                self.open_progress_windows.insert(id);
            }
            RowAction::Resume(id) => self.spawn_resume(id),
            RowAction::Pause(id) => self.spawn_pause(id),
            RowAction::OpenFile(path) => {
                if let Err(e) = abdm_win::shell::open_path(&path) {
                    tracing::warn!(path = %path.display(), "Failed to open downloaded file: {e}");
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
                    tracing::warn!(path = %path.display(), "Failed to open download folder: {e}");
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
                        tracing::warn!(download_id = id, "Failed to reset download: {e}");
                        ui_events.push(UiIncomingEvent::StatusMessage(format!("{e}")));
                    }
                });
                self.refresh_snapshot_now();
                ctx.request_repaint();
                self.set_toast(ToastKind::Info, s.common.reset);
            }
            RowAction::AskDelete(id, name, is_finished) => {
                self.delete_confirm = Some(DeleteConfirmState::for_target(
                    id,
                    name,
                    is_finished,
                    self.settings.delete_local_file_by_default,
                ));
            }
        }
    }

    pub(super) fn delete_downloads(
        &mut self,
        ctx: &egui::Context,
        targets: &[DeleteTarget],
        also_delete_file: bool,
    ) {
        let s = self.strings;
        let mut removed = 0usize;
        let mut first_error: Option<String> = None;
        for target in targets {
            self.remove_item_from_local_state(target.id);
            let delete_local_file = also_delete_file && target.is_finished;
            match self.rt.block_on(self.manager.remove(target.id, delete_local_file)) {
                Ok(()) => removed += 1,
                Err(e) => {
                    tracing::warn!(download_id = target.id, "Failed to remove download: {e}");
                    if first_error.is_none() {
                        first_error = Some(format!("{e}"));
                    }
                }
            }
        }
        self.refresh_snapshot_now();
        ctx.request_repaint();
        if let Some(err) = first_error {
            self.set_toast(ToastKind::Error, err);
        } else if targets.len() == 1 {
            if let Some(target) = targets.first() {
                self.set_toast(ToastKind::Success, s.fmt_removed_item(&target.name));
            }
        } else if removed > 0 {
            self.set_toast(ToastKind::Success, s.fmt_removed_items(removed));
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
        if self.selection.contains(id) {
            self.selection.remove(id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::DownloadStatus;
    use abdm_engine::{CompletedDownloadItemState, ProcessingDownloadItemState};

    fn active_item(id: DownloadId, status: DownloadJobStatus) -> ProcessingDownloadItemState {
        ProcessingDownloadItemState {
            id,
            folder: format!(r"C:\Downloads\{id}"),
            name: format!("item-{id}.bin"),
            download_link: format!("https://example.test/item-{id}.bin"),
            content_length: 1000,
            save_location: format!(r"C:\Downloads\{id}\item-{id}.bin"),
            date_added: 100 + id,
            start_time: None,
            complete_time: None,
            status,
            download_status: DownloadStatus::Added,
            speed: 100,
            average_speed: 250,
            support_resume: Some(true),
            parts: Vec::new(),
            progress: 250,
            percent: Some(25),
            remaining_time: Some(30),
            is_waiting: false,
            is_hls: false,
            duration: None,
            total_segments: 0,
            completed_segments: 0,
        }
    }

    fn completed_item(id: DownloadId) -> CompletedDownloadItemState {
        CompletedDownloadItemState {
            id,
            folder: format!(r"C:\Downloads\{id}"),
            name: format!("done-{id}.bin"),
            download_link: format!("https://example.test/done-{id}.bin"),
            content_length: 2048,
            save_location: format!(r"C:\Downloads\{id}\done-{id}.bin"),
            date_added: 900 + id,
            start_time: Some(1),
            complete_time: Some(2),
        }
    }

    fn queue(id: i64, items: Vec<DownloadId>, max_concurrent: u32) -> QueueModel {
        let mut q = QueueModel::new(id, "Q");
        q.queue_items = items;
        q.max_concurrent = max_concurrent;
        q.stop_queue_on_empty = true;
        q
    }

    #[test]
    fn build_rows_maps_active_and_completed_fields() {
        let snapshot = MonitorSnapshot {
            active: vec![
                active_item(1, DownloadJobStatus::Downloading),
                {
                    let mut a = active_item(
                        2,
                        DownloadJobStatus::Canceled {
                            reason: "network down".into(),
                            is_normal: false,
                        },
                    );
                    a.content_length = 0;
                    a.percent = None;
                    a.progress = 0;
                    a
                },
                active_item(
                    3,
                    DownloadJobStatus::Canceled {
                        reason: "paused by user".into(),
                        is_normal: true,
                    },
                ),
            ],
            completed: vec![completed_item(4)],
            ..Default::default()
        };

        let cat_names = HashMap::from([(10, "Video".to_string())]);
        let item_cats = HashMap::from([(1, 10), (4, 10), (2, 99)]);
        let rows =
            build_rows_from_snapshot(&snapshot, &cat_names, &item_cats, "None", true, &|id| {
                (id == 1 || id == 3).then_some(7)
            });
        assert_eq!(rows.len(), 4);

        let r1 = &rows[0];
        assert_eq!(r1.id, 1);
        assert_eq!(r1.name, "item-1.bin");
        assert_eq!(r1.link, "https://example.test/item-1.bin");
        assert_eq!(r1.folder, r"C:\Downloads\1");
        assert_eq!(r1.size, Some(1000));
        assert_eq!(r1.percent, Some(25.0));
        assert_eq!(r1.speed, 250, "average speed selected");
        assert_eq!(r1.eta_secs, Some(30));
        assert_eq!(r1.status, RowStatusKind::Downloading);
        assert_eq!(r1.category_id, Some(10));
        assert_eq!(r1.category_name, "Video");
        assert_eq!(r1.queue_id, Some(7));
        assert_eq!(r1.error_message, None);
        assert_eq!(r1.date_added_ms, 101);

        // Error cancel: exposes reason, ignores speed, drops size/eta, unknown category falls back.
        let r2 = &rows[1];
        assert_eq!(r2.status, RowStatusKind::Error);
        assert_eq!(r2.error_message.as_deref(), Some("network down"));
        assert_eq!(r2.speed, 0);
        assert_eq!(r2.eta_secs, None);
        assert_eq!(r2.size, None);
        assert_eq!(r2.percent, None);
        assert_eq!(r2.category_name, "None");
        assert_eq!(r2.queue_id, None);

        // Normal cancel is a pause, not an error.
        let r3 = &rows[2];
        assert_eq!(r3.status, RowStatusKind::Paused);
        assert_eq!(r3.error_message, None);
        assert_eq!(r3.speed, 0);
        assert_eq!(r3.eta_secs, None);
        assert_eq!(r3.queue_id, Some(7));

        // Completed rows are always 100% / Finished regardless of average-speed setting.
        let r4 = &rows[3];
        assert_eq!(r4.status, RowStatusKind::Finished);
        assert_eq!(r4.percent, Some(100.0));
        assert_eq!(r4.speed, 0);
        assert_eq!(r4.eta_secs, None);
        assert_eq!(r4.size, Some(2048));
        assert_eq!(r4.category_name, "Video");
        assert_eq!(r4.error_message, None);
    }

    #[test]
    fn build_rows_uses_instant_speed_when_average_speed_disabled() {
        let snapshot = MonitorSnapshot {
            active: vec![active_item(1, DownloadJobStatus::Downloading)],
            ..Default::default()
        };
        let rows = build_rows_from_snapshot(
            &snapshot,
            &HashMap::new(),
            &HashMap::new(),
            "None",
            false,
            &|_| None,
        );
        assert_eq!(rows[0].speed, 100);
        assert_eq!(rows[0].category_name, "None");
    }

    #[test]
    fn queue_tick_spawns_first_resumable_item_within_limit() {
        let q = queue(1, vec![1, 2, 3], 2);
        let active_ids = HashSet::from([1]);
        // 1 active, 2 paused/resumable, 3 error/resumable: 2 should start first.
        let unfinished = HashMap::from([(2, true), (3, true)]);
        let plan = plan_queue_tick(&q, &active_ids, &unfinished);
        assert_eq!(plan.spawn_item, Some(2));
        assert!(!plan.stop_queue);
    }

    #[test]
    fn queue_tick_respects_limit_and_treats_zero_as_one() {
        let q = queue(1, vec![1, 2, 3], 0);
        let active_ids = HashSet::from([1]);
        let unfinished = HashMap::from([(1, false), (2, true)]);
        let plan = plan_queue_tick(&q, &active_ids, &unfinished);
        assert_eq!(
            plan.spawn_item, None,
            "zero max_concurrent clamps to one active slot"
        );
        assert!(!plan.stop_queue);

        // Active item outside this queue does not consume this queue's slot.
        let other_active = HashSet::from([99]);
        let plan = plan_queue_tick(&q, &other_active, &unfinished);
        assert_eq!(plan.spawn_item, Some(2));
    }

    #[test]
    fn queue_tick_skips_active_and_non_resumable_items_until_resumable_one() {
        let q = queue(1, vec![1, 2, 3], 3);
        let active_ids = HashSet::from([1]);
        // 1 running (cannot resume), 2 waiting (cannot resume), 3 paused -> start 3.
        let unfinished = HashMap::from([(1, false), (2, false), (3, true)]);
        let plan = plan_queue_tick(&q, &active_ids, &unfinished);
        assert_eq!(plan.spawn_item, Some(3));
        assert!(!plan.stop_queue);
    }

    #[test]
    fn queue_tick_stops_empty_queue_only_when_flag_enabled() {
        let pending = queue(1, vec![1, 2], 2);
        let active_ids = HashSet::new();
        // Items are already completed/removed from the active snapshot.
        let unresolved = HashMap::new();
        let plan = plan_queue_tick(&pending, &active_ids, &unresolved);
        assert!(plan.stop_queue);
        assert_eq!(plan.spawn_item, None);

        let mut keep = pending.clone();
        keep.stop_queue_on_empty = false;
        let plan = plan_queue_tick(&keep, &active_ids, &unresolved);
        assert!(!plan.stop_queue);
        assert_eq!(plan.spawn_item, None);
    }

    #[test]
    fn escape_target_follows_dialog_priority_then_search() {
        assert_eq!(
            escape_target(true, true, true, true, false),
            EscapeTarget::DeleteConfirm
        );
        assert_eq!(
            escape_target(false, true, true, true, false),
            EscapeTarget::CategoryDialog
        );
        assert_eq!(
            escape_target(false, false, true, true, false),
            EscapeTarget::QueueDialog
        );
        assert_eq!(
            escape_target(false, false, false, true, false),
            EscapeTarget::SettingsDialog
        );
        assert_eq!(
            escape_target(false, false, false, false, false),
            EscapeTarget::Search
        );
        assert_eq!(
            escape_target(false, false, false, false, true),
            EscapeTarget::None
        );
    }

    #[test]
    fn next_row_selection_handles_empty_bounds_and_missing_selection() {
        assert_eq!(next_row_selection(Some(0), 0, true), None);
        assert_eq!(next_row_selection(None, 3, true), Some(0));
        assert_eq!(next_row_selection(None, 3, false), Some(0));
        assert_eq!(next_row_selection(Some(0), 3, true), Some(0));
        assert_eq!(next_row_selection(Some(1), 3, true), Some(0));
        assert_eq!(next_row_selection(Some(1), 3, false), Some(2));
        assert_eq!(next_row_selection(Some(2), 3, false), Some(2));
        // Out-of-range current index clamps instead of panicking.
        assert_eq!(next_row_selection(Some(99), 3, true), Some(2));
        assert_eq!(next_row_selection(Some(99), 3, false), Some(2));
    }
}
