//! HLS segment runtime state and single-segment download worker with retries.

use crate::destination::SegmentedDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use crate::job_common::{
    compute_retry_backoff, consume_speed_limiters, handle_worker_retry, sleep_with_cancel,
    WorkerTarget,
};
use abdm_core::{DownloadId, MediaSegment, PartDownloadStatus, SpeedLimiter};
use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio_util::sync::CancellationToken;

const SEGMENT_MAX_TRIES: u32 = 6;
const SEGMENT_WRITE_BUFFER_SIZE: usize = 64 * 1024;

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
                if let Some(out_err) = handle_worker_retry(
                    download_id,
                    WorkerTarget::Segment(seg_id),
                    e,
                    &mut tries,
                    SEGMENT_MAX_TRIES,
                    "HLS segment connection failed",
                ) {
                    break Err(out_err);
                }
                continue;
            }
        };

        if let Err(e) = info.expect_success() {
            if let Some(out_err) = handle_worker_retry(
                download_id,
                WorkerTarget::Segment(seg_id),
                e,
                &mut tries,
                SEGMENT_MAX_TRIES,
                "HLS segment response was unsuccessful",
            ) {
                break Err(out_err);
            }
            continue;
        }

        seg_rt.segment.lock().length = info.content_length;

        let (temp_dir, append_mode) = {
            let dest = destination.read();
            (dest.temp_dir().to_path_buf(), dest.append_mode())
        };
        let file = match SegmentedDownloadDestination::open_segment_writer_async(
            &temp_dir,
            seg_id,
            append_mode,
        )
        .await
        {
            Ok(f) => f,
            Err(e) => break Err(e),
        };
        let mut writer = BufWriter::with_capacity(SEGMENT_WRITE_BUFFER_SIZE, file);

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
                if let Err(e) = writer.flush().await {
                    break Err(EngineError::Io(e));
                }
                break Ok(());
            };
            if chunk.is_empty() {
                continue;
            }

            tokio::select! {
                () = cancel.cancelled() => break Err(EngineError::Cancelled),
                () = consume_speed_limiters(&global_limiter, &job_limiter, chunk.len()) => {}
            }

            if let Err(e) = writer.write_all(&chunk).await {
                break Err(EngineError::Io(e));
            }
            written += chunk.len() as i64;
            seg_rt.segment.lock().current = written;
            seg_rt.set_status(PartDownloadStatus::ReceivingData);
        };

        drop(writer);

        match stream_res {
            Ok(()) => {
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
                SegmentedDownloadDestination::remove_segment_async(&temp_dir, seg_id).await;
                break Err(EngineError::Cancelled);
            }
            Err(e) => {
                SegmentedDownloadDestination::remove_segment_async(&temp_dir, seg_id).await;
                if let Some(out_err) = handle_worker_retry(
                    download_id,
                    WorkerTarget::Segment(seg_id),
                    e,
                    &mut tries,
                    SEGMENT_MAX_TRIES,
                    "HLS segment stream failed",
                ) {
                    break Err(out_err);
                }
                continue;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_client::HttpClientConfig;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const OK_RESPONSE: &str =
        "HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nsegment-data";
    const BUSY_RESPONSE: &str =
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    const TRUNCATED_RESPONSE: &str =
        "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort";

    fn make_dest(tmp: &tempfile::TempDir) -> Arc<RwLock<SegmentedDownloadDestination>> {
        Arc::new(RwLock::new(SegmentedDownloadDestination::new(
            tmp.path().join("segments"),
            tmp.path().join("out.ts"),
            false,
        )))
    }

    fn make_seg(id: i64) -> Arc<SegmentRuntime> {
        Arc::new(SegmentRuntime::new(MediaSegment::new(
            id,
            "https://example.com/seg.ts",
            4.0,
        )))
    }

    /// Raw TCP server returning `responses` in order, repeating the last entry afterwards.
    async fn spawn_seq_server(responses: Vec<&'static str>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let counter = Arc::new(AtomicUsize::new(0));
        let counter_server = Arc::clone(&counter);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let idx = counter_server.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let resp = responses
                    .get(idx)
                    .copied()
                    .or_else(|| responses.last().copied())
                    .unwrap_or("");
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (format!("http://{addr}/seg.ts"), counter)
    }

    async fn spawn_slow_stream_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let chunk = vec![b'x'; 512];
                    for _ in 0..1000 {
                        if stream.write_all(&chunk).await.is_err() {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                });
            }
        });
        format!("http://{addr}/slow.ts")
    }

    #[tokio::test]
    async fn download_single_segment_retries_transient_503_and_completes() {
        let (url, connections) = spawn_seq_server(vec![BUSY_RESPONSE, OK_RESPONSE]).await;
        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(7);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            Arc::clone(&dest),
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            CancellationToken::new(),
            Duration::from_millis(1),
        )
        .await;

        assert!(res.is_ok(), "got {res:?}");
        assert_eq!(connections.load(Ordering::SeqCst), 2);
        let snap = seg.snapshot();
        assert!(snap.is_completed);
        assert_eq!(snap.length, Some(12));
        assert_eq!(snap.current, 12);
        assert_eq!(seg.status(), PartDownloadStatus::Completed);
        assert!(!seg.active.load(Ordering::Acquire));
        assert_eq!(
            std::fs::read(dest.read().segment_path(7)).unwrap(),
            b"segment-data"
        );
    }

    #[tokio::test]
    async fn download_single_segment_fails_after_max_tries() {
        let (url, connections) = spawn_seq_server(vec![BUSY_RESPONSE]).await;
        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(1);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            dest,
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            CancellationToken::new(),
            Duration::from_millis(1),
        )
        .await;

        assert!(
            matches!(res, Err(EngineError::TooManyError { .. })),
            "got {res:?}"
        );
        assert_eq!(
            connections.load(Ordering::SeqCst),
            SEGMENT_MAX_TRIES as usize
        );
        assert!(!seg.is_completed());
        assert!(matches!(
            seg.status(),
            PartDownloadStatus::Canceled {
                is_normal: false,
                ..
            }
        ));
        assert!(!seg.active.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn download_single_segment_retries_truncated_stream_then_fails() {
        let (url, connections) = spawn_seq_server(vec![TRUNCATED_RESPONSE]).await;
        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(2);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            Arc::clone(&dest),
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            CancellationToken::new(),
            Duration::from_millis(1),
        )
        .await;

        assert!(
            matches!(res, Err(EngineError::TooManyError { .. })),
            "got {res:?}"
        );
        assert_eq!(
            connections.load(Ordering::SeqCst),
            SEGMENT_MAX_TRIES as usize
        );
        assert!(!dest.read().is_segment_valid(2));
    }

    #[tokio::test]
    async fn download_single_segment_cancel_interrupts_backoff_wait() {
        let (url, connections) = spawn_seq_server(vec![BUSY_RESPONSE]).await;
        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(3);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel_clone.cancel();
        });

        let started = Instant::now();
        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            dest,
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            cancel,
            Duration::from_secs(30),
        )
        .await;

        assert!(matches!(res, Err(EngineError::Cancelled)), "got {res:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(connections.load(Ordering::SeqCst), 1);
        assert!(matches!(
            seg.status(),
            PartDownloadStatus::Canceled {
                is_normal: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn download_single_segment_cancel_mid_stream_removes_partial_file() {
        let url = spawn_slow_stream_server().await;
        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(4);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            cancel_clone.cancel();
        });

        let started = Instant::now();
        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            Arc::clone(&dest),
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            cancel,
            Duration::from_millis(1),
        )
        .await;

        assert!(matches!(res, Err(EngineError::Cancelled)), "got {res:?}");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(!dest.read().is_segment_valid(4));
        assert!(!seg.is_completed());
        assert!(matches!(
            seg.status(),
            PartDownloadStatus::Canceled {
                is_normal: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn download_single_segment_write_failure_returns_io_error() {
        let (url, _connections) = spawn_seq_server(vec![OK_RESPONSE]).await;
        let tmp = tempfile::tempdir().unwrap();
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let dest = Arc::new(RwLock::new(SegmentedDownloadDestination::new(
            blocked,
            tmp.path().join("out.ts"),
            false,
        )));
        let seg = make_seg(5);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(url),
            client,
            dest,
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            CancellationToken::new(),
            Duration::from_millis(1),
        )
        .await;

        assert!(matches!(res, Err(EngineError::Io(_))), "got {res:?}");
        assert!(!seg.is_completed());
        assert!(matches!(
            seg.status(),
            PartDownloadStatus::Canceled {
                is_normal: false,
                ..
            }
        ));
        assert!(!seg.active.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn download_single_segment_streams_large_buffered_payload_exact_bytes() {
        let payload_len = SEGMENT_WRITE_BUFFER_SIZE * 2 + 5432;
        let payload: Vec<u8> = (0..payload_len).map(|i| (i % 241) as u8).collect();
        let payload_server = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload_server.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                for chunk in payload_server.chunks(8192) {
                    let _ = stream.write_all(chunk).await;
                }
                let _ = stream.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = make_dest(&tmp);
        let seg = make_seg(9);
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

        let res = download_single_segment(
            1,
            Arc::clone(&seg),
            RequestCredentials::new(format!("http://{addr}/seg9.ts")),
            client,
            Arc::clone(&dest),
            SpeedLimiter::new(0),
            SpeedLimiter::new(0),
            CancellationToken::new(),
            Duration::from_millis(1),
        )
        .await;

        assert!(res.is_ok(), "got {res:?}");
        assert!(seg.is_completed());
        assert_eq!(seg.snapshot().current, payload_len as i64);
        assert_eq!(std::fs::read(dest.read().segment_path(9)).unwrap(), payload);
    }
}
