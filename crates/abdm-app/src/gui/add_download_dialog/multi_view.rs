use abdm_core::{Category, OnDuplicateStrategy, QueueModel};
use egui::RichText;
use egui_extras::{Column, TableBuilder};

use super::AddDialogState;
use crate::gui::widgets::{
    card_frame, folder_picker_row_labeled, inline_banner, optical_button_text, secondary_button,
    secondary_button_enabled,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(super) struct MultiViewEvents {
    pub paste_clipboard_clicked: bool,
    pub import_file_clicked: bool,
}

pub(super) fn render_multi_view(
    ui: &mut egui::Ui,
    state: &mut AddDialogState,
    cats: &[Category],
    queues: &[QueueModel],
    s: &Strings,
    p: ThemePalette,
) -> MultiViewEvents {
    let mut paste_clipboard_clicked = false;
    let mut import_file_clicked = false;

    // Action bar: Paste, Import from File, Select All / Deselect All, Clear
    ui.horizontal_wrapped(|ui| {
        if secondary_button(ui, s.add_dialog.paste_urls, p).clicked() {
            paste_clipboard_clicked = true;
        }
        if secondary_button(ui, s.add_dialog.import_from_file, p).clicked() {
            import_file_clicked = true;
        }
        let has_items = !state.batch_items.is_empty();
        if secondary_button_enabled(ui, s.add_dialog.select_all, has_items, p).clicked() {
            state.set_all_batch_selected(true);
        }
        if secondary_button_enabled(ui, s.add_dialog.select_none, has_items, p).clicked() {
            state.set_all_batch_selected(false);
        }
        if secondary_button_enabled(ui, s.add_dialog.clear_list, has_items, p).clicked() {
            state.clear_batch_items(s);
        }
        let toggle_lbl = if state.show_advanced {
            s.add_dialog.advanced_hide
        } else {
            s.add_dialog.advanced_show
        };
        if secondary_button(ui, toggle_lbl, p).clicked() {
            state.show_advanced = !state.show_advanced;
        }
    });

    if let Some((is_err, msg)) = state.batch_notice.clone() {
        ui.add_space(4.0);
        let (fg, bg) = if is_err {
            (p.error, p.error_bg)
        } else {
            (p.info, p.info_bg)
        };
        if !is_err && state.cleared_batch_backup.is_some() {
            let mut undo_clicked = false;
            egui::Frame::NONE
                .fill(bg)
                .stroke(egui::Stroke::new(1.0_f32, fg.linear_multiply(0.45)))
                .corner_radius(egui::CornerRadius::same(
                    crate::theme::CONTROL_CORNER_RADIUS,
                ))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(&msg).color(fg)).wrap());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(ui, s.add_dialog.undo_clear, p).clicked() {
                                undo_clicked = true;
                            }
                        });
                    });
                });
            if undo_clicked {
                state.undo_clear_batch_items();
            }
        } else {
            inline_banner(ui, &msg, fg, bg, fg.linear_multiply(0.45));
        }
    }

    // Bulk settings card
    ui.add_space(6.0);
    card_frame(p).show(ui, |ui| {
        ui.label(
            RichText::new(s.add_dialog.bulk_settings_heading)
                .small()
                .strong()
                .color(p.muted),
        );
        ui.add_space(4.0);
        let folder_w = (ui.available_width() - 220.0).max(160.0);
        egui::Grid::new("add_batch_bulk_grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(s.add_dialog.shared_folder);
                if folder_picker_row_labeled(
                    ui,
                    &mut state.folder,
                    folder_w,
                    s.add_dialog.browse,
                    p,
                ) {
                    let folder = state.folder.clone();
                    state.apply_shared_folder_to_selected(&folder);
                }
                ui.end_row();

                ui.label(s.add_dialog.shared_category);
                ui.horizontal_wrapped(|ui| {
                    let selected_cat_label = state
                        .category_id
                        .and_then(|cid| cats.iter().find(|c| c.id == cid))
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| s.common.none.to_string());
                    egui::ComboBox::from_id_salt("add_batch_cat_combo")
                        .selected_text(optical_button_text(ui, selected_cat_label))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut state.category_id,
                                    None,
                                    optical_button_text(ui, s.common.none),
                                )
                                .clicked()
                            {
                                state.apply_shared_category_to_selected(None, cats);
                            }
                            for c in cats {
                                if ui
                                    .selectable_value(
                                        &mut state.category_id,
                                        Some(c.id),
                                        optical_button_text(ui, &c.name),
                                    )
                                    .clicked()
                                {
                                    state.apply_shared_category_to_selected(Some(c.id), cats);
                                }
                            }
                        });

                    ui.add_space(12.0);
                    ui.label(s.add_dialog.shared_queue);
                    let selected_q_label = state
                        .queue_id
                        .and_then(|qid| queues.iter().find(|q| q.id == qid))
                        .map(|q| q.name.clone())
                        .unwrap_or_else(|| s.common.none.to_string());
                    egui::ComboBox::from_id_salt("add_batch_q_combo")
                        .selected_text(optical_button_text(ui, selected_q_label))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut state.queue_id,
                                None,
                                optical_button_text(ui, s.common.none),
                            );
                            for q in queues {
                                ui.selectable_value(
                                    &mut state.queue_id,
                                    Some(q.id),
                                    optical_button_text(ui, &q.name),
                                );
                            }
                        });
                });
                ui.end_row();
            });

        if state.show_advanced {
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(s.add_dialog.threads);
                ui.add_sized(
                    [64.0, 24.0],
                    egui::DragValue::new(&mut state.threads).range(1..=32),
                );
                ui.add_space(10.0);
                ui.label(s.add_dialog.speed_limit_kbps);
                ui.add_sized(
                    [78.0, 24.0],
                    egui::DragValue::new(&mut state.speed_limit_kbps).range(0..=1_000_000),
                );
                ui.add_space(10.0);
                ui.label(s.add_dialog.duplicate_strategy);
                let dup_lbl = match state.duplicate_strategy {
                    OnDuplicateStrategy::AddNumber => s.add_dialog.dup_add_number,
                    OnDuplicateStrategy::Override => s.add_dialog.dup_override,
                    OnDuplicateStrategy::Abort => s.add_dialog.dup_abort,
                };
                egui::ComboBox::from_id_salt("add_batch_dup_combo")
                    .selected_text(optical_button_text(ui, dup_lbl))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.duplicate_strategy,
                            OnDuplicateStrategy::AddNumber,
                            optical_button_text(ui, s.add_dialog.dup_add_number),
                        );
                        ui.selectable_value(
                            &mut state.duplicate_strategy,
                            OnDuplicateStrategy::Override,
                            optical_button_text(ui, s.add_dialog.dup_override),
                        );
                        ui.selectable_value(
                            &mut state.duplicate_strategy,
                            OnDuplicateStrategy::Abort,
                            optical_button_text(ui, s.add_dialog.dup_abort),
                        );
                    });
            });
        }
    });

    ui.add_space(6.0);
    if state.batch_items.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(28.0);
            ui.label(RichText::new(s.add_dialog.empty_batch_hint).color(p.muted));
        });
        return MultiViewEvents {
            paste_clipboard_clicked,
            import_file_clicked,
        };
    }

    let all_selected = state.batch_items.iter().all(|row| row.selected);
    let mut header_check = all_selected;
    let table_h = ui.available_height().max(150.0);

    TableBuilder::new(ui)
        .id_salt("add_batch_review_table")
        .striped(true)
        .resizable(true)
        .max_scroll_height(table_h)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(28.0)) // Checkbox
        .column(Column::initial(180.0).at_least(120.0)) // Filename
        .column(Column::remainder().at_least(180.0)) // URL
        .column(Column::initial(100.0).at_least(76.0)) // Category
        .column(Column::initial(160.0).at_least(100.0)) // Folder
        .header(26.0, |mut header| {
            header.col(|ui| {
                if ui.checkbox(&mut header_check, "").changed() {
                    state.set_all_batch_selected(header_check);
                }
            });
            header.col(|ui| {
                ui.label(RichText::new(s.add_dialog.col_filename).strong().small());
            });
            header.col(|ui| {
                ui.label(RichText::new(s.add_dialog.col_url).strong().small());
            });
            header.col(|ui| {
                ui.label(RichText::new(s.add_dialog.col_category).strong().small());
            });
            header.col(|ui| {
                ui.label(RichText::new(s.add_dialog.col_folder).strong().small());
            });
        })
        .body(|body| {
            body.rows(28.0, state.batch_items.len(), |mut row| {
                let idx = row.index();
                let item = &mut state.batch_items[idx];
                row.col(|ui| {
                    ui.checkbox(&mut item.selected, "");
                });
                row.col(|ui| {
                    let edit = egui::TextEdit::singleline(&mut item.filename)
                        .id_salt(("batch_fname", idx))
                        .desired_width(ui.available_width().max(80.0))
                        .hint_text(s.add_dialog.filename_placeholder);
                    if ui.add(edit).changed() {
                        item.on_filename_edited(cats);
                    }
                });
                row.col(|ui| {
                    let attachments = s.fmt_batch_item_attachments(
                        item.headers.len(),
                        item.download_page.is_some(),
                        item.is_hls,
                    );
                    let display = if attachments.is_empty() {
                        item.url.clone()
                    } else {
                        format!("{} [{attachments}]", item.url)
                    };
                    let lbl = ui.add(
                        egui::Label::new(RichText::new(display).small().color(p.on_surface))
                            .truncate(),
                    );
                    lbl.on_hover_text(&item.url);
                });
                row.col(|ui| {
                    let cat_name = item
                        .category_id
                        .and_then(|cid| cats.iter().find(|c| c.id == cid))
                        .map(|c| c.name.as_str())
                        .unwrap_or(s.common.none);
                    ui.add(
                        egui::Label::new(RichText::new(cat_name).small().color(p.muted)).truncate(),
                    );
                });
                row.col(|ui| {
                    let lbl = ui.add(
                        egui::Label::new(RichText::new(&item.folder).small().color(p.muted))
                            .truncate(),
                    );
                    lbl.on_hover_text(&item.folder);
                });
            });
        });

    MultiViewEvents {
        paste_clipboard_clicked,
        import_file_clicked,
    }
}
