use std::collections::HashMap;

use abdm_core::{auto_categorize, extract_file_name_from_url, sanitize_windows_filename, Category};

use crate::backend::AddDownloadPrefill;

/// One row in the multi-URL review table, retaining per-item browser metadata.
#[derive(Debug, Clone)]
pub(super) struct BatchDownloadRow {
    pub selected: bool,
    pub url: String,
    pub filename: String,
    pub filename_manual: bool,
    pub folder: String,
    pub folder_manual: bool,
    pub category_id: Option<i64>,
    pub category_manual: bool,
    pub headers: HashMap<String, String>,
    pub download_page: Option<String>,
    pub is_hls: bool,
}

impl BatchDownloadRow {
    pub fn from_prefill(
        prefill: AddDownloadPrefill,
        default_folder: &str,
        categories: &[Category],
    ) -> Self {
        let url = prefill.url.trim().to_string();
        let raw_name = prefill
            .suggested_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| extract_file_name_from_url(&url))
            .unwrap_or_default();
        let filename = if raw_name.is_empty() {
            String::new()
        } else {
            sanitize_windows_filename(&raw_name)
        };
        let matched_cat = prefill
            .category_id
            .and_then(|cid| categories.iter().find(|c| c.id == cid))
            .or_else(|| {
                if filename.is_empty() {
                    None
                } else {
                    auto_categorize(categories, &filename, Some(&url))
                }
            });
        let folder = prefill
            .folder
            .clone()
            .filter(|f| !f.trim().is_empty())
            .or_else(|| {
                matched_cat
                    .and_then(|c| c.get_download_path())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| default_folder.to_string());
        let is_hls = prefill.is_hls || url.to_ascii_lowercase().contains(".m3u8");

        Self {
            selected: true,
            url,
            filename,
            filename_manual: prefill.suggested_name.is_some(),
            folder,
            folder_manual: prefill.folder.is_some(),
            category_id: matched_cat.map(|c| c.id),
            category_manual: prefill.category_id.is_some(),
            headers: prefill.headers,
            download_page: prefill.download_page,
            is_hls,
        }
    }

    /// Re-run auto-categorization and default folder resolution when the user
    /// edits this row's filename (unless category/folder were overridden).
    pub fn on_filename_edited(&mut self, categories: &[Category]) {
        self.filename_manual = !self.filename.trim().is_empty();
        if self.filename.trim().is_empty() {
            return;
        }
        if let Some(cat) = auto_categorize(categories, self.filename.trim(), Some(self.url.trim()))
        {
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

    /// Apply an explicit per-row category override, updating the row folder
    /// to the category's configured path unless the user already set a manual folder.
    pub fn set_category_override(&mut self, category_id: Option<i64>, categories: &[Category]) {
        self.category_id = category_id;
        self.category_manual = true;
        if !self.folder_manual {
            if let Some(path) = category_id
                .and_then(|cid| categories.iter().find(|c| c.id == cid))
                .and_then(|c| c.get_download_path())
            {
                self.folder = path.to_string();
            }
        }
    }

    /// Apply an explicit per-row folder override.
    pub fn set_folder_override(&mut self, folder: String) {
        self.folder = folder;
        self.folder_manual = true;
    }

    /// Sanitized filename used when actually creating the `DownloadItem`.
    pub fn sanitized_filename(&self) -> String {
        let raw = if self.filename.trim().is_empty() {
            extract_file_name_from_url(self.url.trim())
                .unwrap_or_else(|| "download.bin".to_string())
        } else {
            self.filename.trim().to_string()
        };
        sanitize_windows_filename(&raw)
    }
}
