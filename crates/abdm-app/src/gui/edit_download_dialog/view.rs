use abdm_core::{extract_url_host, validate_http_url, PerHostSettingsItem};
use egui::RichText;

use super::super::widgets::{
    dialog_footer_divider, dialog_footer_frame, form_error_label, inline_banner, primary_button,
    secondary_button, secondary_button_enabled,
};
use super::super::{AbdmApp, ToastKind};
use super::{edit_dialog_viewport_id, EditAction, EDIT_DIALOG_DEFAULT_SIZE, EDIT_DIALOG_MIN_SIZE};

fn edit_dialog_panel_frame(p: crate::theme::ThemePalette, margin: egui::Margin) -> egui::Frame {
    egui::Frame::NONE.fill(p.background).inner_margin(margin)
}

impl AbdmApp {
    pub(in crate::gui) fn render_edit_download_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.edit_dialog.take() else {
            self.edit_dialog_window.reset();
            self.focus_edit_dialog_frames = 0;
            return;
        };
        let p = self.palette;
        let s = self.strings;
        state.poll_probe(s);
        state.on_url_changed();

        let errors = state.validate(s);
        let show_errors = !errors.is_empty()
            && (state.submitted_once
                || state.captured_protocol_mismatch
                || state.probed_is_hls.is_some_and(|h| h != state.is_hls));
        let root_ctx = ctx.clone();
        let viewport_id = edit_dialog_viewport_id();
        let title = s.fmt_edit_window_title(&state.name);
        let pos = self
            .edit_dialog_window
            .position_for(ctx, EDIT_DIALOG_DEFAULT_SIZE);
        self.edit_dialog_window.sync_title(ctx, viewport_id, &title);
        let builder = egui::ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size(EDIT_DIALOG_DEFAULT_SIZE)
            .with_min_inner_size(EDIT_DIALOG_MIN_SIZE)
            .with_resizable(true)
            .with_position(pos);

        let mut cancel_clicked = false;
        let mut closed_by_os = false;
        let mut submit_action: Option<EditAction> = None;
        let mut open_page_url: Option<String> = None;
        let mut save_as_host_rule: Option<PerHostSettingsItem> = None;
        let mut focus_frames = self.focus_edit_dialog_frames;
        let mut sent_focus = false;

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ctx, _class| {
            closed_by_os = vp_ctx.input(|i| i.viewport().close_requested());
            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape))
                && !vp_ctx.memory(|m| m.any_popup_open())
            {
                cancel_clicked = true;
            }
            if focus_frames > 0 {
                focus_frames -= 1;
                sent_focus = true;
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }

            egui::TopBottomPanel::bottom(egui::Id::new("edit_dl_footer"))
                .frame(dialog_footer_frame(p))
                .show(vp_ctx, |ui| {
                    dialog_footer_divider(ui, p);
                    ui.horizontal(|ui| {
                        let capture_label = if state.capture_from_browser {
                            s.edit_dialog.capture_stop
                        } else {
                            s.edit_dialog.capture_from_browser
                        };
                        let toggle_resp = if state.capture_from_browser {
                            primary_button(ui, capture_label, true, p)
                        } else {
                            secondary_button(ui, capture_label, p)
                        };
                        if toggle_resp.clicked() {
                            state.capture_from_browser = !state.capture_from_browser;
                            if state.capture_from_browser {
                                state.captured_protocol_mismatch = false;
                            }
                        }

                        let has_host = extract_url_host(state.url.trim()).is_some();
                        if secondary_button_enabled(
                            ui,
                            s.edit_dialog.save_as_host_rule,
                            has_host,
                            p,
                        )
                        .clicked()
                        {
                            save_as_host_rule = state.to_per_host_rule();
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(ui, s.edit_dialog.save_and_resume, true, p).clicked()
                            {
                                state.submitted_once = true;
                                if errors.is_empty() {
                                    submit_action = Some(EditAction::SaveAndResume);
                                }
                            }
                            if secondary_button(ui, s.edit_dialog.save, p).clicked() {
                                state.submitted_once = true;
                                if errors.is_empty() {
                                    submit_action = Some(EditAction::Save);
                                }
                            }
                            if secondary_button(ui, s.edit_dialog.cancel, p).clicked() {
                                cancel_clicked = true;
                            }
                        });
                    });
                });

            if show_errors {
                egui::TopBottomPanel::bottom(egui::Id::new("edit_dl_errors"))
                    .frame(
                        egui::Frame::NONE
                            .fill(p.error_bg)
                            .inner_margin(egui::Margin {
                                left: 14,
                                right: 14,
                                top: 8,
                                bottom: 8,
                            }),
                    )
                    .show(vp_ctx, |ui| {
                        for err in &errors {
                            form_error_label(ui, err, p);
                        }
                    });
            }

            egui::CentralPanel::default()
                .frame(edit_dialog_panel_frame(
                    p,
                    egui::Margin {
                        left: 14,
                        right: 14,
                        top: 12,
                        bottom: 4,
                    },
                ))
                .show(vp_ctx, |ui| {
                    let content_w = ui.available_width();
                    let input_w = (content_w - 128.0).max(150.0);
                    let probe_text_w = (input_w - 108.0).max(120.0);
                    let page_text_w = (input_w - 150.0).max(120.0);
                    let pass_text_w = (input_w - 72.0).max(120.0);

                    egui::ScrollArea::vertical()
                        .id_salt("edit_dl_body_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}:", s.edit_dialog.item_label))
                                        .small()
                                        .color(p.muted),
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(&state.name).strong())
                                        .truncate(),
                                )
                                .on_hover_text(&state.name);
                                let proto = if state.is_hls {
                                    s.edit_dialog.protocol_hls
                                } else {
                                    s.edit_dialog.protocol_http
                                };
                                egui::Frame::NONE
                                    .fill(p.info_bg)
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        p.info.linear_multiply(0.35),
                                    ))
                                    .corner_radius(egui::CornerRadius::same(
                                        crate::theme::CONTROL_CORNER_RADIUS,
                                    ))
                                    .inner_margin(egui::Margin::symmetric(6, 1))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(proto).small().strong().color(p.info),
                                        );
                                    });
                            });
                            ui.add_space(8.0);

                            if state.capture_from_browser {
                                inline_banner(
                                    ui,
                                    s.edit_dialog.capture_waiting_hint,
                                    p.warning,
                                    p.warning_bg,
                                    p.warning.linear_multiply(0.45),
                                );
                                ui.add_space(8.0);
                            } else if let Some(note) = &state.capture_notice {
                                inline_banner(
                                    ui,
                                    note,
                                    p.success,
                                    p.success_bg,
                                    p.success.linear_multiply(0.45),
                                );
                                ui.add_space(8.0);
                            }

                            egui::Grid::new("edit_dl_grid")
                                .num_columns(2)
                                .spacing([12.0, 10.0])
                                .show(ui, |ui| {
                                    ui.label(s.edit_dialog.url);
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut state.url)
                                                .desired_width(probe_text_w)
                                                .hint_text(s.edit_dialog.url_placeholder),
                                        );
                                        let btn_text = if state.probing {
                                            s.edit_dialog.probing
                                        } else {
                                            s.edit_dialog.probe
                                        };
                                        let url_ok = validate_http_url(state.url.trim()).is_ok();
                                        if secondary_button_enabled(
                                            ui,
                                            btn_text,
                                            !state.probing && url_ok,
                                            p,
                                        )
                                        .clicked()
                                        {
                                            self.start_edit_probe(&root_ctx, &mut state);
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(s.edit_dialog.download_page);
                                    ui.horizontal(|ui| {
                                        let has_page = !state.download_page.trim().is_empty();
                                        ui.add(
                                            egui::TextEdit::singleline(&mut state.download_page)
                                                .desired_width(if has_page {
                                                    page_text_w
                                                } else {
                                                    input_w
                                                })
                                                .hint_text(s.edit_dialog.download_page_placeholder),
                                        );
                                        if has_page
                                            && secondary_button(
                                                ui,
                                                s.edit_dialog.open_download_page,
                                                p,
                                            )
                                            .clicked()
                                        {
                                            open_page_url =
                                                Some(state.download_page.trim().to_string());
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(s.edit_dialog.user_agent);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.user_agent)
                                            .desired_width(input_w)
                                            .hint_text(s.edit_dialog.user_agent_placeholder),
                                    );
                                    ui.end_row();

                                    ui.label(s.edit_dialog.username);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.username)
                                            .desired_width(input_w)
                                            .hint_text(s.edit_dialog.username_placeholder),
                                    );
                                    ui.end_row();

                                    ui.label(s.edit_dialog.password);
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut state.password)
                                                .password(!state.show_password)
                                                .desired_width(pass_text_w)
                                                .hint_text(s.edit_dialog.password_placeholder),
                                        );
                                        let vis_label = if state.show_password {
                                            s.edit_dialog.hide_password
                                        } else {
                                            s.edit_dialog.show_password
                                        };
                                        if secondary_button(ui, vis_label, p).clicked() {
                                            state.show_password = !state.show_password;
                                        }
                                    });
                                    ui.end_row();

                                    ui.label(s.edit_dialog.threads);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.threads_text)
                                            .desired_width(input_w)
                                            .hint_text(s.edit_dialog.threads_placeholder),
                                    );
                                    ui.end_row();

                                    ui.label(s.edit_dialog.speed_limit_kbps);
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::DragValue::new(&mut state.speed_limit_kbps)
                                                .speed(10)
                                                .range(0..=1_000_000),
                                        );
                                        ui.label(
                                            RichText::new(s.edit_dialog.speed_limit_hint)
                                                .small()
                                                .color(p.muted),
                                        );
                                    });
                                    ui.end_row();

                                    ui.label(s.edit_dialog.headers);
                                    egui::ScrollArea::vertical()
                                        .id_salt("edit_dl_headers_scroll")
                                        .max_height(130.0)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::multiline(&mut state.headers_text)
                                                    .desired_width(input_w)
                                                    .desired_rows(5)
                                                    .hint_text(s.edit_dialog.headers_placeholder),
                                            );
                                        });
                                    ui.end_row();

                                    ui.label(s.edit_dialog.checksum);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.file_checksum)
                                            .code_editor()
                                            .desired_width(input_w)
                                            .hint_text(s.edit_dialog.checksum_placeholder),
                                    );
                                    ui.end_row();
                                });

                            if let Some((ok, msg)) = &state.probe_result {
                                ui.add_space(6.0);
                                let (fg, bg) = if *ok {
                                    (p.info, p.info_bg)
                                } else {
                                    (p.error, p.error_bg)
                                };
                                inline_banner(ui, msg, fg, bg, fg.linear_multiply(0.45));
                            }
                        });
                });
        });

        if let Some(page_url) = open_page_url {
            if let Err(e) = abdm_win::shell::open_url(&page_url) {
                tracing::warn!(url = %page_url, "Failed to open download page: {e}");
                self.set_toast(ToastKind::Error, e.to_string());
            }
        }

        if let Some(rule) = save_as_host_rule {
            self.open_per_host_rules_dialog(Some(rule));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        let closed = submit_action.is_some() || cancel_clicked || closed_by_os;
        self.focus_edit_dialog_frames = if closed { 0 } else { focus_frames };
        if sent_focus {
            ctx.request_repaint();
        }

        if let Some(action) = submit_action {
            let resume_after = matches!(action, EditAction::SaveAndResume);
            self.submit_edit_download(ctx, &state, resume_after);
        } else if !cancel_clicked && !closed_by_os {
            self.edit_dialog = Some(state);
        }
    }
}
