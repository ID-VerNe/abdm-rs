use abdm_core::ChecksumAlgorithm;
use egui::RichText;

use super::super::widgets::{
    card_frame, danger_outline_button_enabled, dialog_footer_divider, dialog_footer_frame,
    form_error_label, inline_banner, optical_button_text, primary_button, progress_bar,
    secondary_button, secondary_button_enabled,
};
use super::super::{AbdmApp, ToastKind};
use super::{
    checksum_dialog_viewport_id, ChecksumItemState, ChecksumItemStatus,
    CHECKSUM_DIALOG_DEFAULT_SIZE, CHECKSUM_DIALOG_MIN_SIZE,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;
use crate::view_model::{format_bytes, format_optional_bytes_localized};

fn checksum_panel_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.background)
        .inner_margin(egui::Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 6,
        })
}

fn status_badge_style(
    status: &ChecksumItemStatus,
    s: &Strings,
    p: ThemePalette,
) -> (String, egui::Color32, egui::Color32) {
    match status {
        ChecksumItemStatus::Idle => (s.checksum.status_idle.to_string(), p.muted, p.surface),
        ChecksumItemStatus::Checking { percent, .. } => {
            (s.fmt_checksum_checking_pct(*percent), p.info, p.info_bg)
        }
        ChecksumItemStatus::Matches => (
            s.checksum.status_matches.to_string(),
            p.success,
            p.success_bg,
        ),
        ChecksumItemStatus::DoesNotMatch => (
            s.checksum.status_does_not_match.to_string(),
            p.error,
            p.error_bg,
        ),
        ChecksumItemStatus::Computed => (s.checksum.status_computed.to_string(), p.info, p.info_bg),
        ChecksumItemStatus::MissingFile => (
            s.checksum.status_missing_file.to_string(),
            p.warning,
            p.warning_bg,
        ),
        ChecksumItemStatus::Error(_) => (s.checksum.status_error.to_string(), p.error, p.error_bg),
    }
}

enum CardAction {
    SaveExpected(usize),
    CopyComputed(String),
}

fn render_item_card(
    ui: &mut egui::Ui,
    idx: usize,
    item: &mut ChecksumItemState,
    s: &Strings,
    p: ThemePalette,
    actions: &mut Vec<CardAction>,
) {
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());

        // Header: filename + size on left, status badge on right.
        ui.horizontal(|ui| {
            let (badge_text, badge_fg, badge_bg) = status_badge_style(&item.status, s, p);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::Frame::NONE
                    .fill(badge_bg)
                    .stroke(egui::Stroke::new(1.0_f32, badge_fg.linear_multiply(0.35)))
                    .corner_radius(egui::CornerRadius::same(
                        crate::theme::CONTROL_CORNER_RADIUS,
                    ))
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&badge_text).small().strong().color(badge_fg));
                    });
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&item.name).strong()).truncate())
                        .on_hover_text(&item.name);
                    if item.content_length > 0 {
                        ui.label(
                            RichText::new(format_optional_bytes_localized(
                                Some(item.content_length as u64),
                                s,
                            ))
                            .small()
                            .color(p.muted),
                        );
                    }
                });
            });
        });

        let path_str = item.file_path.to_string_lossy();
        ui.add(
            egui::Label::new(RichText::new(path_str.as_ref()).small().color(p.muted)).truncate(),
        )
        .on_hover_text(path_str.as_ref());

        if let ChecksumItemStatus::Checking {
            percent,
            bytes_read,
            total_bytes,
        } = item.status
        {
            ui.add_space(6.0);
            let frac = (percent as f32 / 100.0).clamp(0.0, 1.0);
            let pct_label = format!("{percent}%");
            progress_bar(ui, frac, p.info, 14.0, Some(&pct_label), p);
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    format_bytes(bytes_read),
                    format_bytes(total_bytes)
                ))
                .small()
                .color(p.muted),
            );
        }

        ui.add_space(6.0);
        let input_w = (ui.available_width() - 160.0).max(160.0);

        // Expected checksum input + Save button.
        ui.horizontal(|ui| {
            ui.add_sized(
                [74.0, 22.0],
                egui::Label::new(
                    RichText::new(s.checksum.expected_label)
                        .small()
                        .color(p.muted),
                ),
            );
            let resp = ui.add(
                egui::TextEdit::singleline(&mut item.expected_input)
                    .code_editor()
                    .desired_width(input_w)
                    .hint_text(s.checksum.expected_placeholder),
            );
            if resp.changed() {
                item.save_error = None;
                item.reevaluate_match();
            }
            if secondary_button_enabled(ui, s.checksum.save, item.can_save_expected(), p)
                .on_hover_text(s.checksum.save_tooltip)
                .clicked()
            {
                actions.push(CardAction::SaveExpected(idx));
            }
        });

        if !item.expected_input.trim().is_empty() && !item.is_expected_valid() {
            form_error_label(ui, s.checksum.err_invalid_expected, p);
        } else if let Some(err) = &item.save_error {
            form_error_label(ui, err, p);
        }

        // Computed hash row + Copy button.
        if let Some(hex) = &item.computed_hex {
            ui.add_space(4.0);
            let algo_label = item
                .computed_algorithm
                .map(|a| format!("{} ({})", s.checksum.computed_label, a.display_name()))
                .unwrap_or_else(|| s.checksum.computed_label.to_string());
            ui.horizontal(|ui| {
                ui.add_sized(
                    [74.0, 22.0],
                    egui::Label::new(
                        RichText::new(s.checksum.computed_label)
                            .small()
                            .color(p.muted),
                    ),
                )
                .on_hover_text(&algo_label);
                let mut readonly_hex = hex.clone();
                ui.add(
                    egui::TextEdit::singleline(&mut readonly_hex)
                        .code_editor()
                        .desired_width(input_w)
                        .interactive(true),
                )
                .on_hover_text(hex);
                if secondary_button(ui, s.checksum.copy, p)
                    .on_hover_text(s.checksum.copy_tooltip)
                    .clicked()
                {
                    actions.push(CardAction::CopyComputed(hex.clone()));
                }
            });

            if matches!(item.status, ChecksumItemStatus::Computed) {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(s.checksum.no_expected_hint)
                        .small()
                        .color(p.muted),
                );
            }
        }

        match &item.status {
            ChecksumItemStatus::MissingFile => {
                ui.add_space(6.0);
                inline_banner(
                    ui,
                    s.checksum.missing_file_detail,
                    p.warning,
                    p.warning_bg,
                    p.warning.linear_multiply(0.45),
                );
            }
            ChecksumItemStatus::Error(msg) => {
                ui.add_space(6.0);
                inline_banner(ui, msg, p.error, p.error_bg, p.error.linear_multiply(0.45));
            }
            _ => {}
        }
    });
}

impl AbdmApp {
    pub(in crate::gui) fn render_checksum_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.checksum_dialog.take() else {
            self.checksum_dialog_window.reset();
            self.focus_checksum_dialog_frames = 0;
            return;
        };

        let p = self.palette;
        let s = self.strings;
        if state.poll_events() {
            ctx.request_repaint();
        }

        let viewport_id = checksum_dialog_viewport_id();
        let title = s.fmt_checksum_window_title(state.items.len());
        let pos = self
            .checksum_dialog_window
            .position_for(ctx, CHECKSUM_DIALOG_DEFAULT_SIZE);
        self.checksum_dialog_window
            .sync_title(ctx, viewport_id, &title);

        let builder = egui::ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size(CHECKSUM_DIALOG_DEFAULT_SIZE)
            .with_min_inner_size(CHECKSUM_DIALOG_MIN_SIZE)
            .with_resizable(true)
            .with_position(pos);

        let mut close_clicked = false;
        let mut closed_by_os = false;
        let mut start_clicked = false;
        let mut cancel_check_clicked = false;
        let mut selected_algo = state.algorithm;
        let mut card_actions: Vec<CardAction> = Vec::new();
        let mut focus_frames = self.focus_checksum_dialog_frames;
        let mut sent_focus = false;

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ctx, _class| {
            closed_by_os = vp_ctx.input(|i| i.viewport().close_requested());
            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape))
                && !vp_ctx.memory(|m| m.any_popup_open())
            {
                close_clicked = true;
            }
            if focus_frames > 0 {
                focus_frames -= 1;
                sent_focus = true;
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }

            egui::TopBottomPanel::bottom(egui::Id::new("checksum_dl_footer"))
                .frame(dialog_footer_frame(p))
                .show(vp_ctx, |ui| {
                    dialog_footer_divider(ui, p);
                    ui.horizontal(|ui| {
                        if state.is_running {
                            if danger_outline_button_enabled(ui, s.checksum.cancel_check, true, p)
                                .clicked()
                            {
                                cancel_check_clicked = true;
                            }
                        } else {
                            let check_lbl = if state.has_any_result() {
                                s.checksum.recheck
                            } else {
                                s.checksum.check_all
                            };
                            if primary_button(ui, check_lbl, true, p).clicked() {
                                start_clicked = true;
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(ui, s.checksum.close, p).clicked() {
                                close_clicked = true;
                            }
                        });
                    });
                });

            egui::CentralPanel::default()
                .frame(checksum_panel_frame(p))
                .show(vp_ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(s.checksum.algorithm).strong());
                        ui.add_enabled_ui(!state.is_running, |ui| {
                            egui::ComboBox::from_id_salt("checksum_algo_combo")
                                .selected_text(optical_button_text(
                                    ui,
                                    selected_algo.display_name(),
                                ))
                                .show_ui(ui, |ui| {
                                    for algo in ChecksumAlgorithm::ALL {
                                        ui.selectable_value(
                                            &mut selected_algo,
                                            algo,
                                            optical_button_text(ui, algo.display_name()),
                                        );
                                    }
                                });
                        });
                    });
                    ui.add_space(8.0);

                    egui::ScrollArea::vertical()
                        .id_salt("checksum_items_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (idx, item) in state.items.iter_mut().enumerate() {
                                render_item_card(ui, idx, item, s, p, &mut card_actions);
                                ui.add_space(8.0);
                            }
                        });
                });
        });

        if selected_algo != state.algorithm {
            state.set_algorithm(selected_algo);
        }

        for action in card_actions {
            match action {
                CardAction::SaveExpected(idx) => {
                    if let Some(item) = state.items.get_mut(idx) {
                        self.save_expected_checksum(ctx, item);
                    }
                }
                CardAction::CopyComputed(hex) => {
                    ctx.copy_text(hex);
                    self.set_toast(ToastKind::Success, s.toast.checksum_copied);
                }
            }
        }

        if cancel_check_clicked {
            state.cancel_running();
            ctx.request_repaint();
        } else if start_clicked {
            self.start_checksum_verification(ctx, &mut state);
            ctx.request_repaint();
        }

        let closed = close_clicked || closed_by_os;
        self.focus_checksum_dialog_frames = if closed { 0 } else { focus_frames };
        if sent_focus {
            ctx.request_repaint();
        }

        if closed {
            state.cancel_running();
            self.checksum_dialog_window.reset();
        } else {
            self.checksum_dialog = Some(state);
        }
    }
}
