use abdm_core::{validate_http_url, Category, OnDuplicateStrategy, QueueModel};
use egui::RichText;

use super::batch::extract_urls_from_text;
use super::AddDialogState;
use crate::gui::per_host_rules_dialog::format_rule_summary;
use crate::gui::widgets::{
    card_frame, folder_picker_row_labeled, inline_banner, optical_button_text, secondary_button,
    secondary_button_enabled,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(super) struct SingleViewEvents {
    pub probe_clicked: bool,
    pub switched_to_multi_urls: Option<Vec<String>>,
}

pub(super) fn render_single_view(
    ui: &mut egui::Ui,
    state: &mut AddDialogState,
    cats: &[Category],
    queues: &[QueueModel],
    has_validation_errors: bool,
    s: &Strings,
    p: ThemePalette,
) -> SingleViewEvents {
    let mut probe_clicked = false;
    let mut switched_to_multi_urls: Option<Vec<String>> = None;

    let content_w = ui.available_width();
    let input_w = (content_w - 128.0).max(150.0);
    let probe_text_w = (input_w - 108.0).max(120.0);
    let folder_text_w = (input_w - 84.0).max(120.0);

    egui::ScrollArea::vertical()
        .id_salt("add_dl_body_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("add_dl_grid")
                .num_columns(2)
                .spacing([12.0, 10.0])
                .show(ui, |ui| {
                    ui.label(s.add_dialog.url);
                    ui.horizontal(|ui| {
                        let url_resp = ui.add(
                            egui::TextEdit::singleline(&mut state.url)
                                .desired_width(probe_text_w)
                                .hint_text(s.add_dialog.url_placeholder),
                        );
                        // Detect multi-URL pastes directly into the single-line input.
                        if url_resp.has_focus() {
                            let pasted_multi = ui.input(|i| {
                                i.events.iter().find_map(|ev| match ev {
                                    egui::Event::Paste(text) => {
                                        let urls = extract_urls_from_text(text);
                                        (urls.len() >= 2).then_some(urls)
                                    }
                                    _ => None,
                                })
                            });
                            if pasted_multi.is_some() {
                                switched_to_multi_urls = pasted_multi;
                            }
                        }
                        if switched_to_multi_urls.is_none() && url_resp.changed() {
                            let urls = extract_urls_from_text(&state.url);
                            if urls.len() >= 2 {
                                switched_to_multi_urls = Some(urls);
                            }
                        }

                        let btn_text = if state.probing {
                            s.add_dialog.probing
                        } else {
                            s.add_dialog.probe
                        };
                        let url_ok = validate_http_url(state.url.trim()).is_ok();
                        if secondary_button_enabled(ui, btn_text, !state.probing && url_ok, p)
                            .clicked()
                        {
                            probe_clicked = true;
                        }
                    });
                    ui.end_row();

                    ui.label(s.add_dialog.filename);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut state.filename)
                                .desired_width(input_w)
                                .hint_text(s.add_dialog.filename_placeholder),
                        )
                        .changed()
                    {
                        state.filename_manual = !state.filename.trim().is_empty();
                    }
                    ui.end_row();

                    ui.label(s.add_dialog.folder);
                    if folder_picker_row_labeled(
                        ui,
                        &mut state.folder,
                        folder_text_w,
                        s.add_dialog.browse,
                        p,
                    ) {
                        state.folder_manual = true;
                    }
                    ui.end_row();

                    ui.label(s.add_dialog.category);
                    let selected_cat_label = state
                        .category_id
                        .and_then(|cid| cats.iter().find(|c| c.id == cid))
                        .map(|c| c.name.clone())
                        .unwrap_or_else(|| s.common.none.to_string());
                    egui::ComboBox::from_id_salt("add_cat_combo")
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
                                state.category_manual = true;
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
                                    state.category_manual = true;
                                    if c.use_path {
                                        state.folder = c.path.clone();
                                        state.folder_manual = false;
                                    }
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(s.add_dialog.queue);
                    let selected_q_label = state
                        .queue_id
                        .and_then(|qid| queues.iter().find(|q| q.id == qid))
                        .map(|q| q.name.clone())
                        .unwrap_or_else(|| s.common.none.to_string());
                    egui::ComboBox::from_id_salt("add_q_combo")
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
                    ui.end_row();
                });

            if let Some((ok, msg)) = &state.probe_result {
                ui.add_space(4.0);
                let (fg, bg) = if *ok {
                    (p.info, p.info_bg)
                } else {
                    (p.error, p.error_bg)
                };
                inline_banner(ui, msg, fg, bg, fg.linear_multiply(0.45));
            }

            if let Some(rule) = &state.matched_host_rule {
                ui.add_space(4.0);
                let summary = format_rule_summary(rule, s);
                let note = s.fmt_host_rule_matched_banner(&rule.host, &summary);
                inline_banner(ui, &note, p.info, p.info_bg, p.info.linear_multiply(0.45));
            }

            if state.browser_header_count > 0 || state.browser_has_page {
                ui.add_space(4.0);
                let note =
                    s.fmt_ext_prefill_note(state.browser_header_count, state.browser_has_page);
                inline_banner(ui, &note, p.info, p.info_bg, p.info.linear_multiply(0.45));
            }

            ui.add_space(6.0);
            let toggle_lbl = if state.show_advanced {
                s.add_dialog.advanced_hide
            } else {
                s.add_dialog.advanced_show
            };
            if secondary_button(ui, toggle_lbl, p).clicked() {
                state.show_advanced = !state.show_advanced;
            }

            if state.show_advanced {
                ui.add_space(4.0);
                card_frame(p).show(ui, |ui| {
                    let adv_w = ui.available_width();
                    let adv_input_w = (adv_w - 128.0).max(150.0);
                    egui::Grid::new("add_dl_adv_grid")
                        .num_columns(2)
                        .spacing([12.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(s.add_dialog.threads);
                            if ui
                                .add_sized(
                                    [90.0, 24.0],
                                    egui::DragValue::new(&mut state.threads).range(1..=32),
                                )
                                .changed()
                            {
                                state.threads_manual = true;
                            }
                            ui.end_row();

                            ui.label(s.add_dialog.speed_limit_kbps);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_sized(
                                        [90.0, 24.0],
                                        egui::DragValue::new(&mut state.speed_limit_kbps)
                                            .range(0..=1_000_000),
                                    )
                                    .changed()
                                {
                                    state.speed_limit_manual = true;
                                }
                                ui.label(
                                    RichText::new(s.add_dialog.speed_limit_hint)
                                        .small()
                                        .color(p.muted),
                                );
                            });
                            ui.end_row();

                            ui.label(s.add_dialog.duplicate_strategy);
                            let dup_lbl = match state.duplicate_strategy {
                                OnDuplicateStrategy::AddNumber => s.add_dialog.dup_add_number,
                                OnDuplicateStrategy::Override => s.add_dialog.dup_override,
                                OnDuplicateStrategy::Abort => s.add_dialog.dup_abort,
                            };
                            egui::ComboBox::from_id_salt("add_dup_combo")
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
                            ui.end_row();

                            ui.label(s.add_dialog.download_page);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.download_page)
                                    .desired_width(adv_input_w)
                                    .hint_text(s.add_dialog.download_page_placeholder),
                            );
                            ui.end_row();

                            ui.label(s.add_dialog.checksum);
                            ui.add(
                                egui::TextEdit::singleline(&mut state.file_checksum)
                                    .code_editor()
                                    .desired_width(adv_input_w)
                                    .hint_text(s.add_dialog.checksum_placeholder),
                            );
                            ui.end_row();

                            ui.label(s.add_dialog.headers);
                            egui::ScrollArea::vertical()
                                .id_salt("add_dl_headers_scroll")
                                .max_height(112.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(&mut state.headers_text)
                                            .desired_width(adv_input_w)
                                            .desired_rows(4)
                                            .hint_text(s.add_dialog.headers_placeholder),
                                    );
                                });
                            ui.end_row();
                        });
                    ui.checkbox(&mut state.is_hls, s.add_dialog.is_hls);
                });
            }

            if state.filename.trim().is_empty() && !(state.submitted_once && has_validation_errors)
            {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(s.add_dialog.hint_auto_filename)
                        .small()
                        .color(p.muted),
                );
            }
        });

    SingleViewEvents {
        probe_clicked,
        switched_to_multi_urls,
    }
}
