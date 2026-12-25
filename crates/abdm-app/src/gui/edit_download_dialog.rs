use std::collections::HashMap;
use std::sync::Arc;

use abdm_core::{
    validate_http_url, DownloadCredentials, DownloadId, DownloadItem, DownloadStatus,
    HlsDownloadCredentials, HttpDownloadCredentials,
};
use abdm_engine::{is_hls_content_type, RequestCredentials};
use egui::RichText;
use tokio::sync::mpsc;

use super::add_download_dialog::{centered_dialog_position, ProbeResult};
use super::widgets::{
    dialog_footer_divider, dialog_footer_frame, form_error_label, inline_banner, primary_button,
    secondary_button, secondary_button_enabled,
};
use super::{AbdmApp, ToastKind};
use crate::backend::AddDownloadPrefill;
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::view_model::format_bytes;

const EDIT_DIALOG_DEFAULT_SIZE: egui::Vec2 = egui::Vec2::new(620.0, 500.0);
const EDIT_DIALOG_MIN_SIZE: egui::Vec2 = egui::Vec2::new(480.0, 380.0);

#[derive(Default)]
pub(super) struct EditDialogWindowMeta {
    title: Option<String>,
    position: Option<egui::Pos2>,
}

impl EditDialogWindowMeta {
    fn position_for(&mut self, ctx: &egui::Context, size: egui::Vec2) -> egui::Pos2 {
        if let Some(pos) = self.position {
            return pos;
        }
        let pos = centered_dialog_position(ctx, size);
        self.position = Some(pos);
        pos
    }

    fn sync_title(&mut self, ctx: &egui::Context, viewport: egui::ViewportId, title: &str) {
        match self.title.as_deref() {
            Some(prev) if prev == title => {}
            Some(_) => {
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Title(title.to_owned()));
                self.title = Some(title.to_owned());
            }
            None => self.title = Some(title.to_owned()),
        }
    }

    fn reset(&mut self) {
        self.title = None;
        self.position = None;
    }
}

fn edit_dialog_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("abdm_edit_download_window")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditAction {
    Save,
    SaveAndResume,
}

fn non_empty_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_hls_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains(".m3u8")
}

pub(super) fn prefill_is_hls(prefill: &AddDownloadPrefill) -> bool {
    prefill.is_hls || is_hls_url(&prefill.url)
}

fn format_headers_text(headers: &HashMap<String, String>) -> String {
    let mut pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    pairs.sort_by(|a, b| {
        a.0.to_ascii_lowercase()
            .cmp(&b.0.to_ascii_lowercase())
            .then_with(|| a.0.cmp(b.0))
    });
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_headers_text(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = parse_header_arg(trimmed) {
            map.insert(k, v);
        }
    }
    map
}

pub(super) struct EditDialogState {
    pub id: DownloadId,
    pub name: String,
    pub is_hls: bool,
    pub url: String,
    pub download_page: String,
    pub user_agent: String,
    pub username: String,
    pub password: String,
    pub show_password: bool,
    pub headers_text: String,
    pub capture_from_browser: bool,
    pub capture_notice: Option<String>,
    pub captured_protocol_mismatch: bool,
    pub submitted_once: bool,
    pub probing: bool,
    pub probe_result: Option<(bool, String)>,
    pub probe_rx: Option<mpsc::UnboundedReceiver<ProbeResult>>,
    pub probed_is_hls: Option<bool>,
    last_url: String,
}

impl EditDialogState {
    pub fn from_item(item: &DownloadItem) -> Self {
        let headers_text = item.headers().map(format_headers_text).unwrap_or_default();
        let url = item.link().to_string();
        Self {
            id: item.id(),
            name: item.name().to_string(),
            is_hls: matches!(item, DownloadItem::Hls(_)),
            last_url: url.clone(),
            url,
            download_page: item.download_page().unwrap_or_default().to_string(),
            user_agent: item.user_agent().unwrap_or_default().to_string(),
            username: item.username().unwrap_or_default().to_string(),
            password: item.password().unwrap_or_default().to_string(),
            show_password: false,
            headers_text,
            capture_from_browser: false,
            capture_notice: None,
            captured_protocol_mismatch: false,
            submitted_once: false,
            probing: false,
            probe_result: None,
            probe_rx: None,
            probed_is_hls: None,
        }
    }

    pub fn needs_fast_repaint(&self) -> bool {
        self.probing
    }

    pub fn on_url_changed(&mut self) {
        if self.url != self.last_url {
            self.last_url = self.url.clone();
            self.probe_result = None;
            self.probed_is_hls = None;
            self.captured_protocol_mismatch = false;
        }
    }

    pub fn validate(&self, s: &Strings) -> Vec<&'static str> {
        let mut errs = Vec::new();
        let url = self.url.trim();
        if url.is_empty() {
            errs.push(s.edit_dialog.err_url_empty);
        } else if validate_http_url(url).is_err() {
            errs.push(s.edit_dialog.err_url_invalid);
        } else if !self.is_hls
            && (is_hls_url(url)
                || self.probed_is_hls == Some(true)
                || self.captured_protocol_mismatch)
        {
            errs.push(s.edit_dialog.err_protocol_mismatch_http);
        } else if self.is_hls
            && (self.probed_is_hls == Some(false) || self.captured_protocol_mismatch)
        {
            errs.push(s.edit_dialog.err_protocol_mismatch_hls);
        }

        for line in self.headers_text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && parse_header_arg(trimmed).is_none() {
                errs.push(s.edit_dialog.err_header_invalid);
                break;
            }
        }
        errs
    }

    pub fn parsed_headers(&self) -> HashMap<String, String> {
        parse_headers_text(&self.headers_text)
    }

    pub fn to_credentials(&self) -> DownloadCredentials {
        let headers = self.parsed_headers();
        let user_agent = non_empty_trimmed(&self.user_agent).or_else(|| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                .map(|(_, v)| v.clone())
        });
        let headers_opt = (!headers.is_empty()).then_some(headers);
        let username = non_empty_trimmed(&self.username);
        let password = non_empty_trimmed(&self.password);
        let download_page = non_empty_trimmed(&self.download_page);
        let link = self.url.trim().to_string();

        if self.is_hls {
            DownloadCredentials::Hls(HlsDownloadCredentials {
                link,
                headers: headers_opt,
                username,
                password,
                download_page,
                user_agent,
            })
        } else {
            DownloadCredentials::Http(HttpDownloadCredentials {
                link,
                headers: headers_opt,
                username,
                password,
                download_page,
                user_agent,
            })
        }
    }

    /// Applies the first protocol-matching prefill from a browser capture event.
    /// Returns `Err` with a localized protocol mismatch message if none match.
    pub fn apply_browser_prefills(
        &mut self,
        prefills: &[AddDownloadPrefill],
        s: &Strings,
    ) -> Result<(), &'static str> {
        let Some(first) = prefills.first() else {
            return Ok(());
        };
        if let Some(matching) = prefills.iter().find(|p| prefill_is_hls(p) == self.is_hls) {
            self.apply_browser_prefill(matching, s)
        } else {
            self.apply_browser_prefill(first, s)
        }
    }

    pub fn apply_browser_prefill(
        &mut self,
        prefill: &AddDownloadPrefill,
        s: &Strings,
    ) -> Result<(), &'static str> {
        if prefill_is_hls(prefill) != self.is_hls {
            self.captured_protocol_mismatch = true;
            self.capture_notice = None;
            return Err(if self.is_hls {
                s.edit_dialog.err_protocol_mismatch_hls
            } else {
                s.edit_dialog.err_protocol_mismatch_http
            });
        }

        self.url = prefill.url.clone();
        self.last_url = prefill.url.clone();
        if let Some(page) = prefill.download_page.as_deref().and_then(non_empty_trimmed) {
            self.download_page = page;
        }

        let mut remaining_headers = HashMap::new();
        let mut captured_ua: Option<String> = None;
        for (k, v) in &prefill.headers {
            if k.eq_ignore_ascii_case("user-agent") {
                captured_ua = Some(v.clone());
            } else {
                remaining_headers.insert(k.clone(), v.clone());
            }
        }
        if let Some(ua) = captured_ua {
            self.user_agent = ua;
        }
        self.headers_text = format_headers_text(&remaining_headers);

        self.captured_protocol_mismatch = false;
        self.probed_is_hls = None;
        self.probe_result = None;
        self.capture_from_browser = false;
        self.capture_notice = Some(
            s.fmt_edit_captured_note(
                prefill.headers.len(),
                prefill
                    .download_page
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty()),
            ),
        );
        Ok(())
    }

    fn poll_probe(&mut self, s: &Strings) {
        let Some(rx) = &mut self.probe_rx else {
            return;
        };
        if let Ok(res) = rx.try_recv() {
            self.probing = false;
            self.probe_rx = None;
            match res {
                ProbeResult::Ok(info) => {
                    if let Some(mime) = info.mime_type.as_deref() {
                        if is_hls_content_type(mime) {
                            self.probed_is_hls = Some(true);
                        }
                    }
                    let size_str = info
                        .total_length
                        .or(info.content_length)
                        .filter(|&n| n > 0)
                        .map(|n| format_bytes(n as u64))
                        .unwrap_or_else(|| s.common.unknown.to_string());
                    self.probe_result =
                        Some((true, s.fmt_probe_result(&size_str, info.resume_support)));
                }
                ProbeResult::Err(err) => {
                    self.probe_result = Some((false, s.fmt_probe_failed(&err)));
                }
            }
        }
    }
}

fn edit_dialog_panel_frame(p: crate::theme::ThemePalette, margin: egui::Margin) -> egui::Frame {
    egui::Frame::NONE.fill(p.background).inner_margin(margin)
}

impl AbdmApp {
    pub(super) fn open_edit_download_dialog(&mut self, id: DownloadId) {
        let s = self.strings;
        match self.rt.block_on(self.manager.get_download(id)) {
            Ok(Some(item)) => {
                if item.status() == DownloadStatus::Completed {
                    self.set_toast(ToastKind::Info, s.edit_dialog.err_completed_not_editable);
                    return;
                }
                self.edit_dialog = Some(EditDialogState::from_item(&item));
                self.request_edit_dialog_focus();
            }
            Ok(None) => {
                self.set_toast(ToastKind::Error, s.fmt_edit_load_failed(&format!("#{id}")));
            }
            Err(e) => {
                tracing::warn!(download_id = id, "Failed to load download for editing: {e}");
                self.set_toast(ToastKind::Error, s.fmt_edit_load_failed(&e.to_string()));
            }
        }
    }

    pub(super) fn request_edit_dialog_focus(&mut self) {
        self.focus_edit_dialog_frames = 2;
    }

    pub(super) fn render_edit_download_dialog(&mut self, ctx: &egui::Context) {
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

    fn start_edit_probe(&self, ctx: &egui::Context, state: &mut EditDialogState) {
        let headers = state.parsed_headers();
        let creds = RequestCredentials {
            link: state.url.trim().to_string(),
            headers: (!headers.is_empty()).then_some(headers),
            username: non_empty_trimmed(&state.username),
            password: non_empty_trimmed(&state.password),
            download_page: non_empty_trimmed(&state.download_page),
            user_agent: non_empty_trimmed(&state.user_agent),
            if_range: None,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let mgr = Arc::clone(&self.manager);
        let repaint_ctx = ctx.clone();
        state.probing = true;
        state.probe_result = None;
        state.probed_is_hls = None;
        state.probe_rx = Some(rx);
        self.rt.spawn(async move {
            let out = match mgr.probe_url(&creds).await {
                Ok(info) => ProbeResult::Ok(Box::new(info)),
                Err(e) => ProbeResult::Err(e.to_string()),
            };
            let _ = tx.send(out);
            repaint_ctx.request_repaint();
        });
    }

    fn submit_edit_download(
        &mut self,
        ctx: &egui::Context,
        state: &EditDialogState,
        resume_after: bool,
    ) {
        let s = self.strings;
        let creds = state.to_credentials();
        let id = state.id;

        match self.rt.block_on(self.manager.update_credentials(id, creds)) {
            Ok(updated) => {
                let already_active = self
                    .manager
                    .get_job_status(id)
                    .is_some_and(|st| st.is_active());
                if resume_after && !already_active {
                    self.spawn_resume(id);
                }
                self.rows_cache.mark_dirty();
                self.refresh_snapshot_now();
                ctx.request_repaint();
                if resume_after {
                    self.set_toast(
                        ToastKind::Success,
                        s.fmt_edit_saved_and_resumed(updated.name()),
                    );
                } else {
                    self.set_toast(ToastKind::Success, s.fmt_edit_saved(updated.name()));
                }
            }
            Err(e) => {
                tracing::warn!(
                    download_id = id,
                    "Failed to update download credentials: {e}"
                );
                self.set_toast(ToastKind::Error, s.fmt_edit_save_failed(&e.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get, Locale};
    use abdm_core::{HlsDownloadItem, HttpDownloadItem};

    fn sample_http_item() -> DownloadItem {
        let mut headers = HashMap::new();
        headers.insert("Cookie".into(), "session=abc".into());
        headers.insert("Accept".into(), "*/*".into());
        let creds = HttpDownloadCredentials {
            link: "https://example.com/archive.zip".into(),
            headers: Some(headers),
            username: Some("alice".into()),
            password: Some("secret".into()),
            download_page: Some("https://example.com/download".into()),
            user_agent: Some("CustomUA/1.0".into()),
        };
        DownloadItem::Http(HttpDownloadItem::from_credentials(
            creds,
            42,
            r"C:\Downloads",
            "archive.zip",
        ))
    }

    fn sample_hls_item() -> DownloadItem {
        let creds = HlsDownloadCredentials {
            link: "https://cdn.example.com/stream/master.m3u8".into(),
            headers: None,
            username: None,
            password: None,
            download_page: Some("https://example.com/watch".into()),
            user_agent: None,
        };
        DownloadItem::Hls(HlsDownloadItem::from_credentials(
            creds,
            7,
            r"C:\Downloads",
            "stream.ts",
        ))
    }

    #[test]
    fn from_item_populates_http_and_hls_credentials() {
        let http = EditDialogState::from_item(&sample_http_item());
        assert_eq!(http.id, 42);
        assert_eq!(http.name, "archive.zip");
        assert!(!http.is_hls);
        assert_eq!(http.url, "https://example.com/archive.zip");
        assert_eq!(http.download_page, "https://example.com/download");
        assert_eq!(http.user_agent, "CustomUA/1.0");
        assert_eq!(http.username, "alice");
        assert_eq!(http.password, "secret");
        assert_eq!(http.headers_text, "Accept: */*\nCookie: session=abc");
        assert!(!http.capture_from_browser);

        let hls = EditDialogState::from_item(&sample_hls_item());
        assert_eq!(hls.id, 7);
        assert!(hls.is_hls);
        assert_eq!(hls.url, "https://cdn.example.com/stream/master.m3u8");
        assert_eq!(hls.download_page, "https://example.com/watch");
        assert!(hls.headers_text.is_empty());
    }

    #[test]
    fn validate_rejects_empty_invalid_url_malformed_headers_and_protocol_mismatch() {
        let s = get(Locale::En);
        let mut state = EditDialogState::from_item(&sample_http_item());
        assert!(state.validate(s).is_empty());

        state.url = "   ".into();
        assert_eq!(state.validate(s), vec![s.edit_dialog.err_url_empty]);

        state.url = "ftp://example.com/file.zip".into();
        assert_eq!(state.validate(s), vec![s.edit_dialog.err_url_invalid]);

        // HTTP item cannot be switched to an HLS (.m3u8) URL.
        state.url = "https://cdn.example.com/live/playlist.m3u8".into();
        assert_eq!(
            state.validate(s),
            vec![s.edit_dialog.err_protocol_mismatch_http]
        );

        state.url = "https://example.com/fresh.zip".into();
        state.headers_text = "Authorization: Bearer tok\nbad header line".into();
        assert_eq!(state.validate(s), vec![s.edit_dialog.err_header_invalid]);

        state.headers_text = "Authorization: Bearer tok\n\nCookie: sid=123".into();
        assert!(state.validate(s).is_empty());
    }

    #[test]
    fn browser_capture_populates_matching_prefill_and_disables_capture() {
        let s = get(Locale::En);
        let mut state = EditDialogState::from_item(&sample_http_item());
        state.capture_from_browser = true;

        let mut prefill = AddDownloadPrefill::from_url("https://cdn.example.com/fresh.zip?sig=99");
        prefill.download_page = Some("https://example.com/fresh-page".into());
        prefill
            .headers
            .insert("Cookie".into(), "session=refreshed".into());
        prefill
            .headers
            .insert("User-Agent".into(), "BrowserUA/2.0".into());

        assert!(state.apply_browser_prefill(&prefill, s).is_ok());
        assert!(!state.capture_from_browser, "capture must auto-disable");
        assert!(!state.captured_protocol_mismatch);
        assert_eq!(state.url, "https://cdn.example.com/fresh.zip?sig=99");
        assert_eq!(state.download_page, "https://example.com/fresh-page");
        assert_eq!(state.user_agent, "BrowserUA/2.0");
        assert_eq!(state.headers_text, "Cookie: session=refreshed");
        assert!(state.capture_notice.is_some());
        assert!(state.validate(s).is_empty());
    }

    #[test]
    fn browser_capture_rejects_protocol_mismatch_without_overwriting_fields() {
        let s = get(Locale::En);
        let mut hls_state = EditDialogState::from_item(&sample_hls_item());
        hls_state.capture_from_browser = true;
        let orig_url = hls_state.url.clone();

        let http_prefill = AddDownloadPrefill::from_url("https://example.com/not-hls.zip");
        let err = hls_state
            .apply_browser_prefills(&[http_prefill], s)
            .unwrap_err();
        assert_eq!(err, s.edit_dialog.err_protocol_mismatch_hls);
        assert_eq!(hls_state.url, orig_url, "original URL must stay intact");
        assert!(hls_state.captured_protocol_mismatch);
        assert_eq!(
            hls_state.validate(s),
            vec![s.edit_dialog.err_protocol_mismatch_hls]
        );

        // Editing URL clears the captured mismatch flag.
        hls_state.url = "https://cdn.example.com/stream/new.m3u8".into();
        hls_state.on_url_changed();
        assert!(!hls_state.captured_protocol_mismatch);
        assert!(hls_state.validate(s).is_empty());
    }

    #[test]
    fn browser_capture_picks_first_matching_protocol_in_batch() {
        let s = get(Locale::En);
        let mut hls_state = EditDialogState::from_item(&sample_hls_item());
        hls_state.capture_from_browser = true;

        let prefills = vec![
            AddDownloadPrefill::from_url("https://example.com/poster.jpg"),
            AddDownloadPrefill::from_url("https://cdn.example.com/refreshed/index.m3u8"),
        ];
        assert!(hls_state.apply_browser_prefills(&prefills, s).is_ok());
        assert_eq!(
            hls_state.url,
            "https://cdn.example.com/refreshed/index.m3u8"
        );
        assert!(!hls_state.capture_from_browser);
    }

    #[test]
    fn to_credentials_preserves_protocol_and_fields() {
        let mut state = EditDialogState::from_item(&sample_http_item());
        state.url = "  https://example.com/v2.zip  ".into();
        state.user_agent = "  MyAgent/3.0  ".into();
        state.username = "bob".into();
        state.password = "pw".into();
        state.download_page = "https://example.com/ref".into();
        state.headers_text = "Authorization: Bearer xyz\n".into();

        match state.to_credentials() {
            DownloadCredentials::Http(c) => {
                assert_eq!(c.link, "https://example.com/v2.zip");
                assert_eq!(c.user_agent.as_deref(), Some("MyAgent/3.0"));
                assert_eq!(c.username.as_deref(), Some("bob"));
                assert_eq!(c.password.as_deref(), Some("pw"));
                assert_eq!(c.download_page.as_deref(), Some("https://example.com/ref"));
                assert_eq!(
                    c.headers
                        .as_ref()
                        .and_then(|h| h.get("Authorization"))
                        .map(String::as_str),
                    Some("Bearer xyz")
                );
            }
            DownloadCredentials::Hls(_) => panic!("expected HTTP credentials"),
        }

        let hls_state = EditDialogState::from_item(&sample_hls_item());
        assert!(matches!(
            hls_state.to_credentials(),
            DownloadCredentials::Hls(_)
        ));
    }
}
