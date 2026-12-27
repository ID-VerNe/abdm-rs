mod row;

use std::collections::HashMap;

use abdm_core::DownloadId;
use egui::{Color32, CornerRadius, Sense, Stroke};
use egui_extras::{Column, TableBuilder};

use super::selection::{should_clear_on_blank_click, PointerSelectionInput};
use super::widgets::{sort_header_button, RowAction, SelectGesture};
use super::AbdmApp;
use crate::view_model::{RowSummary, SidebarFilter, SortColumn, SortOrder};
use row::{render_download_row, RowRenderContext};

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
const TABLE_HEADER_HEIGHT: f32 = 28.0;

/// The results canvas starts below the table header strip (plus the item
/// spacing egui allocates between the header and the body scroll area).
fn results_canvas_rect(pane_rect: egui::Rect, item_spacing_y: f32) -> egui::Rect {
    let top = (pane_rect.top() + TABLE_HEADER_HEIGHT + item_spacing_y).min(pane_rect.bottom());
    egui::Rect::from_min_max(egui::pos2(pane_rect.left(), top), pane_rect.max)
}

/// Row hit band matching the painted row stripe (`gapless_rect` in
/// egui_extras): cells span `row_rect`, while half the item spacing on each
/// side is painted as part of the row.
fn row_hit_band(row_rect: egui::Rect, item_spacing_y: f32) -> egui::Rect {
    row_rect.expand2(egui::vec2(0.0, item_spacing_y * 0.5))
}

fn select_gesture_from_modifiers(modifiers: egui::Modifiers) -> SelectGesture {
    let toggle = modifiers.command || modifiers.ctrl;
    match (toggle, modifiers.shift) {
        (true, true) => SelectGesture::RangeToggle,
        (true, false) => SelectGesture::Toggle,
        (false, true) => SelectGesture::Range,
        (false, false) => SelectGesture::Replace,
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

    pub(super) fn render_table(
        &mut self,
        ctx: &egui::Context,
        rows: &[RowSummary],
        filtered: &[&RowSummary],
    ) {
        let p = self.palette;
        let s = self.strings;
        let view_title = self.active_view_title();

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
                        egui::RichText::new(s.fmt_table_header_count(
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
                    if super::widgets::empty_state(
                        ui,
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
                    if super::widgets::empty_state(
                        ui,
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

                let item_spacing_y = ui.spacing().item_spacing.y;
                let pane_rect = ui.available_rect_before_wrap();
                let results_rect = results_canvas_rect(pane_rect, item_spacing_y);
                // Background click layer covering the results canvas below the
                // header. Registered before the table so row cells, scrollbars
                // and column resize handles win the hit test on top of it; a
                // click resolved here landed on empty canvas.
                let blank_click = ui.interact(
                    results_rect,
                    ui.id().with("downloads_table_blank_click"),
                    Sense::click(),
                );

                let visible_ids: Vec<DownloadId> = filtered.iter().map(|row| row.id).collect();
                let selected_completed_ids: Vec<DownloadId> = filtered
                    .iter()
                    .filter(|row| row.status.is_finished() && self.selection.contains(row.id))
                    .map(|row| row.id)
                    .collect();
                let mut selected_by_queue: HashMap<i64, Vec<DownloadId>> = HashMap::new();
                for row in filtered {
                    if self.selection.contains(row.id) {
                        if let Some(qid) = row.queue_id {
                            selected_by_queue.entry(qid).or_default().push(row.id);
                        }
                    }
                }
                let show_sort_indicator =
                    !matches!(self.filter, SidebarFilter::Queue(_)) || self.explicit_sort;
                let mut pending_actions: Vec<RowAction> = Vec::new();
                let suppress_click = self.selection.is_marquee_dragging();
                let click_gesture = if suppress_click {
                    None
                } else {
                    Some(select_gesture_from_modifiers(ctx.input(|i| i.modifiers)))
                };
                let table_w = ui.available_width().max(TABLE_MIN_WIDTH);
                let selected_index = self
                    .selection
                    .lead()
                    .and_then(|id| filtered.iter().position(|row| row.id == id));
                let scroll_to_selected = self.scroll_to_selected;
                self.scroll_to_selected = false;
                let mut row_rects: Vec<(DownloadId, egui::Rect)> =
                    Vec::with_capacity(filtered.len());

                let outer_out = egui::ScrollArea::horizontal()
                    .id_salt("downloads_table_hscroll")
                    .auto_shrink([false, false])
                    .drag_to_scroll(false)
                    .show(ui, |ui| {
                        ui.set_width(table_w);
                        // Row text must not intercept clicks/drags meant for the
                        // cell response or the marquee selection layer.
                        ui.style_mut().interaction.selectable_labels = false;
                        let mut table = TableBuilder::new(ui)
                            .striped(true)
                            .resizable(true)
                            .drag_to_scroll(false)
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
                        let body_out = table
                            .header(TABLE_HEADER_HEIGHT, |mut header| {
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
                                        let is_active_col =
                                            show_sort_indicator && self.sort_col == col;
                                        let indicator = if is_active_col {
                                            match self.sort_order {
                                                SortOrder::Asc => Some(s.table.sort_asc),
                                                SortOrder::Desc => Some(s.table.sort_desc),
                                            }
                                        } else {
                                            None
                                        };
                                        let header_label = match indicator {
                                            Some(order) => s.fmt_table_sort_header(title, order),
                                            None => title.to_string(),
                                        };
                                        if sort_header_button(
                                            ui,
                                            &header_label,
                                            is_active_col,
                                            align_right,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            if is_active_col {
                                                self.sort_order = self.sort_order.toggle();
                                            } else {
                                                self.sort_col = col;
                                                self.sort_order = SortOrder::Asc;
                                            }
                                            self.explicit_sort = true;
                                        }
                                    });
                                }
                            })
                            .body(|mut body| {
                                for row in filtered {
                                    let is_sel = self.selection.contains(row.id);
                                    let selected_same_queue_ids: &[DownloadId] = row
                                        .queue_id
                                        .and_then(|qid| selected_by_queue.get(&qid))
                                        .map(Vec::as_slice)
                                        .unwrap_or(&[]);
                                    body.row(32.0, |mut r| {
                                        let mut row_rect = egui::Rect::NOTHING;
                                        render_download_row(
                                            &mut r,
                                            row,
                                            RowRenderContext {
                                                strings: s,
                                                palette: p,
                                                click_gesture,
                                                is_selected: is_sel,
                                                selected_completed_ids: &selected_completed_ids,
                                                selected_same_queue_ids,
                                            },
                                            &mut pending_actions,
                                            &mut row_rect,
                                        );
                                        row_rects
                                            .push((row.id, row_hit_band(row_rect, item_spacing_y)));
                                    });
                                }
                            });
                        body_out.inner_rect
                    });

                // The marquee canvas spans the whole results viewport (rows and
                // blank space below them), so rubber-band selection can start
                // from empty space just like it can from a row.
                let canvas_rect = outer_out.inner_rect.intersect(results_rect);
                let dialog_open = self.delete_confirm.is_some()
                    || self.category_dialog.is_some()
                    || self.queue_dialog.is_some()
                    || self.settings_dialog.is_some()
                    || self.per_host_rules_dialog.is_some()
                    || self.add_dialog.is_some()
                    || self.edit_dialog.is_some();
                let mut marquee_was_dragging = false;
                let marquee_paint = if dialog_open {
                    self.selection.cancel_marquee();
                    None
                } else {
                    // Capture before handle_pointer: a tiny drag (5-6px) can
                    // move the marquee yet still count as an egui click.
                    marquee_was_dragging = self.selection.is_marquee_dragging();
                    let dragged_id = ctx.dragged_id();
                    let pointer_input = ctx.input(|i| PointerSelectionInput {
                        pos: i.pointer.interact_pos(),
                        pressed: i.pointer.primary_pressed(),
                        down: i.pointer.primary_down(),
                        released: i.pointer.primary_released(),
                        additive: i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift,
                        other_drag_active: dragged_id.is_some(),
                    });
                    self.selection.handle_pointer(
                        canvas_rect,
                        &row_rects,
                        &visible_ids,
                        pointer_input,
                    )
                };
                if let Some(rect) = marquee_paint {
                    let fill = Color32::from_rgba_unmultiplied(
                        p.primary.r(),
                        p.primary.g(),
                        p.primary.b(),
                        36,
                    );
                    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::ZERO,
                        Stroke::new(1.0_f32, p.primary),
                        egui::StrokeKind::Inside,
                    );
                }

                for action in pending_actions {
                    match action {
                        RowAction::Select(id, gesture) => {
                            self.selection.apply_click(&visible_ids, id, gesture);
                        }
                        other => self.execute_row_action(ctx, other),
                    }
                }

                // Clicking empty canvas clears the selection. The pressed point
                // (not the release point) decides whether the gesture began on
                // a row band or its painted spacing.
                let press_origin = ctx.input(|i| i.pointer.press_origin());
                let press_on_row = press_origin
                    .is_some_and(|pos| row_rects.iter().any(|(_, band)| band.contains(pos)));
                let additive = ctx.input(|i| i.modifiers.any());
                if should_clear_on_blank_click(
                    blank_click.clicked(),
                    press_on_row,
                    marquee_was_dragging,
                    additive,
                    dialog_open,
                ) && !self.selection.is_empty()
                {
                    self.selection.clear();
                    ctx.request_repaint();
                }
            });
    }
}

#[cfg(test)]
mod tests;
