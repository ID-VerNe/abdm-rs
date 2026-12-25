use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use abdm_core::{
    compare_checksum_expected, normalize_checksum_input, ChecksumAlgorithm, ChecksumParseError,
    ChecksumProgress, DownloadId, DownloadItem, FileChecksum,
};
use tokio::sync::mpsc;

/// Per-file verification status displayed in the Checksum Verification window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::gui) enum ChecksumItemStatus {
    Idle,
    Checking {
        percent: u8,
        bytes_read: u64,
        total_bytes: u64,
    },
    Matches,
    DoesNotMatch,
    /// Hash was computed successfully, and no expected checksum was provided.
    Computed,
    MissingFile,
    Error(String),
}

/// Events streamed from the background checksum worker back to the GUI.
#[derive(Debug, Clone)]
pub(super) enum ChecksumWorkerEvent {
    Progress {
        id: DownloadId,
        progress: ChecksumProgress,
    },
    Completed {
        id: DownloadId,
        checksum: FileChecksum,
    },
    MissingFile {
        id: DownloadId,
    },
    Error {
        id: DownloadId,
        message: String,
    },
    Canceled {
        id: DownloadId,
    },
    BatchFinished,
}

/// State for a single completed download loaded into the Checksum Verification window.
#[derive(Debug, Clone)]
pub(in crate::gui) struct ChecksumItemState {
    pub id: DownloadId,
    pub name: String,
    pub file_path: PathBuf,
    pub content_length: i64,
    pub expected_input: String,
    pub saved_checksum: Option<String>,
    pub computed_hex: Option<String>,
    pub computed_algorithm: Option<ChecksumAlgorithm>,
    pub status: ChecksumItemStatus,
    pub save_error: Option<String>,
}

impl ChecksumItemState {
    pub fn from_item(item: &DownloadItem) -> Self {
        let saved = item.file_checksum().map(ToString::to_string);
        Self {
            id: item.id(),
            name: item.name().to_string(),
            file_path: item.file_path(),
            content_length: item.content_length(),
            expected_input: saved.clone().unwrap_or_default(),
            saved_checksum: saved,
            computed_hex: None,
            computed_algorithm: None,
            status: ChecksumItemStatus::Idle,
            save_error: None,
        }
    }

    pub fn normalized_expected(&self) -> Result<Option<String>, ChecksumParseError> {
        normalize_checksum_input(&self.expected_input)
    }

    pub fn is_expected_valid(&self) -> bool {
        self.normalized_expected().is_ok()
    }

    /// True when the edited expected checksum is valid and differs from the saved value.
    pub fn can_save_expected(&self) -> bool {
        match self.normalized_expected() {
            Ok(norm) => norm != self.saved_checksum,
            Err(_) => false,
        }
    }

    /// Re-evaluates match status against any already-computed digest when the user
    /// edits the expected checksum input.
    pub fn reevaluate_match(&mut self) {
        let (Some(hex), Some(algo)) = (self.computed_hex.as_deref(), self.computed_algorithm)
        else {
            return;
        };
        if !matches!(
            self.status,
            ChecksumItemStatus::Matches
                | ChecksumItemStatus::DoesNotMatch
                | ChecksumItemStatus::Computed
        ) {
            return;
        }
        self.status = match compare_checksum_expected(&self.expected_input, hex, algo) {
            Some(true) => ChecksumItemStatus::Matches,
            Some(false) => ChecksumItemStatus::DoesNotMatch,
            None => ChecksumItemStatus::Computed,
        };
    }
}

/// Top-level state for the standalone Checksum Verification window.
pub(in crate::gui) struct ChecksumDialogState {
    pub algorithm: ChecksumAlgorithm,
    pub items: Vec<ChecksumItemState>,
    pub is_running: bool,
    pub cancel_flag: Arc<AtomicBool>,
    pub(super) event_rx: Option<mpsc::UnboundedReceiver<ChecksumWorkerEvent>>,
}

impl ChecksumDialogState {
    pub fn from_items(items: Vec<DownloadItem>) -> Self {
        let item_states: Vec<ChecksumItemState> =
            items.iter().map(ChecksumItemState::from_item).collect();
        let algorithm = infer_initial_algorithm(&item_states);
        Self {
            algorithm,
            items: item_states,
            is_running: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            event_rx: None,
        }
    }

    pub fn needs_fast_repaint(&self) -> bool {
        self.is_running
    }

    pub fn has_any_result(&self) -> bool {
        self.items
            .iter()
            .any(|i| i.computed_hex.is_some() || !matches!(i.status, ChecksumItemStatus::Idle))
    }

    pub fn set_algorithm(&mut self, algorithm: ChecksumAlgorithm) {
        if self.algorithm == algorithm || self.is_running {
            return;
        }
        self.algorithm = algorithm;
        for item in &mut self.items {
            item.computed_hex = None;
            item.computed_algorithm = None;
            item.status = ChecksumItemStatus::Idle;
        }
    }

    pub fn cancel_running(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    pub(super) fn prepare_for_run(
        &mut self,
        rx: mpsc::UnboundedReceiver<ChecksumWorkerEvent>,
    ) -> (Arc<AtomicBool>, Vec<(DownloadId, PathBuf)>) {
        self.cancel_running();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Arc::clone(&cancel_flag);
        self.event_rx = Some(rx);
        self.is_running = true;

        let mut targets = Vec::with_capacity(self.items.len());
        for item in &mut self.items {
            item.computed_hex = None;
            item.computed_algorithm = None;
            item.status = ChecksumItemStatus::Idle;
            targets.push((item.id, item.file_path.clone()));
        }
        (cancel_flag, targets)
    }

    pub fn poll_events(&mut self) -> bool {
        let Some(mut rx) = self.event_rx.take() else {
            return false;
        };
        let mut received_any = false;
        let mut finished = false;
        while let Ok(ev) = rx.try_recv() {
            received_any = true;
            if matches!(ev, ChecksumWorkerEvent::BatchFinished) {
                finished = true;
            }
            self.apply_event(ev);
        }
        if !finished {
            self.event_rx = Some(rx);
        }
        received_any
    }

    pub(super) fn apply_event(&mut self, event: ChecksumWorkerEvent) {
        match event {
            ChecksumWorkerEvent::Progress { id, progress } => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.status = ChecksumItemStatus::Checking {
                        percent: progress.percent,
                        bytes_read: progress.bytes_read,
                        total_bytes: progress.total_bytes,
                    };
                }
            }
            ChecksumWorkerEvent::Completed { id, checksum } => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    let status = match compare_checksum_expected(
                        &item.expected_input,
                        &checksum.value,
                        checksum.algorithm,
                    ) {
                        Some(true) => ChecksumItemStatus::Matches,
                        Some(false) => ChecksumItemStatus::DoesNotMatch,
                        None => ChecksumItemStatus::Computed,
                    };
                    item.computed_hex = Some(checksum.value);
                    item.computed_algorithm = Some(checksum.algorithm);
                    item.status = status;
                }
            }
            ChecksumWorkerEvent::MissingFile { id } => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.computed_hex = None;
                    item.computed_algorithm = None;
                    item.status = ChecksumItemStatus::MissingFile;
                }
            }
            ChecksumWorkerEvent::Error { id, message } => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    item.computed_hex = None;
                    item.computed_algorithm = None;
                    item.status = ChecksumItemStatus::Error(message);
                }
            }
            ChecksumWorkerEvent::Canceled { id } => {
                if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                    if matches!(item.status, ChecksumItemStatus::Checking { .. }) {
                        item.status = ChecksumItemStatus::Idle;
                    }
                }
            }
            ChecksumWorkerEvent::BatchFinished => {
                self.is_running = false;
                for item in &mut self.items {
                    if matches!(item.status, ChecksumItemStatus::Checking { .. }) {
                        item.status = ChecksumItemStatus::Idle;
                    }
                }
            }
        }
    }
}

/// If all items with a valid saved checksum agree on one algorithm, select it automatically;
/// otherwise default to SHA-256.
fn infer_initial_algorithm(items: &[ChecksumItemState]) -> ChecksumAlgorithm {
    let mut detected: Option<ChecksumAlgorithm> = None;
    for item in items {
        let Some(saved) = item.saved_checksum.as_deref() else {
            continue;
        };
        let Ok(parsed) = FileChecksum::parse(saved) else {
            continue;
        };
        match detected {
            None => detected = Some(parsed.algorithm),
            Some(prev) if prev == parsed.algorithm => {}
            Some(_) => return ChecksumAlgorithm::Sha256,
        }
    }
    detected.unwrap_or(ChecksumAlgorithm::Sha256)
}
