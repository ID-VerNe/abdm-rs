use std::collections::{HashMap, HashSet};

use abdm_core::{DownloadId, OnDuplicateStrategy, PerHostSettingsItem};
use abdm_engine::HttpResponseInfo;
use tokio::sync::mpsc;

use super::batch::WildcardSpec;
use super::batch_row::BatchDownloadRow;

/// Structured per-row validation result for batch review mode.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct BatchValidation {
    pub no_items_selected: bool,
    pub invalid_url_rows: HashSet<usize>,
    pub empty_folder_rows: HashSet<usize>,
    /// Maps each colliding selected row index to its conflicting destination path.
    pub duplicate_path_rows: HashMap<usize, String>,
}

impl BatchValidation {
    pub fn has_collisions(&self) -> bool {
        !self.duplicate_path_rows.is_empty()
    }

    pub fn is_invalid_url(&self, idx: usize) -> bool {
        self.invalid_url_rows.contains(&idx)
    }

    pub fn is_empty_folder(&self, idx: usize) -> bool {
        self.empty_folder_rows.contains(&idx)
    }

    pub fn collision_path(&self, idx: usize) -> Option<&str> {
        self.duplicate_path_rows.get(&idx).map(String::as_str)
    }
}

pub(in crate::gui) enum ProbeResult {
    Ok(Box<HttpResponseInfo>),
    Err(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gui) enum AddAction {
    StartNow,
    AddToQueue,
    DownloadLater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gui) enum AddDialogMode {
    Single,
    Multi,
    Wildcard,
}

pub(in crate::gui) struct BatchAddResult {
    pub action: AddAction,
    pub added_items: Vec<(DownloadId, Option<i64>)>,
    pub failed: usize,
    pub start_failed: usize,
    pub waiting: usize,
    pub first_error: Option<String>,
}

pub(in crate::gui) struct AddDialogState {
    pub mode: AddDialogMode,
    pub url: String,
    pub filename: String,
    pub folder: String,
    pub category_id: Option<i64>,
    pub queue_id: Option<i64>,
    pub threads: u32,
    pub(super) default_threads: u32,
    pub(super) threads_manual: bool,
    pub headers_text: String,
    pub download_page: String,
    pub file_checksum: String,
    pub speed_limit_kbps: u64,
    pub(super) speed_limit_manual: bool,
    pub(super) matched_host_rule: Option<PerHostSettingsItem>,
    pub duplicate_strategy: OnDuplicateStrategy,
    pub is_hls: bool,
    pub show_advanced: bool,
    pub browser_header_count: usize,
    pub browser_has_page: bool,
    pub submitted_once: bool,
    pub probing: bool,
    pub probe_result: Option<(bool, String)>,
    pub probe_rx: Option<mpsc::UnboundedReceiver<ProbeResult>>,
    pub(super) batch_items: Vec<BatchDownloadRow>,
    pub(super) cleared_batch_backup: Option<Vec<BatchDownloadRow>>,
    pub(super) removed_row_backup: Option<(usize, BatchDownloadRow)>,
    pub(super) batch_notice: Option<(bool, String)>,
    pub(super) wildcard: WildcardSpec,
    pub(super) last_url: String,
    pub(super) last_probed_url: String,
    pub(super) auto_probe_due: Option<std::time::Instant>,
    pub(super) filename_manual: bool,
    pub(super) category_manual: bool,
    pub(super) folder_manual: bool,
}
