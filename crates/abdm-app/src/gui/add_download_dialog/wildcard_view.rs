use abdm_core::{extract_file_name_from_url, sanitize_windows_filename};
use egui::RichText;

use super::batch::{
    preview_wildcard, WildcardPadding, WildcardRangeKind, WildcardSpec,
};
use crate::gui::widgets::{card_frame, inline_banner, optical_button_text};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(super) fn render_wildcard_view(
    ui: &mut egui::Ui,
    spec: &mut WildcardSpec,
    s: &Strings,
    p: ThemePalette,
) {
    let content_w = ui.available_width();
    let input_w = (content_w - 136.0).max(180.0);

    egui::ScrollArea::vertical()
        .id_salt("add_dl_wildcard_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("add_dl_wildcard_grid")
                .num_columns(2)
                .spacing([12.0, 10.0])
                .show(ui, |ui| {
                    ui.label(s.add_dialog.wildcard_pattern);
                    ui.add(
                        egui::TextEdit::singleline(&mut spec.pattern)
                            .desired_width(input_w)
                            .hint_text(s.add_dialog.wildcard_pattern_placeholder),
                    );
                    ui.end_row();

                    ui.label("");
                    ui.label(
                        RichText::new(s.add_dialog.wildcard_pattern_hint)
                            .small()
                            .color(p.muted),
                    );
                    ui.end_row();

                    ui.label(s.add_dialog.wildcard_range_type);
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                spec.kind == WildcardRangeKind::Numeric,
                                optical_button_text(ui, s.add_dialog.wildcard_type_numeric),
                            )
                            .clicked()
                            && spec.kind != WildcardRangeKind::Numeric
                        {
                            spec.kind = WildcardRangeKind::Numeric;
                            spec.start = "01".to_string();
                            spec.end = "10".to_string();
                        }
                        if ui
                            .selectable_label(
                                spec.kind == WildcardRangeKind::Alphabetic,
                                optical_button_text(ui, s.add_dialog.wildcard_type_alphabetic),
                            )
                            .clicked()
                            && spec.kind != WildcardRangeKind::Alphabetic
                        {
                            spec.kind = WildcardRangeKind::Alphabetic;
                            spec.start = "a".to_string();
                            spec.end = "z".to_string();
                        }
                    });
                    ui.end_row();

                    ui.label(s.add_dialog.wildcard_start);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut spec.start).desired_width(96.0));
                        ui.add_space(12.0);
                        ui.label(s.add_dialog.wildcard_end);
                        ui.add(egui::TextEdit::singleline(&mut spec.end).desired_width(96.0));
                    });
                    ui.end_row();

                    if spec.kind == WildcardRangeKind::Numeric {
                        ui.label(s.add_dialog.wildcard_padding);
                        ui.horizontal(|ui| {
                            let pad_label = match spec.padding {
                                WildcardPadding::Auto => s.add_dialog.wildcard_pad_auto,
                                WildcardPadding::None => s.add_dialog.wildcard_pad_none,
                                WildcardPadding::Fixed(_) => s.add_dialog.wildcard_pad_fixed,
                            };
                            egui::ComboBox::from_id_salt("wildcard_pad_combo")
                                .selected_text(optical_button_text(ui, pad_label))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut spec.padding,
                                        WildcardPadding::Auto,
                                        optical_button_text(ui, s.add_dialog.wildcard_pad_auto),
                                    );
                                    ui.selectable_value(
                                        &mut spec.padding,
                                        WildcardPadding::None,
                                        optical_button_text(ui, s.add_dialog.wildcard_pad_none),
                                    );
                                    let is_fixed =
                                        matches!(spec.padding, WildcardPadding::Fixed(_));
                                    if ui
                                        .selectable_label(
                                            is_fixed,
                                            optical_button_text(
                                                ui,
                                                s.add_dialog.wildcard_pad_fixed,
                                            ),
                                        )
                                        .clicked()
                                        && !is_fixed
                                    {
                                        spec.padding = WildcardPadding::Fixed(3);
                                    }
                                });
                            if let WildcardPadding::Fixed(ref mut width) = spec.padding {
                                ui.add_sized(
                                    [60.0, 24.0],
                                    egui::DragValue::new(width).range(1..=16),
                                );
                            }
                        });
                        ui.end_row();
                    }
                });

            ui.add_space(10.0);
            match preview_wildcard(spec) {
                Ok(preview) => {
                    inline_banner(
                        ui,
                        &s.fmt_wildcard_preview_count(preview.count),
                        p.info,
                        p.info_bg,
                        p.info.linear_multiply(0.45),
                    );
                    ui.add_space(6.0);
                    card_frame(p).show(ui, |ui| {
                        ui.label(
                            RichText::new(s.add_dialog.wildcard_preview_heading)
                                .small()
                                .strong()
                                .color(p.muted),
                        );
                        ui.add_space(4.0);
                        let last_idx = preview.sample_urls.len().saturating_sub(1);
                        for (i, url) in preview.sample_urls.iter().enumerate() {
                            if preview.truncated && i == last_idx {
                                ui.label(RichText::new("…").small().color(p.muted));
                            }
                            let fname = extract_file_name_from_url(url)
                                .map(|n| sanitize_windows_filename(&n))
                                .unwrap_or_else(|| "download.bin".to_string());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&fname).small().strong());
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(url).small().color(p.muted),
                                    )
                                    .truncate(),
                                );
                            });
                        }
                    });
                }
                Err(err) => {
                    let msg = err.message(s);
                    inline_banner(
                        ui,
                        &msg,
                        p.error,
                        p.error_bg,
                        p.error.linear_multiply(0.45),
                    );
                }
            }
        });
}
