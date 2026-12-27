mod state;
#[cfg(test)]
mod tests;
mod view;

use std::sync::Arc;

use abdm_core::{validate_http_url, DownloadId, DownloadStatus};
use abdm_engine::RequestCredentials;
use tokio::sync::mpsc;

use super::add_download_dialog::{centered_dialog_position, ProbeResult};
use super::{AbdmApp, StartToastMessages, ToastKind};
pub(super) use state::EditDialogState;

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

pub(super) fn non_empty_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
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

    fn start_edit_probe(&self, ctx: &egui::Context, state: &mut EditDialogState) {
        let headers = state.parsed_headers();
        let creds = RequestCredentials {
            link: state.url.trim().to_string(),
            headers: (!headers.is_empty()).then_some(headers),
            username: non_empty_trimmed(&state.username),
            password: non_empty_trimmed(&state.password),
            download_page: non_empty_trimmed(&state.download_page)
                .filter(|p| !p.chars().any(char::is_control) && validate_http_url(p).is_ok()),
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
        let file_checksum = state.normalized_file_checksum();
        let threads = state.parsed_threads();
        let speed_limit = state.speed_limit_bytes();
        let id = state.id;

        if let Err(e) = creds.validate() {
            self.set_toast(ToastKind::Error, s.fmt_edit_save_failed(&e.to_string()));
            return;
        }

        let result = self.rt.block_on(self.manager.change_config(
            id,
            None,
            Box::new(move |item| {
                item.apply_credentials(creds);
                item.set_preferred_connection_count(threads);
                item.set_speed_limit(speed_limit);
                item.set_file_checksum(file_checksum);
            }),
        ));

        match result {
            Ok(updated) => {
                let already_active = self
                    .manager
                    .get_job_status(id)
                    .is_some_and(|st| st.is_active());
                if resume_after && !already_active {
                    self.spawn_resume(
                        id,
                        Some(StartToastMessages {
                            started: s.fmt_edit_saved_and_resumed(updated.name()),
                            waiting: s.fmt_edit_saved_and_waiting(updated.name()),
                        }),
                    );
                } else {
                    self.set_toast(ToastKind::Success, s.fmt_edit_saved(updated.name()));
                }
                self.rows_cache.mark_dirty();
                self.refresh_snapshot_now();
                ctx.request_repaint();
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
