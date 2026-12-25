use std::sync::Arc;

use abdm_core::{
    expand_path_vars, extract_file_name_from_url, normalize_checksum_input,
    sanitize_windows_filename, DownloadItemContext, NewDownloadItemProps, DEFAULT_QUEUE_ID,
};
use abdm_engine::RequestCredentials;
use tokio::sync::mpsc;

use super::super::{AbdmApp, StartToastMessages, ToastKind};
use super::build::{build_download_item, DownloadBuildSpec};
use super::model::{AddAction, AddDialogState, BatchAddResult, ProbeResult};

impl AbdmApp {
    pub(super) fn start_probe(&self, ctx: &egui::Context, state: &mut AddDialogState) {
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

    pub(super) fn submit_add_download(&mut self, state: &AddDialogState, action: AddAction) {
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
        let file_checksum = normalize_checksum_input(&state.file_checksum)
            .ok()
            .flatten();
        let item = build_download_item(DownloadBuildSpec {
            url,
            folder: &folder,
            file_name: &file_name,
            headers: state.parsed_headers(),
            download_page,
            file_checksum,
            is_hls: state.is_hls,
            threads: state.threads_manual.then_some(state.threads),
            speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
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
                    self.spawn_start(
                        id,
                        Some(StartToastMessages {
                            started: s.fmt_started_item(&file_name),
                            waiting: s.fmt_waiting_item(&file_name),
                        }),
                    );
                    if self.settings.show_download_progress_dialog {
                        self.open_progress_windows.insert(id);
                        self.pending_progress_opens
                            .insert(id, std::time::Instant::now());
                    }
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

    pub(super) fn submit_batch_add_downloads(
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
                    file_checksum: None,
                    is_hls: row.is_hls,
                    threads: state.threads_manual.then_some(state.threads),
                    speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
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
            let mut start_failed = 0usize;
            let mut waiting = 0usize;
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
                            match mgr.start(id).await {
                                Ok(()) => {
                                    if mgr.is_waiting(id) {
                                        waiting += 1;
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        download_id = id,
                                        "Failed to start batch download: {e}"
                                    );
                                    start_failed += 1;
                                    if first_error.is_none() {
                                        first_error = Some(e.to_string());
                                    }
                                }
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
                start_failed,
                waiting,
                first_error,
            });
            repaint_ctx.request_repaint();
        });
    }
}
