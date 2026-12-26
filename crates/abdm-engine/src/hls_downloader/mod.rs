//! HLS (`.m3u8`) download job supporting master playlist variant selection,
//! `#EXT-X-MAP`, encryption detection, concurrent segment downloads,
//! pause/resume/retry, and clean segment assembly.
//!
//! Mirrors Kotlin `HLSDownloadJob.kt` and `HLSPartDownloader.kt`.

mod prepare;
mod segment_worker;

use self::prepare::{
    build_segments_from_playlist, fetch_media_playlist, revalidate_existing_segments,
};
use self::segment_worker::{download_single_segment, SegmentRuntime};
use crate::destination::SegmentedDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use crate::job::{DownloadJob, JobContext, JobEvent};
use crate::job_common::{
    cleanup_destination, mark_job_failed, mark_job_paused, pause_job_teardown,
    persist_item_and_parts,
};
use crate::monitor::{JobProgressSnapshot, UiPart};
use abdm_core::{
    DownloadId, DownloadItem, DownloadJobExtraConfig, DownloadJobStatus, DownloadStatus,
    HlsDownloadItem, MediaSegment, Parts, SpeedLimiter, LENGTH_UNKNOWN,
};
use async_trait::async_trait;
use parking_lot::{Mutex, RwLock};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// HLS download job fetching M3U8 segments concurrently into [`SegmentedDownloadDestination`].
pub struct HlsDownloadJob {
    id: DownloadId,
    item: Arc<RwLock<HlsDownloadItem>>,
    ctx: JobContext,
    client: HttpDownloaderClient,
    destination: Arc<RwLock<SegmentedDownloadDestination>>,
    segments: Arc<RwLock<Vec<Arc<SegmentRuntime>>>>,
    status: Arc<RwLock<DownloadJobStatus>>,
    is_active: Arc<AtomicBool>,
    booted: Arc<AtomicBool>,
    job_limiter: SpeedLimiter,
    cancel_token: Arc<Mutex<Option<CancellationToken>>>,
    coordinator_handle: Arc<AsyncMutex<Option<JoinHandle<()>>>>,
    save_lock: Arc<AsyncMutex<()>>,
}

impl HlsDownloadJob {
    pub fn new(item: HlsDownloadItem, ctx: JobContext, client: HttpDownloaderClient) -> Self {
        let temp_dir = ctx.download_data_folder.join(item.id.to_string());
        let output_file = PathBuf::from(&item.folder).join(&item.name);
        let destination = SegmentedDownloadDestination::new(temp_dir, output_file, false);
        let job_limiter = SpeedLimiter::new(item.speed_limit);

        Self {
            id: item.id,
            item: Arc::new(RwLock::new(item)),
            ctx,
            client,
            destination: Arc::new(RwLock::new(destination)),
            segments: Arc::new(RwLock::new(Vec::new())),
            status: Arc::new(RwLock::new(DownloadJobStatus::Idle)),
            is_active: Arc::new(AtomicBool::new(false)),
            booted: Arc::new(AtomicBool::new(false)),
            job_limiter,
            cancel_token: Arc::new(Mutex::new(None)),
            coordinator_handle: Arc::new(AsyncMutex::new(None)),
            save_lock: Arc::new(AsyncMutex::new(())),
        }
    }

    async fn persist_state_inner(
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        item: &RwLock<HlsDownloadItem>,
        segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
        id: DownloadId,
    ) -> EngineResult<()> {
        let item_snap = DownloadItem::Hls(item.read().clone());
        let seg_list: Vec<MediaSegment> = segments.read().iter().map(|s| s.snapshot()).collect();
        persist_item_and_parts(
            ctx,
            save_lock,
            id,
            item_snap,
            Parts::MediaSegments { list: seg_list },
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_coordinator(
        id: DownloadId,
        item: Arc<RwLock<HlsDownloadItem>>,
        ctx: JobContext,
        client: HttpDownloaderClient,
        destination: Arc<RwLock<SegmentedDownloadDestination>>,
        segments: Arc<RwLock<Vec<Arc<SegmentRuntime>>>>,
        status: Arc<RwLock<DownloadJobStatus>>,
        is_active: Arc<AtomicBool>,
        job_limiter: SpeedLimiter,
        save_lock: Arc<AsyncMutex<()>>,
        cancel: CancellationToken,
    ) {
        *status.write() = DownloadJobStatus::Resuming;
        let _ = ctx
            .event_tx
            .send(JobEvent::Starting(DownloadItem::Hls(item.read().clone())));

        if segments.read().is_empty() {
            let creds = RequestCredentials::from_hls_creds(&item.read().credentials());
            let (playlist_url, playlist) =
                match fetch_media_playlist(&client, &creds, &cancel).await {
                    Ok(pair) => pair,
                    Err(EngineError::Cancelled) => {
                        Self::finish_paused(
                            &item, &status, &is_active, &ctx, &save_lock, &segments, id,
                        )
                        .await;
                        return;
                    }
                    Err(e) => {
                        Self::finish_failed(
                            e, &item, &status, &is_active, &ctx, &save_lock, &segments, id,
                        )
                        .await;
                        return;
                    }
                };
            match build_segments_from_playlist(&playlist_url, &playlist) {
                Ok(list) => {
                    item.write().duration = Some(playlist.total_duration());
                    *segments.write() = list;
                }
                Err(e) => {
                    Self::finish_failed(
                        e, &item, &status, &is_active, &ctx, &save_lock, &segments, id,
                    )
                    .await;
                    return;
                }
            }
        } else {
            revalidate_existing_segments(&destination, &segments).await;
        }

        if segments.read().iter().all(|s| s.is_completed()) {
            Self::finish_completed(
                &item,
                &status,
                &is_active,
                &ctx,
                &save_lock,
                &segments,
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
        let _ = Self::persist_state_inner(&ctx, &save_lock, &item, &segments, id).await;
        let _ = ctx
            .event_tx
            .send(JobEvent::Started(DownloadItem::Hls(item.read().clone())));

        let pool_res = Self::run_segment_pool(
            &item,
            &ctx,
            &client,
            &destination,
            &segments,
            &job_limiter,
            &cancel,
        )
        .await;

        if cancel.is_cancelled() {
            Self::finish_paused(&item, &status, &is_active, &ctx, &save_lock, &segments, id).await;
            return;
        }
        match pool_res {
            Ok(()) => {
                Self::finish_completed(
                    &item,
                    &status,
                    &is_active,
                    &ctx,
                    &save_lock,
                    &segments,
                    &destination,
                    id,
                )
                .await;
            }
            Err(EngineError::Cancelled) => {
                Self::finish_paused(&item, &status, &is_active, &ctx, &save_lock, &segments, id)
                    .await;
            }
            Err(e) => {
                Self::finish_failed(
                    e, &item, &status, &is_active, &ctx, &save_lock, &segments, id,
                )
                .await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_segment_pool(
        item: &Arc<RwLock<HlsDownloadItem>>,
        ctx: &JobContext,
        client: &HttpDownloaderClient,
        destination: &Arc<RwLock<SegmentedDownloadDestination>>,
        segments: &Arc<RwLock<Vec<Arc<SegmentRuntime>>>>,
        job_limiter: &SpeedLimiter,
        cancel: &CancellationToken,
    ) -> EngineResult<()> {
        let base_creds = RequestCredentials::from_hls_creds(&item.read().credentials());
        let download_id = item.read().id;
        let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(i64, EngineResult<()>)>();
        let mut active_tasks: Vec<JoinHandle<()>> = Vec::new();
        let mut active_count: usize = 0;
        let mut first_error: Option<EngineError> = None;
        let pool_cancel = cancel.child_token();

        loop {
            if pool_cancel.is_cancelled() {
                break;
            }

            let desired_threads = item
                .read()
                .preferred_connection_count
                .unwrap_or_else(|| ctx.settings().default_thread_count)
                .max(1) as usize;

            while active_count < desired_threads && first_error.is_none() {
                let next_seg = {
                    let list = segments.read();
                    list.iter()
                        .find(|s| !s.active.load(Ordering::Acquire) && !s.is_completed())
                        .cloned()
                };
                let Some(seg_rt) = next_seg else {
                    break;
                };
                seg_rt.active.store(true, Ordering::Release);
                let seg_id = seg_rt.snapshot().segment_index;

                let mut seg_creds = base_creds.clone();
                seg_creds.link = seg_rt.snapshot().link;

                let (client, dest, global_limiter, job_limiter, token, retry_delay, tx) = (
                    client.clone(),
                    Arc::clone(destination),
                    ctx.global_speed_limiter.clone(),
                    job_limiter.clone(),
                    pool_cancel.clone(),
                    ctx.retry_base_delay,
                    done_tx.clone(),
                );

                active_count += 1;
                active_tasks.push(tokio::spawn(async move {
                    let res = download_single_segment(
                        download_id,
                        seg_rt,
                        seg_creds,
                        client,
                        dest,
                        global_limiter,
                        job_limiter,
                        token,
                        retry_delay,
                    )
                    .await;
                    let _ = tx.send((seg_id, res));
                }));
            }

            if active_count == 0 {
                break;
            }

            tokio::select! {
                () = pool_cancel.cancelled() => break,
                msg = done_rx.recv() => match msg {
                    Some((_id, Ok(()))) | Some((_id, Err(EngineError::Cancelled))) => {
                        active_count = active_count.saturating_sub(1);
                    }
                    Some((_id, Err(e))) => {
                        active_count = active_count.saturating_sub(1);
                        if first_error.is_none() {
                            first_error = Some(e);
                            pool_cancel.cancel();
                        }
                    }
                    None => break,
                }
            }
        }

        pool_cancel.cancel();
        for h in active_tasks {
            let _ = h.await;
        }

        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        if let Some(e) = first_error {
            return Err(e);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_paused(
        item: &RwLock<HlsDownloadItem>,
        status: &RwLock<DownloadJobStatus>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
        id: DownloadId,
    ) {
        mark_job_paused(
            status,
            is_active,
            ctx,
            || {
                let mut it = item.write();
                if it.status != DownloadStatus::Completed {
                    it.status = DownloadStatus::Paused;
                }
                DownloadItem::Hls(it.clone())
            },
            Self::persist_state_inner(ctx, save_lock, item, segments, id),
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_failed(
        err: EngineError,
        item: &RwLock<HlsDownloadItem>,
        status: &RwLock<DownloadJobStatus>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
        id: DownloadId,
    ) {
        mark_job_failed(
            err,
            status,
            is_active,
            ctx,
            || {
                let mut it = item.write();
                it.status = DownloadStatus::Error;
                DownloadItem::Hls(it.clone())
            },
            Self::persist_state_inner(ctx, save_lock, item, segments, id),
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_completed(
        item: &RwLock<HlsDownloadItem>,
        status: &Arc<RwLock<DownloadJobStatus>>,
        is_active: &AtomicBool,
        ctx: &JobContext,
        save_lock: &AsyncMutex<()>,
        segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
        destination: &Arc<RwLock<SegmentedDownloadDestination>>,
        id: DownloadId,
    ) {
        let mut ordered_ids: Vec<i64> = segments
            .read()
            .iter()
            .map(|s| s.snapshot().segment_index)
            .collect();
        ordered_ids.sort_unstable();

        let dest_ref = Arc::clone(destination);
        let status_ref = Arc::clone(status);
        let assemble_res = tokio::task::spawn_blocking(move || {
            dest_ref.read().assemble(&ordered_ids, |pct| {
                *status_ref.write() = DownloadJobStatus::PreparingFile { percent: pct };
            })
        })
        .await
        .map_err(|e| EngineError::Other(e.to_string()))
        .and_then(|r| r);

        match assemble_res {
            Ok(total_bytes) => {
                {
                    let mut it = item.write();
                    it.content_length = total_bytes as i64;
                    it.status = DownloadStatus::Completed;
                    it.complete_time = Some(chrono::Utc::now().timestamp_millis());
                }
                *status.write() = DownloadJobStatus::Finished;
                is_active.store(false, Ordering::Release);
                let _ = Self::persist_state_inner(ctx, save_lock, item, segments, id).await;
                let _ = ctx
                    .event_tx
                    .send(JobEvent::Completed(DownloadItem::Hls(item.read().clone())));
            }
            Err(e) => {
                Self::finish_failed(e, item, status, is_active, ctx, save_lock, segments, id).await;
            }
        }
    }
}

#[async_trait]
impl DownloadJob for HlsDownloadJob {
    fn id(&self) -> DownloadId {
        self.id
    }

    fn download_item(&self) -> DownloadItem {
        DownloadItem::Hls(self.item.read().clone())
    }

    fn status(&self) -> DownloadJobStatus {
        self.status.read().clone()
    }

    fn downloaded_bytes(&self) -> i64 {
        self.segments
            .read()
            .iter()
            .map(|s| {
                let seg = s.snapshot();
                if seg.is_completed {
                    seg.length.unwrap_or(seg.current)
                } else {
                    seg.current
                }
            })
            .sum()
    }

    fn progress_snapshot(&self) -> JobProgressSnapshot {
        let item = self.download_item();
        let segs = self.segments.read();
        let total = segs.len();
        let mut completed = 0usize;
        let mut ui_parts = Vec::with_capacity(total);
        for s in segs.iter() {
            let seg = s.snapshot();
            if seg.is_completed {
                completed += 1;
            }
            ui_parts.push(UiPart::from_segment(&seg, s.status(), total));
        }
        let downloaded_bytes = ui_parts.iter().map(|p| p.how_much_proceed).sum();

        JobProgressSnapshot {
            duration: match &item {
                DownloadItem::Hls(h) => h.duration,
                _ => None,
            },
            item,
            status: self.status(),
            downloaded_bytes,
            support_resume: Some(true),
            parts: ui_parts,
            is_hls: true,
            total_segments: total,
            completed_segments: completed,
        }
    }

    fn output_file(&self) -> PathBuf {
        self.destination.read().output_file()
    }

    async fn boot(&self) -> EngineResult<()> {
        if self.booted.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        if let Some(Parts::MediaSegments { list }) =
            self.ctx.part_storage.get_parts(self.id).await?
        {
            *self.segments.write() = list
                .into_iter()
                .map(|s| Arc::new(SegmentRuntime::new(s)))
                .collect();
        }
        Ok(())
    }

    async fn boot_new(&self) -> EngineResult<()> {
        if self.booted.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        Ok(())
    }

    async fn resume(&self) -> EngineResult<()> {
        self.boot().await?;
        if self.is_active.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let token = CancellationToken::new();
        *self.cancel_token.lock() = Some(token.clone());

        let (id, item, ctx, client, dest, segments, status, is_active, save_lock) = (
            self.id,
            Arc::clone(&self.item),
            self.ctx.clone(),
            self.client.clone(),
            Arc::clone(&self.destination),
            Arc::clone(&self.segments),
            Arc::clone(&self.status),
            Arc::clone(&self.is_active),
            Arc::clone(&self.save_lock),
        );
        *status.write() = DownloadJobStatus::Resuming;
        let job_limiter = self.job_limiter.clone();

        let handle = tokio::spawn(async move {
            Self::run_coordinator(
                id,
                item,
                ctx,
                client,
                dest,
                segments,
                status,
                is_active,
                job_limiter,
                save_lock,
                token,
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
        let _ = self.save_state().await;
        Ok(())
    }

    async fn reset(&self) -> EngineResult<()> {
        self.pause().await?;
        self.destination.read().cleanup_junk();
        self.segments.write().clear();
        {
            let mut it = self.item.write();
            it.content_length = LENGTH_UNKNOWN;
            it.status = DownloadStatus::Added;
            it.start_time = None;
            it.complete_time = None;
            it.duration = None;
        }
        *self.status.write() = DownloadJobStatus::Idle;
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
        let mut wrapped = DownloadItem::Hls(self.item.read().clone());
        updater(&mut wrapped);
        let DownloadItem::Hls(new_hls) = wrapped else {
            return Err(EngineError::Other(
                "cannot change HLS download item type to HTTP".to_string(),
            ));
        };
        let new_output = PathBuf::from(&new_hls.folder).join(&new_hls.name);
        let output_changed = prev_output != new_output;
        if output_changed && was_active {
            self.pause().await?;
        }
        if output_changed {
            self.destination.read().move_output(&new_output)?;
        }
        let speed_limit = new_hls.speed_limit;
        let link_changed = self.item.read().link != new_hls.link;
        *self.item.write() = new_hls;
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
        Parts::MediaSegments {
            list: self.segments.read().iter().map(|s| s.snapshot()).collect(),
        }
    }

    async fn save_state(&self) -> EngineResult<()> {
        Self::persist_state_inner(
            &self.ctx,
            &self.save_lock,
            &self.item,
            &self.segments,
            self.id,
        )
        .await
    }
}
