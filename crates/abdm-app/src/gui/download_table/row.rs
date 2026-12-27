use std::path::Path;
use std::path::PathBuf;

use abdm_core::DownloadId;
use egui::{RichText, Sense};
use egui_extras::TableRow;

use super::super::widgets::{
    optical_button_text, progress_bar, status_color, status_pill, RowAction, SelectGesture,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;
use crate::view_model::{
    format_eta, format_optional_bytes_localized, format_speed, format_timestamp_ms, RowStatusKind,
    RowSummary,
};

pub(super) fn should_show_reset_action(status: RowStatusKind) -> bool {
    !status.is_finished()
}

pub(super) fn resolve_queue_move_targets(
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

pub(super) struct RowRenderContext<'a> {
    pub strings: &'a Strings,
    pub palette: ThemePalette,
    pub click_gesture: Option<SelectGesture>,
    pub is_selected: bool,
    pub selected_completed_ids: &'a [DownloadId],
    pub selected_same_queue_ids: &'a [DownloadId],
}

pub(super) fn render_download_row(
    r: &mut TableRow<'_, '_>,
    row: &RowSummary,
    ctx: RowRenderContext<'_>,
    actions: &mut Vec<RowAction>,
    row_rect: &mut egui::Rect,
) {
    let RowRenderContext {
        strings: s,
        palette: p,
        click_gesture,
        is_selected,
        selected_completed_ids,
        selected_same_queue_ids,
    } = ctx;
    r.set_selected(is_selected);
    let full_path = Path::new(&row.folder).join(&row.name);

    let record_row_response = |resp: &egui::Response, actions: &mut Vec<RowAction>| {
        if let Some(gesture) = click_gesture {
            if resp.clicked() {
                actions.push(RowAction::Select(row.id, gesture));
            }
        }
        if resp.secondary_clicked() && !is_selected {
            actions.push(RowAction::Select(row.id, SelectGesture::Replace));
        }
        if resp.double_clicked() {
            if row.status.is_finished() && full_path.exists() {
                actions.push(RowAction::OpenFile(full_path.clone()));
            } else {
                actions.push(RowAction::OpenProgress(row.id));
            }
        }
        resp.context_menu(|ui| {
            if row.status.can_be_resumed()
                && ui
                    .button(optical_button_text(ui, s.table.menu_resume))
                    .clicked()
            {
                actions.push(RowAction::Resume(row.id));
                ui.close_menu();
            }
            if row.status.can_be_paused()
                && ui
                    .button(optical_button_text(ui, s.table.menu_pause))
                    .clicked()
            {
                actions.push(RowAction::Pause(row.id));
                ui.close_menu();
            }
            if ui
                .button(optical_button_text(ui, s.table.menu_details))
                .clicked()
            {
                actions.push(RowAction::OpenProgress(row.id));
                ui.close_menu();
            }
            if !row.status.is_finished()
                && ui
                    .button(optical_button_text(ui, s.table.menu_edit_link))
                    .clicked()
            {
                actions.push(RowAction::EditDownload(row.id));
                ui.close_menu();
            }
            if row.status.is_finished()
                && ui
                    .button(optical_button_text(ui, s.table.menu_open_file))
                    .clicked()
            {
                actions.push(RowAction::OpenFile(full_path.clone()));
                ui.close_menu();
            }
            if ui
                .button(optical_button_text(ui, s.table.menu_show_in_folder))
                .clicked()
            {
                actions.push(RowAction::OpenFolder(PathBuf::from(&full_path)));
                ui.close_menu();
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
                    ui.close_menu();
                }
            }
            if ui
                .button(optical_button_text(ui, s.table.menu_copy_link))
                .clicked()
            {
                actions.push(RowAction::CopyLink(row.link.clone()));
                ui.close_menu();
            }
            if should_show_reset_action(row.status)
                && ui
                    .button(optical_button_text(ui, s.table.menu_reset))
                    .clicked()
            {
                actions.push(RowAction::AskReset(row.id, row.name.clone()));
                ui.close_menu();
            }
            if let Some((qid, targets)) = resolve_queue_move_targets(
                row.id,
                row.queue_id,
                is_selected,
                selected_same_queue_ids,
            ) {
                ui.separator();
                if ui
                    .button(optical_button_text(ui, s.table.menu_move_up))
                    .clicked()
                {
                    actions.push(RowAction::MoveInQueue(qid, targets.clone(), -1));
                    ui.close_menu();
                }
                if ui
                    .button(optical_button_text(ui, s.table.menu_move_down))
                    .clicked()
                {
                    actions.push(RowAction::MoveInQueue(qid, targets, 1));
                    ui.close_menu();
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
                ui.close_menu();
            }
        });
    };

    // Every cell's whole max_rect is interactive (click selects, double-click
    // opens, right-click shows the menu). Row labels are configured non-selectable
    // by the parent table scope so they never steal clicks from the cell response.
    let mut name_needs_tip = false;
    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        let needed = ui.fonts(|f| {
            f.layout_no_wrap(
                row.name.clone(),
                egui::FontId::proportional(13.5),
                p.on_surface,
            )
            .size()
            .x
        });
        name_needs_tip = needed > ui.available_width() - 12.0;
        ui.add(egui::Label::new(RichText::new(&row.name).color(p.on_surface)).truncate());
    });
    let cell = if name_needs_tip {
        cell.on_hover_text(&row.name)
    } else {
        cell
    };
    record_row_response(&cell, actions);

    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(
                RichText::new(format_optional_bytes_localized(row.size, s)).monospace(),
            ));
        });
    });
    record_row_response(&cell, actions);

    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        let frac = row
            .percent
            .map(|v| (v / 100.0).clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let pct_text = row
            .percent
            .map(|v| format!("{v:.0}%"))
            .unwrap_or_else(|| "-".to_string());
        progress_bar(
            ui,
            frac,
            status_color(row.status, p),
            16.0,
            Some(&pct_text),
            p,
        );
    });
    record_row_response(&cell, actions);

    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(
                RichText::new(format_speed(row.speed)).monospace(),
            ));
        });
    });
    record_row_response(&cell, actions);

    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(
                RichText::new(format_eta(row.eta_secs)).monospace(),
            ));
        });
    });
    record_row_response(&cell, actions);

    // Status pill + clickable inline error snippet
    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        ui.horizontal(|ui| {
            status_pill(ui, row.status.localized_label(s), row.status, p);
            if let Some(err) = &row.error_message {
                let label = ui
                    .add(
                        egui::Label::new(RichText::new(err.as_str()).small().color(p.error))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_text(err);
                record_row_response(&label, actions);
                if click_gesture.is_some() && label.clicked() && !label.double_clicked() {
                    actions.push(RowAction::OpenProgress(row.id));
                }
            }
        });
    });
    record_row_response(&cell, actions);

    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        ui.add(egui::Label::new(
            RichText::new(format_timestamp_ms(row.date_added_ms))
                .small()
                .color(p.muted),
        ));
    });
    record_row_response(&cell, actions);

    let mut category_needs_tip = false;
    let (_, cell) = r.col(|ui| {
        *row_rect = row_rect.union(ui.max_rect());
        let needed = ui.fonts(|f| {
            f.layout_no_wrap(
                row.category_name.clone(),
                egui::FontId::proportional(11.5),
                p.on_surface,
            )
            .size()
            .x
        });
        category_needs_tip = needed > ui.available_width() - 12.0;
        ui.add(egui::Label::new(RichText::new(&row.category_name).small()).truncate());
    });
    let cell = if category_needs_tip {
        cell.on_hover_text(&row.category_name)
    } else {
        cell
    };
    record_row_response(&cell, actions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_menu_item_is_hidden_only_for_finished_rows() {
        assert!(!should_show_reset_action(RowStatusKind::Finished));
        for status in [
            RowStatusKind::Downloading,
            RowStatusKind::Resuming,
            RowStatusKind::Preparing,
            RowStatusKind::Retrying,
            RowStatusKind::Waiting,
            RowStatusKind::Paused,
            RowStatusKind::Added,
            RowStatusKind::Error,
        ] {
            assert!(
                should_show_reset_action(status),
                "expected reset action to be visible for {status:?}"
            );
        }
    }

    #[test]
    fn queue_move_targets_use_same_queue_selection_or_clicked_row() {
        assert_eq!(resolve_queue_move_targets(5, None, true, &[5, 6]), None);
        assert_eq!(
            resolve_queue_move_targets(5, Some(1), true, &[5, 6]),
            Some((1, vec![5, 6]))
        );
        assert_eq!(
            resolve_queue_move_targets(5, Some(1), false, &[6, 7]),
            Some((1, vec![5]))
        );
    }
}
