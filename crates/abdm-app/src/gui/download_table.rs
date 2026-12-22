use std::path::{Path, PathBuf};

use abdm_core::DownloadId;
use egui::{RichText, Sense, Vec2};
use egui_extras::{Column, TableBuilder};

use super::widgets::{
    danger_button, empty_state, progress_bar, secondary_button, sort_header_button, status_color,
    status_pill, RowAction,
};
use super::AbdmApp;
use crate::i18n::Strings;
use crate::theme::ThemePalette;
use crate::view_model::{
    filter_and_sort_rows, format_eta_localized, format_optional_bytes_localized, format_speed,
    format_timestamp_ms, RowSummary, SidebarFilter, SortColumn, SortOrder,
};

// Column width budget: the minimum table width must fit the default 1160px window
// (1160 - 220 sidebar - 24 panel margins = 916px) without clipping any column.
const COL_NAME_MIN_W: f32 = 190.0;
const COL_SIZE_W: f32 = 78.0;
const COL_PROGRESS_W: f32 = 108.0;
const COL_SPEED_W: f32 = 84.0;
const COL_TIME_W: f32 = 74.0;
const COL_STATUS_W: f32 = 108.0;
const COL_ADDED_W: f32 = 108.0;
const COL_CATEGORY_W: f32 = 84.0;
const COL_SPACING: f32 = 8.0;
const TABLE_MIN_WIDTH: f32 = COL_NAME_MIN_W
    + COL_SIZE_W
    + COL_PROGRESS_W
    + COL_SPEED_W
    + COL_TIME_W
    + COL_STATUS_W
    + COL_ADDED_W
    + COL_CATEGORY_W
    + COL_SPACING * 7.0;

pub(super) struct DeleteConfirmState {
    pub id: DownloadId,
    pub name: String,
    pub is_finished: bool,
    pub also_delete_file: bool,
}

impl DeleteConfirmState {
    pub fn for_row(row: &RowSummary, default_delete_local_file: bool) -> Self {
        let is_finished = row.status.is_finished();
        Self {
            id: row.id,
            name: row.name.clone(),
            is_finished,
            also_delete_file: is_finished && default_delete_local_file,
        }
    }
}

impl AbdmApp {
    fn active_view_title(&self) -> String {
        let s = self.strings;
        match &self.filter {
            SidebarFilter::All => s.sidebar.all.to_string(),
            SidebarFilter::Downloading => s.sidebar.downloading.to_string(),
            SidebarFilter::Finished => s.sidebar.finished.to_string(),
            SidebarFilter::Paused => s.sidebar.paused.to_string(),
            SidebarFilter::Error => s.sidebar.error.to_string(),
            SidebarFilter::Queue(qid) => self
                .manager
                .queue_manager()
                .get_queue(*qid)
                .map(|q| q.name)
                .unwrap_or_else(|| s.sidebar.section_queues.to_string()),
            SidebarFilter::Category(cid) => self
                .categories
                .read()
                .iter()
                .find(|c| c.id == *cid)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| s.sidebar.section_categories.to_string()),
        }
    }

    pub(super) fn render_table(&mut self, ctx: &egui::Context, rows: &[RowSummary]) {
        let p = self.palette;
        let s = self.strings;
        let view_title = self.active_view_title();
        let filtered =
            filter_and_sort_rows(rows, &self.filter, &self.search, self.sort_col, self.sort_order);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(p.background)
                    .inner_margin(egui::Margin::symmetric(12, 10)),
            )
            .show(ctx, |ui| {
                // Trunk Test orientation header: active view + filtered/total count
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(s.fmt_table_header_count(
                            &view_title,
                            filtered.len(),
                            rows.len(),
                        ))
                        .strong()
                        .size(16.0)
                        .color(p.on_background),
                    );
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                self.render_update_banner(ui);

                if rows.is_empty() {
                    if empty_state(
                        ui,
                        "↓",
                        s.empty.no_downloads_title,
                        s.empty.no_downloads_desc,
                        Some(s.empty.no_downloads_cta),
                        p,
                    ) {
                        self.open_add_dialog_with_prefills(vec![]);
                    }
                    return;
                }

                if filtered.is_empty() {
                    if empty_state(
                        ui,
                        "∅",
                        s.empty.no_matches_title,
                        s.empty.no_matches_desc,
                        Some(s.empty.no_matches_cta),
                        p,
                    ) {
                        self.search.clear();
                        self.filter = SidebarFilter::All;
                    }
                    return;
                }

                let mut pending_actions: Vec<RowAction> = Vec::new();
                let selected_id = self.selected_id;
                let table_w = ui.available_width().max(TABLE_MIN_WIDTH);
                let selected_index =
                    selected_id.and_then(|id| filtered.iter().position(|r| r.id == id));
                let scroll_to_selected = self.scroll_to_selected;
                self.scroll_to_selected = false;

                egui::ScrollArea::horizontal()
                    .id_salt("downloads_table_hscroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(table_w);
                        let mut table = TableBuilder::new(ui)
                            .striped(true)
                            .resizable(true)
                            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                            .column(Column::remainder().at_least(COL_NAME_MIN_W)) // Name
                            .column(Column::initial(COL_SIZE_W).at_least(COL_SIZE_W)) // Size
                            .column(Column::initial(COL_PROGRESS_W).at_least(COL_PROGRESS_W)) // Progress
                            .column(Column::initial(COL_SPEED_W).at_least(COL_SPEED_W)) // Speed
                            .column(Column::initial(COL_TIME_W).at_least(COL_TIME_W)) // Time Left
                            .column(Column::initial(COL_STATUS_W).at_least(COL_STATUS_W)) // Status
                            .column(Column::initial(COL_ADDED_W).at_least(COL_ADDED_W)) // Added
                            .column(Column::initial(COL_CATEGORY_W).at_least(COL_CATEGORY_W)) // Category
                            .sense(Sense::click());
                        if scroll_to_selected {
                            if let Some(idx) = selected_index {
                                table = table.scroll_to_row(idx, Some(egui::Align::Center));
                            }
                        }
                        table
                            .header(28.0, |mut header| {
                                let cols = [
                                    (s.table.col_name, SortColumn::Name, false),
                                    (s.table.col_size, SortColumn::Size, true),
                                    (s.table.col_progress, SortColumn::Progress, true),
                                    (s.table.col_speed, SortColumn::Speed, true),
                                    (s.table.col_time_left, SortColumn::TimeLeft, true),
                                    (s.table.col_status, SortColumn::Status, false),
                                    (s.table.col_added, SortColumn::DateAdded, false),
                                    (s.table.col_category, SortColumn::Category, false),
                                ];
                                for (title, col, align_right) in cols {
                                    header.col(|ui| {
                                        let indicator = if self.sort_col == col {
                                            match self.sort_order {
                                                SortOrder::Asc => " ▲",
                                                SortOrder::Desc => " ▼",
                                            }
                                        } else {
                                            ""
                                        };
                                        if sort_header_button(
                                            ui,
                                            &format!("{title}{indicator}"),
                                            self.sort_col == col,
                                            align_right,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            if self.sort_col == col {
                                                self.sort_order = self.sort_order.toggle();
                                            } else {
                                                self.sort_col = col;
                                                self.sort_order = SortOrder::Asc;
                                            }
                                        }
                                    });
                                }
                            })
                            .body(|mut body| {
                                for row in &filtered {
                                    let is_sel = selected_id == Some(row.id);
                                    body.row(32.0, |mut r| {
                                        r.set_selected(is_sel);
                                        let full_path = Path::new(&row.folder).join(&row.name);

                                        // Each cell's whole rect is interactive (click selects,
                                        // double-click opens, right-click anywhere shows the menu).
                                        let mut name_needs_tip = false;
                                        let (_, cell) = r.col(|ui| {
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
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&row.name).color(p.on_surface),
                                                )
                                                .truncate(),
                                            );
                                        });
                                        let cell = if name_needs_tip {
                                            cell.on_hover_text(&row.name)
                                        } else {
                                            cell
                                        };
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let (_, cell) = r.col(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(egui::Label::new(
                                                        RichText::new(format_optional_bytes_localized(
                                                            row.size, s,
                                                        ))
                                                        .monospace(),
                                                    ));
                                                },
                                            );
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let (_, cell) = r.col(|ui| {
                                            let frac = row
                                                .percent
                                                .map(|v| (v / 100.0).clamp(0.0, 1.0))
                                                .unwrap_or(0.0);
                                            let pct_text = row
                                                .percent
                                                .map(|v| format!("{v:.0}%"))
                                                .unwrap_or_else(|| "—".to_string());
                                            progress_bar(
                                                ui,
                                                frac,
                                                status_color(row.status, p),
                                                16.0,
                                                Some(&pct_text),
                                                p,
                                            );
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let (_, cell) = r.col(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(egui::Label::new(
                                                        RichText::new(format_speed(row.speed))
                                                            .monospace(),
                                                    ));
                                                },
                                            );
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let (_, cell) = r.col(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(egui::Label::new(
                                                        RichText::new(format_eta_localized(
                                                            row.eta_secs,
                                                            s,
                                                        ))
                                                        .monospace(),
                                                    ));
                                                },
                                            );
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        // Status pill + clickable inline error snippet
                                        let (_, cell) = r.col(|ui| {
                                            ui.horizontal(|ui| {
                                                status_pill(
                                                    ui,
                                                    row.status.localized_label(s),
                                                    row.status,
                                                    p,
                                                );
                                                if let Some(err) = &row.error_message {
                                                    let label = ui.add(
                                                        egui::Label::new(
                                                            RichText::new(err.as_str())
                                                                .small()
                                                                .color(p.error),
                                                        )
                                                        .truncate()
                                                        .sense(Sense::click()),
                                                    );
                                                    let label = label.on_hover_text(err);
                                                    handle_row_response(
                                                        &label,
                                                        row,
                                                        &full_path,
                                                        s,
                                                        p,
                                                        &mut pending_actions,
                                                    );
                                                    if label.clicked() && !label.double_clicked() {
                                                        pending_actions
                                                            .push(RowAction::OpenProgress(row.id));
                                                    }
                                                }
                                            });
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let (_, cell) = r.col(|ui| {
                                            ui.add(egui::Label::new(
                                                RichText::new(format_timestamp_ms(row.date_added_ms))
                                                    .small()
                                                    .color(p.muted),
                                            ));
                                        });
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );

                                        let mut category_needs_tip = false;
                                        let (_, cell) = r.col(|ui| {
                                            let needed = ui.fonts(|f| {
                                                f.layout_no_wrap(
                                                    row.category_name.clone(),
                                                    egui::FontId::proportional(11.5),
                                                    p.on_surface,
                                                )
                                                .size()
                                                .x
                                            });
                                            category_needs_tip =
                                                needed > ui.available_width() - 12.0;
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&row.category_name).small(),
                                                )
                                                .truncate(),
                                            );
                                        });
                                        let cell = if category_needs_tip {
                                            cell.on_hover_text(&row.category_name)
                                        } else {
                                            cell
                                        };
                                        handle_row_response(
                                            &cell,
                                            row,
                                            &full_path,
                                            s,
                                            p,
                                            &mut pending_actions,
                                        );
                                    });
                                }
                            });
                    });

                for action in pending_actions {
                    self.execute_row_action(ctx, action);
                }
            });
    }

    pub(super) fn render_delete_confirm(&mut self, ctx: &egui::Context) {
        let Some(mut del) = self.delete_confirm.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut confirmed = false;

        let limit = super::widgets::dialog_screen_limit(ctx);
        super::widgets::modal_scrim(ctx, p);
        egui::Window::new(s.delete_confirm.title)
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0_f32.min(limit.x))
            .max_width(limit.x)
            .max_height(limit.y)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(s.fmt_delete_prompt(&del.name));
                if del.is_finished {
                    ui.add_space(6.0);
                    ui.checkbox(&mut del.also_delete_file, s.delete_confirm.also_delete_file);
                    ui.label(
                        RichText::new(s.delete_confirm.also_delete_file_hint)
                            .small()
                            .color(p.muted),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, s.delete_confirm.delete, p).clicked() {
                            confirmed = true;
                        }
                        if secondary_button(ui, s.delete_confirm.cancel, p).clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            });

        if confirmed {
            self.delete_download(ctx, del.id, &del.name, del.also_delete_file);
        } else if keep_open && !cancel_clicked {
            self.delete_confirm = Some(del);
        }
    }
}

fn handle_row_response(
    resp: &egui::Response,
    row: &RowSummary,
    full_path: &Path,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<RowAction>,
) {
    if resp.clicked() || resp.secondary_clicked() {
        actions.push(RowAction::Select(row.id));
    }
    if resp.double_clicked() {
        if row.status.is_finished() && full_path.exists() {
            actions.push(RowAction::OpenFile(full_path.to_path_buf()));
        } else {
            actions.push(RowAction::OpenProgress(row.id));
        }
    }
    resp.context_menu(|ui| {
        if !row.status.is_finished()
            && !row.status.is_active()
            && ui.button(s.table.menu_resume).clicked()
        {
            actions.push(RowAction::Resume(row.id));
            ui.close_menu();
        }
        if row.status.is_active() && ui.button(s.table.menu_pause).clicked() {
            actions.push(RowAction::Pause(row.id));
            ui.close_menu();
        }
        if ui.button(s.table.menu_details).clicked() {
            actions.push(RowAction::OpenProgress(row.id));
            ui.close_menu();
        }
        if row.status.is_finished() && ui.button(s.table.menu_open_file).clicked() {
            actions.push(RowAction::OpenFile(full_path.to_path_buf()));
            ui.close_menu();
        }
        if ui.button(s.table.menu_show_in_folder).clicked() {
            actions.push(RowAction::OpenFolder(PathBuf::from(full_path)));
            ui.close_menu();
        }
        if ui.button(s.table.menu_copy_link).clicked() {
            actions.push(RowAction::CopyLink(row.link.clone()));
            ui.close_menu();
        }
        if ui.button(s.table.menu_reset).clicked() {
            actions.push(RowAction::Reset(row.id));
            ui.close_menu();
        }
        ui.separator();
        if ui
            .button(RichText::new(s.table.menu_delete).color(p.error))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::RowStatusKind;

    #[test]
    fn fixed_column_budget_fits_default_window_without_horizontal_scroll() {
        // Default window 1160 with sidebar 220 and 12px panel margins on both sides.
        let default_table_avail = 1160.0 - 220.0 - 24.0;
        assert!(
            TABLE_MIN_WIDTH <= default_table_avail,
            "table min width {TABLE_MIN_WIDTH} must fit default {default_table_avail}"
        );
        let expected = COL_NAME_MIN_W
            + COL_SIZE_W
            + COL_PROGRESS_W
            + COL_SPEED_W
            + COL_TIME_W
            + COL_STATUS_W
            + COL_ADDED_W
            + COL_CATEGORY_W
            + COL_SPACING * 7.0;
        assert_eq!(TABLE_MIN_WIDTH, expected);
    }

    #[test]
    fn table_builder_emits_row_text_shapes_for_completed_items() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(940.0, 620.0),
            )),
            ..Default::default()
        };
        let s = crate::i18n::get(crate::i18n::Locale::ZhCn);
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let rows = vec![
            RowSummary {
                id: 0,
                name: "ABDownloadManager_1.12.0_windows_x64.exe".into(),
                link: "https://github.com/amir1376/ab-download-manager/releases/download/v1.12.0/ABDownloadManager_1.12.0_windows_x64.exe".into(),
                folder: r"C:\Users\VerNe\Downloads\ABDM".into(),
                size: Some(78_746_114),
                percent: Some(100.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Finished,
                date_added_ms: 1_797_937_312_160,
                category_id: None,
                category_name: s.common.none.to_string(),
                queue_id: None,
                error_message: None,
            },
            RowSummary {
                id: 1,
                name: "ABDownloadManager_1.12.0_windows_x64_1.exe".into(),
                link: "https://github.com/amir1376/ab-download-manager/releases/download/v1.12.0/ABDownloadManager_1.12.0_windows_x64.exe".into(),
                folder: r"C:\Users\VerNe\Downloads\ABDM".into(),
                size: Some(78_746_114),
                percent: Some(100.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Finished,
                date_added_ms: 1_797_937_325_740,
                category_id: None,
                category_name: s.common.none.to_string(),
                queue_id: None,
                error_message: None,
            },
        ];

        let out = ctx.run(raw_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut dummy_sel = None;
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::remainder().at_least(190.0))
                    .column(Column::initial(90.0).at_least(70.0))
                    .column(Column::initial(135.0).at_least(96.0))
                    .column(Column::initial(100.0).at_least(74.0))
                    .column(Column::initial(88.0).at_least(68.0))
                    .column(Column::initial(125.0).at_least(95.0))
                    .column(Column::initial(130.0).at_least(100.0))
                    .column(Column::initial(98.0).at_least(72.0))
                    .header(28.0, |mut header| {
                        for title in [
                            s.table.col_name,
                            s.table.col_size,
                            s.table.col_progress,
                            s.table.col_speed,
                            s.table.col_time_left,
                            s.table.col_status,
                            s.table.col_added,
                            s.table.col_category,
                        ] {
                            header.col(|ui| {
                                ui.label(title);
                            });
                        }
                    })
                    .body(|mut body| {
                        for row in &rows {
                            body.row(32.0, |mut r| {
                                r.col(|ui| {
                                    let resp = ui.add(
                                        egui::Label::new(RichText::new(&row.name).color(p.on_surface))
                                            .truncate()
                                            .sense(Sense::click()),
                                    );
                                    if resp.clicked() {
                                        dummy_sel = Some(row.id);
                                    }
                                });
                                r.col(|ui| {
                                    ui.label("75.10 MB");
                                });
                                r.col(|ui| {
                                    let _ = progress_bar(ui, 1.0, p.success, 16.0, Some("100%"), p);
                                });
                                r.col(|ui| {
                                    ui.label("—");
                                });
                                r.col(|ui| {
                                    ui.label("—");
                                });
                                r.col(|ui| {
                                    status_pill(ui, s.table.status_finished, row.status, p);
                                });
                                r.col(|ui| {
                                    ui.label("2026-12-22 19:01");
                                });
                                r.col(|ui| {
                                    ui.label(&row.category_name);
                                });
                            });
                        }
                    });
            });
        });
        out.shapes.iter().for_each(|s| {
            if let egui::epaint::Shape::Text(t) = &s.shape {
                println!("TEXT {:?} @ {:?}", t.galley.text(), t.pos);
            }
        });
        let found_exe = out.shapes.iter().any(|s| match &s.shape {
            egui::epaint::Shape::Text(t) => t.galley.text().contains("ABDownloadManager"),
            _ => false,
        });
        assert!(found_exe, "Expected TableBuilder to render completed download name!");
    }
}
