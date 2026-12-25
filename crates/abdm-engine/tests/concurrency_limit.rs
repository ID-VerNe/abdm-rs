//! Integration tests for `DownloadManager` `max_concurrent_downloads` enforcement
//! and FIFO waiting queue behavior.

use abdm_core::{
    DownloadId, DownloadItem, DownloadSettings, DownloadStatus, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, StoragePaths,
};
use abdm_engine::{
    DownloadManager, DownloadManagerConfig, DownloadManagerEvent, DownloadMonitor, HttpClientConfig,
};
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::Notify;

const PAYLOAD_LEN: usize = 4096;

#[derive(Clone)]
struct GatedServerState {
    payload: Arc<Vec<u8>>,
    gates: Arc<Vec<Arc<Notify>>>,
    released: Arc<Mutex<HashSet<usize>>>,
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
    started_order: Arc<Mutex<Vec<usize>>>,
    started_set: Arc<Mutex<HashSet<usize>>>,
}

impl GatedServerState {
    fn new(count: usize) -> Self {
        Self {
            payload: Arc::new(vec![0x5Au8; PAYLOAD_LEN]),
            gates: Arc::new((0..count).map(|_| Arc::new(Notify::new())).collect()),
            released: Arc::new(Mutex::new(HashSet::new())),
            in_flight: Arc::new(AtomicUsize::new(0)),
            peak_in_flight: Arc::new(AtomicUsize::new(0)),
            started_order: Arc::new(Mutex::new(Vec::new())),
            started_set: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn release(&self, idx: usize) {
        self.released.lock().unwrap().insert(idx);
        self.gates[idx].notify_waiters();
    }

    fn release_all(&self) {
        let mut rel = self.released.lock().unwrap();
        for (idx, gate) in self.gates.iter().enumerate() {
            rel.insert(idx);
            gate.notify_waiters();
        }
    }

    fn started_snapshot(&self) -> Vec<usize> {
        self.started_order.lock().unwrap().clone()
    }

    fn peak(&self) -> usize {
        self.peak_in_flight.load(Ordering::SeqCst)
    }
}

async fn start_gated_server(state: GatedServerState) -> SocketAddr {
    let app = Router::new()
        .route("/gated/{idx}", get(serve_gated).head(head_gated))
        .route("/fast", get(serve_fast).head(head_fast))
        .route("/fail-500", get(serve_fail).head(serve_fail))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

async fn head_gated(State(st): State<GatedServerState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.payload.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .body(Body::empty())
        .unwrap()
}

async fn serve_gated(
    State(st): State<GatedServerState>,
    AxumPath(idx): AxumPath<usize>,
    headers: HeaderMap,
) -> Response {
    let cur = st.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
    st.peak_in_flight.fetch_max(cur, Ordering::SeqCst);

    if st.started_set.lock().unwrap().insert(idx) {
        st.started_order.lock().unwrap().push(idx);
    }

    struct InFlightGuard(Arc<AtomicUsize>);
    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let _guard = InFlightGuard(Arc::clone(&st.in_flight));

    loop {
        if st.released.lock().unwrap().contains(&idx) {
            break;
        }
        st.gates[idx].notified().await;
    }

    build_payload_response(&st.payload, &headers)
}

async fn head_fast(State(st): State<GatedServerState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.payload.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .body(Body::empty())
        .unwrap()
}

async fn serve_fast(State(st): State<GatedServerState>, headers: HeaderMap) -> Response {
    build_payload_response(&st.payload, &headers)
}

async fn serve_fail() -> Response {
    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Body::from("boom"))
        .unwrap()
}

fn build_payload_response(payload: &[u8], headers: &HeaderMap) -> Response {
    if let Some(raw) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = raw.strip_prefix("bytes=") {
            if let Some((s, e)) = spec.split_once('-') {
                if let Ok(start) = s.trim().parse::<usize>() {
                    let end = if e.trim().is_empty() {
                        payload.len() - 1
                    } else {
                        e.trim()
                            .parse::<usize>()
                            .unwrap_or(payload.len() - 1)
                            .min(payload.len() - 1)
                    };
                    if start <= end && start < payload.len() {
                        let slice = payload[start..=end].to_vec();
                        return Response::builder()
                            .status(StatusCode::PARTIAL_CONTENT)
                            .header(
                                header::CONTENT_RANGE,
                                format!("bytes {start}-{end}/{}", payload.len()),
                            )
                            .header(header::CONTENT_LENGTH, slice.len().to_string())
                            .body(Body::from(slice))
                            .unwrap();
                    }
                }
            }
        }
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, payload.len().to_string())
        .body(Body::from(payload.to_vec()))
        .unwrap()
}

fn new_manager(max_concurrent_downloads: u32) -> (TempDir, Arc<DownloadManager>) {
    let dir = TempDir::new().unwrap();
    let cfg = DownloadManagerConfig {
        storage_paths: StoragePaths::new(dir.path().join("meta")),
        settings: DownloadSettings {
            default_thread_count: 1,
            max_concurrent_downloads,
            max_download_retry_count: 0,
            ..DownloadSettings::default()
        },
        http_config: HttpClientConfig::default(),
        retry_base_delay: Duration::from_millis(10),
    };
    let mgr = DownloadManager::from_config(cfg).unwrap();
    (dir, mgr)
}

async fn add_http_item(
    mgr: &DownloadManager,
    out_dir: &std::path::Path,
    url: String,
    name: &str,
) -> DownloadId {
    let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(url),
        0,
        out_dir.to_string_lossy().into_owned(),
        name,
    ));
    mgr.add_download(NewDownloadItemProps::new(item))
        .await
        .unwrap()
}

async fn wait_until<F>(timeout: Duration, mut pred: F)
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("condition not satisfied within {timeout:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fifo_waiting_queue_enforces_cap_and_updates_monitor() {
    let state = GatedServerState::new(6);
    let addr = start_gated_server(state.clone()).await;
    let (dir, mgr) = new_manager(2);
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut ids = Vec::new();
    for i in 0..6 {
        ids.push(
            add_http_item(
                &mgr,
                &out_dir,
                format!("http://{addr}/gated/{i}"),
                &format!("fifo_{i}.bin"),
            )
            .await,
        );
    }

    let monitor = DownloadMonitor::start(Arc::clone(&mgr), Duration::from_millis(50));

    for &id in &ids {
        mgr.resume(id).await.unwrap();
    }

    wait_until(Duration::from_secs(5), || {
        state.started_snapshot().len() == 2
    })
    .await;

    assert_eq!(mgr.get_active_count(), 2);
    assert_eq!(mgr.waiting_ids(), ids[2..].to_vec());
    assert!(!mgr.is_waiting(ids[0]));
    assert!(!mgr.is_waiting(ids[1]));
    for &id in &ids[2..] {
        assert!(mgr.is_waiting(id));
    }

    let snap = monitor.refresh_now().await;
    assert_eq!(snap.active_count, 2);
    let waiting_in_snap: Vec<DownloadId> = snap
        .active
        .iter()
        .filter(|a| a.is_waiting)
        .map(|a| a.id)
        .collect();
    assert_eq!(waiting_in_snap, ids[2..].to_vec());
    for item in snap.active.iter().filter(|a| a.is_waiting) {
        assert!(item.can_be_paused());
        assert!(!item.can_be_resumed());
    }

    // Release items one by one and confirm FIFO promotion.
    for (i, &id) in ids.iter().enumerate() {
        state.release(i);
        let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(id))
            .await
            .expect("download timed out")
            .unwrap();
        assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));

        if i + 2 < ids.len() {
            let expected_started = i + 3;
            wait_until(Duration::from_secs(5), || {
                state.started_snapshot().len() >= expected_started
            })
            .await;
        }
    }

    let started = state.started_snapshot();
    assert_eq!(started.len(), 6);
    let mut initial_pair = started[..2].to_vec();
    initial_pair.sort_unstable();
    assert_eq!(initial_pair, vec![0, 1]);
    assert_eq!(&started[2..], &[2, 3, 4, 5]);
    assert!(
        state.peak() <= 2,
        "peak concurrent downloads exceeded cap: {}",
        state.peak()
    );
    assert!(mgr.waiting_ids().is_empty());
    assert_eq!(mgr.get_active_count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_resume_storm_never_exceeds_limit() {
    let state = GatedServerState::new(10);
    let addr = start_gated_server(state.clone()).await;
    let (dir, mgr) = new_manager(2);
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut ids = Vec::new();
    for i in 0..10 {
        ids.push(
            add_http_item(
                &mgr,
                &out_dir,
                format!("http://{addr}/gated/{i}"),
                &format!("storm_{i}.bin"),
            )
            .await,
        );
    }

    // Fire 10 concurrent resume calls simultaneously.
    let futs = ids.iter().map(|&id| {
        let m = Arc::clone(&mgr);
        async move { m.resume(id).await }
    });
    for res in futures_util::future::join_all(futs).await {
        res.unwrap();
    }

    wait_until(Duration::from_secs(5), || {
        state.started_snapshot().len() == 2
    })
    .await;
    assert_eq!(mgr.get_active_count(), 2);
    assert_eq!(mgr.waiting_ids().len(), 8);
    assert!(state.peak() <= 2);

    // Duplicate resume of an already-waiting item must not duplicate it in the queue.
    let waiting_before = mgr.waiting_ids();
    mgr.resume(waiting_before[0]).await.unwrap();
    assert_eq!(mgr.waiting_ids(), waiting_before);

    state.release_all();
    for &id in &ids {
        let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(id))
            .await
            .expect("download timed out")
            .unwrap();
        assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    }

    assert!(
        state.peak() <= 2,
        "concurrent resume storm exceeded cap: {}",
        state.peak()
    );
    assert!(mgr.waiting_ids().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_and_remove_waiting_items_and_pause_active_promotes_next() {
    let state = GatedServerState::new(5);
    let addr = start_gated_server(state.clone()).await;
    let (dir, mgr) = new_manager(1);
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut ids = Vec::new();
    for i in 0..5 {
        ids.push(
            add_http_item(
                &mgr,
                &out_dir,
                format!("http://{addr}/gated/{i}"),
                &format!("pr_{i}.bin"),
            )
            .await,
        );
    }

    for &id in &ids {
        mgr.resume(id).await.unwrap();
    }
    wait_until(Duration::from_secs(5), || {
        state.started_snapshot() == vec![0]
    })
    .await;
    assert_eq!(mgr.waiting_ids(), vec![ids[1], ids[2], ids[3], ids[4]]);

    // Pause waiting item 1 -> leaves waiting queue, transitions to Paused.
    mgr.pause(ids[1]).await.unwrap();
    assert!(!mgr.is_waiting(ids[1]));
    assert_eq!(mgr.waiting_ids(), vec![ids[2], ids[3], ids[4]]);
    let item1 = mgr.get_download(ids[1]).await.unwrap().unwrap();
    assert_eq!(item1.status(), DownloadStatus::Paused);

    // Remove waiting item 2 -> leaves waiting queue and storage.
    mgr.remove(ids[2], true).await.unwrap();
    assert!(!mgr.is_waiting(ids[2]));
    assert!(mgr.get_download(ids[2]).await.unwrap().is_none());
    assert_eq!(mgr.waiting_ids(), vec![ids[3], ids[4]]);

    // Pause active item 0 -> promotes waiting item 3 (skipping paused 1 and removed 2).
    mgr.pause(ids[0]).await.unwrap();
    wait_until(Duration::from_secs(5), || {
        state.started_snapshot() == vec![0, 3]
    })
    .await;
    assert_eq!(mgr.waiting_ids(), vec![ids[4]]);

    // Release 3 and 4 -> both complete; 1 and 2 must never have started.
    state.release(3);
    state.release(4);
    for &id in &[ids[3], ids[4]] {
        let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(id))
            .await
            .expect("download timed out")
            .unwrap();
        assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    }

    assert_eq!(state.started_snapshot(), vec![0, 3, 4]);
    assert!(mgr.waiting_ids().is_empty());
    assert_eq!(
        mgr.get_download(ids[1]).await.unwrap().unwrap().status(),
        DownloadStatus::Paused
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_active_download_promotes_next_waiting_item() {
    let state = GatedServerState::new(1);
    let addr = start_gated_server(state.clone()).await;
    let (dir, mgr) = new_manager(1);
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let failing_id = add_http_item(
        &mgr,
        &out_dir,
        format!("http://{addr}/fail-500"),
        "fail.bin",
    )
    .await;
    let next_id = add_http_item(&mgr, &out_dir, format!("http://{addr}/fast"), "ok.bin").await;

    mgr.resume(failing_id).await.unwrap();
    mgr.resume(next_id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(next_id))
        .await
        .expect("waiting download was not promoted after failure")
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert!(mgr.waiting_ids().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_settings_promotes_on_raise_and_does_not_interrupt_on_lower() {
    let state = GatedServerState::new(6);
    let addr = start_gated_server(state.clone()).await;
    let (dir, mgr) = new_manager(2);
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut ids = Vec::new();
    for i in 0..6 {
        ids.push(
            add_http_item(
                &mgr,
                &out_dir,
                format!("http://{addr}/gated/{i}"),
                &format!("live_{i}.bin"),
            )
            .await,
        );
    }

    for &id in &ids {
        mgr.resume(id).await.unwrap();
    }
    wait_until(Duration::from_secs(5), || {
        let mut started = state.started_snapshot();
        started.sort_unstable();
        started == vec![0, 1]
    })
    .await;
    assert_eq!(mgr.waiting_ids(), vec![ids[2], ids[3], ids[4], ids[5]]);

    // Raise limit from 2 -> 4: two waiting items (2 and 3) should start immediately.
    let mut s = mgr.settings();
    s.max_concurrent_downloads = 4;
    mgr.update_settings(s.clone());
    wait_until(Duration::from_secs(5), || {
        let mut started = state.started_snapshot();
        started.sort_unstable();
        started == vec![0, 1, 2, 3]
    })
    .await;
    assert_eq!(mgr.get_active_count(), 4);
    assert_eq!(mgr.waiting_ids(), vec![ids[4], ids[5]]);

    // Lower limit from 4 -> 1: existing 4 active items must NOT be interrupted.
    s.max_concurrent_downloads = 1;
    mgr.update_settings(s.clone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(mgr.get_active_count(), 4);
    assert_eq!(mgr.waiting_ids(), vec![ids[4], ids[5]]);

    // Finish item 0: active drops from 4 -> 3 (still >= 1), so 4 and 5 stay waiting.
    state.release(0);
    let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(ids[0]))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(mgr.get_active_count(), 3);
    assert_eq!(mgr.waiting_ids(), vec![ids[4], ids[5]]);

    // Set limit to 0 (unlimited): remaining waiting items 4 and 5 start immediately.
    s.max_concurrent_downloads = 0;
    mgr.update_settings(s);
    wait_until(Duration::from_secs(5), || {
        let mut started = state.started_snapshot();
        started.sort_unstable();
        started == vec![0, 1, 2, 3, 4, 5]
    })
    .await;
    assert!(mgr.waiting_ids().is_empty());

    state.release_all();
    for &id in &ids[1..] {
        let ev = tokio::time::timeout(Duration::from_secs(5), mgr.wait_for_download(id))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    }
}
