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
                                    egui::Label::new(
                                        RichText::new(&row.name).color(p.on_surface),
                                    )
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

fn run_select_table_frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> (egui::Rect, bool) {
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