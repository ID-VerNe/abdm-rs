use egui::RichText;

use super::state::{format_rule_summary, PerHostRulesDialogState};
use crate::gui::widgets::{
    card_frame, danger_outline_button_enabled, form_error_label, inline_banner, primary_button,
    secondary_button, show_modal_window, ModalFocusHost, ModalWindowConfig,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(in crate::gui) const PER_HOST_RULES_MODAL_ID: &str = "abdm_per_host_rules_modal";

pub(super) enum PerHostDialogOutcome {
    KeepOpen,
    Cancel,
    Save,
}

pub(super) fn render_per_host_rules_modal(
    ctx: &egui::Context,
    focus_host: &mut ModalFocusHost,
    state: &mut PerHostRulesDialogState,
    s: &Strings,
    p: ThemePalette,
) -> PerHostDialogOutcome {
    let mut keep_open = true;
    let mut cancel_clicked = false;
    let mut save_clicked = false;

    show_modal_window(
        ctx,
        focus_host,
        ModalWindowConfig {
            id: egui::Id::new(PER_HOST_RULES_MODAL_ID),
            title: s.per_host_rules.title,
            default_width: 740.0,
            default_height: Some(480.0),
            resizable: false,
            order: egui::Order::Middle,
            render_scrim: true,
            interactive: true,
        },
        &mut keep_open,
        p,
        |ui, focus| {
            egui::TopBottomPanel::bottom("per_host_rules_footer")
                .frame(egui::Frame::NONE)
                .show_inside(ui, |ui| {
                    if let Some(err) = &state.feedback_error {
                        ui.add_space(6.0);
                        inline_banner(ui, err, p.error, p.error_bg, p.error.linear_multiply(0.45));
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(s.per_host_rules.blank_inherit_hint)
                                .small()
                                .color(p.muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(ui, s.per_host_rules.save, true, p).clicked() {
                                save_clicked = true;
                            }
                            if secondary_button(ui, s.per_host_rules.cancel, p).clicked() {
                                cancel_clicked = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                });

            egui::SidePanel::left("per_host_rules_list_panel")
                .resizable(false)
                .exact_width(240.0)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 4,
                    bottom: 4,
                }))
                .show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(s.per_host_rules.rules_heading)
                                .strong()
                                .color(p.on_surface),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let new_resp = secondary_button(ui, s.per_host_rules.new_rule, p);
                            focus.set_initial_focus_response(&new_resp);
                            if new_resp.clicked() {
                                state.start_new_rule();
                            }
                        });
                    });
                    ui.add_space(6.0);

                    let mut clicked_idx: Option<usize> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("per_host_rules_list_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if state.rules.is_empty() {
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(s.per_host_rules.empty_list)
                                        .small()
                                        .color(p.muted),
                                );
                            } else {
                                for (idx, rule) in state.rules.iter().enumerate() {
                                    let selected = state.selected_index == Some(idx);
                                    let fill = if selected { p.selected_bg } else { p.surface };
                                    let stroke_color = if selected { p.primary } else { p.divider };
                                    let summary = format_rule_summary(rule, s);
                                    let resp = egui::Frame::NONE
                                        .fill(fill)
                                        .stroke(egui::Stroke::new(1.0_f32, stroke_color))
                                        .corner_radius(egui::CornerRadius::same(
                                            crate::theme::CONTROL_CORNER_RADIUS,
                                        ))
                                        .inner_margin(egui::Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.vertical(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&rule.host)
                                                            .strong()
                                                            .color(p.on_surface),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(summary)
                                                            .small()
                                                            .color(p.muted),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                        })
                                        .response
                                        .interact(egui::Sense::click());
                                    if resp.clicked() {
                                        clicked_idx = Some(idx);
                                    }
                                    ui.add_space(4.0);
                                }
                            }
                        });
                    if let Some(idx) = clicked_idx {
                        state.select_rule(idx);
                    }
                });

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    left: 6,
                    right: 0,
                    top: 4,
                    bottom: 4,
                }))
                .show_inside(ui, |ui| {
                    let heading = if state.selected_index.is_some() {
                        s.per_host_rules.editor_edit
                    } else {
                        s.per_host_rules.editor_new
                    };
                    ui.label(RichText::new(heading).strong().color(p.on_surface));
                    ui.add_space(6.0);

                    card_frame(p).show(ui, |ui| {
                        let content_w = ui.available_width();
                        let input_w = (content_w - 130.0).max(160.0);
                        let pass_w = (input_w - 68.0).max(110.0);

                        egui::Grid::new("per_host_rule_editor_grid")
                            .num_columns(2)
                            .spacing([10.0, 10.0])
                            .show(ui, |ui| {
                                ui.label(s.per_host_rules.host);
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.editor.host)
                                            .desired_width(input_w)
                                            .hint_text(s.per_host_rules.host_placeholder),
                                    );
                                    ui.label(
                                        RichText::new(s.per_host_rules.host_hint)
                                            .small()
                                            .color(p.muted),
                                    );
                                });
                                ui.end_row();

                                ui.label(s.per_host_rules.username);
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.editor.username)
                                        .desired_width(input_w)
                                        .hint_text(s.per_host_rules.username_placeholder),
                                );
                                ui.end_row();

                                ui.label(s.per_host_rules.password);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.editor.password)
                                            .password(!state.editor.show_password)
                                            .desired_width(pass_w)
                                            .hint_text(s.per_host_rules.password_placeholder),
                                    );
                                    let vis_label = if state.editor.show_password {
                                        s.per_host_rules.hide_password
                                    } else {
                                        s.per_host_rules.show_password
                                    };
                                    if secondary_button(ui, vis_label, p).clicked() {
                                        state.editor.show_password = !state.editor.show_password;
                                    }
                                });
                                ui.end_row();

                                ui.label(s.per_host_rules.user_agent);
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.editor.user_agent)
                                        .desired_width(input_w)
                                        .hint_text(s.per_host_rules.user_agent_placeholder),
                                );
                                ui.end_row();

                                ui.label(s.per_host_rules.threads);
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.editor.thread_count_text)
                                        .desired_width(120.0)
                                        .hint_text(s.per_host_rules.threads_placeholder),
                                );
                                ui.end_row();

                                ui.label(s.per_host_rules.speed_limit_kbps);
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut state.editor.speed_limit_kbps_text,
                                    )
                                    .desired_width(120.0)
                                    .hint_text(s.per_host_rules.speed_limit_placeholder),
                                );
                                ui.end_row();
                            });

                        if state.submitted_once {
                            let errs = state.validate_editor(s);
                            if !errs.is_empty() {
                                ui.add_space(6.0);
                                for err in errs {
                                    form_error_label(ui, err, p);
                                }
                            }
                        }

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let action_label = if state.selected_index.is_some() {
                                s.per_host_rules.apply_rule
                            } else {
                                s.per_host_rules.add_rule
                            };
                            if secondary_button(ui, action_label, p).clicked() {
                                let _ = state.apply_editor_to_list(s);
                            }
                            if danger_outline_button_enabled(
                                ui,
                                s.per_host_rules.delete_rule,
                                state.selected_index.is_some(),
                                p,
                            )
                            .clicked()
                            {
                                state.delete_selected_rule();
                            }
                        });
                    });
                });
        },
    );

    if !keep_open || cancel_clicked {
        PerHostDialogOutcome::Cancel
    } else if save_clicked {
        PerHostDialogOutcome::Save
    } else {
        PerHostDialogOutcome::KeepOpen
    }
}
