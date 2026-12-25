use abdm_core::validate_http_url;
use egui::RichText;

use super::super::widgets::{
    dialog_footer_divider, dialog_footer_frame, form_error_label, optical_button_text,
    primary_button, secondary_button,
};
use super::super::AbdmApp;
use super::batch::{extract_urls_from_text, preview_wildcard};
use super::multi_view::render_multi_view;
use super::single_view::render_single_view;
use super::wildcard_view::render_wildcard_view;
use super::{
    add_dialog_viewport_id, AddAction, AddDialogMode, ADD_DIALOG_MIN_SIZE, ADD_DIALOG_MULTI_SIZE,
    ADD_DIALOG_SINGLE_SIZE,
};
use crate::backend::AddDownloadPrefill;

fn add_dialog_panel_frame(p: crate::theme::ThemePalette, margin: egui::Margin) -> egui::Frame {
    egui::Frame::NONE.fill(p.background).inner_margin(margin)
}

impl AbdmApp {
    pub(in crate::gui) fn render_add_download_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.add_dialog.take() else {
            self.add_dialog_window.reset();
            self.focus_add_dialog_frames = 0;
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let cats_snapshot = self.categories.read().clone();
        let default_folder = self.settings.default_download_folder.clone();

        state.poll_probe(s, &cats_snapshot);
        state.on_url_changed(&cats_snapshot, &default_folder);
        let matched_rule = (state.mode == AddDialogMode::Single)
            .then(|| self.manager.match_per_host_settings(state.url.trim()))
            .flatten();
        state.sync_host_rule(matched_rule);
        if state.mode == AddDialogMode::Single {
            if let Some(due) = state.auto_probe_due {
                if !state.probing && std::time::Instant::now() >= due {
                    state.auto_probe_due = None;
                    self.start_probe(ctx, &mut state);
                }
            }
        }

        let queued = self.manager.queue_manager().get_all();
        let errors = state.validate(s);
        let root_ctx = ctx.clone();
        let viewport_id = add_dialog_viewport_id();
        let title = s.add_dialog.title;
        let desired_size = if state.mode == AddDialogMode::Multi {
            ADD_DIALOG_MULTI_SIZE
        } else {
            ADD_DIALOG_SINGLE_SIZE
        };
        let pos = self.add_dialog_window.position_for(ctx, desired_size);
        self.add_dialog_window.sync_title(ctx, viewport_id, title);
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(desired_size)
            .with_min_inner_size(ADD_DIALOG_MIN_SIZE)
            .with_resizable(true)
            .with_position(pos);

        let mut cancel_clicked = false;
        let mut closed_by_os = false;
        let mut submit_action: Option<AddAction> = None;
        let mut probe_clicked = false;
        let mut import_file_clicked = false;
        let mut paste_clipboard_clicked = false;
        let mut load_wildcard_clicked = false;
        let mut focus_frames = self.focus_add_dialog_frames;
        let mut sent_focus = false;
        let expand_for_multi =
            state.mode == AddDialogMode::Multi && !self.add_dialog_window.expanded_for_multi;
        if expand_for_multi {
            self.add_dialog_window.expanded_for_multi = true;
        }

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ctx, _class| {
            closed_by_os = vp_ctx.input(|i| i.viewport().close_requested());
            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape))
                && !vp_ctx.memory(|m| m.any_popup_open())
            {
                cancel_clicked = true;
            }
            if expand_for_multi {
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(ADD_DIALOG_MULTI_SIZE));
            }
            if focus_frames > 0 {
                focus_frames -= 1;
                sent_focus = true;
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }

            // Top mode tabs + quick Import from File button
            egui::TopBottomPanel::top(egui::Id::new("add_dl_tabs"))
                .frame(
                    egui::Frame::NONE
                        .fill(p.surface)
                        .inner_margin(egui::Margin::symmetric(14, 8)),
                )
                .show(vp_ctx, |ui| {
                    ui.horizontal(|ui| {
                        let single_sel = state.mode == AddDialogMode::Single;
                        if ui
                            .selectable_label(
                                single_sel,
                                optical_button_text(ui, s.add_dialog.tab_single),
                            )
                            .clicked()
                        {
                            state.mode = AddDialogMode::Single;
                            state.submitted_once = false;
                        }
                        let multi_sel = state.mode == AddDialogMode::Multi;
                        let multi_lbl = s.fmt_batch_tab_label(state.batch_items.len());
                        if ui
                            .selectable_label(multi_sel, optical_button_text(ui, multi_lbl))
                            .clicked()
                        {
                            if state.batch_items.is_empty()
                                && validate_http_url(state.url.trim()).is_ok()
                            {
                                let mut prefill = AddDownloadPrefill::from_url(state.url.trim());
                                if !state.filename.trim().is_empty() {
                                    prefill.suggested_name =
                                        Some(state.filename.trim().to_string());
                                }
                                prefill.folder = Some(state.folder.clone());
                                prefill.category_id = state.category_id;
                                prefill.headers = state.parsed_headers();
                                prefill.download_page = (!state.download_page.trim().is_empty())
                                    .then(|| state.download_page.trim().to_string());
                                prefill.is_hls = state.is_hls;
                                state.load_prefills_into_batch(
                                    vec![prefill],
                                    &default_folder,
                                    &cats_snapshot,
                                    true,
                                );
                            } else {
                                state.mode = AddDialogMode::Multi;
                                state.auto_probe_due = None;
                                state.submitted_once = false;
                            }
                        }
                        let wc_sel = state.mode == AddDialogMode::Wildcard;
                        if ui
                            .selectable_label(
                                wc_sel,
                                optical_button_text(ui, s.add_dialog.tab_wildcard),
                            )
                            .clicked()
                        {
                            state.mode = AddDialogMode::Wildcard;
                            state.auto_probe_due = None;
                            state.submitted_once = false;
                        }

                        if state.mode == AddDialogMode::Single {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if secondary_button(ui, s.add_dialog.import_from_file, p)
                                        .clicked()
                                    {
                                        import_file_clicked = true;
                                    }
                                },
                            );
                        }
                    });
                });

            // Footer panel
            egui::TopBottomPanel::bottom(egui::Id::new("add_dl_footer"))
                .frame(dialog_footer_frame(p))
                .show(vp_ctx, |ui| {
                    dialog_footer_divider(ui, p);
                    ui.horizontal(|ui| {
                        if state.mode == AddDialogMode::Multi {
                            ui.label(
                                RichText::new(s.fmt_batch_selected_count(
                                    state.selected_batch_count(),
                                    state.batch_items.len(),
                                ))
                                .small()
                                .color(p.muted),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.mode == AddDialogMode::Wildcard {
                                let can_load = preview_wildcard(&state.wildcard).is_ok();
                                if primary_button(
                                    ui,
                                    s.add_dialog.wildcard_load_to_review,
                                    can_load,
                                    p,
                                )
                                .clicked()
                                {
                                    load_wildcard_clicked = true;
                                }
                                if secondary_button(ui, s.add_dialog.cancel, p).clicked() {
                                    cancel_clicked = true;
                                }
                            } else {
                                if primary_button(ui, s.add_dialog.start_now, true, p).clicked() {
                                    state.submitted_once = true;
                                    if errors.is_empty() {
                                        submit_action = Some(AddAction::StartNow);
                                    }
                                }
                                if secondary_button(ui, s.add_dialog.add_to_queue, p).clicked() {
                                    state.submitted_once = true;
                                    if errors.is_empty() {
                                        submit_action = Some(AddAction::AddToQueue);
                                    }
                                }
                                if secondary_button(ui, s.add_dialog.add_paused, p).clicked() {
                                    state.submitted_once = true;
                                    if errors.is_empty() {
                                        submit_action = Some(AddAction::DownloadLater);
                                    }
                                }
                                if secondary_button(ui, s.add_dialog.cancel, p).clicked() {
                                    cancel_clicked = true;
                                }
                            }
                        });
                    });
                });

            if state.submitted_once && !errors.is_empty() {
                egui::TopBottomPanel::bottom(egui::Id::new("add_dl_errors"))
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
                .frame(add_dialog_panel_frame(
                    p,
                    egui::Margin {
                        left: 14,
                        right: 14,
                        top: 10,
                        bottom: 6,
                    },
                ))
                .show(vp_ctx, |ui| match state.mode {
                    AddDialogMode::Single => {
                        let ev = render_single_view(
                            ui,
                            &mut state,
                            &cats_snapshot,
                            &queued,
                            !errors.is_empty(),
                            s,
                            p,
                        );
                        probe_clicked = ev.probe_clicked;
                        if let Some(urls) = ev.switched_to_multi_urls {
                            let prefills: Vec<AddDownloadPrefill> =
                                urls.into_iter().map(AddDownloadPrefill::from_url).collect();
                            state.load_prefills_into_batch(
                                prefills,
                                &default_folder,
                                &cats_snapshot,
                                true,
                            );
                        }
                    }
                    AddDialogMode::Multi => {
                        let ev = render_multi_view(ui, &mut state, &cats_snapshot, &queued, s, p);
                        paste_clipboard_clicked = ev.paste_clipboard_clicked;
                        import_file_clicked = ev.import_file_clicked;
                    }
                    AddDialogMode::Wildcard => {
                        render_wildcard_view(ui, &mut state.wildcard, s, p);
                    }
                });
        });

        if probe_clicked {
            state.auto_probe_due = None;
            self.start_probe(&root_ctx, &mut state);
        }
        if paste_clipboard_clicked {
            match abdm_win::clipboard::read_text().ok().flatten() {
                Some(text) => {
                    let urls = extract_urls_from_text(&text);
                    if urls.is_empty() {
                        state.batch_notice =
                            Some((true, s.add_dialog.err_clipboard_no_urls.to_string()));
                    } else {
                        let prefills: Vec<AddDownloadPrefill> =
                            urls.into_iter().map(AddDownloadPrefill::from_url).collect();
                        let added = state.load_prefills_into_batch(
                            prefills,
                            &default_folder,
                            &cats_snapshot,
                            false,
                        );
                        state.batch_notice = Some((false, s.fmt_import_summary(added, 0)));
                    }
                }
                None => {
                    state.batch_notice =
                        Some((true, s.add_dialog.err_clipboard_no_urls.to_string()));
                }
            }
        }
        if import_file_clicked {
            let picked = rfd::FileDialog::new()
                .set_title(s.add_dialog.import_dialog_title)
                .add_filter(s.add_dialog.import_filter_text, &["txt", "lst", "urls"])
                .pick_file();
            if let Some(path) = picked {
                match std::fs::read_to_string(&path) {
                    Ok(contents) => {
                        state.import_url_list_text(&contents, &default_folder, &cats_snapshot, s);
                    }
                    Err(e) => {
                        state.batch_notice = Some((true, s.fmt_import_read_failed(&e.to_string())));
                        state.mode = AddDialogMode::Multi;
                    }
                }
            }
        }
        if load_wildcard_clicked {
            state.load_wildcard_into_batch(&default_folder, &cats_snapshot, s);
        }

        let closed = submit_action.is_some() || cancel_clicked || closed_by_os;
        self.focus_add_dialog_frames = if closed { 0 } else { focus_frames };
        if sent_focus {
            ctx.request_repaint();
        }

        if let Some(action) = submit_action {
            match state.mode {
                AddDialogMode::Single => self.submit_add_download(&state, action),
                AddDialogMode::Multi => self.submit_batch_add_downloads(&root_ctx, &state, action),
                AddDialogMode::Wildcard => {}
            }
        } else if !cancel_clicked && !closed_by_os {
            self.add_dialog = Some(state);
        }
    }
}
