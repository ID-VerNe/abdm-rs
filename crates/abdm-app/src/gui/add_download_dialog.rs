use std::collections::HashMap;
use std::sync::Arc;

use abdm_core::{
    auto_categorize, extract_file_name_from_url, sanitize_windows_filename, validate_http_url,
    Category, DownloadCredentials, DownloadItem, DownloadItemContext, HlsDownloadCredentials,
    HlsDownloadItem, HttpDownloadCredentials, HttpDownloadItem, NewDownloadItemProps,
    OnDuplicateStrategy, DEFAULT_QUEUE_ID,
};
use abdm_engine::{is_hls_content_type, HttpResponseInfo, RequestCredentials};
use egui::{RichText, Vec2};
use tokio::sync::mpsc;

use super::widgets::{
    card_frame, dialog_screen_limit, folder_picker_row_labeled, form_error_label, inline_banner,
    modal_scrim, primary_button, secondary_button, secondary_button_enabled,
};
use super::{AbdmApp, ToastKind};
use crate::backend::AddDownloadPrefill;
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::view_model::format_bytes;

pub(super) enum ProbeResult {
    Ok(Box<HttpResponseInfo>),
    Err(String),
}

pub(super) enum AddAction {
    StartNow,
    AddToQueue,
    DownloadLater,
}

pub(super) struct AddDialogState {
    pub url: String,
    pub filename: String,
    pub folder: String,
    pub category_id: Option<i64>,
    pub queue_id: Option<i64>,
    pub threads: u32,
    pub headers_text: String,
    pub download_page: String,
    pub speed_limit_kbps: u64,
    pub duplicate_strategy: OnDuplicateStrategy,
    pub is_hls: bool,
    pub show_advanced: bool,
    /// Headers attached by the browser extension (kept folded under Advanced).
    pub browser_header_count: usize,
    /// Whether a referer/source page was attached by the browser extension.
    pub browser_has_page: bool,
    pub submitted_once: bool,
    pub probing: bool,
    pub probe_result: Option<(bool, String)>,
    pub probe_rx: Option<mpsc::UnboundedReceiver<ProbeResult>>,
    pub remaining_prefills: Vec<AddDownloadPrefill>,
    last_url: String,
    last_probed_url: String,
    auto_probe_due: Option<std::time::Instant>,
    filename_manual: bool,
    category_manual: bool,
    folder_manual: bool,
}

impl AddDialogState {
    pub fn from_prefill(
        prefill: AddDownloadPrefill,
        default_folder: &str,
        default_threads: u32,
        categories: &[Category],
        remaining_prefills: Vec<AddDownloadPrefill>,
    ) -> Self {
        let filename = prefill
            .suggested_name
            .clone()
            .or_else(|| extract_file_name_from_url(&prefill.url))
            .unwrap_or_default();
        let matched_cat = prefill
            .category_id
            .and_then(|cid| categories.iter().find(|c| c.id == cid))
            .or_else(|| {
                if filename.is_empty() {
                    None
                } else {
                    auto_categorize(categories, &filename, Some(&prefill.url))
                }
            });
        let folder = prefill
            .folder
            .clone()
            .or_else(|| {
                matched_cat
                    .and_then(|c| c.get_download_path())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| default_folder.to_string());
        let browser_header_count = prefill.headers.len();
        let browser_has_page = prefill.download_page.is_some();
        let headers_text = prefill
            .headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n");

        let has_initial_url = validate_http_url(prefill.url.trim()).is_ok();
        let auto_probe_due = has_initial_url.then(std::time::Instant::now);
        let filename_manual = prefill.suggested_name.is_some();
        let folder_manual = prefill.folder.is_some();
        let category_manual = prefill.category_id.is_some();

        Self {
            last_url: prefill.url.clone(),
            last_probed_url: String::new(),
            auto_probe_due,
            filename_manual,
            category_manual,
            folder_manual,
            url: prefill.url,
            filename,
            folder,
            category_id: matched_cat.map(|c| c.id),
            queue_id: prefill.queue_id,
            threads: default_threads.max(1),
            headers_text,
            download_page: prefill.download_page.unwrap_or_default(),
            speed_limit_kbps: 0,
            duplicate_strategy: OnDuplicateStrategy::AddNumber,
            is_hls: prefill.is_hls,
            show_advanced: false,
            browser_header_count,
            browser_has_page,
            submitted_once: false,
            probing: false,
            probe_result: None,
            probe_rx: None,
            remaining_prefills,
        }
    }

    pub fn needs_fast_repaint(&self) -> bool {
        self.probing || self.auto_probe_due.is_some()
    }

    fn apply_auto_metadata(&mut self, file_name: &str, categories: &[Category]) {
        if !self.filename_manual && !file_name.trim().is_empty() {
            self.filename = sanitize_windows_filename(file_name);
        }
        let target_name = if !self.filename.trim().is_empty() {
            self.filename.as_str()
        } else {
            file_name
        };
        if !target_name.trim().is_empty() {
            if let Some(cat) = auto_categorize(categories, target_name, Some(self.url.trim())) {
                if !self.category_manual {
                    self.category_id = Some(cat.id);
                }
                if !self.folder_manual {
                    if let Some(path) = cat.get_download_path() {
                        self.folder = path.to_string();
                    }
                }
            }
        }
    }

    fn on_url_changed(&mut self, categories: &[Category], default_folder: &str) {
        if self.url == self.last_url {
            return;
        }
        self.last_url = self.url.clone();
        self.probe_result = None;
        let trimmed = self.url.trim().to_string();
        if validate_http_url(&trimmed).is_ok() {
            if let Some(extracted) = extract_file_name_from_url(&trimmed) {
                self.apply_auto_metadata(&extracted, categories);
            }
            if trimmed.to_ascii_lowercase().contains(".m3u8") {
                self.is_hls = true;
            }
            if trimmed != self.last_probed_url {
                self.auto_probe_due =
                    Some(std::time::Instant::now() + std::time::Duration::from_millis(300));
            }
        } else {
            self.auto_probe_due = None;
            if !self.category_manual {
                self.category_id = None;
            }
            if !self.folder_manual {
                self.folder = default_folder.to_string();
            }
        }
    }

    pub fn validate(&self, s: &Strings) -> Vec<&'static str> {
        let mut errs = Vec::new();
        let url = self.url.trim();
        if url.is_empty() {
            errs.push(s.add_dialog.err_url_empty);
        } else if validate_http_url(url).is_err() {
            errs.push(s.add_dialog.err_url_invalid);
        }
        if self.folder.trim().is_empty() {
            errs.push(s.add_dialog.err_folder_empty);
        }
        for line in self.headers_text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && parse_header_arg(trimmed).is_none() {
                errs.push(s.add_dialog.err_header_invalid);
                break;
            }
        }
        errs
    }

    pub fn parsed_headers(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for line in self.headers_text.lines() {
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

    fn poll_probe(&mut self, s: &Strings, categories: &[Category]) {
        let Some(rx) = &mut self.probe_rx else {
            return;
        };
        if let Ok(res) = rx.try_recv() {
            self.probing = false;
            self.probe_rx = None;
            match res {
                ProbeResult::Ok(info) => {
                    if let Some(fname) = info.file_name {
                        self.apply_auto_metadata(&fname, categories);
                    }
                    if info.mime_type.as_deref().is_some_and(is_hls_content_type) {
                        self.is_hls = true;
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

/// Extract the first HTTP(S) URL contained in free-form clipboard text.
fn clipboard_url_from_text(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = [lower.find("https://"), lower.find("http://")]
        .into_iter()
        .flatten()
        .min()?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '<' | '>' | ')' | ']' | '}' | '）' | '】' | '」' | '。' | '，' | '；'
                )
        })
        .unwrap_or(rest.len());
    let candidate = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    validate_http_url(candidate).ok()?;
    Some(candidate.to_string())
}

impl AbdmApp {
    pub(super) fn open_add_dialog_with_prefills(&mut self, mut prefills: Vec<AddDownloadPrefill>) {
        if prefills.is_empty() {
            // Opened manually: pull an HTTP(S) URL from the clipboard when present.
            let clipboard_url = abdm_win::clipboard::read_text()
                .ok()
                .flatten()
                .and_then(|text| clipboard_url_from_text(&text))
                .unwrap_or_default();
            prefills.push(AddDownloadPrefill::from_url(clipboard_url));
        }
        let first = prefills.remove(0);
        let cats = self.categories.read().clone();
        self.add_dialog = Some(AddDialogState::from_prefill(
            first,
            &self.settings.default_download_folder,
            self.settings.thread_count,
            &cats,
            prefills,
        ));
    }

    pub(super) fn render_add_download_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.add_dialog.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let cats_snapshot = self.categories.read().clone();
        state.poll_probe(s, &cats_snapshot);
        state.on_url_changed(&cats_snapshot, &self.settings.default_download_folder);
        if let Some(due) = state.auto_probe_due {
            if !state.probing && std::time::Instant::now() >= due {
                state.auto_probe_due = None;
                self.start_probe(ctx, &mut state);
            }
        }

        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut submit_action: Option<AddAction> = None;
        let errors = state.validate(s);

        // Keep the dialog inside the viewport: the form body scrolls while the
        // title bar and the primary actions stay visible.
        let limit = dialog_screen_limit(ctx);
        let max_window_w = limit.x;
        let max_window_h = limit.y;
        let body_max_h = (max_window_h - 116.0).max(160.0);
        let default_w = 600.0_f32.min(max_window_w);
        modal_scrim(ctx, p);

        egui::Window::new(s.add_dialog.title)
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(true)
            .default_width(default_w)
            .max_width(max_window_w)
            .max_height(max_window_h)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let content_w = ui.available_width();
                let input_w = (content_w - 128.0).max(150.0);
                let probe_text_w = (input_w - 108.0).max(120.0);
                let folder_text_w = (input_w - 84.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("add_dl_body_scroll")
                    .max_height(body_max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Grid::new("add_dl_grid")
                            .num_columns(2)
                            .spacing([12.0, 10.0])
                            .show(ui, |ui| {
                                ui.label(s.add_dialog.url);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut state.url)
                                            .desired_width(probe_text_w)
                                            .hint_text(s.add_dialog.url_placeholder),
                                    );
                                    let btn_text = if state.probing {
                                        s.add_dialog.probing
                                    } else {
                                        s.add_dialog.probe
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
                                        state.auto_probe_due = None;
                                        self.start_probe(ctx, &mut state);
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
                                let cats = &cats_snapshot;
                                let selected_cat_label = state
                                    .category_id
                                    .and_then(|cid| cats.iter().find(|c| c.id == cid))
                                    .map(|c| c.name.clone())
                                    .unwrap_or_else(|| s.common.none.to_string());
                                egui::ComboBox::from_id_salt("add_cat_combo")
                                    .selected_text(selected_cat_label)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_value(
                                                &mut state.category_id,
                                                None,
                                                s.common.none,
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
                                                    &c.name,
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
                                let queues = self.manager.queue_manager().get_all();
                                let selected_q_label = state
                                    .queue_id
                                    .and_then(|qid| queues.iter().find(|q| q.id == qid))
                                    .map(|q| q.name.clone())
                                    .unwrap_or_else(|| s.common.none.to_string());
                                egui::ComboBox::from_id_salt("add_q_combo")
                                    .selected_text(selected_q_label)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut state.queue_id,
                                            None,
                                            s.common.none,
                                        );
                                        for q in &queues {
                                            ui.selectable_value(
                                                &mut state.queue_id,
                                                Some(q.id),
                                                &q.name,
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

                        // Extension payloads stay folded: tell the user what was
                        // attached instead of dumping dozens of headers into the form.
                        if state.browser_header_count > 0 || state.browser_has_page {
                            ui.add_space(4.0);
                            let note = s.fmt_ext_prefill_note(
                                state.browser_header_count,
                                state.browser_has_page,
                            );
                            inline_banner(
                                ui,
                                &note,
                                p.info,
                                p.info_bg,
                                p.info.linear_multiply(0.45),
                            );
                        }

                        // Progressive disclosure: Advanced starts collapsed.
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
                                        ui.add_sized(
                                            [90.0, 24.0],
                                            egui::DragValue::new(&mut state.threads).range(1..=32),
                                        );
                                        ui.end_row();

                                        ui.label(s.add_dialog.speed_limit_kbps);
                                        ui.horizontal(|ui| {
                                            ui.add_sized(
                                                [90.0, 24.0],
                                                egui::DragValue::new(&mut state.speed_limit_kbps)
                                                    .range(0..=1_000_000),
                                            );
                                            ui.label(
                                                RichText::new(s.add_dialog.speed_limit_hint)
                                                    .small()
                                                    .color(p.muted),
                                            );
                                        });
                                        ui.end_row();

                                        ui.label(s.add_dialog.duplicate_strategy);
                                        let dup_lbl = match state.duplicate_strategy {
                                            OnDuplicateStrategy::AddNumber => {
                                                s.add_dialog.dup_add_number
                                            }
                                            OnDuplicateStrategy::Override => {
                                                s.add_dialog.dup_override
                                            }
                                            OnDuplicateStrategy::Abort => s.add_dialog.dup_abort,
                                        };
                                        egui::ComboBox::from_id_salt("add_dup_combo")
                                            .selected_text(dup_lbl)
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut state.duplicate_strategy,
                                                    OnDuplicateStrategy::AddNumber,
                                                    s.add_dialog.dup_add_number,
                                                );
                                                ui.selectable_value(
                                                    &mut state.duplicate_strategy,
                                                    OnDuplicateStrategy::Override,
                                                    s.add_dialog.dup_override,
                                                );
                                                ui.selectable_value(
                                                    &mut state.duplicate_strategy,
                                                    OnDuplicateStrategy::Abort,
                                                    s.add_dialog.dup_abort,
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

                                        ui.label(s.add_dialog.headers);
                                        // Cap the height: long browser header lists scroll
                                        // inside this field instead of blowing up the dialog.
                                        egui::ScrollArea::vertical()
                                            .id_salt("add_dl_headers_scroll")
                                            .max_height(112.0)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::TextEdit::multiline(
                                                        &mut state.headers_text,
                                                    )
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

                        // Inline 3-part validation errors
                        if state.submitted_once && !errors.is_empty() {
                            ui.add_space(6.0);
                            for err in &errors {
                                form_error_label(ui, err, p);
                            }
                        } else if state.filename.trim().is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(s.add_dialog.hint_auto_filename)
                                    .small()
                                    .color(p.muted),
                            );
                        }
                    });

                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    if !state.remaining_prefills.is_empty() {
                        ui.label(
                            RichText::new(s.fmt_pending_prefills(state.remaining_prefills.len()))
                                .small()
                                .color(p.muted),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                    });
                });
            });

        if let Some(action) = submit_action {
            self.submit_add_download(&state, action);
            if !state.remaining_prefills.is_empty() {
                self.open_add_dialog_with_prefills(state.remaining_prefills);
            }
        } else if keep_open && !cancel_clicked {
            self.add_dialog = Some(state);
        } else if !state.remaining_prefills.is_empty() {
            self.open_add_dialog_with_prefills(state.remaining_prefills);
        }
    }

    fn start_probe(&self, ctx: &egui::Context, state: &mut AddDialogState) {
        let headers = state.parsed_headers();
        let trimmed_url = state.url.trim().to_string();
        state.last_probed_url = trimmed_url.clone();
        let creds = RequestCredentials {
            link: trimmed_url,
            headers: (!headers.is_empty()).then_some(headers),
            username: None,
            password: None,
            download_page: (!state.download_page.trim().is_empty())
                .then(|| state.download_page.trim().to_string()),
            user_agent: None,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let mgr = Arc::clone(&self.manager);
        let repaint_ctx = ctx.clone();
        state.probing = true;
        state.probe_result = None;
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

    fn submit_add_download(&mut self, state: &AddDialogState, action: AddAction) {
        let s = self.strings;
        let url = state.url.trim().to_string();
        let raw_name = if state.filename.trim().is_empty() {
            extract_file_name_from_url(&url).unwrap_or_else(|| "download.bin".to_string())
        } else {
            state.filename.trim().to_string()
        };
        let file_name = sanitize_windows_filename(&raw_name);
        let folder = state.folder.trim().to_string();
        let _ = std::fs::create_dir_all(&folder);

        let headers = state.parsed_headers();
        let user_agent = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            .map(|(_, v)| v.clone());
        let download_page = {
            let t = state.download_page.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let is_hls = state.is_hls || url.to_ascii_lowercase().contains(".m3u8");
        let creds = if is_hls {
            DownloadCredentials::Hls(HlsDownloadCredentials {
                link: url,
                headers: (!headers.is_empty()).then_some(headers),
                username: None,
                password: None,
                download_page,
                user_agent,
            })
        } else {
            DownloadCredentials::Http(HttpDownloadCredentials {
                link: url,
                headers: (!headers.is_empty()).then_some(headers),
                username: None,
                password: None,
                download_page,
                user_agent,
            })
        };

        let mut item = match creds {
            DownloadCredentials::Http(c) => {
                DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, &folder, &file_name))
            }
            DownloadCredentials::Hls(c) => {
                DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, &folder, &file_name))
            }
        };
        item.set_preferred_connection_count(Some(state.threads.max(1)));
        item.set_speed_limit(state.speed_limit_kbps.saturating_mul(1024));

        let queue_id = match action {
            AddAction::AddToQueue => Some(state.queue_id.unwrap_or(DEFAULT_QUEUE_ID)),
            _ => state.queue_id,
        };

        let res = self.rt.block_on(self.manager.add_download(NewDownloadItemProps {
            download_item: item,
            on_duplicate_strategy: state.duplicate_strategy,
            extra_config: None,
            context: DownloadItemContext {
                added_by: Some("gui".to_string()),
                queue_id,
                ..Default::default()
            },
        }));

        match res {
            Ok(id) => {
                if let Some(cid) = state.category_id {
                    self.item_categories.write().insert(id, cid);
                    {
                        let mut cats = self.categories.write();
                        if let Some(c) = cats.iter_mut().find(|c| c.id == cid) {
                            c.add_item(id);
                        }
                    }
                    self.persist_categories();
                }
                self.selected_id = Some(id);
                if matches!(action, AddAction::StartNow) {
                    self.spawn_start(id);
                    if self.settings.show_download_progress_dialog {
                        self.open_progress_windows.insert(id);
                        self.pending_progress_opens
                            .insert(id, std::time::Instant::now());
                    }
                    self.set_toast(ToastKind::Success, s.fmt_started_item(&file_name));
                } else if matches!(action, AddAction::AddToQueue) {
                    self.set_toast(ToastKind::Success, s.fmt_queued_item(&file_name));
                } else {
                    self.set_toast(ToastKind::Success, s.fmt_added_item(&file_name));
                }
                self.refresh_snapshot_now();
            }
            Err(e) => self.set_toast(ToastKind::Error, s.fmt_add_failed(&e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::default_categories;
    use std::path::Path;

    #[test]
    fn url_change_auto_populates_filename_category_folder_and_schedules_probe() {
        let dl_dir = r"C:\Downloads\ABDM";
        let cats = default_categories(Path::new(dl_dir));
        let mut state = AddDialogState::from_prefill(
            AddDownloadPrefill::from_url(""),
            dl_dir,
            8,
            &cats,
            vec![],
        );
        assert!(state.filename.is_empty());
        assert!(state.category_id.is_none());
        assert!(state.auto_probe_due.is_none());

        state.url = "https://github.com/amir1376/ab-download-manager/releases/download/v1.12.0/ABDownloadManager_1.12.0_windows_x64.exe".to_string();
        state.on_url_changed(&cats, dl_dir);

        assert_eq!(state.filename, "ABDownloadManager_1.12.0_windows_x64.exe");
        assert_eq!(state.category_id, Some(1)); // Programs
        assert!(state.folder.ends_with("Programs"));
        assert!(state.auto_probe_due.is_some());
    }

    #[test]
    fn browser_prefill_keeps_advanced_collapsed_and_records_attachments() {
        let dl_dir = r"C:\Downloads\ABDM";
        let cats = default_categories(Path::new(dl_dir));
        let mut prefill = AddDownloadPrefill::from_url("https://example.com/file.zip");
        prefill
            .headers
            .insert("Referer".into(), "https://example.com/".into());
        prefill
            .headers
            .insert("User-Agent".into(), "Mozilla/5.0".into());
        prefill.download_page = Some("https://example.com/".into());

        let state = AddDialogState::from_prefill(prefill, dl_dir, 8, &cats, vec![]);

        assert!(!state.show_advanced, "extension prefills must start folded");
        assert_eq!(state.browser_header_count, 2);
        assert!(state.browser_has_page);
        assert!(state.headers_text.contains("User-Agent: Mozilla/5.0"));
    }

    #[test]
    fn clipboard_text_extracts_first_http_url() {
        assert_eq!(
            clipboard_url_from_text("  https://example.com/a.zip\n").as_deref(),
            Some("https://example.com/a.zip")
        );
        assert_eq!(
            clipboard_url_from_text("下载链接：https://example.com/file.bin 请查收").as_deref(),
            Some("https://example.com/file.bin")
        );
        assert_eq!(
            clipboard_url_from_text("(http://example.com/x?q=1).").as_deref(),
            Some("http://example.com/x?q=1")
        );
        assert!(clipboard_url_from_text("just some text").is_none());
        assert!(clipboard_url_from_text("ftp://example.com/a").is_none());
        assert!(clipboard_url_from_text("").is_none());
    }
}
