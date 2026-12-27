mod state;
#[cfg(test)]
mod tests;
mod view;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use abdm_core::{
    compute_file_checksum, ChecksumAlgorithm, ChecksumError, DownloadId, DownloadStatus,
};
use tokio::sync::mpsc;

use super::add_download_dialog::centered_dialog_position;
use super::{AbdmApp, ToastKind};
use state::ChecksumWorkerEvent;
pub(super) use state::{
    ChecksumAlgorithmMode, ChecksumDialogState, ChecksumItemState, ChecksumItemStatus,
};

const CHECKSUM_DIALOG_DEFAULT_SIZE: egui::Vec2 = egui::Vec2::new(680.0, 480.0);
const CHECKSUM_DIALOG_MIN_SIZE: egui::Vec2 = egui::Vec2::new(520.0, 340.0);

#[derive(Default)]
pub(super) struct ChecksumWindowMeta {
    title: Option<String>,
    position: Option<egui::Pos2>,
}

impl ChecksumWindowMeta {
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

fn checksum_dialog_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("abdm_checksum_window")
}

impl AbdmApp {
    pub(super) fn open_checksum_dialog(&mut self, ctx: &egui::Context, ids: Vec<DownloadId>) {
        let s = self.strings;
        let mut seen = HashSet::new();
        let mut completed_items = Vec::new();
        for id in ids {
            if !seen.insert(id) {
                continue;
            }
            match self.rt.block_on(self.manager.get_download(id)) {
                Ok(Some(item)) if item.status() == DownloadStatus::Completed => {
                    completed_items.push(item);
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(
                        download_id = id,
                        "Failed to load download for checksum verification: {e}"
                    );
                }
            }
        }

        if completed_items.is_empty() {
            self.set_toast(ToastKind::Info, s.checksum.no_completed_selected);
            return;
        }

        if let Some(prev) = self.checksum_dialog.as_mut() {
            prev.cancel_running();
        }
        let mut state = ChecksumDialogState::from_items(completed_items);
        self.start_checksum_verification(ctx, &mut state);
        self.checksum_dialog = Some(state);
        self.request_checksum_dialog_focus();
        ctx.request_repaint();
    }

    pub(super) fn request_checksum_dialog_focus(&mut self) {
        self.focus_checksum_dialog_frames = 2;
    }

    pub(super) fn start_checksum_verification(
        &self,
        ctx: &egui::Context,
        state: &mut ChecksumDialogState,
    ) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (cancel_flag, targets) = state.prepare_for_run(rx);
        self.spawn_checksum_worker(ctx, cancel_flag, targets, tx);
    }

    pub(super) fn start_single_item_checksum_verification(
        &self,
        ctx: &egui::Context,
        state: &mut ChecksumDialogState,
        id: DownloadId,
        algorithm: ChecksumAlgorithm,
    ) {
        let (tx, rx) = mpsc::unbounded_channel();
        let Some((cancel_flag, target)) = state.prepare_for_single_item_run(id, algorithm, rx)
        else {
            return;
        };
        self.spawn_checksum_worker(ctx, cancel_flag, vec![target], tx);
    }

    fn spawn_checksum_worker(
        &self,
        ctx: &egui::Context,
        cancel_flag: Arc<AtomicBool>,
        targets: Vec<(DownloadId, PathBuf, ChecksumAlgorithm)>,
        tx: mpsc::UnboundedSender<ChecksumWorkerEvent>,
    ) {
        let repaint_ctx = ctx.clone();

        self.rt.spawn(async move {
            for (id, path, algorithm) in targets {
                if cancel_flag.load(Ordering::Relaxed) {
                    let _ = tx.send(ChecksumWorkerEvent::Canceled { id });
                    break;
                }

                let tx_prog = tx.clone();
                let ctx_prog = repaint_ctx.clone();
                let res = compute_file_checksum(&path, algorithm, &cancel_flag, |progress| {
                    let _ = tx_prog.send(ChecksumWorkerEvent::Progress { id, progress });
                    ctx_prog.request_repaint();
                })
                .await;

                match res {
                    Ok(checksum) => {
                        let _ = tx.send(ChecksumWorkerEvent::Completed { id, checksum });
                    }
                    Err(ChecksumError::FileMissing(_)) => {
                        let _ = tx.send(ChecksumWorkerEvent::MissingFile { id });
                    }
                    Err(ChecksumError::Canceled) => {
                        let _ = tx.send(ChecksumWorkerEvent::Canceled { id });
                        repaint_ctx.request_repaint();
                        break;
                    }
                    Err(ChecksumError::Io(e)) => {
                        let _ = tx.send(ChecksumWorkerEvent::Error {
                            id,
                            message: e.to_string(),
                        });
                    }
                }
                repaint_ctx.request_repaint();
            }

            let _ = tx.send(ChecksumWorkerEvent::BatchFinished);
            repaint_ctx.request_repaint();
        });
    }

    pub(super) fn save_expected_checksum(
        &mut self,
        ctx: &egui::Context,
        item: &mut ChecksumItemState,
    ) {
        let s = self.strings;
        let normalized = match item.normalized_expected() {
            Ok(val) => val,
            Err(_) => {
                item.save_error = Some(s.checksum.err_invalid_expected.to_string());
                return;
            }
        };

        match self.rt.block_on(
            self.manager
                .update_file_checksum(item.id, normalized.clone()),
        ) {
            Ok(_) => {
                item.saved_checksum = normalized.clone();
                item.expected_input = normalized.clone().unwrap_or_default();
                item.save_error = None;
                item.reevaluate_match();
                if normalized.is_some() {
                    self.set_toast(ToastKind::Success, s.toast.checksum_saved);
                } else {
                    self.set_toast(ToastKind::Success, s.toast.checksum_cleared);
                }
                ctx.request_repaint();
            }
            Err(e) => {
                tracing::warn!(
                    download_id = item.id,
                    "Failed to save expected checksum: {e}"
                );
                let msg = s.fmt_checksum_save_failed(&e.to_string());
                item.save_error = Some(msg.clone());
                self.set_toast(ToastKind::Error, msg);
            }
        }
    }
}
