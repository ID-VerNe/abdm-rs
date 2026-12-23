//! Probe validation, initial part partitioning, destination preparation, and
//! retry-policy decisions for HTTP downloads.

use crate::destination::SimpleDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::HttpResponseInfo;
use crate::http_downloader::pool::RangedPartState;
use crate::job_common::{compute_retry_backoff, sleep_with_cancel};
use abdm_core::{
    split_to_range, DownloadJobStatus, HttpDownloadItem, PartDownloadStatus, RangedPart,
    LENGTH_UNKNOWN,
};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Validate HTTP probe metadata against existing item state (ETag, length, resume support, HTML).
pub(super) fn validate_probe_response(
    item: &RwLock<HttpDownloadItem>,
    supports_concurrent: &RwLock<Option<bool>>,
    strict_download: &AtomicBool,
    info: &HttpResponseInfo,
) -> EngineResult<()> {
    info.expect_success()?;

    let prev_concurrent = *supports_concurrent.read();
    if prev_concurrent == Some(true) && !info.resume_support {
        return Err(EngineError::ServerResumeSupportChange);
    }

    let is_html_target = {
        let it = item.read();
        let lower = it.name.to_ascii_lowercase();
        lower.ends_with(".html") || lower.ends_with(".htm")
    };

    if info.is_web_page {
        if is_html_target {
            strict_download.store(false, Ordering::Release);
            *supports_concurrent.write() = Some(false);
            let mut it = item.write();
            it.content_length = LENGTH_UNKNOWN;
            it.server_etag = None;
            return Ok(());
        }
        return Err(EngineError::GotWebPage);
    }

    *supports_concurrent.write() = Some(info.resume_support);

    let total_length = info.total_length;
    let new_etag = info.etag.clone();

    let mut it = item.write();
    if it.content_length == LENGTH_UNKNOWN {
        it.content_length = total_length.unwrap_or(LENGTH_UNKNOWN);
        it.server_etag = new_etag;
    } else {
        if let Some(new_len) = total_length {
            if new_len != it.content_length {
                return Err(EngineError::LengthChanged {
                    expected: it.content_length,
                    actual: new_len,
                });
            }
        }
        if let (Some(old_etag), Some(new_tag)) = (&it.server_etag, &new_etag) {
            if old_etag != new_tag {
                return Err(EngineError::EtagChanged {
                    expected: old_etag.clone(),
                    actual: new_tag.clone(),
                });
            }
        }
    }

    Ok(())
}

/// Partition `content_length` into initial [`RangedPartState`] entries if `parts` is empty.
pub(super) fn create_initial_parts_if_empty(
    parts: &RwLock<Vec<Arc<RangedPartState>>>,
    content_length: i64,
    concurrent_ok: bool,
    min_part_size: i64,
    max_threads: i64,
) -> EngineResult<()> {
    if !parts.read().is_empty() {
        return Ok(());
    }

    let initial = if content_length == LENGTH_UNKNOWN || content_length < 0 {
        vec![RangedPart::new(0, None)]
    } else if content_length == 0 {
        vec![RangedPart::with_current(0, Some(-1), 0)]
    } else if concurrent_ok {
        split_to_range(content_length, min_part_size, max_threads)?
            .into_iter()
            .map(|r| RangedPart::new(*r.start(), Some(*r.end())))
            .collect()
    } else {
        vec![RangedPart::new(0, Some(content_length - 1))]
    };

    *parts.write() = initial
        .into_iter()
        .map(|p| Arc::new(RangedPartState::new(p, min_part_size)))
        .collect();
    Ok(())
}

/// Validate existing partial file on disk, reset invalid/non-resumable parts, and preallocate target.
pub(super) async fn prepare_destination_file(
    destination: &Arc<RwLock<SimpleDownloadDestination>>,
    status: &Arc<RwLock<DownloadJobStatus>>,
    parts: &RwLock<Vec<Arc<RangedPartState>>>,
    content_len: i64,
    concurrent_ok: bool,
    strict: bool,
) -> EngineResult<()> {
    let dest_size = if strict && (concurrent_ok || content_len >= 0) {
        content_len
    } else {
        LENGTH_UNKNOWN
    };

    let was_valid = {
        let d = destination.read();
        d.set_expected_size(dest_size);
        d.is_existing_file_valid()
    };

    if !was_valid || !concurrent_ok {
        for p in parts.read().iter() {
            if (!p.is_completed() || !was_valid) && (!concurrent_ok || !was_valid) {
                let mut part = p.snapshot_part();
                part.reset_current();
                p.split.set_current(part.current);
                p.split.set_safe_zone(part.current - 1);
                p.completed.store(false, Ordering::Release);
                p.set_status(PartDownloadStatus::Idle);
            }
        }
    }

    let dest_ref = Arc::clone(destination);
    let status_ref = Arc::clone(status);
    tokio::task::spawn_blocking(move || {
        let d = dest_ref.read();
        d.prepare_file(|pct| {
            *status_ref.write() = DownloadJobStatus::PreparingFile { percent: pct };
        })
    })
    .await
    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?
}

/// Decide whether to retry after `err`, sleeping with exponential backoff when retrying.
#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_retry_or_fail(
    err: &EngineError,
    download_id: abdm_core::DownloadId,
    failed_tries: &mut u32,
    downloaded_before_retry: &mut i64,
    max_retries: u32,
    retry_base_delay: Duration,
    parts: &RwLock<Vec<Arc<RangedPartState>>>,
    status: &RwLock<DownloadJobStatus>,
    cancel: &CancellationToken,
) -> bool {
    if err.is_normal_cancellation() || err.is_critical_validation() || !err.is_retryable() {
        return false;
    }

    let downloaded_now: i64 = parts
        .read()
        .iter()
        .map(|p| p.snapshot_part().how_much_proceed())
        .sum();

    if downloaded_now > *downloaded_before_retry {
        *failed_tries = 0;
    } else {
        *failed_tries = failed_tries.saturating_add(1);
    }
    *downloaded_before_retry = downloaded_now;

    if *failed_tries > max_retries {
        tracing::warn!(
            download_id = download_id,
            failed_tries = *failed_tries,
            max_retries = max_retries,
            error = %err,
            "HTTP download retry limit exhausted"
        );
        return false;
    }

    let delay = compute_retry_backoff(retry_base_delay, *failed_tries);
    tracing::warn!(
        download_id = download_id,
        attempt = *failed_tries,
        max_retries = max_retries,
        delay_ms = delay.as_millis() as u64,
        error = %err,
        "Retrying HTTP download after transient error"
    );
    *status.write() = DownloadJobStatus::Retrying {
        time_until_retry_ms: delay.as_millis() as i64,
    };
    sleep_with_cancel(delay, cancel).await
}
