//! Shared action menu builders used by both pointer context menus and
//! keyboard-accessible menu triggers (toolbar Actions button, sidebar action
//! buttons, and `Shift+F10`).

use std::path::{Path, PathBuf};

use abdm_core::DownloadId;
use egui::RichText;

use super::{optical_button_text, RowAction};
use crate::i18n::Strings;
use crate::theme::ThemePalette;
use crate::view_model::{RowStatusKind, RowSummary};

/// Returns whether the Reset menu action should be shown for a row status.
pub fn should_show_reset_action(status: RowStatusKind) -> bool {
    !status.is_finished()
}

/// Resolves queue move targets for a row, matching multi-selection in the same queue.
pub fn resolve_queue_move_targets(
    row_id: DownloadId,
    row_queue_id: Option<i64>,
    is_selected: bool,
    selected_same_queue_ids: &[DownloadId],
) -> Option<(i64, Vec<DownloadId>)> {
    let qid = row_queue_id?;
    if is_selected && !selected_same_queue_ids.is_empty() {
        Some((qid, selected_same_queue_ids.to_vec()))
    } else {
        Some((qid, vec![row_id]))
    }
}

/// Context needed to render the shared download row action menu.
pub struct RowMenuContext<'a> {
    pub row: &'a RowSummary,
    pub is_selected: bool,
    pub selected_completed_ids: &'a [DownloadId],
    pub selected_same_queue_ids: &'a [DownloadId],
    pub strings: &'a Strings,
    pub palette: ThemePalette,
}

/// Renders the shared download `RowAction` menu items into `ui`.
/// Returns `true` if any item was activated (caller should close popup/menu).
pub fn render_download_row_menu(
    ui: &mut egui::Ui,
    ctx: RowMenuContext<'_>,
    actions: &mut Vec<RowAction>,
) -> bool {
    let RowMenuContext {
        row,
        is_selected,
        selected_completed_ids,
        selected_same_queue_ids,
        strings: s,
        palette: p,
    } = ctx;
    let full_path = Path::new(&row.folder).join(&row.name);
    let mut activated = false;

    if row.status.can_be_resumed()
        && ui
            .button(optical_button_text(ui, s.table.menu_resume))
            .clicked()
    {
        actions.push(RowAction::Resume(row.id));
        activated = true;
    }
    if row.status.can_be_paused()
        && ui
            .button(optical_button_text(ui, s.table.menu_pause))
            .clicked()
    {
        actions.push(RowAction::Pause(row.id));
        activated = true;
    }
    if ui
        .button(optical_button_text(ui, s.table.menu_details))
        .clicked()
    {
        actions.push(RowAction::OpenProgress(row.id));
        activated = true;
    }
    if !row.status.is_finished()
        && ui
            .button(optical_button_text(ui, s.table.menu_edit_link))
            .clicked()
    {
        actions.push(RowAction::EditDownload(row.id));
        activated = true;
    }
    if row.status.is_finished()
        && ui
            .button(optical_button_text(ui, s.table.menu_open_file))
            .clicked()
    {
        actions.push(RowAction::OpenFile(full_path.clone()));
        activated = true;
    }
    if ui
        .button(optical_button_text(ui, s.table.menu_show_in_folder))
        .clicked()
    {
        actions.push(RowAction::OpenFolder(PathBuf::from(&full_path)));
        activated = true;
    }
    let checksum_targets: Option<Vec<DownloadId>> =
        if is_selected && !selected_completed_ids.is_empty() {
            Some(selected_completed_ids.to_vec())
        } else if row.status.is_finished() {
            Some(vec![row.id])
        } else {
            None
        };
    if let Some(targets) = checksum_targets {
        let label = s.fmt_menu_verify_checksum_count(targets.len());
        if ui.button(optical_button_text(ui, &label)).clicked() {
            actions.push(RowAction::VerifyChecksum(targets));
            activated = true;
        }
    }
    if ui
        .button(optical_button_text(ui, s.table.menu_copy_link))
        .clicked()
    {
        actions.push(RowAction::CopyLink(row.link.clone()));
        activated = true;
    }
    if should_show_reset_action(row.status)
        && ui
            .button(optical_button_text(ui, s.table.menu_reset))
            .clicked()
    {
        actions.push(RowAction::AskReset(row.id, row.name.clone()));
        activated = true;
    }
    if let Some((qid, targets)) =
        resolve_queue_move_targets(row.id, row.queue_id, is_selected, selected_same_queue_ids)
    {
        ui.separator();
        if ui
            .button(optical_button_text(ui, s.table.menu_move_up))
            .clicked()
        {
            actions.push(RowAction::MoveInQueue(qid, targets.clone(), -1));
            activated = true;
        }
        if ui
            .button(optical_button_text(ui, s.table.menu_move_down))
            .clicked()
        {
            actions.push(RowAction::MoveInQueue(qid, targets, 1));
            activated = true;
        }
    }
    ui.separator();
    if ui
        .button(optical_button_text(
            ui,
            RichText::new(s.table.menu_delete).color(p.error),
        ))
        .clicked()
    {
        actions.push(RowAction::AskDelete(
            row.id,
            row.name.clone(),
            row.status.is_finished(),
        ));
        activated = true;
    }

    if activated {
        ui.close_menu();
    }
    activated
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueMenuAction {
    Start(i64),
    Stop(i64),
    Manage(i64),
}

/// Renders the shared queue action menu (used by both right-click and keyboard trigger).
pub fn render_queue_action_menu(
    ui: &mut egui::Ui,
    queue_id: i64,
    running: bool,
    s: &Strings,
    actions: &mut Vec<QueueMenuAction>,
) -> bool {
    let mut activated = false;
    if running {
        if ui
            .button(optical_button_text(ui, s.sidebar.stop_queue))
            .clicked()
        {
            actions.push(QueueMenuAction::Stop(queue_id));
            activated = true;
        }
    } else if ui
        .button(optical_button_text(ui, s.sidebar.start_queue))
        .clicked()
    {
        actions.push(QueueMenuAction::Start(queue_id));
        activated = true;
    }
    if ui
        .button(optical_button_text(ui, s.sidebar.manage_queue))
        .clicked()
    {
        actions.push(QueueMenuAction::Manage(queue_id));
        activated = true;
    }
    if activated {
        ui.close_menu();
    }
    activated
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CategoryMenuAction {
    Edit(i64),
    Delete {
        id: i64,
        name: String,
        item_count: usize,
    },
}

/// Renders the shared category action menu (used by both right-click and keyboard trigger).
pub fn render_category_action_menu(
    ui: &mut egui::Ui,
    category_id: i64,
    category_name: &str,
    item_count: usize,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<CategoryMenuAction>,
) -> bool {
    let mut activated = false;
    if ui
        .button(optical_button_text(ui, s.sidebar.edit_category))
        .clicked()
    {
        actions.push(CategoryMenuAction::Edit(category_id));
        activated = true;
    }
    if ui
        .button(optical_button_text(
            ui,
            RichText::new(s.sidebar.delete_category).color(p.error),
        ))
        .clicked()
    {
        actions.push(CategoryMenuAction::Delete {
            id: category_id,
            name: category_name.to_string(),
            item_count,
        });
        activated = true;
    }
    if activated {
        ui.close_menu();
    }
    activated
}
