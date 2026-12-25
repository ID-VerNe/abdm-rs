mod batch;
mod multi_view;
mod single_view;
mod wildcard_view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use abdm_core::{
    auto_categorize, expand_path_vars, extract_file_name_from_url, sanitize_windows_filename,
    validate_http_url, Category, DownloadCredentials, DownloadId, DownloadItem,
    DownloadItemContext, HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, DEFAULT_QUEUE_ID,
};
use abdm_engine::{is_hls_content_type, HttpResponseInfo, RequestCredentials};
use egui::RichText;
use tokio::sync::mpsc;

use super::widgets::{
    dialog_footer_divider, dialog_footer_frame, form_error_label, optical_button_text,
    primary_button, secondary_button,
};
use super::{AbdmApp, ToastKind};
use crate::backend::AddDownloadPrefill;
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::view_model::format_bytes;

use batch::{
    expand_wildcard, extract_urls_from_text, parse_url_list_text, preview_wildcard,
    BatchDownloadRow, WildcardSpec,
};
use multi_view::render_multi_view;
use single_view::render_single_view;
use wildcard_view::render_wildcard_view;

const ADD_DIALOG_SINGLE_SIZE: egui::Vec2 = egui::Vec2::new(620.0, 455.0);
const ADD_DIALOG_MULTI_SIZE: egui::Vec2 = egui::Vec2::new(840.0, 580.0);
const ADD_DIALOG_MIN_SIZE: egui::Vec2 = egui::Vec2::new(500.0, 360.0);
const ADD_DIALOG_TITLE_BAR_ALLOWANCE: f32 = 32.0;

#[derive(Default)]
pub(super) struct AddDialogWindowMeta {
    title: Option<String>,
    position: Option<egui::Pos2>,
    expanded_for_multi: bool,
}

impl AddDialogWindowMeta {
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
        self.expanded_for_multi = false;
    }
}

fn add_dialog_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("abdm_add_download_window")
}

pub(super) fn centered_dialog_position(ctx: &egui::Context, size: egui::Vec2) -> egui::Pos2 {
    let (outer_center, monitor_size) = ctx.input(|i| {
        let vp = i.viewport();
        (vp.outer_rect.map(|r| r.center()), vp.monitor_size)
    });
    let visible_center = outer_center.filter(|c| {
        c.x.is_finite()
            && c.y.is_finite()
            && (-10_000.0..60_000.0).contains(&c.x)
            && (-10_000.0..60_000.0).contains(&c.y)
    });
    let total_h = size.y + ADD_DIALOG_TITLE_BAR_ALLOWANCE;
    match (visible_center, monitor_size) {
        (Some(c), _) => egui::pos2(c.x - size.x * 0.5, c.y - total_h * 0.5),
        (None, Some(m)) => egui::pos2((m.x - size.x) * 0.5, (m.y - total_h) * 0.5),
        (None, None) => egui::pos2(320.0, 220.0),
    }
}

pub(super) enum ProbeResult {
    Ok(Box<HttpResponseInfo>),
    Err(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AddAction {
    StartNow,
    AddToQueue,
    DownloadLater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AddDialogMode {
    Single,
    Multi,
    Wildcard,
}

pub(super) struct BatchAddResult {
    pub action: AddAction,
    pub added_items: Vec<(DownloadId, Option<i64>)>,
    pub failed: usize,
    pub first_error: Option<String>,
}

pub(super) struct AddDialogState {
    pub mode: AddDialogMode,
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
    pub browser_header_count: usize,
    pub browser_has_page: bool,
    pub submitted_once: bool,
    pub probing: bool,
    pub probe_result: Option<(bool, String)>,
    pub probe_rx: Option<mpsc::UnboundedReceiver<ProbeResult>>,
    pub(self) batch_items: Vec<BatchDownloadRow>,
    pub(self) batch_notice: Option<(bool, String)>,
    pub(self) wildcard: WildcardSpec,
    last_url: String,
    last_probed_url: String,
    auto_probe_due: Option<std::time::Instant>,
    pub(super) filename_manual: bool,
    pub(super) category_manual: bool,
    pub(super) folder_manual: bool,
}

impl AddDialogState {
    pub fn from_prefill(
        prefill: AddDownloadPrefill,
        default_folder: &str,
        default_threads: u32,
        categories: &[Category],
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
            mode: AddDialogMode::Single,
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
            batch_items: Vec::new(),
            batch_notice: None,
            wildcard: WildcardSpec::default(),
        }
    }

    pub fn from_prefills(
        prefills: Vec<AddDownloadPrefill>,
        default_folder: &str,
        default_threads: u32,
        categories: &[Category],
    ) -> Self {
        if prefills.is_empty() {
            return Self::from_prefill(
                AddDownloadPrefill::from_url(""),
                default_folder,
                default_threads,
                categories,
            );
        }
        if prefills.len() == 1 {
            let single = prefills.into_iter().next().unwrap();
            return Self::from_prefill(single, default_folder, default_threads, categories);
        }

        let mut state = Self::from_prefill(
            AddDownloadPrefill::from_url(""),
            default_folder,
            default_threads,
            categories,
        );
        state.queue_id = prefills.first().and_then(|p| p.queue_id);
        state.load_prefills_into_batch(prefills, default_folder, categories, true);
        state
    }

    pub fn load_prefills_into_batch(
        &mut self,
        prefills: Vec<AddDownloadPrefill>,
        default_folder: &str,
        categories: &[Category],
        replace: bool,
    ) -> usize {
        if replace {
            self.batch_items.clear();
        }
        let mut seen: HashSet<String> = self
            .batch_items
            .iter()
            .map(|r| r.url.trim().to_string())
            .collect();
        let mut added = 0usize;
        for prefill in prefills {
            let trimmed = prefill.url.trim().to_string();
            if trimmed.is_empty() || !seen.insert(trimmed) {
                continue;
            }
            self.batch_items.push(BatchDownloadRow::from_prefill(
                prefill,
                default_folder,
                categories,
            ));
            added += 1;
        }
        // Disable automatic probing when operating in batch mode.
        self.auto_probe_due = None;
        self.probing = false;
        self.probe_rx = None;
        self.submitted_once = false;
        self.mode = AddDialogMode::Multi;
        added
    }

    pub fn import_url_list_text(
        &mut self,
        text: &str,
        default_folder: &str,
        categories: &[Category],
        s: &Strings,
    ) -> usize {
        let parsed = parse_url_list_text(text);
        if parsed.urls.is_empty() {
            self.batch_notice = Some((true, s.add_dialog.err_import_no_valid_urls.to_string()));
            self.mode = AddDialogMode::Multi;
            return 0;
        }
        let prefills: Vec<AddDownloadPrefill> = parsed
            .urls
            .into_iter()
            .map(AddDownloadPrefill::from_url)
            .collect();
        let loaded = self.load_prefills_into_batch(prefills, default_folder, categories, false);
        self.batch_notice = Some((false, s.fmt_import_summary(loaded, parsed.skipped_invalid)));
        loaded
    }

    pub fn load_wildcard_into_batch(
        &mut self,
        default_folder: &str,
        categories: &[Category],
        s: &Strings,
    ) -> bool {
        match expand_wildcard(&self.wildcard) {
            Ok(urls) => {
                let prefills: Vec<AddDownloadPrefill> =
                    urls.into_iter().map(AddDownloadPrefill::from_url).collect();
                let loaded =
                    self.load_prefills_into_batch(prefills, default_folder, categories, false);
                self.batch_notice = Some((false, s.fmt_import_summary(loaded, 0)));
                true
            }
            Err(_) => false,
        }
    }

    pub fn set_all_batch_selected(&mut self, selected: bool) {
        for item in &mut self.batch_items {
            item.selected = selected;
        }
    }

    pub fn apply_shared_folder_to_selected(&mut self, folder: &str) {
        for item in &mut self.batch_items {
            if item.selected {
                item.folder = folder.to_string();
                item.folder_manual = true;
            }
        }
    }

    pub fn apply_shared_category_to_selected(
        &mut self,
        category_id: Option<i64>,
        cats: &[Category],
    ) {
        let cat_path = category_id
            .and_then(|cid| cats.iter().find(|c| c.id == cid))
            .filter(|c| c.use_path)
            .map(|c| c.path.clone());
        if let Some(ref path) = cat_path {
            self.folder = path.clone();
        }
        for item in &mut self.batch_items {
            if item.selected {
                item.category_id = category_id;
                item.category_manual = true;
                if let Some(ref path) = cat_path {
                    item.folder = path.clone();
                    item.folder_manual = false;
                }
            }
        }
    }

    pub fn selected_batch_count(&self) -> usize {
        self.batch_items.iter().filter(|r| r.selected).count()
    }

    pub fn needs_fast_repaint(&self) -> bool {
        self.mode == AddDialogMode::Single && (self.probing || self.auto_probe_due.is_some())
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
        if self.mode != AddDialogMode::Single || self.url == self.last_url {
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
        match self.mode {
            AddDialogMode::Single => {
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
            }
            AddDialogMode::Multi => {
                let selected: Vec<&BatchDownloadRow> =
                    self.batch_items.iter().filter(|r| r.selected).collect();
                if selected.is_empty() {
                    errs.push(s.add_dialog.err_no_items_selected);
                } else {
                    if selected
                        .iter()
                        .any(|r| validate_http_url(r.url.trim()).is_err())
                    {
                        errs.push(s.add_dialog.err_batch_item_url_invalid);
                    }
                    if selected.iter().any(|r| r.folder.trim().is_empty()) {
                        errs.push(s.add_dialog.err_batch_item_folder_empty);
                    }
                }
            }
            AddDialogMode::Wildcard => {}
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
        if self.mode != AddDialogMode::Single {
            return;
        }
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

fn add_dialog_panel_frame(p: crate::theme::ThemePalette, margin: egui::Margin) -> egui::Frame {
    egui::Frame::NONE.fill(p.background).inner_margin(margin)
}

struct DownloadBuildSpec<'a> {
    url: String,
    folder: &'a str,
    file_name: &'a str,
    headers: HashMap<String, String>,
    download_page: Option<String>,
    is_hls: bool,
    threads: u32,
    speed_limit_kbps: u64,
}

fn build_download_item(spec: DownloadBuildSpec<'_>) -> DownloadItem {
    let DownloadBuildSpec {
        url,
        folder,
        file_name,
        headers,
        download_page,
        is_hls,
        threads,
        speed_limit_kbps,
    } = spec;
    let user_agent = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.clone());
    let is_hls = is_hls || url.to_ascii_lowercase().contains(".m3u8");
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
            DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, folder, file_name))
        }
        DownloadCredentials::Hls(c) => {
            DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, folder, file_name))
        }
    };
    item.set_preferred_connection_count(Some(threads.max(1)));
    item.set_speed_limit(speed_limit_kbps.saturating_mul(1024));
    item
}

impl AbdmApp {
    pub(super) fn open_add_dialog_with_prefills(&mut self, mut prefills: Vec<AddDownloadPrefill>) {
        if prefills.is_empty() {
            if let Some(text) = abdm_win::clipboard::read_text().ok().flatten() {
                let urls = extract_urls_from_text(&text);
                if !urls.is_empty() {
                    prefills = urls.into_iter().map(AddDownloadPrefill::from_url).collect();
                }
            }
        }
        let cats = self.categories.read().clone();
        self.add_dialog = Some(AddDialogState::from_prefills(
            prefills,
            &self.settings.default_download_folder,
            self.settings.thread_count,
            &cats,
        ));
        self.request_add_dialog_focus();
    }

    pub(super) fn request_add_dialog_focus(&mut self) {
        self.focus_add_dialog_frames = 2;
    }

    pub(super) fn handle_batch_add_results(&mut self, ctx: &egui::Context) {
        let s = self.strings;
        let mut any_added = false;
        let mut any_cat_changed = false;
        let mut last_result: Option<BatchAddResult> = None;

        while let Ok(res) = self.batch_add_result_rx.try_recv() {
            if !res.added_items.is_empty() {
                any_added = true;
                for &(id, cat_id) in &res.added_items {
                    if let Some(cid) = cat_id {
                        self.item_categories.write().insert(id, cid);
                        let mut cats = self.categories.write();
                        if let Some(c) = cats.iter_mut().find(|c| c.id == cid) {
                            c.add_item(id);
                            any_cat_changed = true;
                        }
                    }
                }
                if let Some(&(first_id, _)) = res.added_items.first() {
                    self.selection.select_single(first_id);
                }
                if matches!(res.action, AddAction::StartNow)
                    && res.added_items.len() == 1
                    && self.settings.show_download_progress_dialog
                {
                    let id = res.added_items[0].0;
                    self.open_progress_windows.insert(id);
                    self.pending_progress_opens
                        .insert(id, std::time::Instant::now());
                }
            }
            last_result = Some(res);
        }

        let Some(res) = last_result else {
            return;
        };
        if any_cat_changed {
            self.persist_categories();
        }
        if any_added {
            self.rows_cache.mark_dirty();
            self.refresh_snapshot_now();
        }
        ctx.request_repaint();

        let succeeded = res.added_items.len();
        if succeeded == 0 && res.failed > 0 {
            let err = res
                .first_error
                .unwrap_or_else(|| s.common.unknown.to_string());
            self.set_toast(ToastKind::Error, s.fmt_add_failed(&err));
        } else {
            let (verb_en, verb_zh) = match res.action {
                AddAction::StartNow => ("Started", "已开始"),
                AddAction::AddToQueue => ("Queued", "已加入队列"),
                AddAction::DownloadLater => ("Added", "已添加"),
            };
            let kind = if res.failed > 0 {
                ToastKind::Info
            } else {
                ToastKind::Success
            };
            self.set_toast(
                kind,
                s.fmt_batch_add_summary(verb_en, verb_zh, succeeded, res.failed),
            );
        }
    }

    pub(super) fn render_add_download_dialog(&mut self, ctx: &egui::Context) {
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
            if_range: None,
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
        let folder = expand_path_vars(&state.folder);
        if let Err(e) = std::fs::create_dir_all(&folder) {
            tracing::warn!(folder = %folder, "Failed to create download destination folder: {e}");
        }

        let download_page = {
            let t = state.download_page.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        let item = build_download_item(DownloadBuildSpec {
            url,
            folder: &folder,
            file_name: &file_name,
            headers: state.parsed_headers(),
            download_page,
            is_hls: state.is_hls,
            threads: state.threads,
            speed_limit_kbps: state.speed_limit_kbps,
        });

        let queue_id = match action {
            AddAction::AddToQueue => Some(state.queue_id.unwrap_or(DEFAULT_QUEUE_ID)),
            _ => state.queue_id,
        };

        let res = self
            .rt
            .block_on(self.manager.add_download(NewDownloadItemProps {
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
                self.selection.select_single(id);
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
            Err(e) => {
                tracing::warn!("Failed to add download from dialog: {e}");
                self.set_toast(ToastKind::Error, s.fmt_add_failed(&e.to_string()));
            }
        }
    }

    fn submit_batch_add_downloads(
        &mut self,
        ctx: &egui::Context,
        state: &AddDialogState,
        action: AddAction,
    ) {
        let queue_id = match action {
            AddAction::AddToQueue => Some(state.queue_id.unwrap_or(DEFAULT_QUEUE_ID)),
            _ => state.queue_id,
        };
        let entries: Vec<(String, NewDownloadItemProps, Option<i64>)> = state
            .batch_items
            .iter()
            .filter(|row| row.selected)
            .map(|row| {
                let folder = expand_path_vars(&row.folder);
                let file_name = row.sanitized_filename();
                let item = build_download_item(DownloadBuildSpec {
                    url: row.url.trim().to_string(),
                    folder: &folder,
                    file_name: &file_name,
                    headers: row.headers.clone(),
                    download_page: row.download_page.clone(),
                    is_hls: row.is_hls,
                    threads: state.threads,
                    speed_limit_kbps: state.speed_limit_kbps,
                });
                let props = NewDownloadItemProps {
                    download_item: item,
                    on_duplicate_strategy: state.duplicate_strategy,
                    extra_config: None,
                    context: DownloadItemContext {
                        added_by: Some("gui_batch".to_string()),
                        queue_id,
                        ..Default::default()
                    },
                };
                (folder, props, row.category_id)
            })
            .collect();

        if entries.is_empty() {
            return;
        }

        let mgr = Arc::clone(&self.manager);
        let tx = self.batch_add_result_tx.clone();
        let repaint_ctx = ctx.clone();

        self.rt.spawn(async move {
            let mut added_items = Vec::with_capacity(entries.len());
            let mut failed = 0usize;
            let mut first_error: Option<String> = None;

            for (folder, props, cat_id) in entries {
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    tracing::warn!(
                        folder = %folder,
                        "Failed to create download destination folder: {e}"
                    );
                }
                match mgr.add_download(props).await {
                    Ok(id) => {
                        if matches!(action, AddAction::StartNow) {
                            if let Err(e) = mgr.start(id).await {
                                tracing::warn!(
                                    download_id = id,
                                    "Failed to start batch download: {e}"
                                );
                            }
                        }
                        added_items.push((id, cat_id));
                    }
                    Err(e) => {
                        tracing::warn!("Failed to add batch download item: {e}");
                        failed += 1;
                        if first_error.is_none() {
                            first_error = Some(e.to_string());
                        }
                    }
                }
            }

            let _ = tx.send(BatchAddResult {
                action,
                added_items,
                failed,
                first_error,
            });
            repaint_ctx.request_repaint();
        });
    }
}
