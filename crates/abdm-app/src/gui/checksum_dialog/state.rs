use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use abdm_core::{
    compare_checksum_expected, normalize_checksum_input, ChecksumAlgorithm, ChecksumComparison,
    ChecksumParseError, ChecksumProgress, DownloadId, DownloadItem, FileChecksum,
};
use tokio::sync::mpsc;

/// Window-level algorithm selection for the Checksum Verification dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gui) enum ChecksumAlgorithmMode {
    /// Resolve each item's algorithm from its expected checksum (falling back to SHA-256).
    #[default]
    Auto,
    /// Force a single algorithm across all items.
    Fixed(ChecksumAlgorithm),
}

impl ChecksumAlgorithmMode {
    pub fn resolve_for_item(self, item: &ChecksumItemState) -> ChecksumAlgorithm {
        match self {
            Self::Fixed(algo) => algo,
            Self::Auto => FileChecksum::parse(&item.expected_input)
                .map(|c| c.algorithm)
                .unwrap_or(ChecksumAlgorithm::Sha256),
        }
    }
}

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
    /// Expected checksum specifies a different algorithm than the computed digest.
    AlgorithmMismatch {
        expected: ChecksumAlgorithm,
        computed: ChecksumAlgorithm,
    },
    /// Hash was computed successfully, and no valid expected checksum was provided.
    Computed,
    MissingFile,
    Error(String),
}

fn status_from_comparison(cmp: ChecksumComparison) -> ChecksumItemStatus {
    match cmp {
        ChecksumComparison::Matches => ChecksumItemStatus::Matches,
        ChecksumComparison::DoesNotMatch => ChecksumItemStatus::DoesNotMatch,
        ChecksumComparison::AlgorithmMismatch { expected, computed } => {
            ChecksumItemStatus::AlgorithmMismatch { expected, computed }
        }
        ChecksumComparison::NoExpected | ChecksumComparison::InvalidExpected => {
            ChecksumItemStatus::Computed
        }
    }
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
                | ChecksumItemStatus::AlgorithmMismatch { .. }
                | ChecksumItemStatus::Computed
        ) {
            return;
        }
        self.status =
            status_from_comparison(compare_checksum_expected(&self.expected_input, hex, algo));
    }
}

/// Top-level state for the standalone Checksum Verification window.
pub(in crate::gui) struct ChecksumDialogState {
    pub algorithm_mode: ChecksumAlgorithmMode,
    pub items: Vec<ChecksumItemState>,
    pub is_running: bool,
    pub cancel_flag: Arc<AtomicBool>,
    pub(super) event_rx: Option<mpsc::UnboundedReceiver<ChecksumWorkerEvent>>,
}

impl ChecksumDialogState {
    pub fn from_items(items: Vec<DownloadItem>) -> Self {
        let item_states: Vec<ChecksumItemState> =
            items.iter().map(ChecksumItemState::from_item).collect();
        Self {
            algorithm_mode: ChecksumAlgorithmMode::Auto,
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

    pub fn set_algorithm_mode(&mut self, mode: ChecksumAlgorithmMode) {
        if self.algorithm_mode == mode || self.is_running {
            return;
        }
        self.algorithm_mode = mode;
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
    ) -> (
        Arc<AtomicBool>,
        Vec<(DownloadId, PathBuf, ChecksumAlgorithm)>,
    ) {
        self.cancel_running();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Arc::clone(&cancel_flag);
        self.event_rx = Some(rx);
        self.is_running = true;

        let mode = self.algorithm_mode;
        let mut targets = Vec::with_capacity(self.items.len());
        for item in &mut self.items {
            let algo = mode.resolve_for_item(item);
            item.computed_hex = None;
            item.computed_algorithm = None;
            item.status = ChecksumItemStatus::Idle;
            targets.push((item.id, item.file_path.clone(), algo));
        }
        (cancel_flag, targets)
    }

    pub(super) fn prepare_for_single_item_run(
        &mut self,
        id: DownloadId,
        algorithm: ChecksumAlgorithm,
        rx: mpsc::UnboundedReceiver<ChecksumWorkerEvent>,
    ) -> Option<(Arc<AtomicBool>, (DownloadId, PathBuf, ChecksumAlgorithm))> {
        if self.is_running {
            return None;
        }
        let item = self.items.iter_mut().find(|i| i.id == id)?;
        item.computed_hex = None;
        item.computed_algorithm = None;
        item.status = ChecksumItemStatus::Idle;
        let target = (item.id, item.file_path.clone(), algorithm);

        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Arc::clone(&cancel_flag);
        self.event_rx = Some(rx);
        self.is_running = true;
        Some((cancel_flag, target))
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
                    let status = status_from_comparison(compare_checksum_expected(
                        &item.expected_input,
                        &checksum.value,
                        checksum.algorithm,
                    ));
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
