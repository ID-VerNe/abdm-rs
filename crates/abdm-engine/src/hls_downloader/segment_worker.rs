//! HLS segment runtime state and single-segment download worker with retries.

use crate::destination::SegmentedDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use crate::job_common::{
    classify_worker_error, compute_retry_backoff, consume_speed_limiters, sleep_with_cancel,
};
use abdm_core::{DownloadId, MediaSegment, PartDownloadStatus, SpeedLimiter};
use parking_lot::{Mutex, RwLock};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SEGMENT_MAX_TRIES: u32 = 6;

/// Runtime state of a single HLS media segment.
pub(super) struct SegmentRuntime {
    pub(super) segment: Mutex<MediaSegment>,
    status: Mutex<PartDownloadStatus>,
    pub(super) active: AtomicBool,
}

impl SegmentRuntime {
    pub(super) fn new(seg: MediaSegment) -> Self {
        let initial_status = if seg.is_completed {
            PartDownloadStatus::Completed
        } else {
            PartDownloadStatus::Idle
        };
        Self {
            segment: Mutex::new(seg),
            status: Mutex::new(initial_status),
            active: AtomicBool::new(false),
        }
    }

    pub(super) fn snapshot(&self) -> MediaSegment {
        self.segment.lock().clone()
    }

    pub(super) fn status(&self) -> PartDownloadStatus {
        self.status.lock().clone()
    }

    pub(super) fn set_status(&self, st: PartDownloadStatus) {
        *self.status.lock() = st;
    }

    pub(super) fn is_completed(&self) -> bool {
        self.segment.lock().is_completed
    }
}

/// Download a single HLS segment to its temp file with retry and speed limiting.
#[allow(clippy::too_many_arguments)]
pub(super) async fn download_single_segment(
    download_id: DownloadId,
    seg_rt: Arc<SegmentRuntime>,
    creds: RequestCredentials,
    client: HttpDownloaderClient,
    destination: Arc<RwLock<SegmentedDownloadDestination>>,
    global_limiter: SpeedLimiter,
    job_limiter: SpeedLimiter,
    cancel: CancellationToken,
    retry_base_delay: Duration,
) -> EngineResult<()> {
    let seg_id = seg_rt.snapshot().segment_index;
    let mut tries: u32 = 0;

    let res = loop {
        if cancel.is_cancelled() {
            break Err(EngineError::Cancelled);
        }

        if tries > 0 {
            let delay = compute_retry_backoff(retry_base_delay, tries);
            if !sleep_with_cancel(delay, &cancel).await {
                break Err(EngineError::Cancelled);
            }
        }

        seg_rt.set_status(PartDownloadStatus::Connecting);
        seg_rt.segment.lock().reset_current();

        let connect_res = tokio::select! {
            () = cancel.cancelled() => Err(EngineError::Cancelled),
            r = client.connect(&creds, None, None) => r,
        };

        let (mut resp, info) = match connect_res {
            Ok(pair) => pair,
            Err(EngineError::Cancelled) => break Err(EngineError::Cancelled),
            Err(e) => {
                tries += 1;
                let (retry, out_err) = classify_worker_error(e, tries, SEGMENT_MAX_TRIES);
                tracing::warn!(
                    download_id = download_id,
                    segment = seg_id,
                    attempt = tries,
                    max_tries = SEGMENT_MAX_TRIES,
                    retry = retry,
                    error = %out_err,
                    "HLS segment connection failed"
                );
                if retry {
                    continue;
                }
                break Err(out_err);
            }
        };

        if let Err(e) = info.expect_success() {
            tries += 1;
            let (retry, out_err) = classify_worker_error(e, tries, SEGMENT_MAX_TRIES);
            tracing::warn!(
                download_id = download_id,
                segment = seg_id,
                attempt = tries,
                max_tries = SEGMENT_MAX_TRIES,
                retry = retry,
                error = %out_err,
                "HLS segment response was unsuccessful"
            );
            if retry {
                continue;
            }
            break Err(out_err);
        }

        seg_rt.segment.lock().length = info.content_length;

        let mut file = match destination.read().open_segment_writer(seg_id) {
            Ok(f) => f,
            Err(e) => break Err(e),
        };

        let mut written: i64 = 0;
        let stream_res = loop {
            let chunk_opt = tokio::select! {
                () = cancel.cancelled() => break Err(EngineError::Cancelled),
                c = resp.chunk() => match c {
                    Ok(opt) => opt,
                    Err(e) => break Err(EngineError::Http(e)),
                },
            };

            let Some(chunk) = chunk_opt else {
                break Ok(());
            };
            if chunk.is_empty() {
                continue;
            }

            tokio::select! {
                () = cancel.cancelled() => break Err(EngineError::Cancelled),
                () = consume_speed_limiters(&global_limiter, &job_limiter, chunk.len()) => {}
            }

            if let Err(e) = file.write_all(&chunk) {
                break Err(EngineError::Io(e));
            }
            written += chunk.len() as i64;
            seg_rt.segment.lock().current = written;
            seg_rt.set_status(PartDownloadStatus::ReceivingData);
        };

        match stream_res {
            Ok(()) => {
                if let Err(e) = file.flush() {
                    tracing::warn!(
                        download_id = download_id,
                        segment = seg_id,
                        "Failed to flush HLS segment file: {e}"
                    );
                }
                if let Err(e) = file.sync_data() {
                    tracing::warn!(
                        download_id = download_id,
                        segment = seg_id,
                        "Failed to sync HLS segment file: {e}"
                    );
                }
                {
                    let mut seg = seg_rt.segment.lock();
                    seg.current = written;
                    seg.length = Some(written);
                    seg.is_completed = true;
                }
                seg_rt.set_status(PartDownloadStatus::Completed);
                break Ok(());
            }
            Err(EngineError::Cancelled) => {
                destination.read().remove_segment(seg_id);
                break Err(EngineError::Cancelled);
            }
            Err(e) => {
                destination.read().remove_segment(seg_id);
                tries += 1;
                let (retry, out_err) = classify_worker_error(e, tries, SEGMENT_MAX_TRIES);
                tracing::warn!(
                    download_id = download_id,
                    segment = seg_id,
                    attempt = tries,
                    max_tries = SEGMENT_MAX_TRIES,
                    retry = retry,
                    error = %out_err,
                    "HLS segment stream failed"
                );
                if retry {
                    continue;
                }
                break Err(out_err);
            }
        }
    };

    if let Err(ref e) = res {
        if !seg_rt.is_completed() {
            seg_rt.set_status(PartDownloadStatus::Canceled {
                reason: e.reason(),
                is_normal: e.is_normal_cancellation(),
            });
        }
    }
    seg_rt.active.store(false, Ordering::Release);
    res
}
