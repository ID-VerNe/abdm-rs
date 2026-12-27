use std::collections::{HashMap, HashSet};
use std::path::Path;

use abdm_core::{
    auto_categorize, expand_path_vars, extract_file_name_from_url, normalize_checksum_input,
    sanitize_windows_filename, validate_http_url, Category, OnDuplicateStrategy,
    PerHostSettingsItem,
};
use abdm_engine::is_hls_content_type;

use super::super::per_host_rules_dialog::bytes_per_sec_to_kbps;
use super::batch::{expand_wildcard, parse_url_list_text, WildcardSpec};
use super::batch_row::BatchDownloadRow;
use super::model::{AddDialogMode, AddDialogState, BatchValidation, ProbeResult};
use crate::backend::AddDownloadPrefill;
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::view_model::format_bytes;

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
            default_threads: default_threads.max(1),
            threads: default_threads.max(1),
            threads_manual: false,
            headers_text,
            download_page: prefill.download_page.unwrap_or_default(),
            file_checksum: String::new(),
            speed_limit_kbps: 0,
            speed_limit_manual: false,
            matched_host_rule: None,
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
            cleared_batch_backup: None,
            removed_row_backup: None,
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
        self.cleared_batch_backup = None;
        self.removed_row_backup = None;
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

    pub fn is_blank_single(&self) -> bool {
        self.mode == AddDialogMode::Single
            && self.url.trim().is_empty()
            && self.filename.trim().is_empty()
            && self.headers_text.trim().is_empty()
            && self.download_page.trim().is_empty()
            && self.file_checksum.trim().is_empty()
            && self.batch_items.is_empty()
            && !self.threads_manual
            && !self.speed_limit_manual
            && !self.folder_manual
            && !self.category_manual
    }

    pub fn to_single_prefill(&self) -> AddDownloadPrefill {
        let mut prefill = AddDownloadPrefill::from_url(self.url.trim());
        if !self.filename.trim().is_empty() {
            prefill.suggested_name = Some(self.filename.trim().to_string());
        }
        prefill.folder = Some(self.folder.clone());
        prefill.category_id = self.category_id;
        prefill.queue_id = self.queue_id;
        prefill.headers = self.parsed_headers();
        prefill.download_page =
            (!self.download_page.trim().is_empty()).then(|| self.download_page.trim().to_string());
        prefill.is_hls = self.is_hls;
        prefill
    }

    pub fn merge_incoming_prefills(
        &mut self,
        mut prefills: Vec<AddDownloadPrefill>,
        default_folder: &str,
        categories: &[Category],
        s: &Strings,
    ) -> usize {
        let stay_wildcard = self.mode == AddDialogMode::Wildcard;
        if self.mode == AddDialogMode::Single {
            if self.url.trim().is_empty() {
                // Blank URL with edited options: carry manual overrides onto the incoming
                // captures instead of dropping the user's choices.
                for prefill in &mut prefills {
                    if prefill.folder.is_none() && self.folder_manual {
                        prefill.folder = Some(self.folder.clone());
                    }
                    if prefill.category_id.is_none() && self.category_manual {
                        prefill.category_id = self.category_id;
                    }
                    if prefill.queue_id.is_none() && self.queue_id.is_some() {
                        prefill.queue_id = self.queue_id;
                    }
                }
            } else {
                let current = self.to_single_prefill();
                self.load_prefills_into_batch(vec![current], default_folder, categories, false);
            }
        }
        let added = self.load_prefills_into_batch(prefills, default_folder, categories, false);
        if stay_wildcard {
            self.mode = AddDialogMode::Wildcard;
        }
        self.batch_notice = Some((false, s.fmt_browser_capture_merged(added)));
        added
    }

    pub fn import_url_list_text(
        &mut self,
        text: &str,
        default_folder: &str,
        categories: &[Category],
        s: &Strings,
    ) -> usize {
        self.cleared_batch_backup = None;
        self.removed_row_backup = None;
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

    pub fn clear_batch_items(&mut self, s: &Strings) {
        if self.batch_items.is_empty() {
            return;
        }
        let backup = std::mem::take(&mut self.batch_items);
        let count = backup.len();
        self.removed_row_backup = None;
        self.cleared_batch_backup = Some(backup);
        self.batch_notice = Some((false, s.fmt_batch_cleared(count)));
    }

    pub fn undo_clear_batch_items(&mut self) -> bool {
        let Some(backup) = self.cleared_batch_backup.take() else {
            return false;
        };
        self.batch_items = backup;
        self.batch_notice = None;
        true
    }

    pub fn remove_batch_item(&mut self, index: usize, s: &Strings) -> bool {
        if index >= self.batch_items.len() {
            return false;
        }
        let removed = self.batch_items.remove(index);
        let display_name = removed.sanitized_filename();
        self.cleared_batch_backup = None;
        self.removed_row_backup = Some((index, removed));
        self.batch_notice = Some((false, s.fmt_batch_row_removed(&display_name)));
        true
    }

    pub fn undo_remove_batch_item(&mut self) -> bool {
        let Some((index, row)) = self.removed_row_backup.take() else {
            return false;
        };
        let insert_at = index.min(self.batch_items.len());
        self.batch_items.insert(insert_at, row);
        self.batch_notice = None;
        true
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

    pub(super) fn sync_host_rule(&mut self, rule: Option<PerHostSettingsItem>) {
        if self.matched_host_rule == rule {
            return;
        }
        self.matched_host_rule = rule;
        if !self.threads_manual {
            self.threads = self
                .matched_host_rule
                .as_ref()
                .and_then(|r| r.thread_count)
                .filter(|&n| n > 0)
                .unwrap_or(self.default_threads);
        }
        if !self.speed_limit_manual {
            self.speed_limit_kbps = self
                .matched_host_rule
                .as_ref()
                .and_then(|r| r.speed_limit)
                .filter(|&l| l > 0)
                .map(bytes_per_sec_to_kbps)
                .unwrap_or(0);
        }
    }

    pub(super) fn on_url_changed(&mut self, categories: &[Category], default_folder: &str) {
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
                if normalize_checksum_input(&self.file_checksum).is_err() {
                    errs.push(s.add_dialog.err_checksum_invalid);
                }
            }
            AddDialogMode::Multi => {
                let batch = self.validate_batch();
                if batch.no_items_selected {
                    errs.push(s.add_dialog.err_no_items_selected);
                } else {
                    if !batch.invalid_url_rows.is_empty() {
                        errs.push(s.add_dialog.err_batch_item_url_invalid);
                    }
                    if !batch.empty_folder_rows.is_empty() {
                        errs.push(s.add_dialog.err_batch_item_folder_empty);
                    }
                }
            }
            AddDialogMode::Wildcard => {}
        }
        errs
    }

    pub(super) fn validate_batch(&self) -> BatchValidation {
        self.validate_batch_with_case(cfg!(windows))
    }

    pub(super) fn validate_batch_with_case(&self, case_insensitive: bool) -> BatchValidation {
        let mut out = BatchValidation::default();
        let mut selected_count = 0usize;
        let mut by_dest: HashMap<String, (String, Vec<usize>)> = HashMap::new();

        for (idx, row) in self.batch_items.iter().enumerate() {
            if !row.selected {
                continue;
            }
            selected_count += 1;
            if validate_http_url(row.url.trim()).is_err() {
                out.invalid_url_rows.insert(idx);
            }
            if row.folder.trim().is_empty() {
                out.empty_folder_rows.insert(idx);
            } else {
                let expanded = expand_path_vars(row.folder.trim());
                let filename = row.sanitized_filename();
                let display_path = Path::new(&expanded)
                    .join(&filename)
                    .to_string_lossy()
                    .into_owned();
                let key = destination_path_key(&expanded, &filename, case_insensitive);
                by_dest
                    .entry(key)
                    .or_insert_with(|| (display_path, Vec::new()))
                    .1
                    .push(idx);
            }
        }

        if selected_count == 0 {
            out.no_items_selected = true;
        }
        for (_, (display_path, indices)) in by_dest {
            if indices.len() > 1 {
                for idx in indices {
                    out.duplicate_path_rows.insert(idx, display_path.clone());
                }
            }
        }
        out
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

    pub(super) fn poll_probe(&mut self, s: &Strings, categories: &[Category]) {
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

pub(super) fn destination_path_key(
    expanded_folder: &str,
    filename: &str,
    case_insensitive: bool,
) -> String {
    let mut folder = expanded_folder.trim().replace('\\', "/");
    while folder.ends_with('/') && folder.len() > 1 && !folder.ends_with(":/") {
        folder.pop();
    }
    let joined = if folder.ends_with('/') {
        format!("{folder}{filename}")
    } else {
        format!("{folder}/{filename}")
    };
    if case_insensitive {
        joined.to_lowercase()
    } else {
        joined
    }
}
