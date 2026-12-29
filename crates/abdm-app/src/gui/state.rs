use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use abdm_core::{Category, DownloadId, DownloadJobStatus, DownloadStatus, QueueEvent, QueueModel};
use abdm_engine::MonitorSnapshot;
use abdm_win::keep_awake::KeepAwakeGuard;
use parking_lot::RwLock;

use super::delete_confirm::{ConfirmActionState, DeleteConfirmState, DeleteTarget};
use super::selection::SelectionState;
use super::widgets::{map_job_status, RowAction};
use super::{AbdmApp, ToastKind};
use crate::backend::UiIncomingEvent;
use crate::i18n::Strings;
use crate::view_model::{
    filter_and_sort_rows_with_order, RowStatusKind, RowSummary, SidebarFilter, SortColumn,
    SortOrder,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct IncomingToastAction {
    pub(super) kind: ToastKind,
    pub(super) message: String,
    pub(super) refresh_snapshot: bool,
}

pub(super) fn resolve_incoming_toast(
    ev: UiIncomingEvent,
    strings: &Strings,
) -> Option<IncomingToastAction> {
    match ev {
        UiIncomingEvent::InfoToast {
            message,
            refresh_snapshot,
        } => Some(IncomingToastAction {
            kind: ToastKind::Info,
            message,
            refresh_snapshot,
        }),
        UiIncomingEvent::SuccessToast {
            message,
            refresh_snapshot,
        } => Some(IncomingToastAction {
            kind: ToastKind::Success,
            message,
            refresh_snapshot,
        }),
        UiIncomingEvent::ErrorToast {
            message,
            refresh_snapshot,
        } => Some(IncomingToastAction {
            kind: ToastKind::Error,
            message,
            refresh_snapshot,
        }),
        UiIncomingEvent::SilentBrowserDownloadAdded { id } => Some(IncomingToastAction {
            kind: ToastKind::Success,
            message: strings.fmt_added_from_browser(id),
            refresh_snapshot: true,
        }),
        UiIncomingEvent::OpenAddDialog(_)
        | UiIncomingEvent::FocusWindow
        | UiIncomingEvent::QueueEvent(_)
        | UiIncomingEvent::DownloadCompleted { .. }
        | UiIncomingEvent::DownloadError { .. }
        | UiIncomingEvent::DownloadRemoved { .. }
        | UiIncomingEvent::RefreshSnapshot => None,
    }
}

pub(super) struct DeleteResult {
    pub id: DownloadId,
    pub name: String,
    pub result: Result<(), String>,
}

pub(super) struct DeleteBatchResult {
    pub results: Vec<DeleteResult>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn should_block_main_shortcuts(
    has_delete_confirm: bool,
    has_confirm_action: bool,
    has_category_dialog: bool,
    has_queue_dialog: bool,
    has_settings_dialog: bool,
    has_add_dialog: bool,
    has_edit_dialog: bool,
    wants_keyboard_input: bool,
) -> bool {
    has_delete_confirm
        || has_confirm_action
        || has_category_dialog
        || has_queue_dialog
        || has_settings_dialog
        || has_add_dialog
        || has_edit_dialog
        || wants_keyboard_input
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextMenuShortcutTarget {
    SidebarPopup(egui::Id),
    ToolbarActions,
}

pub(super) fn resolve_context_menu_shortcut(
    focused_sidebar_popup: Option<egui::Id>,
    has_selected_rows: bool,
) -> Option<ContextMenuShortcutTarget> {
    if let Some(popup_id) = focused_sidebar_popup {
        Some(ContextMenuShortcutTarget::SidebarPopup(popup_id))
    } else if has_selected_rows {
        Some(ContextMenuShortcutTarget::ToolbarActions)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RowShortcutInput {
    pub enter: bool,
    pub space: bool,
    pub delete: bool,
    pub ctrl_e: bool,
    pub ctrl_c: bool,
    pub ctrl_o: bool,
    pub widget_has_focus: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MainShortcutAction {
    Row(RowAction),
    PauseOrResumeSelected,
    AskDeleteSelected,
}

pub(super) fn resolve_row_shortcut(
    input: RowShortcutInput,
    lead: &RowSummary,
    file_exists: bool,
) -> Option<MainShortcutAction> {
    if input.enter && !input.widget_has_focus {
        let full_path = std::path::PathBuf::from(&lead.folder).join(&lead.name);
        return if lead.status.is_finished() && file_exists {
            Some(MainShortcutAction::Row(RowAction::OpenFile(full_path)))
        } else {
            Some(MainShortcutAction::Row(RowAction::OpenProgress(lead.id)))
        };
    }
    if input.ctrl_e {
        return (!lead.status.is_finished())
            .then_some(MainShortcutAction::Row(RowAction::EditDownload(lead.id)));
    }
    if input.ctrl_c {
        return Some(MainShortcutAction::Row(RowAction::CopyLink(
            lead.link.clone(),
        )));
    }
    if input.ctrl_o {
        let full_path = std::path::PathBuf::from(&lead.folder).join(&lead.name);
        return Some(MainShortcutAction::Row(RowAction::OpenFolder(full_path)));
    }
    if input.space && !input.widget_has_focus {
        return Some(MainShortcutAction::PauseOrResumeSelected);
    }
    if input.delete {
        return Some(MainShortcutAction::AskDeleteSelected);
    }
    None
}

fn hash_job_status(status: &DownloadJobStatus, hasher: &mut DefaultHasher) {
    match status {
        DownloadJobStatus::Downloading => 0u8.hash(hasher),
        DownloadJobStatus::Retrying {
            time_until_retry_ms,
        } => {
            1u8.hash(hasher);
            time_until_retry_ms.hash(hasher);
        }
        DownloadJobStatus::Resuming => 2u8.hash(hasher),
        DownloadJobStatus::PreparingFile { percent } => {
            3u8.hash(hasher);
            percent.hash(hasher);
        }
        DownloadJobStatus::Canceled { reason, is_normal } => {
            4u8.hash(hasher);
            reason.hash(hasher);
            is_normal.hash(hasher);
        }
        DownloadJobStatus::Idle => 5u8.hash(hasher),
        DownloadJobStatus::Finished => 6u8.hash(hasher),
    }
}

pub(super) fn compute_rows_fingerprint(
    snapshot: &MonitorSnapshot,
    cats: &[Category],
    item_cats: &HashMap<DownloadId, i64>,
    queues: &[QueueModel],
    none_label: &str,
    use_average_speed: bool,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    none_label.hash(&mut hasher);
    use_average_speed.hash(&mut hasher);

    snapshot.active.len().hash(&mut hasher);
    for a in &snapshot.active {
        a.id.hash(&mut hasher);
        a.name.hash(&mut hasher);
        a.download_link.hash(&mut hasher);
        a.folder.hash(&mut hasher);
        a.content_length.hash(&mut hasher);
        a.percent.hash(&mut hasher);
        a.speed.hash(&mut hasher);
        a.average_speed.hash(&mut hasher);
        a.remaining_time.hash(&mut hasher);
        hash_job_status(&a.status, &mut hasher);
        a.is_waiting.hash(&mut hasher);
        a.progress.hash(&mut hasher);
        a.date_added.hash(&mut hasher);
    }

    snapshot.completed.len().hash(&mut hasher);
    for c in &snapshot.completed {
        c.id.hash(&mut hasher);
        c.name.hash(&mut hasher);
        c.download_link.hash(&mut hasher);
        c.folder.hash(&mut hasher);
        c.content_length.hash(&mut hasher);
        c.date_added.hash(&mut hasher);
    }

    cats.len().hash(&mut hasher);
    for cat in cats {
        cat.id.hash(&mut hasher);
        cat.name.hash(&mut hasher);
    }

    // Order-independent hash for item_categories so iteration order never causes churn.
    item_cats.len().hash(&mut hasher);
    let mut ic_acc: u64 = 0;
    for (&id, &cid) in item_cats {
        let mut entry = DefaultHasher::new();
        id.hash(&mut entry);
        cid.hash(&mut entry);
        ic_acc = ic_acc.wrapping_add(entry.finish());
    }
    ic_acc.hash(&mut hasher);

    queues.len().hash(&mut hasher);
    for q in queues {
        q.id.hash(&mut hasher);
        q.queue_items.hash(&mut hasher);
    }

    hasher.finish()
}

pub(super) struct RowsCache {
    dirty: bool,
    rows_key: Option<u64>,
    filter: SidebarFilter,
    search: String,
    sort_col: SortColumn,
    sort_order: SortOrder,
    explicit_sort: bool,
    rows: Arc<Vec<RowSummary>>,
    filtered_indices: Arc<Vec<usize>>,
    #[cfg(test)]
    pub rows_rebuilds: u64,
    #[cfg(test)]
    pub filter_rebuilds: u64,
}

impl Default for RowsCache {
    fn default() -> Self {
        Self {
            dirty: true,
            rows_key: None,
            filter: SidebarFilter::All,
            search: String::new(),
            sort_col: SortColumn::DateAdded,
            sort_order: SortOrder::Desc,
            explicit_sort: false,
            rows: Arc::new(Vec::new()),
            filtered_indices: Arc::new(Vec::new()),
            #[cfg(test)]
            rows_rebuilds: 0,
            #[cfg(test)]
            filter_rebuilds: 0,
        }
    }
}

impl RowsCache {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    #[cfg(test)]
    pub fn get_or_rebuild(
        &mut self,
        rows_key: u64,
        filter: &SidebarFilter,
        search: &str,
        sort_col: SortColumn,
        sort_order: SortOrder,
        build: impl FnOnce() -> Vec<RowSummary>,
    ) -> (Arc<Vec<RowSummary>>, Arc<Vec<usize>>) {
        self.get_or_rebuild_with_order(rows_key, filter, search, sort_col, sort_order, true, build)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_or_rebuild_with_order(
        &mut self,
        rows_key: u64,
        filter: &SidebarFilter,
        search: &str,
        sort_col: SortColumn,
        sort_order: SortOrder,
        explicit_sort: bool,
        build: impl FnOnce() -> Vec<RowSummary>,
    ) -> (Arc<Vec<RowSummary>>, Arc<Vec<usize>>) {
        let rows_changed = self.dirty || self.rows_key != Some(rows_key);
        if rows_changed {
            self.rows = Arc::new(build());
            self.rows_key = Some(rows_key);
            self.dirty = false;
            #[cfg(test)]
            {
                self.rows_rebuilds += 1;
            }
        }

        let view_changed = rows_changed
            || self.filter != *filter
            || self.search != search
            || self.sort_col != sort_col
            || self.sort_order != sort_order
            || self.explicit_sort != explicit_sort;
        if view_changed {
            let filtered = filter_and_sort_rows_with_order(
                &self.rows,
                filter,
                search,
                sort_col,
                sort_order,
                explicit_sort,
            );
            let id_to_idx: HashMap<DownloadId, usize> = self
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| (r.id, i))
                .collect();
            let indices: Vec<usize> = filtered
                .iter()
                .filter_map(|r| id_to_idx.get(&r.id).copied())
                .collect();
            self.filtered_indices = Arc::new(indices);
            self.filter = filter.clone();
            self.search.clear();
            self.search.push_str(search);
            self.sort_col = sort_col;
            self.sort_order = sort_order;
            self.explicit_sort = explicit_sort;
            #[cfg(test)]
            {
                self.filter_rebuilds += 1;
            }
        }

        (Arc::clone(&self.rows), Arc::clone(&self.filtered_indices))
    }
}

pub(super) fn apply_delete_outcomes(
    snapshot: &mut MonitorSnapshot,
    open_progress_windows: &mut HashSet<DownloadId>,
    pending_progress_opens: &mut HashMap<DownloadId, std::time::Instant>,
    selection: &mut SelectionState,
    item_categories: &RwLock<HashMap<DownloadId, i64>>,
    categories: &RwLock<Vec<Category>>,
    results: &[DeleteResult],
) -> (usize, bool, Option<String>) {
    let mut removed = 0usize;
    let mut cat_changed = false;
    let mut first_error: Option<String> = None;

    for res in results {
        match &res.result {
            Ok(()) => {
                removed += 1;
                let id = res.id;
                snapshot.active.retain(|a| a.id != id);
                snapshot.completed.retain(|c| c.id != id);
                snapshot.active_count = snapshot
                    .active
                    .iter()
                    .filter(|a| a.status.is_active())
                    .count();
                open_progress_windows.remove(&id);
                pending_progress_opens.remove(&id);
                if selection.contains(id) {
                    selection.remove(id);
                }
                item_categories.write().remove(&id);
                let mut cats = categories.write();
                for cat in cats.iter_mut() {
                    let before = cat.items.len();
                    cat.remove_item(id);
                    if cat.items.len() != before {
                        cat_changed = true;
                    }
                }
            }
            Err(err) => {
                tracing::warn!(download_id = res.id, "Failed to remove download: {err}");
                if first_error.is_none() {
                    first_error = Some(err.clone());
                }
            }
        }
    }

    (removed, cat_changed, first_error)
}

/// Projects the monitor snapshot into table rows. Pure so ordering, fallback
/// category labels, speed selection and error mapping are unit-testable without
/// constructing the full egui application.
#[cfg(test)]
pub(super) fn build_rows_from_snapshot(
    snapshot: &MonitorSnapshot,
    cat_names: &HashMap<i64, String>,
    item_cats: &HashMap<DownloadId, i64>,
    none_label: &str,
    use_average_speed: bool,
    queue_lookup: &dyn Fn(DownloadId) -> Option<i64>,
) -> Vec<RowSummary> {
    build_rows_from_snapshot_with_queue_pos(
        snapshot,
        cat_names,
        item_cats,
        none_label,
        use_average_speed,
        &|id| queue_lookup(id).map(|qid| (qid, 0)),
    )
}

pub(super) fn build_rows_from_snapshot_with_queue_pos(
    snapshot: &MonitorSnapshot,
    cat_names: &HashMap<i64, String>,
    item_cats: &HashMap<DownloadId, i64>,
    none_label: &str,
    use_average_speed: bool,
    queue_lookup: &dyn Fn(DownloadId) -> Option<(i64, usize)>,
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
        let queue_entry = queue_lookup(a.id);
        rows.push(RowSummary {
            id: a.id,
            name: a.name.clone(),
            link: a.download_link.clone(),
            folder: a.folder.clone(),
            size: (a.content_length > 0).then_some(a.content_length as u64),
            percent: a.percent.map(|p| p as f32),
            speed,
            eta_secs: a.status.is_active().then_some(a.remaining_time).flatten(),
            status: map_job_status(
                &a.status,
                a.is_waiting,
                a.progress > 0 || a.download_status == DownloadStatus::Paused,
            ),
            date_added_ms: a.date_added,
            category_id: cat_id,
            category_name,
            queue_id: queue_entry.map(|(qid, _)| qid),
            queue_position: queue_entry.map(|(_, pos)| pos),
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
        let queue_entry = queue_lookup(c.id);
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
            queue_id: queue_entry.map(|(qid, _)| qid),
            queue_position: queue_entry.map(|(_, pos)| pos),
            error_message: None,
        });
    }
    rows
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EscapeTarget {
    DeleteConfirm,
    ConfirmAction,
    CategoryDialog,
    QueueDialog,
    SettingsDialog,
    Search,
    None,
}

pub(super) fn escape_target(
    has_delete_confirm: bool,
    has_confirm_action: bool,
    has_category_dialog: bool,
    has_queue_dialog: bool,
    has_settings_dialog: bool,
    search_empty: bool,
) -> EscapeTarget {
    if has_delete_confirm {
        EscapeTarget::DeleteConfirm
    } else if has_confirm_action {
        EscapeTarget::ConfirmAction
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
    pub(super) fn get_or_rebuild_rows(&mut self) -> (Arc<Vec<RowSummary>>, Arc<Vec<usize>>) {
        let qm = self.manager.queue_manager();
        let queues = qm.get_all();
        let cats = self.categories.read();
        let item_cats = self.item_categories.read();
        let rows_key = compute_rows_fingerprint(
            &self.snapshot,
            &cats,
            &item_cats,
            &queues,
            self.strings.common.none,
            self.settings.use_average_speed,
        );
        let cat_names_ref = &*cats;
        let item_cats_ref = &*item_cats;
        let snapshot = &self.snapshot;
        let none_label = self.strings.common.none;
        let use_average_speed = self.settings.use_average_speed;

        self.rows_cache.get_or_rebuild_with_order(
            rows_key,
            &self.filter,
            &self.search,
            self.sort_col,
            self.sort_order,
            self.explicit_sort,
            || {
                let cat_names: HashMap<i64, String> = cat_names_ref
                    .iter()
                    .map(|c| (c.id, c.name.clone()))
                    .collect();
                let mut queue_positions: HashMap<DownloadId, (i64, usize)> = HashMap::new();
                for q in &queues {
                    for (pos, &item_id) in q.queue_items.iter().enumerate() {
                        queue_positions.entry(item_id).or_insert((q.id, pos));
                    }
                }
                build_rows_from_snapshot_with_queue_pos(
                    snapshot,
                    &cat_names,
                    item_cats_ref,
                    none_label,
                    use_average_speed,
                    &|id| queue_positions.get(&id).copied(),
                )
            },
        )
    }

    pub(super) fn handle_delete_results(&mut self, ctx: &egui::Context) {
        let s = self.strings;
        let mut any_removed = false;
        let mut any_cat_changed = false;
        let mut first_error: Option<String> = None;
        let mut total_removed = 0usize;
        let mut total_batches_single_name: Option<String> = None;
        let mut total_targets = 0usize;

        while let Ok(batch) = self.delete_result_rx.try_recv() {
            total_targets += batch.results.len();
            if total_targets == 1 {
                total_batches_single_name = batch.results.first().map(|r| r.name.clone());
            }
            let (removed, cat_changed, batch_err) = apply_delete_outcomes(
                &mut self.snapshot,
                &mut self.open_progress_windows,
                &mut self.pending_progress_opens,
                &mut self.selection,
                &self.item_categories,
                &self.categories,
                &batch.results,
            );
            if let Some(edit_id) = self.edit_dialog.as_ref().map(|d| d.id) {
                if batch
                    .results
                    .iter()
                    .any(|r| r.id == edit_id && r.result.is_ok())
                {
                    self.edit_dialog = None;
                }
            }
            total_removed += removed;
            if removed > 0 {
                any_removed = true;
            }
            if cat_changed {
                any_cat_changed = true;
            }
            if first_error.is_none() {
                first_error = batch_err;
            }
        }

        if total_targets == 0 {
            return;
        }
        if any_cat_changed {
            self.persist_categories();
        }
        if any_removed {
            self.rows_cache.mark_dirty();
            self.refresh_snapshot_now();
        }
        ctx.request_repaint();
        if let Some(err) = first_error {
            self.set_toast(ToastKind::Error, err);
        } else if total_targets == 1 {
            if let Some(name) = total_batches_single_name {
                self.set_toast(ToastKind::Success, s.fmt_removed_item(&name));
            }
        } else if total_removed > 0 {
            self.set_toast(ToastKind::Success, s.fmt_removed_items(total_removed));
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
        let s = self.strings;
        let mut needs_refresh = false;
        for ev in self.ui_events.drain() {
            match ev {
                UiIncomingEvent::OpenAddDialog(prefills) => {
                    if self
                        .edit_dialog
                        .as_ref()
                        .is_some_and(|d| d.capture_from_browser)
                    {
                        if let Some(dialog) = self.edit_dialog.as_mut() {
                            let _ = dialog.apply_browser_prefills(&prefills, s);
                        }
                        self.request_edit_dialog_focus();
                        ctx.request_repaint();
                    } else {
                        self.open_add_dialog_with_prefills(prefills);
                    }
                }
                UiIncomingEvent::FocusWindow => {
                    if self.focus_edit_dialog_frames > 0 {
                        ctx.request_repaint();
                    } else if self.add_dialog.is_some() {
                        // Browser wake-ups must only surface the standalone
                        // add-download window; leave the main window minimized.
                        self.request_add_dialog_focus();
                        ctx.request_repaint();
                    } else {
                        self.restore_main_window(ctx);
                    }
                }
                UiIncomingEvent::QueueEvent(ev) => self.handle_queue_event(ctx, ev),
                UiIncomingEvent::DownloadCompleted { id, name, folder } => {
                    let now = std::time::Instant::now();
                    let has_remaining = self.has_remaining_download_work();
                    let outcome =
                        self.power
                            .on_download_completed(id, name.clone(), has_remaining, now);
                    self.handle_power_trigger_outcome(ctx, outcome);

                    if self.settings.show_download_completion_dialog {
                        self.open_progress_windows.insert(id);
                    }

                    let file_path = std::path::PathBuf::from(&folder).join(&name);
                    let no_sound =
                        super::notifications::should_suppress_balloon_sound(&self.settings);
                    if let Some(note) = self
                        .notifications
                        .on_download_completed(now, name, file_path, s, no_sound)
                    {
                        self.send_tray_notification(&note);
                    }
                    if let Some(path) = super::notifications::resolve_sound_path(
                        &self.settings,
                        abdm_win::SoundEvent::Success,
                    ) {
                        let custom = (!path.is_empty()).then_some(path);
                        abdm_win::audio::play_notification_sound(
                            custom,
                            abdm_win::SoundEvent::Success,
                        );
                    }
                    needs_refresh = true;
                }
                UiIncomingEvent::DownloadError { name, reason } => {
                    let now = std::time::Instant::now();
                    let no_sound =
                        super::notifications::should_suppress_balloon_sound(&self.settings);
                    if let Some(note) = self
                        .notifications
                        .on_download_error(now, name, reason, s, no_sound)
                    {
                        self.send_tray_notification(&note);
                    }
                    if let Some(path) = super::notifications::resolve_sound_path(
                        &self.settings,
                        abdm_win::SoundEvent::Error,
                    ) {
                        let custom = (!path.is_empty()).then_some(path);
                        abdm_win::audio::play_notification_sound(
                            custom,
                            abdm_win::SoundEvent::Error,
                        );
                    }
                    needs_refresh = true;
                }
                UiIncomingEvent::DownloadRemoved { id } => {
                    self.power.on_download_removed(id);
                }
                UiIncomingEvent::RefreshSnapshot => {
                    needs_refresh = true;
                }
                other => {
                    if let Some(action) = resolve_incoming_toast(other, self.strings) {
                        if action.refresh_snapshot {
                            needs_refresh = true;
                        }
                        self.set_toast(action.kind, action.message);
                        ctx.request_repaint();
                    }
                }
            }
        }
        if needs_refresh {
            self.rows_cache.mark_dirty();
            self.refresh_snapshot_now();
            ctx.request_repaint();
        }
    }

    fn has_remaining_download_work(&self) -> bool {
        self.manager.active_or_waiting_count() > 0
            || self.manager.has_unfinished_work_in_running_queues()
    }

    fn handle_queue_event(&mut self, ctx: &egui::Context, ev: QueueEvent) {
        let s = self.strings;
        let qm = self.manager.queue_manager();
        let queue_info = |qid: i64| {
            qm.get_queue(qid)
                .map(|q| (q.name, q.power_action))
                .unwrap_or_else(|| (format!("#{qid}"), abdm_core::PowerAction::None))
        };
        let has_remaining = self.has_remaining_download_work();
        let now = std::time::Instant::now();
        let (kind, msg, power_outcome) = match ev {
            QueueEvent::OnQueueStartTimeReached { queue_id, .. } => {
                let (name, _) = queue_info(queue_id);
                (
                    ToastKind::Success,
                    s.fmt_queue_scheduled_started(&name),
                    crate::power::TriggerOutcome::Ignored,
                )
            }
            QueueEvent::QueueEndTimeReached {
                queue_id,
                was_active,
            } => {
                let (name, power_action) = queue_info(queue_id);
                let msg = s.fmt_queue_scheduled_stopped(&name);
                let outcome = self.power.on_queue_end_time_reached(
                    queue_id,
                    name,
                    was_active,
                    power_action,
                    has_remaining,
                    now,
                );
                (ToastKind::Info, msg, outcome)
            }
            QueueEvent::OnQueueBecomesEmpty { queue_id } => {
                let (name, power_action) = queue_info(queue_id);
                let msg = s.fmt_queue_completed_empty(&name);
                let outcome =
                    self.power
                        .on_queue_empty(queue_id, name, power_action, has_remaining, now);
                (ToastKind::Info, msg, outcome)
            }
        };
        if self.tray_hidden {
            if let Some(tray) = &self.tray_icon {
                tray.notify(s.tray.tooltip, &msg);
            }
        }
        self.set_toast(kind, msg);
        self.handle_power_trigger_outcome(ctx, power_outcome);
        self.rows_cache.mark_dirty();
        self.refresh_snapshot_now();
        ctx.request_repaint();
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context, rows: &[&RowSummary]) {
        if super::widgets::dismiss_active_disclosure_on_escape(ctx) {
            return;
        }

        let any_popup_open = ctx.memory(|m| m.any_popup_open());
        let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if esc {
            if any_popup_open {
                ctx.memory_mut(|m| m.close_popup());
                return;
            }
            if self.per_host_rules_dialog.is_some() {
                self.per_host_rules_dialog = None;
                return;
            }
            match escape_target(
                self.delete_confirm.is_some(),
                self.confirm_action.is_some(),
                self.category_dialog.is_some(),
                self.queue_dialog.is_some(),
                self.settings_dialog.is_some(),
                self.search.is_empty(),
            ) {
                EscapeTarget::DeleteConfirm => self.delete_confirm = None,
                EscapeTarget::ConfirmAction => self.confirm_action = None,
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

        if any_popup_open {
            return;
        }

        let modal_open = self.has_open_in_window_modal();
        if !modal_open {
            let ctrl_n = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N));
            let ctrl_f = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
            if ctrl_n {
                self.open_add_dialog_with_prefills(vec![]);
                return;
            }
            if ctrl_f {
                self.focus_search_requested = true;
                return;
            }
        }

        if modal_open
            || should_block_main_shortcuts(
                self.delete_confirm.is_some(),
                self.confirm_action.is_some(),
                self.category_dialog.is_some(),
                self.queue_dialog.is_some(),
                self.settings_dialog.is_some(),
                self.add_dialog.is_some(),
                self.edit_dialog.is_some(),
                ctx.wants_keyboard_input(),
            )
        {
            return;
        }

        let selected_rows: Vec<&RowSummary> = rows
            .iter()
            .copied()
            .filter(|row| self.selection.contains(row.id))
            .collect();

        let shift_f10 = ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
        if shift_f10 {
            match resolve_context_menu_shortcut(
                self.focused_sidebar_popup,
                !selected_rows.is_empty(),
            ) {
                Some(ContextMenuShortcutTarget::SidebarPopup(popup_id)) => {
                    ctx.memory_mut(|m| m.open_popup(popup_id));
                    ctx.request_repaint();
                }
                Some(ContextMenuShortcutTarget::ToolbarActions) => {
                    ctx.memory_mut(|m| {
                        m.open_popup(egui::Id::new(super::toolbar::TOOLBAR_ACTIONS_POPUP_ID));
                    });
                    ctx.request_repaint();
                }
                None => {}
            }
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

        if selected_rows.is_empty() {
            return;
        }

        let widget_has_focus = ctx.memory(|m| m.focused()).is_some();
        let enter = !widget_has_focus
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let space = !widget_has_focus
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        let delete = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        let ctrl_e = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::E));
        let ctrl_c = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::C));
        let ctrl_o = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O));

        let lead = self
            .selection
            .lead()
            .and_then(|id| selected_rows.iter().copied().find(|r| r.id == id))
            .unwrap_or(selected_rows[0]);
        let full_path = std::path::PathBuf::from(&lead.folder).join(&lead.name);
        let file_exists = lead.status.is_finished() && full_path.exists();

        if let Some(action) = resolve_row_shortcut(
            RowShortcutInput {
                enter,
                space,
                delete,
                ctrl_e,
                ctrl_c,
                ctrl_o,
                widget_has_focus,
            },
            lead,
            file_exists,
        ) {
            match action {
                MainShortcutAction::Row(row_action) => {
                    self.execute_row_action(ctx, row_action);
                }
                MainShortcutAction::PauseOrResumeSelected => {
                    let any_pausable = selected_rows.iter().any(|r| r.status.can_be_paused());
                    if any_pausable {
                        for row in selected_rows.iter().filter(|r| r.status.can_be_paused()) {
                            self.spawn_pause(row.id);
                        }
                    } else {
                        for row in selected_rows.iter().filter(|r| r.status.can_be_resumed()) {
                            self.spawn_resume(row.id, None);
                        }
                    }
                }
                MainShortcutAction::AskDeleteSelected => {
                    self.delete_confirm = Some(DeleteConfirmState::for_rows(
                        &selected_rows,
                        self.settings.delete_local_file_by_default,
                    ));
                }
            }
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
            RowAction::EditDownload(id) => {
                self.selection.select_single(id);
                self.open_edit_download_dialog(id);
            }
            RowAction::Resume(id) => self.spawn_resume(id, None),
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
            RowAction::VerifyChecksum(ids) => {
                self.open_checksum_dialog(ctx, ids);
            }
            RowAction::CopyLink(link) => {
                ctx.copy_text(link);
                self.set_toast(ToastKind::Success, s.toast.link_copied);
            }
            RowAction::Reset(id) => self.spawn_reset(id),
            RowAction::AskReset(id, name) => {
                self.confirm_action = Some(ConfirmActionState::ResetDownload { id, name });
            }
            RowAction::AskDelete(id, name, is_finished) => {
                self.delete_confirm = Some(DeleteConfirmState::for_target(
                    id,
                    name,
                    is_finished,
                    self.settings.delete_local_file_by_default,
                ));
            }
            RowAction::MoveInQueue(queue_id, ids, delta) => {
                let qm = self.manager.queue_manager();
                let ui_events = self.ui_events.clone();
                self.rt.spawn(async move {
                    match qm.move_items(queue_id, &ids, delta).await {
                        Ok(()) => ui_events.push(UiIncomingEvent::RefreshSnapshot),
                        Err(e) => {
                            tracing::warn!(queue_id, delta, "Failed to reorder queue items: {e}");
                            ui_events.push(UiIncomingEvent::ErrorToast {
                                message: format!("{e}"),
                                refresh_snapshot: true,
                            });
                        }
                    }
                });
            }
        }
    }

    pub(super) fn spawn_reset(&self, id: DownloadId) {
        let s = self.strings;
        let mgr = Arc::clone(&self.manager);
        let ui_events = self.ui_events.clone();
        self.rt.spawn(async move {
            match mgr.reset(id).await {
                Ok(()) => {
                    ui_events.push(UiIncomingEvent::SuccessToast {
                        message: s.toast.download_reset.to_string(),
                        refresh_snapshot: true,
                    });
                }
                Err(e) => {
                    tracing::warn!(download_id = id, "Failed to reset download: {e}");
                    ui_events.push(UiIncomingEvent::ErrorToast {
                        message: s.fmt_reset_failed(&e.to_string()),
                        refresh_snapshot: true,
                    });
                }
            }
        });
    }

    pub(super) fn delete_downloads(
        &mut self,
        ctx: &egui::Context,
        targets: &[DeleteTarget],
        also_delete_file: bool,
    ) {
        let mgr = Arc::clone(&self.manager);
        let tx = self.delete_result_tx.clone();
        let egui_ctx = ctx.clone();
        let tasks: Vec<(DownloadId, String, bool)> = targets
            .iter()
            .map(|target| {
                (
                    target.id,
                    target.name.clone(),
                    also_delete_file && target.is_finished,
                )
            })
            .collect();
        self.rt.spawn(async move {
            let mut results = Vec::with_capacity(tasks.len());
            for (id, name, delete_local_file) in tasks {
                let result = mgr
                    .remove(id, delete_local_file)
                    .await
                    .map_err(|e| format!("{e}"));
                results.push(DeleteResult { id, name, result });
            }
            let _ = tx.send(DeleteBatchResult { results });
            egui_ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn escape_target_follows_dialog_priority_then_search() {
        assert_eq!(
            escape_target(true, true, true, true, true, false),
            EscapeTarget::DeleteConfirm
        );
        assert_eq!(
            escape_target(false, true, true, true, true, false),
            EscapeTarget::ConfirmAction
        );
        assert_eq!(
            escape_target(false, false, true, true, true, false),
            EscapeTarget::CategoryDialog
        );
        assert_eq!(
            escape_target(false, false, false, true, true, false),
            EscapeTarget::QueueDialog
        );
        assert_eq!(
            escape_target(false, false, false, false, true, false),
            EscapeTarget::SettingsDialog
        );
        assert_eq!(
            escape_target(false, false, false, false, false, false),
            EscapeTarget::Search
        );
        assert_eq!(
            escape_target(false, false, false, false, false, true),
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

    #[test]
    fn failed_delete_preserves_local_state_and_categories() {
        let mut snapshot = MonitorSnapshot {
            active: vec![active_item(1, DownloadJobStatus::Downloading)],
            completed: vec![completed_item(2)],
            active_count: 1,
            ..Default::default()
        };
        let mut open_progress = HashSet::from([1, 2]);
        let mut pending_progress = HashMap::new();
        let mut selection = SelectionState::default();
        selection.select_all_visible(&[1, 2]);

        let mut cat = Category {
            id: 10,
            name: "Video".into(),
            icon: String::new(),
            path: r"C:\Downloads".into(),
            use_path: true,
            accepted_file_types: vec![],
            accepted_url_patterns: vec![],
            items: vec![],
        };
        cat.add_item(1);
        cat.add_item(2);
        let categories = RwLock::new(vec![cat]);
        let item_categories = RwLock::new(HashMap::from([(1, 10), (2, 10)]));

        let results = vec![
            DeleteResult {
                id: 1,
                name: "item-1.bin".into(),
                result: Err("io error".into()),
            },
            DeleteResult {
                id: 2,
                name: "done-2.bin".into(),
                result: Ok(()),
            },
        ];

        let (removed, cat_changed, first_error) = apply_delete_outcomes(
            &mut snapshot,
            &mut open_progress,
            &mut pending_progress,
            &mut selection,
            &item_categories,
            &categories,
            &results,
        );

        assert_eq!(removed, 1);
        assert!(cat_changed);
        assert_eq!(first_error.as_deref(), Some("io error"));
        // Item 1 failed backend removal, so local state and category stay intact.
        assert_eq!(snapshot.active.len(), 1);
        assert_eq!(snapshot.active[0].id, 1);
        assert!(open_progress.contains(&1));
        assert!(selection.contains(1));
        assert_eq!(item_categories.read().get(&1).copied(), Some(10));
        assert!(categories.read()[0].items.contains(&1));
        // Item 2 succeeded, so local state and category are removed.
        assert!(snapshot.completed.is_empty());
        assert!(!open_progress.contains(&2));
        assert!(!selection.contains(2));
        assert_eq!(item_categories.read().get(&2), None);
        assert!(!categories.read()[0].items.contains(&2));
    }

    #[test]
    fn rows_cache_reuses_rows_and_filtered_indices_when_unchanged() {
        let mut cache = RowsCache::default();
        let snapshot = MonitorSnapshot {
            active: vec![active_item(1, DownloadJobStatus::Downloading)],
            completed: vec![completed_item(2)],
            active_count: 1,
            ..Default::default()
        };
        let cats = vec![Category {
            id: 10,
            name: "Video".into(),
            icon: String::new(),
            path: r"C:\Downloads".into(),
            use_path: true,
            accepted_file_types: vec![],
            accepted_url_patterns: vec![],
            items: vec![],
        }];
        let item_cats = HashMap::from([(1, 10)]);
        let key1 = compute_rows_fingerprint(&snapshot, &cats, &item_cats, &[], "None", false);

        let (rows1, idx1) = cache.get_or_rebuild(
            key1,
            &SidebarFilter::All,
            "",
            SortColumn::DateAdded,
            SortOrder::Desc,
            || {
                build_rows_from_snapshot(
                    &snapshot,
                    &HashMap::new(),
                    &item_cats,
                    "None",
                    false,
                    &|_| None,
                )
            },
        );
        assert_eq!(cache.rows_rebuilds, 1);
        assert_eq!(cache.filter_rebuilds, 1);
        assert_eq!(rows1.len(), 2);
        assert_eq!(idx1.len(), 2);

        // Identical key and view parameters: neither rows nor filter rebuilds.
        let (rows2, idx2) = cache.get_or_rebuild(
            key1,
            &SidebarFilter::All,
            "",
            SortColumn::DateAdded,
            SortOrder::Desc,
            || panic!("rows should be served from cache"),
        );
        assert_eq!(cache.rows_rebuilds, 1);
        assert_eq!(cache.filter_rebuilds, 1);
        assert!(Arc::ptr_eq(&rows1, &rows2));
        assert!(Arc::ptr_eq(&idx1, &idx2));

        // Changing search only re-runs filtering, not row building.
        let (rows3, idx3) = cache.get_or_rebuild(
            key1,
            &SidebarFilter::All,
            "done-2",
            SortColumn::DateAdded,
            SortOrder::Desc,
            || panic!("rows should not rebuild on search change"),
        );
        assert_eq!(cache.rows_rebuilds, 1);
        assert_eq!(cache.filter_rebuilds, 2);
        assert!(Arc::ptr_eq(&rows1, &rows3));
        assert_eq!(idx3.len(), 1);
        assert_eq!(rows3[idx3[0]].id, 2);

        // Changing snapshot fingerprint rebuilds both.
        let mut snap2 = snapshot.clone();
        snap2.active[0].speed = 999;
        let key2 = compute_rows_fingerprint(&snap2, &cats, &item_cats, &[], "None", false);
        assert_ne!(key1, key2);
        let (_rows4, _idx4) = cache.get_or_rebuild(
            key2,
            &SidebarFilter::All,
            "done-2",
            SortColumn::DateAdded,
            SortOrder::Desc,
            || {
                build_rows_from_snapshot(
                    &snap2,
                    &HashMap::new(),
                    &item_cats,
                    "None",
                    false,
                    &|_| None,
                )
            },
        );
        assert_eq!(cache.rows_rebuilds, 2);
        assert_eq!(cache.filter_rebuilds, 3);
    }

    #[test]
    fn main_shortcuts_blocked_when_add_or_edit_dialog_open() {
        assert!(!should_block_main_shortcuts(
            false, false, false, false, false, false, false, false
        ));
        assert!(should_block_main_shortcuts(
            false, false, false, false, false, true, false, false
        ));
        assert!(should_block_main_shortcuts(
            false, false, false, false, false, false, true, false
        ));
        assert!(should_block_main_shortcuts(
            true, false, false, false, false, false, false, false
        ));
        assert!(should_block_main_shortcuts(
            false, true, false, false, false, false, false, false
        ));
        assert!(should_block_main_shortcuts(
            false, false, false, false, false, false, false, true
        ));
    }

    #[test]
    fn escape_target_dismisses_confirm_action_before_underlying_dialogs() {
        assert_eq!(
            escape_target(false, true, true, true, true, false),
            EscapeTarget::ConfirmAction
        );
        assert_eq!(
            escape_target(true, true, true, true, true, false),
            EscapeTarget::DeleteConfirm
        );
        assert_eq!(
            escape_target(false, false, false, true, false, false),
            EscapeTarget::QueueDialog
        );
    }

    #[test]
    fn resolve_incoming_toast_maps_typed_events_and_locales() {
        let en = crate::i18n::get(crate::i18n::Locale::En);
        let zh = crate::i18n::get(crate::i18n::Locale::ZhCn);

        assert_eq!(
            resolve_incoming_toast(
                UiIncomingEvent::InfoToast {
                    message: "heads up".into(),
                    refresh_snapshot: false,
                },
                en,
            ),
            Some(IncomingToastAction {
                kind: ToastKind::Info,
                message: "heads up".into(),
                refresh_snapshot: false,
            })
        );
        assert_eq!(
            resolve_incoming_toast(
                UiIncomingEvent::InfoToast {
                    message: "waiting".into(),
                    refresh_snapshot: true,
                },
                en,
            ),
            Some(IncomingToastAction {
                kind: ToastKind::Info,
                message: "waiting".into(),
                refresh_snapshot: true,
            })
        );
        assert_eq!(
            resolve_incoming_toast(
                UiIncomingEvent::SuccessToast {
                    message: "done".into(),
                    refresh_snapshot: true,
                },
                en,
            ),
            Some(IncomingToastAction {
                kind: ToastKind::Success,
                message: "done".into(),
                refresh_snapshot: true,
            })
        );
        assert_eq!(
            resolve_incoming_toast(
                UiIncomingEvent::ErrorToast {
                    message: "failed".into(),
                    refresh_snapshot: true,
                },
                en,
            ),
            Some(IncomingToastAction {
                kind: ToastKind::Error,
                message: "failed".into(),
                refresh_snapshot: true,
            })
        );
        assert_eq!(
            resolve_incoming_toast(UiIncomingEvent::SilentBrowserDownloadAdded { id: 9 }, en),
            Some(IncomingToastAction {
                kind: ToastKind::Success,
                message: en.fmt_added_from_browser(9),
                refresh_snapshot: true,
            })
        );
        assert_eq!(
            resolve_incoming_toast(UiIncomingEvent::SilentBrowserDownloadAdded { id: 9 }, zh),
            Some(IncomingToastAction {
                kind: ToastKind::Success,
                message: zh.fmt_added_from_browser(9),
                refresh_snapshot: true,
            })
        );
        assert_eq!(
            resolve_incoming_toast(UiIncomingEvent::FocusWindow, en),
            None
        );
        assert_eq!(
            resolve_incoming_toast(UiIncomingEvent::OpenAddDialog(vec![]), en),
            None
        );
    }

    #[test]
    fn toast_visibility_keeps_errors_longer_than_info_and_success() {
        use std::time::Duration;

        use super::super::status_bar::{is_toast_visible, toast_duration};

        assert_eq!(toast_duration(ToastKind::Info), Duration::from_secs(4));
        assert_eq!(toast_duration(ToastKind::Success), Duration::from_secs(4));
        assert_eq!(toast_duration(ToastKind::Error), Duration::from_secs(10));

        assert!(is_toast_visible(ToastKind::Info, Duration::from_secs(3)));
        assert!(!is_toast_visible(ToastKind::Info, Duration::from_secs(4)));
        assert!(is_toast_visible(ToastKind::Success, Duration::from_secs(3)));
        assert!(!is_toast_visible(
            ToastKind::Success,
            Duration::from_secs(4)
        ));
        assert!(is_toast_visible(ToastKind::Error, Duration::from_secs(4)));
        assert!(is_toast_visible(ToastKind::Error, Duration::from_secs(9)));
        assert!(!is_toast_visible(ToastKind::Error, Duration::from_secs(10)));
    }

    #[test]
    fn build_rows_maps_waiting_and_paused_zero_progress_items() {
        let mut waiting = active_item(1, DownloadJobStatus::Idle);
        waiting.progress = 0;
        waiting.is_waiting = true;

        let mut paused_zero = active_item(2, DownloadJobStatus::Idle);
        paused_zero.progress = 0;
        paused_zero.download_status = DownloadStatus::Paused;
        paused_zero.is_waiting = false;

        let snapshot = MonitorSnapshot {
            active: vec![waiting, paused_zero],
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
        assert_eq!(rows[0].status, RowStatusKind::Waiting);
        assert!(rows[0].status.can_be_paused());
        assert!(!rows[0].status.can_be_resumed());

        assert_eq!(rows[1].status, RowStatusKind::Paused);
        assert!(!rows[1].status.can_be_paused());
        assert!(rows[1].status.can_be_resumed());
    }

    #[test]
    fn row_shortcuts_dispatch_enter_edit_copy_open_folder_space_and_delete() {
        let mut active_row = RowSummary {
            id: 10,
            name: "archive.zip".into(),
            link: "https://example.test/archive.zip".into(),
            folder: r"C:\Downloads".into(),
            size: Some(4096),
            percent: Some(40.0),
            speed: 1024,
            eta_secs: Some(2),
            status: RowStatusKind::Downloading,
            date_added_ms: 1000,
            category_id: None,
            category_name: "None".into(),
            queue_id: None,
            queue_position: None,
            error_message: None,
        };

        // Enter on active row opens progress; blocked when a widget has keyboard focus.
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    enter: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::Row(RowAction::OpenProgress(10)))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    enter: true,
                    widget_has_focus: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            None
        );

        // Ctrl+E edits active rows, Ctrl+C copies link, Ctrl+O opens folder, Space/Delete dispatch.
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    ctrl_e: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::Row(RowAction::EditDownload(10)))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    ctrl_c: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::Row(RowAction::CopyLink(
                "https://example.test/archive.zip".into()
            )))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    ctrl_o: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::Row(RowAction::OpenFolder(
                std::path::PathBuf::from(r"C:\Downloads").join("archive.zip")
            )))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    space: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::PauseOrResumeSelected)
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    space: true,
                    widget_has_focus: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            None
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    delete: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::AskDeleteSelected)
        );

        // Finished row: Enter opens file when present, falls back to progress if missing; Ctrl+E disabled.
        active_row.status = RowStatusKind::Finished;
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    enter: true,
                    ..Default::default()
                },
                &active_row,
                true,
            ),
            Some(MainShortcutAction::Row(RowAction::OpenFile(
                std::path::PathBuf::from(r"C:\Downloads").join("archive.zip")
            )))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    enter: true,
                    ..Default::default()
                },
                &active_row,
                false,
            ),
            Some(MainShortcutAction::Row(RowAction::OpenProgress(10)))
        );
        assert_eq!(
            resolve_row_shortcut(
                RowShortcutInput {
                    ctrl_e: true,
                    ..Default::default()
                },
                &active_row,
                true,
            ),
            None
        );
    }

    #[test]
    fn context_menu_shortcut_prefers_focused_sidebar_item_then_selected_row() {
        let popup_id = egui::Id::new("queue_popup_1");
        assert_eq!(
            resolve_context_menu_shortcut(Some(popup_id), true),
            Some(ContextMenuShortcutTarget::SidebarPopup(popup_id))
        );
        assert_eq!(
            resolve_context_menu_shortcut(None, true),
            Some(ContextMenuShortcutTarget::ToolbarActions)
        );
        assert_eq!(resolve_context_menu_shortcut(None, false), None);
    }

    #[test]
    fn in_window_modal_gates_background_panels() {
        use super::super::has_open_in_window_modal;

        assert!(!has_open_in_window_modal(
            false, false, false, false, false, false
        ));
        assert!(has_open_in_window_modal(
            true, false, false, false, false, false
        ));
        assert!(has_open_in_window_modal(
            false, true, false, false, false, false
        ));
        assert!(has_open_in_window_modal(
            false, false, true, false, false, false
        ));
        assert!(has_open_in_window_modal(
            false, false, false, true, false, false
        ));
        assert!(has_open_in_window_modal(
            false, false, false, false, true, false
        ));
        assert!(has_open_in_window_modal(
            false, false, false, false, false, true
        ));
    }
}
