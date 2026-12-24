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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_client::HttpResponseInfo;
    use abdm_core::{HttpDownloadCredentials, RangedPart, LENGTH_UNKNOWN};
    use std::sync::atomic::AtomicBool;

    fn make_item(name: &str) -> HttpDownloadItem {
        HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new("https://example.com/file.bin"),
            1,
            r"C:\Downloads",
            name,
        )
    }

    fn make_info(status_code: u16) -> HttpResponseInfo {
        HttpResponseInfo {
            status_code,
            message: "OK".to_string(),
            final_url: "https://example.com/file.bin".to_string(),
            response_headers: Default::default(),
            content_length: None,
            content_range: None,
            total_length: None,
            is_partial: false,
            resume_support: true,
            is_web_page: false,
            mime_type: None,
            file_name: None,
            last_modified: None,
            etag: None,
            requires_auth: false,
            require_basic_auth: false,
        }
    }

    #[test]
    fn validate_probe_response_rejects_resume_support_downgrade_and_web_page() {
        let item = RwLock::new(make_item("file.bin"));
        let supports = RwLock::new(Some(true));
        let strict = AtomicBool::new(true);

        let mut info = make_info(200);
        info.resume_support = false;
        let err = validate_probe_response(&item, &supports, &strict, &info).unwrap_err();
        assert!(matches!(err, EngineError::ServerResumeSupportChange));

        let supports = RwLock::new(Some(false));
        let mut info = make_info(200);
        info.is_web_page = true;
        let err = validate_probe_response(&item, &supports, &strict, &info).unwrap_err();
        assert!(matches!(err, EngineError::GotWebPage));

        let mut info = make_info(503);
        info.message = "Service Unavailable".to_string();
        let err = validate_probe_response(&item, &supports, &strict, &info).unwrap_err();
        assert!(matches!(
            err,
            EngineError::HttpStatus {
                status_code: 503,
                ..
            }
        ));
    }

    #[test]
    fn validate_probe_response_allows_html_target_and_resets_resume_state() {
        let mut item = make_item("page.html");
        item.content_length = 50;
        item.server_etag = Some("old".to_string());
        let item = RwLock::new(item);
        let supports = RwLock::new(Some(true));
        let strict = AtomicBool::new(true);
        let mut info = make_info(200);
        info.is_web_page = true;
        info.resume_support = true;

        validate_probe_response(&item, &supports, &strict, &info).unwrap();

        assert!(!strict.load(Ordering::Acquire));
        assert_eq!(*supports.read(), Some(false));
        assert_eq!(item.read().content_length, LENGTH_UNKNOWN);
        assert!(item.read().server_etag.is_none());
    }

    #[test]
    fn validate_probe_response_checks_length_and_etag_and_records_initial_metadata() {
        let mut item = make_item("file.bin");
        item.content_length = 100;
        item.server_etag = Some("v1".to_string());
        let item = RwLock::new(item);
        let supports = RwLock::new(Some(true));
        let strict = AtomicBool::new(true);

        let mut info = make_info(200);
        info.total_length = Some(200);
        let err = validate_probe_response(&item, &supports, &strict, &info).unwrap_err();
        assert!(matches!(
            err,
            EngineError::LengthChanged {
                expected: 100,
                actual: 200
            }
        ));

        let mut info = make_info(200);
        info.total_length = Some(100);
        info.etag = Some("v2".to_string());
        let err = validate_probe_response(&item, &supports, &strict, &info).unwrap_err();
        assert!(matches!(
            err,
            EngineError::EtagChanged { expected, actual } if expected == "v1" && actual == "v2"
        ));

        let mut info = make_info(200);
        info.total_length = Some(100);
        info.etag = Some("v1".to_string());
        validate_probe_response(&item, &supports, &strict, &info).unwrap();
        assert_eq!(*supports.read(), Some(true));

        // Fresh item takes total_length and etag from the probe response.
        let fresh = RwLock::new(make_item("new.bin"));
        let supports = RwLock::new(None);
        let mut info = make_info(200);
        info.total_length = Some(4096);
        info.etag = Some("etag-1".to_string());
        validate_probe_response(&fresh, &supports, &strict, &info).unwrap();
        assert_eq!(fresh.read().content_length, 4096);
        assert_eq!(fresh.read().server_etag.as_deref(), Some("etag-1"));
        assert_eq!(*supports.read(), Some(true));

        // Unknown total length stays LENGTH_UNKNOWN.
        let unknown = RwLock::new(make_item("stream.bin"));
        let supports = RwLock::new(None);
        let info = make_info(200);
        validate_probe_response(&unknown, &supports, &strict, &info).unwrap();
        assert_eq!(unknown.read().content_length, LENGTH_UNKNOWN);
        assert!(unknown.read().server_etag.is_none());
    }

    #[test]
    fn create_initial_parts_if_empty_handles_unknown_zero_non_concurrent_and_split() {
        let parts = RwLock::new(Vec::new());
        create_initial_parts_if_empty(&parts, LENGTH_UNKNOWN, true, 1024, 4).unwrap();
        assert_eq!(parts.read().len(), 1);
        assert_eq!(parts.read()[0].snapshot_part().to, None);

        let parts = RwLock::new(Vec::new());
        create_initial_parts_if_empty(&parts, 0, true, 1024, 4).unwrap();
        assert_eq!(parts.read().len(), 1);
        assert!(parts.read()[0].is_completed());

        let parts = RwLock::new(Vec::new());
        create_initial_parts_if_empty(&parts, 10_000, false, 1024, 4).unwrap();
        assert_eq!(parts.read().len(), 1);
        assert_eq!(parts.read()[0].snapshot_part().to, Some(9_999));

        let parts = RwLock::new(Vec::new());
        create_initial_parts_if_empty(&parts, 10_000, true, 1024, 2).unwrap();
        let ranges: Vec<_> = parts
            .read()
            .iter()
            .map(|p| {
                let snap = p.snapshot_part();
                (snap.from, snap.to)
            })
            .collect();
        assert_eq!(ranges, vec![(0, Some(4_999)), (5_000, Some(9_999))]);

        // Existing parts are preserved untouched.
        create_initial_parts_if_empty(&parts, 999_999, true, 1024, 8).unwrap();
        assert_eq!(parts.read().len(), 2);
    }

    #[tokio::test]
    async fn handle_retry_or_fail_rejects_non_retryable_critical_and_cancelled_errors() {
        let parts = RwLock::new(Vec::new());
        let status = RwLock::new(DownloadJobStatus::Idle);
        let cancel = CancellationToken::new();
        let mut failed = 0u32;
        let mut before = 0i64;

        for err in [
            EngineError::Cancelled,
            EngineError::LengthChanged {
                expected: 1,
                actual: 2,
            },
            EngineError::HttpStatus {
                status_code: 404,
                message: "Not Found".to_string(),
            },
        ] {
            let retried = handle_retry_or_fail(
                &err,
                1,
                &mut failed,
                &mut before,
                3,
                Duration::from_millis(1),
                &parts,
                &status,
                &cancel,
            )
            .await;
            assert!(!retried, "unexpected retry for {err:?}");
        }
        assert_eq!(failed, 0);
    }

    #[tokio::test]
    async fn handle_retry_or_fail_resets_tries_on_progress_and_stops_at_limit() {
        let worker = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 1024));
        let parts = RwLock::new(vec![Arc::clone(&worker)]);
        let status = RwLock::new(DownloadJobStatus::Idle);
        let cancel = CancellationToken::new();
        let err = EngineError::HttpStatus {
            status_code: 503,
            message: "Service Unavailable".to_string(),
        };
        let mut before = 0i64;

        // No progress: failure count increases and stops once it exceeds max_retries.
        let mut failed = 0u32;
        let retried = handle_retry_or_fail(
            &err,
            1,
            &mut failed,
            &mut before,
            0,
            Duration::from_millis(1),
            &parts,
            &status,
            &cancel,
        )
        .await;
        assert!(!retried);
        assert_eq!(failed, 1);

        // Progress since last failure resets the retry counter instead of exhausting it.
        worker.split.advance_current(10);
        let mut failed = 3u32;
        let retried = handle_retry_or_fail(
            &err,
            1,
            &mut failed,
            &mut before,
            2,
            Duration::from_millis(1),
            &parts,
            &status,
            &cancel,
        )
        .await;
        assert!(retried);
        assert_eq!(failed, 0);
        assert_eq!(before, 10);
        assert!(matches!(*status.read(), DownloadJobStatus::Retrying { .. }));

        // Without new progress, the next failure increments the counter again.
        let retried = handle_retry_or_fail(
            &err,
            1,
            &mut failed,
            &mut before,
            2,
            Duration::from_millis(1),
            &parts,
            &status,
            &cancel,
        )
        .await;
        assert!(retried);
        assert_eq!(failed, 1);
    }

    #[tokio::test]
    async fn handle_retry_or_fail_cancel_interrupts_backoff_wait() {
        let worker = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 1024));
        let parts = RwLock::new(vec![worker]);
        let status = RwLock::new(DownloadJobStatus::Idle);
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel_clone.cancel();
        });

        let err = EngineError::HttpStatus {
            status_code: 503,
            message: "Service Unavailable".to_string(),
        };
        let mut failed = 0u32;
        let mut before = 0i64;
        let started = std::time::Instant::now();
        let retried = handle_retry_or_fail(
            &err,
            1,
            &mut failed,
            &mut before,
            5,
            Duration::from_secs(60),
            &parts,
            &status,
            &cancel,
        )
        .await;

        assert!(!retried);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel should interrupt backoff wait"
        );
        assert_eq!(failed, 1);
    }
}
