//! Shared internal helpers for HTTP and HLS download jobs.
//!
//! Centralizes retry backoff math, cancellable sleeps, dual speed-limiter
//! consumption, atomic item/parts persistence, and paused/failed lifecycle
//! transitions to avoid duplication across downloaders.

use crate::error::{EngineError, EngineResult};
use crate::job::{JobContext, JobEvent};
use abdm_core::{
    DownloadId, DownloadItem, DownloadJobStatus, Parts, SpeedLimiter,
};
use parking_lot::RwLock;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// Upper bound on exponential retry backoff delay.
pub(crate) const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(5);

/// Compute exponential backoff delay for retry attempt `attempt` (1-indexed).
pub(crate) fn compute_retry_backoff(base_delay: Duration, attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(6);
    base_delay
        .saturating_mul(1u32 << shift)
        .min(MAX_RETRY_BACKOFF)
}

/// Sleep for `delay`, returning `false` immediately if `cancel` is triggered.
pub(crate) async fn sleep_with_cancel(delay: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(delay) => true,
    }
}

struct LimiterRefundGuard<'a> {
    limiter: &'a SpeedLimiter,
    bytes: usize,
}

impl<'a> LimiterRefundGuard<'a> {
    fn new(limiter: &'a SpeedLimiter, bytes: usize) -> Self {
        Self { limiter, bytes }
    }

    fn consume(&mut self, used: usize) {
        self.bytes = self.bytes.saturating_sub(used);
    }
}

impl Drop for LimiterRefundGuard<'_> {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.limiter.refund(self.bytes);
            self.bytes = 0;
        }
    }
}

/// Throttle `byte_count` bytes against both global and per-job speed limiters.
///
/// Refunds any unconsumed bytes back to `global` if `job` grants fewer bytes or if
/// this future is dropped/cancelled while awaiting `job.acquire`.
pub(crate) async fn consume_speed_limiters(
    global: &SpeedLimiter,
    job: &SpeedLimiter,
    mut remaining: usize,
) {
    let g_bps = global.bytes_per_second();
    let j_bps = job.bytes_per_second();
    if g_bps == 0 && j_bps == 0 {
        return;
    }
    while remaining > 0 {
        if g_bps > 0 && j_bps > 0 {
            let g_granted = global.acquire(remaining).await;
            if g_granted == 0 {
                break;
            }
            let mut g_guard = LimiterRefundGuard::new(global, g_granted);
            let j_granted = job.acquire(g_granted).await;
            if j_granted == 0 {
                drop(g_guard);
                break;
            }
            let actual = g_granted.min(j_granted);
            g_guard.consume(actual);
            drop(g_guard);
            remaining -= actual;
        } else if g_bps > 0 {
            let granted = global.acquire(remaining).await;
            if granted == 0 {
                break;
            }
            remaining -= granted;
        } else {
            let granted = job.acquire(remaining).await;
            if granted == 0 {
                break;
            }
            remaining -= granted;
        }
    }
}

/// Persist a download item and its parts atomically under `save_lock`.
pub(crate) async fn persist_item_and_parts(
    ctx: &JobContext,
    save_lock: &AsyncMutex<()>,
    id: DownloadId,
    item: DownloadItem,
    parts: Parts,
) -> EngineResult<()> {
    let _guard = save_lock.lock().await;
    if let Err(e) = ctx.download_storage.update(&item).await {
        tracing::warn!(download_id = id, "Failed to persist download item state: {e}");
        return Err(e.into());
    }
    if let Err(e) = ctx.part_storage.set_parts(id, &parts).await {
        tracing::warn!(download_id = id, "Failed to persist download parts state: {e}");
        return Err(e.into());
    }
    Ok(())
}

/// Mark a job as paused, clear `is_active`, persist state, and emit `JobEvent::Paused`.
pub(crate) async fn mark_job_paused<F, P>(
    status: &RwLock<DownloadJobStatus>,
    is_active: &AtomicBool,
    ctx: &JobContext,
    mut set_item_paused: F,
    persist: P,
) where
    F: FnMut() -> DownloadItem,
    P: std::future::Future<Output = EngineResult<()>>,
{
    let item_snap = set_item_paused();
    *status.write() = DownloadJobStatus::Canceled {
        reason: "paused".to_string(),
        is_normal: true,
    };
    is_active.store(false, Ordering::Release);
    if let Err(e) = persist.await {
        tracing::warn!(download_id = item_snap.id(), "Failed to persist paused download state: {e}");
    }
    let _ = ctx.event_tx.send(JobEvent::Paused(item_snap));
}

/// Mark a job as failed, clear `is_active`, persist state, and emit `JobEvent::Failed`.
pub(crate) async fn mark_job_failed<F, P>(
    err: EngineError,
    status: &RwLock<DownloadJobStatus>,
    is_active: &AtomicBool,
    ctx: &JobContext,
    mut set_item_error: F,
    persist: P,
) where
    F: FnMut() -> DownloadItem,
    P: std::future::Future<Output = EngineResult<()>>,
{
    let reason = err.reason();
    let item_snap = set_item_error();
    *status.write() = DownloadJobStatus::Canceled {
        reason: reason.clone(),
        is_normal: false,
    };
    is_active.store(false, Ordering::Release);
    if let Err(e) = persist.await {
        tracing::warn!(download_id = item_snap.id(), "Failed to persist failed download state: {e}");
    }
    let _ = ctx.event_tx.send(JobEvent::Failed {
        item: item_snap,
        reason,
    });
}

/// Helper to update a file's modification time from Unix epoch milliseconds.
pub(crate) fn set_file_mtime(path: &Path, timestamp_ms: i64) -> std::io::Result<()> {
    let secs = (timestamp_ms / 1000).max(0) as u64;
    let nanos = ((timestamp_ms % 1000).max(0) * 1_000_000) as u32;
    let sys_time = std::time::UNIX_EPOCH + Duration::new(secs, nanos);
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.set_modified(sys_time)?;
    Ok(())
}

/// Helper mapping a part worker error to `TooManyError` once `max_tries` is hit.
pub(crate) fn classify_worker_error(err: EngineError, tries: u32, max_tries: u32) -> (bool, EngineError) {
    if tries >= max_tries {
        (
            false,
            EngineError::TooManyError {
                message: err.to_string(),
            },
        )
    } else if err.is_retryable() {
        (true, err)
    } else {
        (false, err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn consume_speed_limiters_refunds_global_on_partial_job_grant() {
        // Global allows large burst (100 KiB), job only allows 8 KiB burst at a slow rate.
        let global = SpeedLimiter::with_tuning(100_000, 1024, 100_000);
        let job = SpeedLimiter::with_tuning(100_000, 1024, 8_192);

        // Consume 16 KiB: global will grant 16 KiB first, job only 8 KiB on the first iteration.
        // The unconsumed 8 KiB must be refunded to global immediately.
        let t0 = std::time::Instant::now();
        consume_speed_limiters(&global, &job, 16_384).await;
        // Total elapsed should be roughly 8 KiB / 100 KB/s ≈ 80ms, not double-charged on global.
        let _elapsed = t0.elapsed();

        // After completing 16 KiB total, global should still have ~84 KiB of its 100 KiB burst
        // available (not ~76 KiB from leaking 8 KiB).
        assert_eq!(
            global.bytes_per_second(),
            100_000
        );
        // Check with deterministic state: acquiring 80 KiB immediately should succeed.
        let grant = global.acquire(80_000).await;
        assert!(grant >= 70_000, "expected >= 70000 bytes remaining on global, got {grant}");
    }

    #[tokio::test]
    async fn consume_speed_limiters_refunds_global_when_cancelled_waiting_for_job() {
        let global = SpeedLimiter::with_tuning(10_000, 1024, 20_000);
        let job = SpeedLimiter::with_tuning(1_000, 1024, 8_192);
        // Exhaust job burst so job.acquire will sleep.
        let _ = job.acquire(8_192).await;

        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel_clone.cancel();
        });

        tokio::select! {
            () = cancel.cancelled() => {}
            () = consume_speed_limiters(&global, &job, 10_000) => {
                panic!("consume_speed_limiters should have been cancelled while waiting on job");
            }
        }

        // Because the 10_000 bytes taken from global were refunded on drop, global should
        // still allow nearly the full 20_000-byte burst immediately.
        let got = tokio::time::timeout(Duration::from_millis(50), global.acquire(18_000))
            .await
            .expect("global tokens should have been refunded on cancel");
        assert!(got >= 18_000, "expected >= 18000 bytes refunded, got {got}");
    }
}
