use std::path::{Path, PathBuf};

use abdm_core::DownloadId;
use egui::{RichText, Sense, Vec2};
use egui_extras::{Column, TableBuilder};

use super::widgets::{
    danger_button, empty_state, progress_bar, secondary_button, status_color, status_pill,
    RowAction,
};
use super::AbdmApp;
use crate::i18n::Strings;
use crate::view_model::{
    filter_and_sort_rows, format_eta_localized, format_optional_bytes_localized, format_speed,
    format_timestamp_ms, RowSummary, SidebarFilter, SortColumn, SortOrder,
};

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
                        "⬇",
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
                        "🔍",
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

                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::remainder().at_least(190.0)) // Name
                    .column(Column::initial(90.0).at_least(70.0)) // Size (right)
                    .column(Column::initial(135.0).at_least(96.0)) // Progress (right)
                    .column(Column::initial(100.0).at_least(74.0)) // Speed (right)
                    .column(Column::initial(88.0).at_least(68.0)) // Time Left (right)
                    .column(Column::initial(125.0).at_least(95.0)) // Status + inline error
                    .column(Column::initial(130.0).at_least(100.0)) // Added
                    .column(Column::initial(98.0).at_least(72.0)) // Category
                    .sense(Sense::click())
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
                                let layout = if align_right {
                                    egui::Layout::right_to_left(egui::Align::Center)
                                } else {
                                    egui::Layout::left_to_right(egui::Align::Center)
                                };
                                ui.with_layout(layout, |ui| {
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(format!("{title}{indicator}"))
                                                    .strong()
                                                    .small()
                                                    .color(p.on_surface),
                                            )
                                            .sense(Sense::click()),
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
                                let (_, cell) = r.col(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&row.name).color(p.on_surface),
                                        )
                                        .truncate(),
                                    );
                                });
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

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
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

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
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

                                let (_, cell) = r.col(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.add(egui::Label::new(
                                                RichText::new(format_speed(row.speed)).monospace(),
                                            ));
                                        },
                                    );
                                });
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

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
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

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
                                            let short = err.chars().take(18).collect::<String>();
                                            let label = ui.add(
                                                egui::Label::new(
                                                    RichText::new(short)
                                                        .small()
                                                        .color(p.error),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            );
                                            handle_row_response(
                                                &label,
                                                row,
                                                &full_path,
                                                s,
                                                &mut pending_actions,
                                            );
                                            if label.clicked() && !label.double_clicked() {
                                                pending_actions
                                                    .push(RowAction::OpenProgress(row.id));
                                            }
                                        }
                                    });
                                });
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

                                let (_, cell) = r.col(|ui| {
                                    ui.add(egui::Label::new(
                                        RichText::new(format_timestamp_ms(row.date_added_ms))
                                            .small()
                                            .color(p.muted),
                                    ));
                                });
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);

                                let (_, cell) = r.col(|ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(&row.category_name).small())
                                            .truncate(),
                                    );
                                });
                                handle_row_response(&cell, row, &full_path, s, &mut pending_actions);
                            });
                        }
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

        egui::Window::new(s.delete_confirm.title)
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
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
        if ui.button(s.table.menu_delete).clicked() {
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
