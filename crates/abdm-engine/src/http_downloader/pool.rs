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
    candidates
        .sort_by_key(|p| std::cmp::Reverse(p.snapshot_part().remaining_length().unwrap_or(0)));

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_client::HttpClientConfig;
    use abdm_core::{
        DownloadSettings, FileDownloadListStorage, FilePartListStorage, HttpDownloadCredentials,
        RangedPart, StoragePaths, TransactionalFileSaver,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_static_response(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{addr}/file.bin")
    }

    async fn spawn_slow_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000000\r\nConnection: close\r\n\r\n")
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
        format!("http://{addr}/slow.bin")
    }

    fn test_ctx(tmp: &tempfile::TempDir, settings: DownloadSettings) -> JobContext {
        let paths = StoragePaths::new(tmp.path());
        paths.ensure_dirs().unwrap();
        let saver = TransactionalFileSaver::new();
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        JobContext {
            download_storage: Arc::new(FileDownloadListStorage::new(
                paths.downloads_dir(),
                saver.clone(),
            )),
            part_storage: Arc::new(FilePartListStorage::new(paths.parts_dir(), saver)),
            global_speed_limiter: SpeedLimiter::new(0),
            download_data_folder: tmp.path().join("data"),
            settings: Arc::new(RwLock::new(settings)),
            retry_base_delay: Duration::from_millis(1),
            event_tx,
        }
    }

    fn test_item(
        url: String,
        folder: &std::path::Path,
        content_length: i64,
    ) -> Arc<RwLock<HttpDownloadItem>> {
        let mut item = HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(url),
            1,
            folder.to_string_lossy().to_string(),
            "file.bin",
        );
        item.content_length = content_length;
        Arc::new(RwLock::new(item))
    }

    fn test_destination(tmp: &tempfile::TempDir) -> Arc<RwLock<SimpleDownloadDestination>> {
        Arc::new(RwLock::new(SimpleDownloadDestination::new(
            tmp.path().join("out.bin"),
            1,
            false,
            false,
        )))
    }

    #[test]
    fn pick_next_or_split_respects_dynamic_split_and_min_part_size() {
        let split_count = AtomicUsize::new(0);

        // Existing inactive part is always preferred and does not count as a split.
        let idle = Arc::new(RangedPartState::new(RangedPart::new(10, Some(19)), 100));
        let active = Arc::new(RangedPartState::new(RangedPart::new(0, Some(9)), 100));
        active.active.store(true, Ordering::Release);
        let parts = RwLock::new(vec![active, Arc::clone(&idle)]);
        let picked = pick_next_or_split(&parts, true, 100, &split_count).unwrap();
        assert!(Arc::ptr_eq(&picked, &idle));
        assert_eq!(split_count.load(Ordering::Relaxed), 0);

        // No idle part and dynamic split disabled -> None.
        assert!(pick_next_or_split(&parts, false, 100, &split_count).is_none());

        // Remaining range too small for min_part_size -> None.
        let small = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 100));
        small.active.store(true, Ordering::Release);
        let parts = RwLock::new(vec![small]);
        assert!(pick_next_or_split(&parts, true, 100, &split_count).is_none());
        assert_eq!(split_count.load(Ordering::Relaxed), 0);

        // Splittable range is halved and counted.
        let big = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 10));
        big.active.store(true, Ordering::Release);
        let parts = RwLock::new(vec![Arc::clone(&big)]);
        let picked = pick_next_or_split(&parts, true, 10, &split_count).unwrap();
        assert_eq!(split_count.load(Ordering::Relaxed), 1);
        assert_eq!(picked.snapshot_part().from, 50);
        assert_eq!(picked.snapshot_part().to, Some(99));
        assert_eq!(big.snapshot_part().to, Some(49));
        assert_eq!(parts.read().len(), 2);
    }

    #[tokio::test]
    async fn run_part_pool_propagates_non_cancel_worker_error() {
        let url = spawn_static_response(
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        let tmp = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&tmp, DownloadSettings::default());
        let item = test_item(url, tmp.path(), 100);
        let destination = test_destination(&tmp);
        let worker = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 1024));
        let parts = Arc::new(RwLock::new(vec![Arc::clone(&worker)]));
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let job_limiter = SpeedLimiter::new(0);
        let cancel = CancellationToken::new();
        let split_count = Arc::new(AtomicUsize::new(0));

        let res = run_part_pool(
            &item,
            &ctx,
            &client,
            &destination,
            &parts,
            false,
            true,
            None,
            &job_limiter,
            &cancel,
            Duration::from_millis(1),
            &split_count,
        )
        .await;

        assert!(
            matches!(
                res,
                Err(EngineError::HttpStatus {
                    status_code: 404,
                    ..
                })
            ),
            "got {res:?}"
        );
        assert!(!worker.is_completed());
        assert!(!worker.active.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn run_part_pool_cancel_stops_and_cleans_up_all_workers() {
        let url = spawn_slow_server().await;
        let tmp = tempfile::tempdir().unwrap();
        let settings = DownloadSettings {
            dynamic_part_creation_mode: false,
            ..Default::default()
        };
        let ctx = test_ctx(&tmp, settings);
        let item = test_item(url, tmp.path(), 10_000);
        let destination = test_destination(&tmp);
        let p1 = Arc::new(RangedPartState::new(
            RangedPart::new(0, Some(4_999)),
            1_000_000,
        ));
        let p2 = Arc::new(RangedPartState::new(
            RangedPart::new(5_000, Some(9_999)),
            1_000_000,
        ));
        let parts = Arc::new(RwLock::new(vec![Arc::clone(&p1), Arc::clone(&p2)]));
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let job_limiter = SpeedLimiter::new(0);
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            cancel_clone.cancel();
        });
        let split_count = Arc::new(AtomicUsize::new(0));

        let res = tokio::time::timeout(
            Duration::from_secs(5),
            run_part_pool(
                &item,
                &ctx,
                &client,
                &destination,
                &parts,
                true,
                false,
                None,
                &job_limiter,
                &cancel,
                Duration::from_millis(1),
                &split_count,
            ),
        )
        .await
        .expect("run_part_pool did not stop after cancellation");

        assert!(matches!(res, Err(EngineError::Cancelled)), "got {res:?}");
        assert!(!p1.active.load(Ordering::Acquire));
        assert!(!p2.active.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn run_part_pool_reports_incomplete_parts_when_no_worker_can_start() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&tmp, DownloadSettings::default());
        let item = test_item("http://127.0.0.1:1/file.bin".to_string(), tmp.path(), 100);
        let destination = test_destination(&tmp);
        let worker = Arc::new(RangedPartState::new(RangedPart::new(0, Some(99)), 1024));
        worker.active.store(true, Ordering::Release);
        let parts = Arc::new(RwLock::new(vec![worker]));
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let job_limiter = SpeedLimiter::new(0);
        let cancel = CancellationToken::new();
        let split_count = Arc::new(AtomicUsize::new(0));

        let res = run_part_pool(
            &item,
            &ctx,
            &client,
            &destination,
            &parts,
            false,
            true,
            None,
            &job_limiter,
            &cancel,
            Duration::from_millis(1),
            &split_count,
        )
        .await;

        assert!(matches!(res, Err(EngineError::Other(_))), "got {res:?}");
    }
}
