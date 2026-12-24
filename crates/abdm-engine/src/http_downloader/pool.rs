//! Ranged part state container, dynamic part splitting, and concurrent worker pool.

use crate::destination::SimpleDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use crate::http_downloader::part_worker::run_single_part_worker;
use crate::job::JobContext;
use abdm_core::{
    FixedMinPartSize, HttpDownloadItem, PartDownloadStatus, PartSplitSupport, RangedPart,
    SpeedLimiter,
};
use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Runtime state of a single ranged HTTP part worker.
pub(super) struct RangedPartState {
    pub(super) split: Arc<PartSplitSupport>,
    status: Mutex<PartDownloadStatus>,
    pub(super) active: AtomicBool,
    pub(super) completed: AtomicBool,
}

impl RangedPartState {
    pub(super) fn new(part: RangedPart, min_part_size: i64) -> Self {
        let completed = part.is_completed();
        let initial_status = if completed {
            PartDownloadStatus::Completed
        } else {
            PartDownloadStatus::Idle
        };
        let split = Arc::new(PartSplitSupport::new(
            part,
            Arc::new(FixedMinPartSize(min_part_size.max(1))),
        ));
        Self {
            split,
            status: Mutex::new(initial_status),
            active: AtomicBool::new(false),
            completed: AtomicBool::new(completed),
        }
    }

    pub(super) fn snapshot_part(&self) -> RangedPart {
        self.split.part()
    }

    pub(super) fn snapshot_status(&self) -> PartDownloadStatus {
        self.status.lock().clone()
    }

    pub(super) fn set_status(&self, status: PartDownloadStatus) {
        *self.status.lock() = status;
    }

    pub(super) fn is_completed(&self) -> bool {
        self.completed.load(Ordering::Acquire) || self.split.part().is_completed()
    }
}

pub(super) fn clone_parts_snapshot(parts: &RwLock<Vec<Arc<RangedPartState>>>) -> Vec<RangedPart> {
    parts.read().iter().map(|p| p.snapshot_part()).collect()
}

/// Pick an inactive incomplete part, or dynamically split the largest splittable part in half.
fn pick_next_or_split(
    parts: &RwLock<Vec<Arc<RangedPartState>>>,
    dynamic_split: bool,
    min_part_size: i64,
    split_count: &AtomicUsize,
) -> Option<Arc<RangedPartState>> {
    let mut list = parts.write();
    if let Some(existing) = list
        .iter()
        .find(|p| !p.active.load(Ordering::Acquire) && !p.is_completed())
        .cloned()
    {
        existing.active.store(true, Ordering::Release);
        return Some(existing);
    }

    if !dynamic_split {
        return None;
    }

    let mut candidates: Vec<Arc<RangedPartState>> = list
        .iter()
        .filter(|p| !p.is_completed() && p.split.can_split())
        .cloned()
        .collect();
    candidates.sort_by_key(|p| std::cmp::Reverse(p.snapshot_part().remaining_length().unwrap_or(0)));

    for cand in candidates {
        if let Some(new_part) = cand.split.split_part() {
            let worker = Arc::new(RangedPartState::new(new_part, min_part_size));
            worker.active.store(true, Ordering::Release);
            list.push(Arc::clone(&worker));
            list.sort_by_key(|p| p.snapshot_part().from);
            split_count.fetch_add(1, Ordering::Relaxed);
            return Some(worker);
        }
    }
    None
}

/// Execute concurrent part workers with dynamic splitting until all parts complete or cancel/error.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_part_pool(
    item: &Arc<RwLock<HttpDownloadItem>>,
    ctx: &JobContext,
    client: &HttpDownloaderClient,
    destination: &Arc<RwLock<SimpleDownloadDestination>>,
    parts: &Arc<RwLock<Vec<Arc<RangedPartState>>>>,
    supports_concurrent: bool,
    strict_mode: bool,
    if_range: Option<String>,
    job_limiter: &SpeedLimiter,
    cancel: &CancellationToken,
    retry_base_delay: Duration,
    split_count: &Arc<AtomicUsize>,
) -> EngineResult<()> {
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(i64, EngineResult<()>)>();
    let mut active_tasks: Vec<JoinHandle<()>> = Vec::new();
    let mut active_count: usize = 0;
    let mut first_error: Option<EngineError> = None;
    let pool_cancel = cancel.child_token();

    loop {
        if pool_cancel.is_cancelled() {
            break;
        }

        let settings = ctx.settings();
        let desired_threads = item
            .read()
            .preferred_connection_count
            .unwrap_or(settings.default_thread_count)
            .max(1) as usize;
        let dynamic_split = supports_concurrent && settings.dynamic_part_creation_mode;
        let min_part_size = settings.min_part_size.max(1) as i64;

        while active_count < desired_threads && first_error.is_none() {
            let Some(worker) = pick_next_or_split(parts, dynamic_split, min_part_size, split_count)
            else {
                break;
            };

            let part_id = worker.snapshot_part().get_id();
            let (download_id, mut creds, expected_total_length) = {
                let it = item.read();
                let c = RequestCredentials::from_http_creds(&it.credentials());
                let len = (it.content_length >= 0).then_some(it.content_length);
                (it.id, c, len)
            };
            creds.if_range = if_range.clone();
            let client = client.clone();
            let dest = Arc::clone(destination);
            let global_limiter = ctx.global_speed_limiter.clone();
            let job_limiter = job_limiter.clone();
            let token = pool_cancel.clone();
            let tx = done_tx.clone();

            active_count += 1;
            active_tasks.push(tokio::spawn(async move {
                let res = run_single_part_worker(
                    download_id,
                    worker,
                    creds,
                    client,
                    dest,
                    supports_concurrent,
                    strict_mode,
                    expected_total_length,
                    global_limiter,
                    job_limiter,
                    token,
                    retry_base_delay,
                )
                .await;
                let _ = tx.send((part_id, res));
            }));
        }

        if active_count == 0 {
            break;
        }

        tokio::select! {
            () = pool_cancel.cancelled() => break,
            msg = done_rx.recv() => match msg {
                Some((_part_id, Ok(()))) | Some((_part_id, Err(EngineError::Cancelled))) => {
                    active_count = active_count.saturating_sub(1);
                }
                Some((_part_id, Err(e))) => {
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

    if parts.read().iter().all(|p| p.is_completed()) {
        Ok(())
    } else {
        Err(EngineError::Other(
            "not all download parts completed".to_string(),
        ))
    }
}
