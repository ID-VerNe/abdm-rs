use std::path::Path;

use abdm_core::{
    expand_path_vars, normalize_portable_path, Category, OnDuplicateStrategy, QueueModel,
};
use egui::RichText;
use egui_extras::{Column, TableBuilder};

use super::model::BatchValidation;
use super::{render_speed_limit_input, render_threads_input, AddDialogState};
use crate::gui::widgets::{
    card_frame, folder_picker_row_labeled, icon_button, inline_banner, optical_button_text,
    secondary_button, secondary_button_enabled,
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
    validation: &BatchValidation,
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
        let can_undo =
            !is_err && (state.cleared_batch_backup.is_some() || state.removed_row_backup.is_some());
        if can_undo {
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
                if state.cleared_batch_backup.is_some() {
                    state.undo_clear_batch_items();
                } else {
                    state.undo_remove_batch_item();
                }
            }
        } else {
            inline_banner(ui, &msg, fg, bg, fg.linear_multiply(0.45));
        }
    }

    if validation.has_collisions() {
        ui.add_space(4.0);
        let banner = s.fmt_batch_collision_banner(
            validation.duplicate_path_rows.len(),
            state.duplicate_strategy,
        );
        inline_banner(
            ui,
            &banner,
            p.warning,
            p.warning_bg,
            p.warning.linear_multiply(0.45),
        );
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
                render_threads_input(ui, state, 64.0);
                ui.add_space(10.0);
                ui.label(s.add_dialog.speed_limit_kbps);
                render_speed_limit_input(ui, state, 78.0, s, p);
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
    let mut remove_idx: Option<usize> = None;

    TableBuilder::new(ui)
        .id_salt("add_batch_review_table")
        .striped(true)
        .resizable(true)
        .max_scroll_height(table_h)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(28.0)) // Checkbox
        .column(Column::initial(160.0).at_least(100.0)) // Filename
        .column(Column::remainder().at_least(120.0)) // URL
        .column(Column::initial(112.0).at_least(80.0)) // Category
        .column(Column::initial(180.0).at_least(110.0)) // Folder
        .column(Column::exact(30.0)) // Remove action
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
            header.col(|_ui| {});
        })
        .body(|body| {
            body.rows(30.0, state.batch_items.len(), |mut row| {
                let idx = row.index();
                let invalid_url = validation.is_invalid_url(idx);
                let empty_folder = validation.is_empty_folder(idx);
                let collision_path = validation.collision_path(idx);
                let item = &mut state.batch_items[idx];

                row.col(|ui| {
                    ui.checkbox(&mut item.selected, "");
                });
                row.col(|ui| {
                    let has_collision = collision_path.is_some();
                    let edit_w = if has_collision {
                        (ui.available_width() - 22.0).max(60.0)
                    } else {
                        ui.available_width().max(80.0)
                    };
                    let resp = ui
                        .scope(|ui| {
                            if has_collision {
                                let stroke = egui::Stroke::new(1.0_f32, p.warning);
                                ui.visuals_mut().widgets.inactive.bg_stroke = stroke;
                                ui.visuals_mut().widgets.hovered.bg_stroke = stroke;
                            }
                            let edit = egui::TextEdit::singleline(&mut item.filename)
                                .id_salt(("batch_fname", idx))
                                .desired_width(edit_w)
                                .hint_text(s.add_dialog.filename_placeholder);
                            ui.add(edit)
                        })
                        .inner;
                    if resp.changed() {
                        item.on_filename_edited(cats);
                    }
                    if let Some(path) = collision_path {
                        let tip = s.fmt_batch_collision_tooltip(path);
                        resp.on_hover_text(&tip);
                        ui.label(RichText::new("!").small().strong().color(p.warning))
                            .on_hover_text(tip);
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
                    let color = if invalid_url { p.error } else { p.on_surface };
                    let lbl = ui.add(
                        egui::Label::new(RichText::new(display).small().color(color)).truncate(),
                    );
                    if invalid_url {
                        lbl.on_hover_text(format!(
                            "{}\n{}",
                            s.add_dialog.row_invalid_url_tooltip, item.url
                        ));
                    } else {
                        lbl.on_hover_text(&item.url);
                    }
                });
                row.col(|ui| {
                    let cat_name = item
                        .category_id
                        .and_then(|cid| cats.iter().find(|c| c.id == cid))
                        .map(|c| c.name.as_str())
                        .unwrap_or(s.common.none);
                    let combo_w = (ui.available_width() - 4.0).max(68.0);
                    egui::ComboBox::from_id_salt(("batch_row_cat_combo", idx))
                        .width(combo_w)
                        .selected_text(optical_button_text(ui, cat_name))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    item.category_id.is_none(),
                                    optical_button_text(ui, s.common.none),
                                )
                                .clicked()
                            {
                                item.set_category_override(None, cats);
                            }
                            for c in cats {
                                if ui
                                    .selectable_label(
                                        item.category_id == Some(c.id),
                                        optical_button_text(ui, &c.name),
                                    )
                                    .clicked()
                                {
                                    item.set_category_override(Some(c.id), cats);
                                }
                            }
                        });
                });
                row.col(|ui| {
                    let edit_w = (ui.available_width() - 32.0).max(68.0);
                    let resp = ui
                        .scope(|ui| {
                            if empty_folder {
                                let stroke = egui::Stroke::new(1.0_f32, p.error);
                                ui.visuals_mut().widgets.inactive.bg_stroke = stroke;
                                ui.visuals_mut().widgets.hovered.bg_stroke = stroke;
                            } else if collision_path.is_some() {
                                let stroke = egui::Stroke::new(1.0_f32, p.warning);
                                ui.visuals_mut().widgets.inactive.bg_stroke = stroke;
                                ui.visuals_mut().widgets.hovered.bg_stroke = stroke;
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut item.folder)
                                    .id_salt(("batch_folder", idx))
                                    .desired_width(edit_w),
                            )
                        })
                        .inner;
                    if resp.changed() {
                        item.folder_manual = true;
                    }
                    if empty_folder {
                        resp.on_hover_text(s.add_dialog.row_empty_folder_tooltip);
                    } else if let Some(path) = collision_path {
                        resp.on_hover_text(s.fmt_batch_collision_tooltip(path));
                    } else {
                        resp.on_hover_text(&item.folder);
                    }
                    if icon_button(ui, "…", s.add_dialog.browse, p).clicked() {
                        let mut dialog = rfd::FileDialog::new();
                        let expanded = expand_path_vars(&item.folder);
                        let current = Path::new(expanded.as_str());
                        if current.is_dir() {
                            dialog = dialog.set_directory(current);
                        }
                        if let Some(dir) = dialog.pick_folder() {
                            item.set_folder_override(normalize_portable_path(
                                &dir.to_string_lossy(),
                            ));
                        }
                    }
                });
                row.col(|ui| {
                    if icon_button(ui, "×", s.add_dialog.remove_row_tooltip, p).clicked() {
                        remove_idx = Some(idx);
                    }
                });
            });
        });

    if let Some(idx) = remove_idx {
        state.remove_batch_item(idx, s);
    }

    MultiViewEvents {
        paste_clipboard_clicked,
        import_file_clicked,
    }
}
