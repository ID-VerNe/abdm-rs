use egui::{RichText, Sense, Vec2};
use egui_extras::{Column, TableBuilder};

use super::*;
use crate::gui::widgets::{progress_bar, status_pill};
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
            queue_position: None,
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
            queue_position: None,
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
                                ui.label("-");
                            });
                            r.col(|ui| {
                                ui.label("-");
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
    assert!(
        found_exe,
        "Expected TableBuilder to render completed download name!"
    );
}

#[test]
fn select_gesture_maps_ctrl_shift_combinations() {
    assert_eq!(
        select_gesture_from_modifiers(egui::Modifiers::NONE),
        SelectGesture::Replace
    );
    assert_eq!(
        select_gesture_from_modifiers(egui::Modifiers::CTRL),
        SelectGesture::Toggle
    );
    assert_eq!(
        select_gesture_from_modifiers(egui::Modifiers::SHIFT),
        SelectGesture::Range
    );
    assert_eq!(
        select_gesture_from_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT),
        SelectGesture::RangeToggle
    );
}

fn run_select_table_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> (egui::Rect, bool) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(600.0, 300.0),
        )),
        events,
        ..Default::default()
    };
    let mut label_rect = egui::Rect::NOTHING;
    let mut cell_clicked = false;
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            let table = TableBuilder::new(ui)
                .striped(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::remainder().at_least(190.0))
                .sense(Sense::click());
            table.body(|mut body| {
                body.row(32.0, |mut r| {
                    let (_, cell) = r.col(|ui| {
                        let resp = ui.add(
                            egui::Label::new(RichText::new("download-selection-test.exe"))
                                .truncate(),
                        );
                        label_rect = resp.rect;
                    });
                    if cell.clicked() {
                        cell_clicked = true;
                    }
                });
            });
        });
    });
    (label_rect, cell_clicked)
}

#[test]
fn clicking_row_label_reaches_cell_response() {
    let ctx = egui::Context::default();
    crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);

    let (label_rect, _) = run_select_table_frame(&ctx, Vec::new());
    assert!(
        label_rect.is_positive(),
        "row label must be laid out on the first frame"
    );
    let pos = label_rect.center();

    run_select_table_frame(&ctx, vec![egui::Event::PointerMoved(pos)]);
    let (_, pressed_clicked) = run_select_table_frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(!pressed_clicked);
    let (_, released_clicked) = run_select_table_frame(
        &ctx,
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(
        released_clicked,
        "clicking row text must reach the cell response instead of being swallowed by Label"
    );
}

struct BlankClickProbe {
    pane: egui::Rect,
    results: egui::Rect,
    row_rect: egui::Rect,
    row_band: egui::Rect,
    row_gap: f32,
    cell_clicked: bool,
    blank_clicked: bool,
}

fn primary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn run_blank_click_table_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> BlankClickProbe {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(700.0, 520.0),
        )),
        events,
        ..Default::default()
    };
    let mut probe = BlankClickProbe {
        pane: egui::Rect::NOTHING,
        results: egui::Rect::NOTHING,
        row_rect: egui::Rect::NOTHING,
        row_band: egui::Rect::NOTHING,
        row_gap: 0.0,
        cell_clicked: false,
        blank_clicked: false,
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            let item_spacing_y = ui.spacing().item_spacing.y;
            let pane = ui.available_rect_before_wrap();
            let results = results_canvas_rect(pane, item_spacing_y);
            let blank = ui.interact(
                results,
                ui.id().with("downloads_table_blank_click"),
                Sense::click(),
            );
            let mut first_cell = egui::Rect::NOTHING;
            let mut cell_clicked = false;
            egui::ScrollArea::horizontal()
                .id_salt("blank_click_test_hscroll")
                .auto_shrink([false, false])
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(600.0));
                    TableBuilder::new(ui)
                        .striped(true)
                        .resizable(true)
                        .drag_to_scroll(false)
                        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                        .column(Column::remainder().at_least(190.0))
                        .column(Column::initial(90.0).at_least(90.0))
                        .sense(Sense::click())
                        .header(TABLE_HEADER_HEIGHT, |mut header| {
                            header.col(|ui| {
                                ui.label("Name");
                            });
                            header.col(|ui| {
                                ui.label("Size");
                            });
                        })
                        .body(|mut body| {
                            for index in 0..2 {
                                body.row(32.0, |mut r| {
                                    let (_, cell) = r.col(|ui| {
                                        ui.add(egui::Label::new(format!("row-{index}")).truncate());
                                    });
                                    if index == 0 {
                                        first_cell = cell.rect;
                                    }
                                    if cell.clicked() {
                                        cell_clicked = true;
                                    }
                                    r.col(|ui| {
                                        ui.label("1 MB");
                                    });
                                });
                            }
                        });
                });
            probe.pane = pane;
            probe.results = results;
            probe.row_rect = first_cell;
            probe.row_band = row_hit_band(first_cell, item_spacing_y);
            probe.row_gap = item_spacing_y;
            probe.cell_clicked = cell_clicked;
            probe.blank_clicked = blank.clicked();
        });
    });
    probe
}

#[test]
fn blank_canvas_click_is_resolved_to_background_not_row_cells() {
    let ctx = egui::Context::default();
    crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);

    // First frame registers widget rects; responses read last frame's rects.
    let _ = run_blank_click_table_frame(&ctx, Vec::new());
    let probe = run_blank_click_table_frame(&ctx, Vec::new());
    assert!(
        probe.results.is_positive(),
        "results canvas must be laid out"
    );
    assert!(probe.row_rect.is_positive(), "row cell must be laid out");
    assert!(probe.row_gap > 0.0);
    assert!(
        (probe.row_rect.top() - probe.results.top()).abs() <= 1.0,
        "results canvas top {} must align with the first row top {}",
        probe.results.top(),
        probe.row_rect.top()
    );

    // 1. Clicking a row cell stays with the row cell; the blank layer does not fire.
    let row_pos = probe.row_rect.center();
    run_blank_click_table_frame(&ctx, vec![egui::Event::PointerMoved(row_pos)]);
    run_blank_click_table_frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(row_pos),
            primary_button(row_pos, true),
        ],
    );
    let clicked = run_blank_click_table_frame(&ctx, vec![primary_button(row_pos, false)]);
    assert!(
        clicked.cell_clicked,
        "row click must stay with the row cell"
    );
    assert!(
        !clicked.blank_clicked,
        "row click must not reach the blank layer"
    );

    // 2. Clicking empty canvas below the rows reaches the blank layer only.
    let blank_pos = egui::pos2(probe.pane.center().x, probe.results.bottom() - 40.0);
    assert!(!probe.row_band.contains(blank_pos));
    run_blank_click_table_frame(&ctx, vec![egui::Event::PointerMoved(blank_pos)]);
    run_blank_click_table_frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(blank_pos),
            primary_button(blank_pos, true),
        ],
    );
    let clicked = run_blank_click_table_frame(&ctx, vec![primary_button(blank_pos, false)]);
    assert!(!clicked.cell_clicked);
    assert!(
        clicked.blank_clicked,
        "clicking empty canvas below the rows must reach the blank layer"
    );

    // 3. Clicking the item-spacing gap between rows resolves to the blank
    // layer, but the expanded row band (the guard render_table uses) must
    // classify it as a row hit so it never clears or changes selection.
    let gap_pos = egui::pos2(
        probe.row_rect.center().x,
        probe.row_rect.bottom() + probe.row_gap * 0.4,
    );
    run_blank_click_table_frame(&ctx, vec![egui::Event::PointerMoved(gap_pos)]);
    run_blank_click_table_frame(
        &ctx,
        vec![
            egui::Event::PointerMoved(gap_pos),
            primary_button(gap_pos, true),
        ],
    );
    let clicked = run_blank_click_table_frame(&ctx, vec![primary_button(gap_pos, false)]);
    assert!(!clicked.cell_clicked);
    assert!(
        clicked.blank_clicked,
        "row spacing resolves to the background layer"
    );
    assert!(
        clicked.row_band.contains(gap_pos),
        "gap click must be guarded as a row hit so it neither selects nor clears"
    );
}
