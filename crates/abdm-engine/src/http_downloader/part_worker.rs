//! Single-part HTTP worker loop (connect, range verification, streaming, throttling, retries).

use crate::destination::SimpleDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use crate::http_downloader::pool::RangedPartState;
use crate::job_common::{
    classify_worker_error, compute_retry_backoff, consume_speed_limiters, sleep_with_cancel,
};
use abdm_core::{DownloadId, PartDownloadStatus, SpeedLimiter};
use parking_lot::RwLock;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const PART_MAX_TRIES: u32 = 8;

/// Fetch and write a single byte-range part with automatic retry on transient errors.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_single_part_worker(
    download_id: DownloadId,
    worker: Arc<RangedPartState>,
    creds: RequestCredentials,
    client: HttpDownloaderClient,
    destination: Arc<RwLock<SimpleDownloadDestination>>,
    supports_concurrent: bool,
    strict_mode: bool,
    global_limiter: SpeedLimiter,
    job_limiter: SpeedLimiter,
    cancel: CancellationToken,
    retry_base_delay: Duration,
) -> EngineResult<()> {
    let mut tries: u32 = 0;
    let part_id = worker.snapshot_part().get_id();

    let result = loop {
        if cancel.is_cancelled() {
            break Err(EngineError::Cancelled);
        }

        let part_snap = worker.snapshot_part();
        if part_snap.is_completed() {
            worker.completed.store(true, Ordering::Release);
            worker.set_status(PartDownloadStatus::Completed);
            break Ok(());
        }

        if tries > 0 {
            let delay = compute_retry_backoff(retry_base_delay, tries);
            if !sleep_with_cancel(delay, &cancel).await {
                break Err(EngineError::Cancelled);
            }
        }

        worker.set_status(PartDownloadStatus::Connecting);
        let range_req = if supports_concurrent {
            (Some(part_snap.current), part_snap.to)
        } else {
            (None, None)
        };

        let connect_res = tokio::select! {
            () = cancel.cancelled() => Err(EngineError::Cancelled),
            res = client.connect(&creds, range_req.0, range_req.1) => res,
        };

        let (mut resp, info) = match connect_res {
            Ok(pair) => pair,
            Err(EngineError::Cancelled) => break Err(EngineError::Cancelled),
            Err(e) => {
                tries += 1;
                let (retry, out_err) = classify_worker_error(e, tries, PART_MAX_TRIES);
                tracing::warn!(
                    download_id = download_id,
                    part_id = part_id,
                    attempt = tries,
                    max_tries = PART_MAX_TRIES,
                    retry = retry,
                    error = %out_err,
                    "HTTP part connection failed"
                );
                if retry {
                    continue;
                }
                break Err(out_err);
            }
        };

        if let Err(e) = info.expect_success() {
            tries += 1;
            let (retry, out_err) = classify_worker_error(e, tries, PART_MAX_TRIES);
            tracing::warn!(
                download_id = download_id,
                part_id = part_id,
                attempt = tries,
                max_tries = PART_MAX_TRIES,
                retry = retry,
                error = %out_err,
                "HTTP part response was unsuccessful"
            );
            if retry {
                continue;
            }
            break Err(out_err);
        }

        if supports_concurrent && strict_mode && !info.is_partial {
            break Err(EngineError::ServerResumeSupportChange);
        }
        if supports_concurrent && strict_mode {
            if let Some(cr) = info.content_range {
                if let Some((start, _end)) = cr.range {
                    if start != part_snap.current {
                        break Err(EngineError::ServerPartMismatch {
                            start: part_snap.current,
                            end: part_snap.to,
                            expected: part_snap.remaining_length(),
                            actual: info.content_length,
                        });
                    }
                }
            }
        }

        let stream_res = stream_part_body(
            &worker,
            &mut resp,
            &destination,
            supports_concurrent,
            strict_mode,
            &global_limiter,
            &job_limiter,
            &cancel,
            &mut tries,
        )
        .await;

        match stream_res {
            Ok(()) => break Ok(()),
            Err(EngineError::Cancelled) => break Err(EngineError::Cancelled),
            Err(e) => {
                tries += 1;
                let (retry, out_err) = classify_worker_error(e, tries, PART_MAX_TRIES);
                tracing::warn!(
                    download_id = download_id,
                    part_id = part_id,
                    attempt = tries,
                    max_tries = PART_MAX_TRIES,
                    retry = retry,
                    error = %out_err,
                    "HTTP part stream failed"
                );
                if retry {
                    continue;
                }
                break Err(out_err);
            }
        }
    };

    if let Err(ref e) = result {
        if !worker.is_completed() {
            worker.set_status(PartDownloadStatus::Canceled {
                reason: e.reason(),
                is_normal: e.is_normal_cancellation(),
            });
        }
    }
    worker.active.store(false, Ordering::Release);
    result
}

#[allow(clippy::too_many_arguments)]
async fn stream_part_body(
    worker: &Arc<RangedPartState>,
    resp: &mut reqwest::Response,
    destination: &Arc<RwLock<SimpleDownloadDestination>>,
    supports_concurrent: bool,
    strict_mode: bool,
    global_limiter: &SpeedLimiter,
    job_limiter: &SpeedLimiter,
    cancel: &CancellationToken,
    tries: &mut u32,
) -> EngineResult<()> {
    let mut received_any = false;
    loop {
        let chunk_opt = tokio::select! {
            () = cancel.cancelled() => return Err(EngineError::Cancelled),
            c = resp.chunk() => c.map_err(EngineError::Http)?,
        };

        let Some(chunk) = chunk_opt else {
            let cur_part = worker.snapshot_part();
            if cur_part.is_blind() || !supports_concurrent || !strict_mode {
                worker.split.set_blind_as_completed();
                worker.completed.store(true, Ordering::Release);
                worker.set_status(PartDownloadStatus::Completed);
                return Ok(());
            } else if cur_part.is_completed() {
                worker.completed.store(true, Ordering::Release);
                worker.set_status(PartDownloadStatus::Completed);
                return Ok(());
            }
            return Err(EngineError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                format!(
                    "server closed stream early at byte {} (expected end {:?})",
                    cur_part.current, cur_part.to
                ),
            )));
        };

        if chunk.is_empty() {
            continue;
        }

        let mut slice: &[u8] = &chunk;
        while !slice.is_empty() {
            let allowed = worker
                .split
                .how_much_can_read(Some(slice.len() as i64), true);
            if allowed <= 0 {
                if worker.snapshot_part().is_completed() {
                    worker.completed.store(true, Ordering::Release);
                    worker.set_status(PartDownloadStatus::Completed);
                    return Ok(());
                }
                return Err(EngineError::Cancelled);
            }

            let take = slice.len().min(allowed as usize);
            let to_write = &slice[..take];

            tokio::select! {
                () = cancel.cancelled() => return Err(EngineError::Cancelled),
                () = consume_speed_limiters(global_limiter, job_limiter, take) => {}
            }

            let write_offset = worker.snapshot_part().current.max(0) as u64;
            destination.read().write_at(write_offset, to_write)?;

            worker.split.advance_current(take as i64);
            slice = &slice[take..];

            if !received_any {
                received_any = true;
                *tries = 0;
                worker.set_status(PartDownloadStatus::ReceivingData);
            }

            if worker.snapshot_part().is_completed() {
                worker.completed.store(true, Ordering::Release);
                worker.set_status(PartDownloadStatus::Completed);
                return Ok(());
            }
        }
    }
}
