//! Multi-connection HTTP download job with dynamic part splitting, resume, retry,
//! ETag/length validation, and global/per-download speed limiting.
//!
//! Mirrors Kotlin `HttpDownloadJob.kt` and `HttpPartDownloader.kt`.

mod part_worker;
mod pool;
mod prepare;

use self::pool::{clone_parts_snapshot, run_part_pool, RangedPartState};
use self::prepare::{
    create_initial_parts_if_empty, handle_retry_or_fail, prepare_destination_file,
    validate_probe_response,
};
use crate::destination::SimpleDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{parse_last_modified_ms, HttpDownloaderClient, RequestCredentials};
use crate::job::{DownloadJob, JobContext, JobEvent};
use crate::job_common::{
    cleanup_destination, mark_job_failed, mark_job_paused, pause_job_teardown,
    persist_item_and_parts, set_file_mtime,
};
use crate::monitor::{JobProgressSnapshot, UiPart};
use abdm_core::{
    DownloadId, DownloadItem, DownloadJobExtraConfig, DownloadJobStatus, DownloadStatus,
    HttpDownloadItem, Parts, SpeedLimiter, LENGTH_UNKNOWN,
};
use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const AUTO_SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// Multi-connection HTTP download job.
pub struct HttpDownloadJob {
    id: DownloadId,
    item: Arc<RwLock<HttpDownloadItem>>,
    ctx: JobContext,
    client: HttpDownloaderClient,
    destination: Arc<RwLock<SimpleDownloadDestination>>,
    parts: Arc<RwLock<Vec<Arc<RangedPartState>>>>,
    status: Arc<RwLock<DownloadJobStatus>>,
    supports_concurrent: Arc<RwLock<Option<bool>>>,
    strict_download: Arc<AtomicBool>,
    is_active: Arc<AtomicBool>,
    booted: Arc<AtomicBool>,
    job_limiter: SpeedLimiter,
    cancel_token: Arc<Mutex<Option<CancellationToken>>>,
    coordinator_handle: Arc<AsyncMutex<Option<JoinHandle<()>>>>,
    save_lock: Arc<AsyncMutex<()>>,
    max_retries_override: Arc<RwLock<Option<u32>>>,
    retry_delay_override: Arc<RwLock<Option<Duration>>>,
    split_count: Arc<AtomicUsize>,
}

impl HttpDownloadJob {
    pub fn new(item: HttpDownloadItem, ctx: JobContext, client: HttpDownloaderClient) -> Self {
        let settings = ctx.settings();
        let output_file = PathBuf::from(&item.folder).join(&item.name);
        let destination = SimpleDownloadDestination::new(
            output_file,
            item.id,
            settings.append_extension_to_incomplete_downloads,
            settings.use_sparse_file_allocation,
        );
        let job_limiter = SpeedLimiter::new(item.speed_limit);

        Self {
            id: item.id,
            item: Arc::new(RwLock::new(item)),
            ctx,
            client,
            destination: Arc::new(RwLock::new(destination)),
            parts: Arc::new(RwLock::new(Vec::new())),
            status: Arc::new(RwLock::new(DownloadJobStatus::Idle)),
            supports_concurrent: Arc::new(RwLock::new(None)),
            strict_download: Arc::new(AtomicBool::new(true)),
            is_active: Arc::new(AtomicBool::new(false)),
            booted: Arc::new(AtomicBool::new(false)),
            job_limiter,
            cancel_token: Arc::new(Mutex::new(None)),
            coordinator_handle: Arc::new(AsyncMutex::new(None)),
            save_lock: Arc::new(AsyncMutex::new(())),
            max_retries_override: Arc::new(RwLock::new(None)),
            retry_delay_override: Arc::new(RwLock::new(None)),
            split_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn split_count(&self) -> usize {
        self.split_count.load(Ordering::Relaxed)
    }

    pub fn set_max_retries(&self, max_retries: Option<u32>) {
        *self.max_retries_override.write() = max_retries;
    }

    pub fn set_retry_base_delay(&self, delay: Option<Duration>) {
        *self.retry_delay_override.write() = delay;
    }

    fn effective_min_part_size(&self) -> i64 {
        self.ctx.settings().min_part_size.max(1) as i64
    }

    fn effective_max_retries(&self) -> u32 {
        self.max_retries_override
            .read()
            .unwrap_or_else(|| self.ctx.settings().max_download_retry_count)
    }

    fn effective_retry_base_delay(&self) -> Duration {
        self.retry_delay_override
            .read()
            .unwrap_or(self.ctx.retry_base_delay)
    }

    fn rebuild_destination(&self) {
        let settings = self.ctx.settings();
        let item = self.item.read();
        let output_file = PathBuf::from(&item.folder).join(&item.name);
        let new_dest = SimpleDownloadDestination::new(
            output_file,
            self.id,
            settings.append_extension_to_incomplete_downloads,
            settings.use_sparse_file_allocation,
        );
        new_dest.set_expected_size(item.content_length);
        *self.destination.write() = new_dest;
    }

    async fn persist_state_inner(
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        item: &RwLock<HttpDownloadItem>,
        parts: &RwLock<Vec<Arc<RangedPartState>>>,
        dest: &Arc<RwLock<SimpleDownloadDestination>>,
        id: DownloadId,
        flush_file: bool,
    ) -> EngineResult<()> {
        if flush_file {
            let dest_clone = Arc::clone(dest);
            let flush_res = tokio::task::spawn_blocking(move || dest_clone.read().flush()).await;
            match flush_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    tracing::warn!(
                        download_id = id,
                        "Failed to flush download file before saving state: {e}"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        download_id = id,
                        "Flush task panicked before saving state: {e}"
                    );
                }
            }
        }
        let item_snap = DownloadItem::Http(item.read().clone());
        let parts_snap = Parts::Ranged {
            list: clone_parts_snapshot(parts),
        };
        persist_item_and_parts(ctx, save_lock, id, item_snap, parts_snap).await
    }

    async fn persist_periodic_if_changed(
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        item: &RwLock<HttpDownloadItem>,
        parts: &RwLock<Vec<Arc<RangedPartState>>>,
        id: DownloadId,
        last_saved: &mut Option<(HttpDownloadItem, Vec<abdm_core::RangedPart>)>,
    ) -> EngineResult<bool> {
        let item_snap = item.read().clone();
        let parts_snap = clone_parts_snapshot(parts);
        if let Some((prev_item, prev_parts)) = last_saved.as_ref() {
            if prev_item == &item_snap && prev_parts == &parts_snap {
                return Ok(false);
            }
        }
        persist_item_and_parts(
            ctx,
            save_lock,
            id,
            DownloadItem::Http(item_snap.clone()),
            Parts::Ranged {
                list: parts_snap.clone(),
            },
        )
        .await?;
        *last_saved = Some((item_snap, parts_snap));
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_coordinator(
        id: DownloadId,
        item: Arc<RwLock<HttpDownloadItem>>,
        ctx: JobContext,
        client: HttpDownloaderClient,
        destination: Arc<RwLock<SimpleDownloadDestination>>,
        parts: Arc<RwLock<Vec<Arc<RangedPartState>>>>,
        status: Arc<RwLock<DownloadJobStatus>>,
        supports_concurrent: Arc<RwLock<Option<bool>>>,
        strict_download: Arc<AtomicBool>,
        is_active: Arc<AtomicBool>,
        job_limiter: SpeedLimiter,
        save_lock: Arc<AsyncMutex<()>>,
        cancel: CancellationToken,
        max_retries: u32,
        retry_base_delay: Duration,
        split_count: Arc<AtomicUsize>,
    ) {
        let mut failed_tries: u32 = 0;
        let mut downloaded_before_retry: i64 = parts
            .read()
            .iter()
            .map(|p| p.snapshot_part().how_much_proceed())
            .sum();

        loop {
            if cancel.is_cancelled() {
                Self::finish_paused(
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            let already_all_done = {
                let ps = parts.read();
                !ps.is_empty() && ps.iter().all(|p| p.is_completed())
            };
            if already_all_done {
                Self::finish_completed(
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            *status.write() = DownloadJobStatus::Resuming;
            let _ = ctx
                .event_tx
                .send(JobEvent::Starting(DownloadItem::Http(item.read().clone())));

            let creds = RequestCredentials::from_http_creds(&item.read().credentials());
            let probe_res = tokio::select! {
                () = cancel.cancelled() => Err(EngineError::Cancelled),
                res = client.probe(&creds) => res,
            };

            let probe_info = match probe_res {
                Ok(info) => info,
                Err(EngineError::Cancelled) => {
                    Self::finish_paused(
                        &item,
                        &status,
                        &is_active,
                        &ctx,
                        &save_lock,
                        &parts,
                        &destination,
                        id,
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    if handle_retry_or_fail(
                        &e,
                        id,
                        &mut failed_tries,
                        &mut downloaded_before_retry,
                        max_retries,
                        retry_base_delay,
                        &parts,
                        &status,
                        &cancel,
                    )
                    .await
                    {
                        continue;
                    }
                    Self::finish_failed(
                        e,
                        &item,
                        &status,
                        &is_active,
                        &ctx,
                        &save_lock,
                        &parts,
                        &destination,
                        id,
                    )
                    .await;
                    return;
                }
            };

            if let Err(e) =
                validate_probe_response(&item, &supports_concurrent, &strict_download, &probe_info)
            {
                if e.is_critical_validation()
                    || !handle_retry_or_fail(
                        &e,
                        id,
                        &mut failed_tries,
                        &mut downloaded_before_retry,
                        max_retries,
                        retry_base_delay,
                        &parts,
                        &status,
                        &cancel,
                    )
                    .await
                {
                    Self::finish_failed(
                        e,
                        &item,
                        &status,
                        &is_active,
                        &ctx,
                        &save_lock,
                        &parts,
                        &destination,
                        id,
                    )
                    .await;
                    return;
                }
                continue;
            }

            let server_last_modified = probe_info
                .last_modified
                .as_deref()
                .and_then(parse_last_modified_ms);
            let content_len = item.read().content_length;
            let concurrent_ok = supports_concurrent.read().unwrap_or(false);
            let strict = strict_download.load(Ordering::Acquire);
            let settings = ctx.settings();
            let max_threads = item
                .read()
                .preferred_connection_count
                .unwrap_or(settings.default_thread_count)
                .max(1) as i64;

            if let Err(e) = create_initial_parts_if_empty(
                &parts,
                content_len,
                concurrent_ok,
                settings.min_part_size.max(1) as i64,
                max_threads,
            ) {
                Self::finish_failed(
                    e,
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            if let Err(e) = prepare_destination_file(
                &destination,
                &status,
                &parts,
                content_len,
                concurrent_ok,
                strict,
            )
            .await
            {
                Self::finish_failed(
                    e,
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            if content_len == 0 {
                let _ = Self::persist_state_inner(
                    &ctx,
                    &save_lock,
                    &item,
                    &parts,
                    &destination,
                    id,
                    true,
                )
                .await;
                Self::finish_completed(
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            {
                let mut it = item.write();
                it.status = DownloadStatus::Downloading;
                if it.start_time.is_none() {
                    it.start_time = Some(chrono::Utc::now().timestamp_millis());
                }
            }
            *status.write() = DownloadJobStatus::Downloading;
            let _ =
                Self::persist_state_inner(&ctx, &save_lock, &item, &parts, &destination, id, true)
                    .await;
            let initial_saved_snapshot = Some((item.read().clone(), clone_parts_snapshot(&parts)));
            let _ = ctx
                .event_tx
                .send(JobEvent::Started(DownloadItem::Http(item.read().clone())));

            let auto_save_cancel = cancel.child_token();
            let auto_save_handle = {
                let (ctx, save_lock, item, parts, token) = (
                    ctx.clone(),
                    Arc::clone(&save_lock),
                    Arc::clone(&item),
                    Arc::clone(&parts),
                    auto_save_cancel.clone(),
                );
                tokio::spawn(async move {
                    let mut last_saved = initial_saved_snapshot;
                    let mut interval = tokio::time::interval(AUTO_SAVE_INTERVAL);
                    interval.tick().await;
                    loop {
                        tokio::select! {
                            () = token.cancelled() => break,
                            _ = interval.tick() => {
                                let _ = Self::persist_periodic_if_changed(
                                    &ctx,
                                    &save_lock,
                                    &item,
                                    &parts,
                                    id,
                                    &mut last_saved,
                                )
                                .await;
                            }
                        }
                    }
                })
            };

            let if_range = item
                .read()
                .server_etag
                .clone()
                .or_else(|| probe_info.last_modified.clone());
            let download_res = run_part_pool(
                &item,
                &ctx,
                &client,
                &destination,
                &parts,
                concurrent_ok,
                strict,
                if_range,
                &job_limiter,
                &cancel,
                retry_base_delay,
                &split_count,
            )
            .await;

            auto_save_cancel.cancel();
            let _ = auto_save_handle.await;

            if cancel.is_cancelled() {
                Self::finish_paused(
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &parts,
                    &destination,
                    id,
                )
                .await;
                return;
            }

            match download_res {
                Ok(()) => {
                    if ctx.settings().use_server_last_modified_time {
                        if let Some(ts_ms) = server_last_modified {
                            let target = destination.read().write_file();
                            if let Err(e) = set_file_mtime(&target, ts_ms) {
                                tracing::warn!(
                                    download_id = id,
                                    path = %target.display(),
                                    "Failed to apply server Last-Modified time: {e}"
                                );
                            }
                        }
                    }
                    Self::finish_completed(
                        &item,
                        &status,
                        &is_active,
                        &ctx,
                        &save_lock,
                        &parts,
                        &destination,
                        id,
                    )
                    .await;
                    return;
                }
                Err(EngineError::Cancelled) => {
                    Self::finish_paused(
                        &item,
                        &status,
                        &is_active,
                        &ctx,
                        &save_lock,
                        &parts,
                        &destination,
                        id,
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    if e.is_critical_validation()
                        || !handle_retry_or_fail(
                            &e,
                            id,
                            &mut failed_tries,
                            &mut downloaded_before_retry,
                            max_retries,
                            retry_base_delay,
                            &parts,
                            &status,
                            &cancel,
                        )
                        .await
                    {
                        Self::finish_failed(
                            e,
                            &item,
                            &status,
                            &is_active,
                            &ctx,
                            &save_lock,
                            &parts,
                            &destination,
                            id,
                        )
                        .await;
                        return;
                    }
                    let _ = Self::persist_state_inner(
                        &ctx,
                        &save_lock,
                        &item,
                        &parts,
                        &destination,
                        id,
                        true,
                    )
                    .await;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_paused(
        item: &RwLock<HttpDownloadItem>,
        status: &RwLock<DownloadJobStatus>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        parts: &RwLock<Vec<Arc<RangedPartState>>>,
        dest: &Arc<RwLock<SimpleDownloadDestination>>,
        id: DownloadId,
    ) {
        let dest_clone = Arc::clone(dest);
        let _ = tokio::task::spawn_blocking(move || dest_clone.read().close_handle()).await;
        mark_job_paused(
            status,
            is_active,
            ctx,
            || {
                let mut it = item.write();
                if it.status != DownloadStatus::Completed {
                    it.status = DownloadStatus::Paused;
                }
                DownloadItem::Http(it.clone())
            },
            Self::persist_state_inner(ctx, save_lock, item, parts, dest, id, true),
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_failed(
        err: EngineError,
        item: &RwLock<HttpDownloadItem>,
        status: &RwLock<DownloadJobStatus>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        parts: &RwLock<Vec<Arc<RangedPartState>>>,
        dest: &Arc<RwLock<SimpleDownloadDestination>>,
        id: DownloadId,
    ) {
        let dest_clone = Arc::clone(dest);
        let _ = tokio::task::spawn_blocking(move || dest_clone.read().close_handle()).await;
        mark_job_failed(
            err,
            status,
            is_active,
            ctx,
            || {
                let mut it = item.write();
                it.status = DownloadStatus::Error;
                DownloadItem::Http(it.clone())
            },
            Self::persist_state_inner(ctx, save_lock, item, parts, dest, id, true),
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_completed(
        item: &RwLock<HttpDownloadItem>,
        status: &Arc<RwLock<DownloadJobStatus>>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        parts: &RwLock<Vec<Arc<RangedPartState>>>,
        dest: &Arc<RwLock<SimpleDownloadDestination>>,
        id: DownloadId,
    ) {
        let dest_clone = Arc::clone(dest);
        let status_clone = Arc::clone(status);
        let finalize_res = tokio::task::spawn_blocking(move || {
            *status_clone.write() = DownloadJobStatus::PreparingFile { percent: Some(100) };
            dest_clone.read().finalize()
        })
        .await
        .map_err(|e| EngineError::Other(e.to_string()))
        .and_then(|r| r);

        if let Err(e) = finalize_res {
            Self::finish_failed(e, item, status, is_active, ctx, save_lock, parts, dest, id).await;
            return;
        }

        {
            let mut it = item.write();
            if it.content_length == LENGTH_UNKNOWN {
                let total: i64 = parts
                    .read()
                    .iter()
                    .map(|p| p.snapshot_part().how_much_proceed())
                    .sum();
                it.content_length = total;
            }
            it.status = DownloadStatus::Completed;
            it.complete_time = Some(chrono::Utc::now().timestamp_millis());
        }

        *status.write() = DownloadJobStatus::Finished;
        is_active.store(false, Ordering::Release);
        if let Err(e) = Self::persist_state_inner(ctx, save_lock, item, parts, dest, id, true).await
        {
            tracing::error!(
                download_id = id,
                error = %e,
                "Failed to persist completed download state"
            );
        }
        let _ = ctx
            .event_tx
            .send(JobEvent::Completed(DownloadItem::Http(item.read().clone())));
    }
}

#[async_trait]
impl DownloadJob for HttpDownloadJob {
    fn id(&self) -> DownloadId {
        self.id
    }

    fn download_item(&self) -> DownloadItem {
        DownloadItem::Http(self.item.read().clone())
    }

    fn status(&self) -> DownloadJobStatus {
        self.status.read().clone()
    }

    fn downloaded_bytes(&self) -> i64 {
        self.parts
            .read()
            .iter()
            .map(|p| p.snapshot_part().how_much_proceed())
            .sum()
    }

    fn progress_snapshot(&self) -> JobProgressSnapshot {
        let item = self.download_item();
        let total_len = item.content_length();
        let parts_ui: Vec<UiPart> = self
            .parts
            .read()
            .iter()
            .map(|p| UiPart::from_ranged(&p.snapshot_part(), p.snapshot_status(), total_len))
            .collect();
        let downloaded_bytes = parts_ui.iter().map(|p| p.how_much_proceed).sum();

        JobProgressSnapshot {
            item,
            status: self.status(),
            downloaded_bytes,
            support_resume: *self.supports_concurrent.read(),
            parts: parts_ui,
            is_hls: false,
            duration: None,
            total_segments: 0,
            completed_segments: 0,
        }
    }

    fn output_file(&self) -> PathBuf {
        self.destination.read().output_file()
    }

    async fn boot(&self) -> EngineResult<()> {
        if self.booted.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        self.rebuild_destination();
        let min_part_size = self.effective_min_part_size();
        if let Some(Parts::Ranged { list }) = self.ctx.part_storage.get_parts(self.id).await? {
            let count = list.len();
            *self.parts.write() = list
                .into_iter()
                .map(|p| Arc::new(RangedPartState::new(p, min_part_size)))
                .collect();
            if count >= 2 {
                *self.supports_concurrent.write() = Some(true);
            }
        }
        Ok(())
    }

    async fn boot_new(&self) -> EngineResult<()> {
        if self.booted.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        self.rebuild_destination();
        Ok(())
    }

    async fn resume(&self) -> EngineResult<()> {
        self.boot().await?;
        if self.is_active.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let token = CancellationToken::new();
        *self.cancel_token.lock() = Some(token.clone());

        let (
            item,
            ctx,
            client,
            dest,
            parts,
            status,
            supports_concurrent,
            strict,
            is_active,
            save_lock,
            split_count,
        ) = (
            Arc::clone(&self.item),
            self.ctx.clone(),
            self.client.clone(),
            Arc::clone(&self.destination),
            Arc::clone(&self.parts),
            Arc::clone(&self.status),
            Arc::clone(&self.supports_concurrent),
            Arc::clone(&self.strict_download),
            Arc::clone(&self.is_active),
            Arc::clone(&self.save_lock),
            Arc::clone(&self.split_count),
        );
        *status.write() = DownloadJobStatus::Resuming;
        let job_limiter = self.job_limiter.clone();
        let (id, max_retries, retry_base_delay) = (
            self.id,
            self.effective_max_retries(),
            self.effective_retry_base_delay(),
        );

        let handle = tokio::spawn(async move {
            Self::run_coordinator(
                id,
                item,
                ctx,
                client,
                dest,
                parts,
                status,
                supports_concurrent,
                strict,
                is_active,
                job_limiter,
                save_lock,
                token,
                max_retries,
                retry_base_delay,
                split_count,
            )
            .await;
        });

        *self.coordinator_handle.lock().await = Some(handle);
        Ok(())
    }

    async fn pause(&self) -> EngineResult<()> {
        self.boot().await?;
        pause_job_teardown(
            &self.cancel_token,
            &self.coordinator_handle,
            &self.is_active,
            |update| update(&mut self.item.write().status),
        )
        .await;
        let dest_clone = Arc::clone(&self.destination);
        let _ = tokio::task::spawn_blocking(move || dest_clone.read().close_handle()).await;
        let _ = self.save_state().await;
        Ok(())
    }

    async fn reset(&self) -> EngineResult<()> {
        self.pause().await?;
        self.destination.read().cleanup_junk();
        self.parts.write().clear();
        {
            let mut it = self.item.write();
            it.content_length = LENGTH_UNKNOWN;
            it.server_etag = None;
            it.status = DownloadStatus::Added;
            it.start_time = None;
            it.complete_time = None;
        }
        *self.supports_concurrent.write() = None;
        self.strict_download.store(true, Ordering::Release);
        *self.status.write() = DownloadJobStatus::Idle;
        self.split_count.store(0, Ordering::Relaxed);
        self.save_state().await?;
        let _ = self
            .ctx
            .event_tx
            .send(JobEvent::Changed(self.download_item()));
        Ok(())
    }

    async fn on_removed(&self, remove_output_file: bool) {
        let _ = self.pause().await;
        cleanup_destination(&self.destination, remove_output_file);
    }

    fn reload_settings(&self) {
        self.job_limiter
            .set_bytes_per_second(self.item.read().speed_limit);
    }

    async fn update_item(
        &self,
        updater: Box<dyn for<'a> FnOnce(&'a mut DownloadItem) + Send>,
        extra_config: Option<DownloadJobExtraConfig>,
    ) -> EngineResult<DownloadItem> {
        self.boot().await?;
        let prev_output = self.output_file();
        let was_active = self.is_active.load(Ordering::Acquire);

        let mut wrapped = DownloadItem::Http(self.item.read().clone());
        updater(&mut wrapped);
        let DownloadItem::Http(new_http) = wrapped else {
            return Err(EngineError::Other(
                "cannot change HTTP download item type to HLS".to_string(),
            ));
        };

        let new_output = PathBuf::from(&new_http.folder).join(&new_http.name);
        let output_changed = prev_output != new_output;
        if output_changed && was_active {
            self.pause().await?;
        }
        if output_changed {
            self.destination.read().move_output(&new_output)?;
        }

        let speed_limit = new_http.speed_limit;
        let link_changed = self.item.read().link != new_http.link;
        *self.item.write() = new_http;
        if output_changed {
            self.rebuild_destination();
        }
        self.job_limiter.set_bytes_per_second(speed_limit);

        if let Some(cfg) = extra_config {
            self.apply_extra_config(cfg).await?;
        }
        self.save_state().await?;

        if link_changed && was_active {
            self.pause().await?;
            self.resume().await?;
        }
        Ok(self.download_item())
    }

    async fn apply_extra_config(&self, _extra_config: DownloadJobExtraConfig) -> EngineResult<()> {
        Ok(())
    }

    fn current_parts(&self) -> Parts {
        Parts::Ranged {
            list: clone_parts_snapshot(&self.parts),
        }
    }

    async fn save_state(&self) -> EngineResult<()> {
        Self::persist_state_inner(
            &self.ctx,
            &self.save_lock,
            &self.item,
            &self.parts,
            &self.destination,
            self.id,
            true,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::{
        DownloadListStorage, DownloadSettings, HttpDownloadCredentials, PartListStorage, RangedPart,
    };
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::mpsc;

    struct CountingDownloadStorage {
        updates: AtomicUsize,
    }

    #[async_trait]
    impl DownloadListStorage for CountingDownloadStorage {
        async fn get_all(&self) -> abdm_core::Result<Vec<DownloadItem>> {
            Ok(Vec::new())
        }
        async fn get_by_id(&self, _id: DownloadId) -> abdm_core::Result<Option<DownloadItem>> {
            Ok(None)
        }
        async fn add(&self, _item: &DownloadItem) -> abdm_core::Result<()> {
            Ok(())
        }
        async fn update(&self, _item: &DownloadItem) -> abdm_core::Result<()> {
            self.updates.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        async fn remove_by_id(&self, _id: DownloadId) -> abdm_core::Result<()> {
            Ok(())
        }
        async fn get_last_id(&self) -> abdm_core::Result<DownloadId> {
            Ok(0)
        }
        async fn next_id(&self) -> abdm_core::Result<DownloadId> {
            Ok(1)
        }
    }

    struct CountingPartStorage {
        writes: AtomicUsize,
    }

    #[async_trait]
    impl PartListStorage for CountingPartStorage {
        async fn get_parts(&self, _id: DownloadId) -> abdm_core::Result<Option<Parts>> {
            Ok(None)
        }
        async fn set_parts(&self, _id: DownloadId, _parts: &Parts) -> abdm_core::Result<()> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        async fn remove_parts(&self, _id: DownloadId) -> abdm_core::Result<()> {
            Ok(())
        }
        async fn clear(&self) -> abdm_core::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn persist_periodic_if_changed_skips_unchanged_ticks_and_writes_on_progress() {
        let dl_store = Arc::new(CountingDownloadStorage {
            updates: AtomicUsize::new(0),
        });
        let part_store = Arc::new(CountingPartStorage {
            writes: AtomicUsize::new(0),
        });
        let (tx, _rx) = mpsc::unbounded_channel();
        let ctx = JobContext {
            download_storage: dl_store.clone(),
            part_storage: part_store.clone(),
            global_speed_limiter: SpeedLimiter::new(0),
            download_data_folder: PathBuf::from("."),
            settings: Arc::new(RwLock::new(DownloadSettings::default())),
            retry_base_delay: Duration::from_millis(10),
            event_tx: tx,
        };
        let save_lock = AsyncMutex::new(());
        let item = RwLock::new(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new("https://example.com/file.bin"),
            7,
            ".",
            "file.bin",
        ));
        let part = Arc::new(RangedPartState::new(RangedPart::new(0, Some(999)), 1024));
        let parts = RwLock::new(vec![Arc::clone(&part)]);

        let mut last_saved = Some((item.read().clone(), clone_parts_snapshot(&parts)));

        // Unchanged tick must skip both item and part writes.
        let saved = HttpDownloadJob::persist_periodic_if_changed(
            &ctx,
            &save_lock,
            &item,
            &parts,
            7,
            &mut last_saved,
        )
        .await
        .unwrap();
        assert!(!saved);
        assert_eq!(dl_store.updates.load(Ordering::SeqCst), 0);
        assert_eq!(part_store.writes.load(Ordering::SeqCst), 0);

        // Advancing part progress triggers exactly one metadata write.
        part.split.advance_current(256);
        let saved = HttpDownloadJob::persist_periodic_if_changed(
            &ctx,
            &save_lock,
            &item,
            &parts,
            7,
            &mut last_saved,
        )
        .await
        .unwrap();
        assert!(saved);
        assert_eq!(dl_store.updates.load(Ordering::SeqCst), 1);
        assert_eq!(part_store.writes.load(Ordering::SeqCst), 1);

        // Subsequent unchanged tick is skipped again.
        let saved = HttpDownloadJob::persist_periodic_if_changed(
            &ctx,
            &save_lock,
            &item,
            &parts,
            7,
            &mut last_saved,
        )
        .await
        .unwrap();
        assert!(!saved);
        assert_eq!(dl_store.updates.load(Ordering::SeqCst), 1);
        assert_eq!(part_store.writes.load(Ordering::SeqCst), 1);
    }
}
