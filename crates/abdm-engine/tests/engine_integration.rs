//! Embedded axum mock HTTP server integration tests for `abdm-engine`.

use abdm_core::{
    DownloadCredentials, DownloadId, DownloadItem, DownloadJobStatus, DownloadListStorage,
    DownloadSettings, DownloadStatus, FileDownloadListStorage, FilePartListStorage,
    FileQueueStorage, HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, Parts, StoragePaths,
    TransactionalFileSaver,
};
use abdm_engine::{
    DownloadManager, DownloadManagerConfig, DownloadManagerEvent, DownloadMonitor, EngineError,
    HttpClientConfig, HttpDownloaderClient, RequestCredentials,
};
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::net::TcpListener;

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

fn deterministic_bytes(size: usize, seed: u64) -> Vec<u8> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut buf = vec![0u8; size];
    rng.fill_bytes(&mut buf);
    buf
}

fn parse_range_header(headers: &HeaderMap, total_len: usize) -> Option<(usize, usize)> {
    let raw = headers.get(header::RANGE)?.to_str().ok()?;
    let spec = raw.strip_prefix("bytes=")?;
    let (s, e) = spec.split_once('-')?;
    let start: usize = s.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end: usize = if e.trim().is_empty() {
        total_len - 1
    } else {
        e.trim().parse::<usize>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

#[derive(Clone)]
struct MockState {
    data: Arc<Vec<u8>>,
    big_data: Arc<Vec<u8>>,
    etag: Arc<Mutex<String>>,
    range_requests: Arc<AtomicUsize>,
    transient_fail_remaining: Arc<AtomicUsize>,
    slow_first_part: Arc<AtomicBool>,
    hls_init: Arc<Vec<u8>>,
    hls_segments: Arc<Vec<Vec<u8>>>,
    hls_low_hit: Arc<AtomicBool>,
    seen_headers: Arc<Mutex<HashMap<String, String>>>,
}

async fn start_mock_server(state: MockState) -> SocketAddr {
    let app = Router::new()
        .route("/file.bin", get(serve_ranged).head(head_ranged))
        .route("/big.bin", get(serve_big).head(head_big))
        .route("/no-range.bin", get(serve_no_range).head(head_no_range))
        .route("/slow-stream.bin", get(serve_slow_stream).head(head_ranged))
        .route("/flaky.bin", get(serve_flaky).head(head_flaky))
        .route("/redirect", get(serve_redirect))
        .route("/redirect-github", get(serve_redirect_github))
        .route(
            "/final-github",
            get(serve_github_asset).head(head_github_asset),
        )
        .route(
            "/final-utf8",
            get(serve_utf8_disposition).head(head_utf8_disposition),
        )
        .route("/hls/master.m3u8", get(serve_hls_master))
        .route("/hls/high/index.m3u8", get(serve_hls_high))
        .route("/hls/low/index.m3u8", get(serve_hls_low))
        .route("/hls/high/init.mp4", get(serve_hls_init))
        .route("/hls/high/{seg}", get(serve_hls_segment))
        .route("/hls/encrypted.m3u8", get(serve_hls_encrypted))
        .route("/hls/slow.m3u8", get(serve_hls_slow_playlist))
        .route("/hls/slow/{seg}", get(serve_hls_slow_segment))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

async fn head_ranged(State(st): State<MockState>) -> Response {
    let etag = st.etag.lock().unwrap().clone();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::empty())
        .unwrap()
}

async fn serve_ranged(State(st): State<MockState>, headers: HeaderMap) -> Response {
    let etag = st.etag.lock().unwrap().clone();
    if let Some((start, end)) = parse_range_header(&headers, st.data.len()) {
        st.range_requests.fetch_add(1, Ordering::Relaxed);
        let slice = st.data[start..=end].to_vec();
        let len = slice.len();
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_LENGTH, len.to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{}", st.data.len()),
            )
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, etag)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(slice))
            .unwrap();
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from((*st.data).clone()))
        .unwrap()
}

async fn head_big(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.big_data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, "\"big-v1\"")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::empty())
        .unwrap()
}

async fn serve_big(State(st): State<MockState>, headers: HeaderMap) -> Response {
    if let Some((start, end)) = parse_range_header(&headers, st.big_data.len()) {
        st.range_requests.fetch_add(1, Ordering::Relaxed);
        let slow = st.slow_first_part.load(Ordering::Relaxed) && start == 0;
        let data = Arc::clone(&st.big_data);
        let total = data.len();
        let chunk_len = end - start + 1;

        if slow {
            // Stream slowly in 64 KiB chunks so another worker finishes early and splits this range.
            let stream =
                async_stream::stream_slow(data, start, end, 64 * 1024, Duration::from_millis(35));
            return Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_LENGTH, chunk_len.to_string())
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{total}"),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::ETAG, "\"big-v1\"")
                .body(Body::from_stream(stream))
                .unwrap();
        }

        let slice = data[start..=end].to_vec();
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total}"),
            )
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, "\"big-v1\"")
            .body(Body::from(slice))
            .unwrap();
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.big_data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, "\"big-v1\"")
        .body(Body::from((*st.big_data).clone()))
        .unwrap()
}

mod async_stream {
    use bytes::Bytes;
    use futures_util::stream;
    use std::sync::Arc;
    use std::time::Duration;

    pub fn stream_slow(
        data: Arc<Vec<u8>>,
        start: usize,
        end: usize,
        chunk_size: usize,
        delay: Duration,
    ) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send {
        stream::unfold(
            (data, start, end, chunk_size, delay),
            |(data, pos, end, chunk_size, delay)| async move {
                if pos > end {
                    return None;
                }
                tokio::time::sleep(delay).await;
                let next_end = (pos + chunk_size - 1).min(end);
                let bytes = Bytes::copy_from_slice(&data[pos..=next_end]);
                Some((Ok(bytes), (data, next_end + 1, end, chunk_size, delay)))
            },
        )
    }
}

async fn head_no_range(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "none")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::empty())
        .unwrap()
}

async fn serve_no_range(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "none")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from((*st.data).clone()))
        .unwrap()
}

async fn serve_slow_stream(State(st): State<MockState>, headers: HeaderMap) -> Response {
    let (start, end) =
        parse_range_header(&headers, st.data.len()).unwrap_or((0, st.data.len() - 1));
    let total = st.data.len();
    let len = end - start + 1;
    let stream = async_stream::stream_slow(
        Arc::clone(&st.data),
        start,
        end,
        16 * 1024,
        Duration::from_millis(60),
    );
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        )
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, st.etag.lock().unwrap().clone())
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn head_flaky(State(st): State<MockState>) -> Response {
    let rem = st.transient_fail_remaining.load(Ordering::Relaxed);
    if rem > 0 {
        st.transient_fail_remaining.fetch_sub(1, Ordering::Relaxed);
        return (StatusCode::SERVICE_UNAVAILABLE, "temporary error").into_response();
    }
    head_ranged(State(st)).await
}

async fn serve_flaky(State(st): State<MockState>, headers: HeaderMap) -> Response {
    let rem = st.transient_fail_remaining.load(Ordering::Relaxed);
    if rem > 0 {
        st.transient_fail_remaining.fetch_sub(1, Ordering::Relaxed);
        return (StatusCode::SERVICE_UNAVAILABLE, "temporary error").into_response();
    }
    serve_ranged(State(st), headers).await
}

async fn serve_redirect() -> Redirect {
    Redirect::temporary("/final-utf8")
}

async fn serve_redirect_github() -> Redirect {
    Redirect::temporary("/final-github")
}

async fn head_github_asset(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, "\"0x8DF576C49F05609\"")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=ABDownloadManager_1.12.0_windows_x64.exe",
        )
        .body(Body::empty())
        .unwrap()
}

async fn serve_github_asset(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, "\"0x8DF576C49F05609\"")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=ABDownloadManager_1.12.0_windows_x64.exe",
        )
        .body(Body::from((*st.data).clone()))
        .unwrap()
}

async fn head_utf8_disposition(State(st): State<MockState>) -> Response {
    let cd = "attachment; filename=\"fallback.bin\"; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E6%96%87%E4%BB%B6.zip";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, HeaderValue::from_static(cd))
        .body(Body::empty())
        .unwrap()
}

async fn serve_utf8_disposition(State(st): State<MockState>) -> Response {
    let cd = "attachment; filename=\"fallback.bin\"; filename*=UTF-8''%E6%B5%8B%E8%AF%95%E6%96%87%E4%BB%B6.zip";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, st.data.len().to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, HeaderValue::from_static(cd))
        .body(Body::from((*st.data).clone()))
        .unwrap()
}

async fn serve_hls_master(State(st): State<MockState>, headers: HeaderMap) -> Response {
    if let Some(v) = headers.get("x-custom-token").and_then(|v| v.to_str().ok()) {
        st.seen_headers
            .lock()
            .unwrap()
            .insert("x-custom-token".into(), v.into());
    }
    let body = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=640x360
low/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080
high/index.m3u8
";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap()
}

async fn serve_hls_low(State(st): State<MockState>) -> Response {
    st.hls_low_hit.store(true, Ordering::Relaxed);
    let body = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-ENDLIST\n";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap()
}

async fn serve_hls_high(State(st): State<MockState>) -> Response {
    let mut body = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init.mp4\"\n",
    );
    for i in 0..st.hls_segments.len() {
        body.push_str(&format!("#EXTINF:4.0,\nseg{i}.ts\n"));
    }
    body.push_str("#EXT-X-ENDLIST\n");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap()
}

async fn serve_hls_init(State(st): State<MockState>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .body(Body::from((*st.hls_init).clone()))
        .unwrap()
}

async fn serve_hls_segment(
    State(st): State<MockState>,
    AxumPath(seg): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    if let Some(v) = headers.get("x-custom-token").and_then(|v| v.to_str().ok()) {
        st.seen_headers
            .lock()
            .unwrap()
            .insert("seg-token".into(), v.into());
    }
    let idx = seg
        .strip_prefix("seg")
        .and_then(|s| s.strip_suffix(".ts"))
        .and_then(|s| s.parse::<usize>().ok());
    match idx.and_then(|i| st.hls_segments.get(i)) {
        Some(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp2t")
            .body(Body::from(bytes.clone()))
            .unwrap(),
        None => (StatusCode::NOT_FOUND, "segment not found").into_response(),
    }
}

async fn serve_hls_encrypted() -> Response {
    let body = "\
#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-KEY:METHOD=AES-128,URI=\"http://127.0.0.1/key.bin\"
#EXTINF:4.0,
enc0.ts
#EXT-X-ENDLIST
";
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap()
}

const HLS_SLOW_SEGMENTS: usize = 3;
const HLS_SLOW_SEGMENT_SIZE: usize = 48 * 1024;

fn hls_slow_segment_bytes(idx: usize) -> Vec<u8> {
    deterministic_bytes(HLS_SLOW_SEGMENT_SIZE, 500 + idx as u64)
}

async fn serve_hls_slow_playlist() -> Response {
    let mut body = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for i in 0..HLS_SLOW_SEGMENTS {
        body.push_str(&format!("#EXTINF:4.0,\nslow/slow-seg{i}.ts\n"));
    }
    body.push_str("#EXT-X-ENDLIST\n");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap()
}

async fn serve_hls_slow_segment(AxumPath(seg): AxumPath<String>) -> Response {
    let idx = seg
        .strip_prefix("slow-seg")
        .and_then(|s| s.strip_suffix(".ts"))
        .and_then(|s| s.parse::<usize>().ok());
    let Some(idx) = idx.filter(|&i| i < HLS_SLOW_SEGMENTS) else {
        return (StatusCode::NOT_FOUND, "segment not found").into_response();
    };
    let data = Arc::new(hls_slow_segment_bytes(idx));
    let len = data.len();
    let stream = async_stream::stream_slow(data, 0, len - 1, 4096, Duration::from_millis(25));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CONTENT_TYPE, "video/mp2t")
        .body(Body::from_stream(stream))
        .unwrap()
}

fn default_mock_state() -> MockState {
    let data = deterministic_bytes(512 * 1024, 42);
    let big_data = deterministic_bytes(3 * 1024 * 1024, 99);
    let hls_init = deterministic_bytes(2048, 7);
    let hls_segments = (0..5)
        .map(|i| deterministic_bytes(16 * 1024 + i * 1000, 100 + i as u64))
        .collect();
    MockState {
        data: Arc::new(data),
        big_data: Arc::new(big_data),
        etag: Arc::new(Mutex::new("\"v1-etag\"".to_string())),
        range_requests: Arc::new(AtomicUsize::new(0)),
        transient_fail_remaining: Arc::new(AtomicUsize::new(0)),
        slow_first_part: Arc::new(AtomicBool::new(false)),
        hls_init: Arc::new(hls_init),
        hls_segments: Arc::new(hls_segments),
        hls_low_hit: Arc::new(AtomicBool::new(false)),
        seen_headers: Arc::new(Mutex::new(HashMap::new())),
    }
}

fn make_manager(tmp: &TempDir, settings: DownloadSettings) -> Arc<DownloadManager> {
    let cfg = DownloadManagerConfig {
        storage_paths: StoragePaths::new(tmp.path().join("store")),
        settings,
        http_config: HttpClientConfig::default(),
        retry_base_delay: Duration::from_millis(25),
    };
    DownloadManager::from_config(cfg).unwrap()
}

#[tokio::test]
async fn single_and_multi_connection_downloads_match_sha256() {
    let st = default_mock_state();
    let expected = sha256_hex(&st.data);
    let addr = start_mock_server(st.clone()).await;
    let url = format!("http://{addr}/file.bin");

    for threads in [1u32, 4u32, 8u32] {
        let tmp = TempDir::new().unwrap();
        let out_dir = tmp.path().join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        let settings = DownloadSettings {
            default_thread_count: threads,
            min_part_size: 16 * 1024,
            append_extension_to_incomplete_downloads: true,
            use_sparse_file_allocation: true,
            max_download_retry_count: 2,
            ..Default::default()
        };
        st.range_requests.store(0, Ordering::Relaxed);
        let mgr = make_manager(&tmp, settings);
        mgr.boot().await.unwrap();

        let item = HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(&url),
            0,
            out_dir.to_string_lossy().into_owned(),
            format!("file_{threads}.bin"),
        );
        let id = mgr
            .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
            .await
            .unwrap();
        mgr.start(id).await.unwrap();

        let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(id))
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev, DownloadManagerEvent::JobCompleted { .. }),
            "expected JobCompleted for threads={threads}, got {ev:?}"
        );

        let actual_bytes = std::fs::read(out_dir.join(format!("file_{threads}.bin"))).unwrap();
        assert_eq!(actual_bytes.len(), st.data.len());
        assert_eq!(sha256_hex(&actual_bytes), expected);
        if threads > 1 {
            assert!(
                st.range_requests.load(Ordering::Relaxed) >= threads as usize,
                "expected >= {threads} ranged requests"
            );
        }
        mgr.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn dynamic_part_splitting_triggers_and_matches_sha256() {
    let st = default_mock_state();
    st.slow_first_part.store(true, Ordering::Relaxed);
    let expected = sha256_hex(&st.big_data);
    let addr = start_mock_server(st.clone()).await;
    let url = format!("http://{addr}/big.bin");

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 4,
        min_part_size: 64 * 1024,
        dynamic_part_creation_mode: true,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };
    let mgr = make_manager(&tmp, settings);
    mgr.boot().await.unwrap();

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(&url),
        0,
        out_dir.to_string_lossy().into_owned(),
        "big.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(20), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));

    // Assert more than the initial 4 ranged requests were issued due to splitting.
    assert!(
        st.range_requests.load(Ordering::Relaxed) > 4,
        "expected dynamic split to produce > 4 range requests, got {}",
        st.range_requests.load(Ordering::Relaxed)
    );

    let actual = std::fs::read(out_dir.join("big.bin")).unwrap();
    assert_eq!(actual.len(), st.big_data.len());
    assert_eq!(sha256_hex(&actual), expected);
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_resumable_server_falls_back_to_single_stream() {
    let st = default_mock_state();
    let expected = sha256_hex(&st.data);
    let addr = start_mock_server(st.clone()).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 8,
        min_part_size: 16 * 1024,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };
    let mgr = make_manager(&tmp, settings);
    mgr.boot().await.unwrap();

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/no-range.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "no_range.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("no_range.bin")).unwrap()),
        expected
    );
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn pause_persist_reload_and_resume_matches_sha256() {
    let st = default_mock_state();
    let expected = sha256_hex(&st.data);
    let addr = start_mock_server(st.clone()).await;
    let slow_url = format!("http://{addr}/slow-stream.bin");

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 2,
        min_part_size: 16 * 1024,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };

    let id = {
        let mgr = make_manager(&tmp, settings.clone());
        mgr.boot().await.unwrap();

        let item = HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(&slow_url),
            0,
            out_dir.to_string_lossy().into_owned(),
            "resumed.bin",
        );
        let id = mgr
            .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
            .await
            .unwrap();
        mgr.start(id).await.unwrap();

        // Wait until some bytes have been downloaded, then pause.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(job) = mgr.get_job(id) {
                if job.downloaded_bytes() > 0 {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "download did not make progress");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        mgr.pause(id).await.unwrap();
        let persisted = mgr.get_download(id).await.unwrap().unwrap();
        assert_eq!(persisted.status(), DownloadStatus::Paused);
        let job = mgr.get_job(id).unwrap();
        let Parts::Ranged { list } = job.current_parts() else {
            panic!("expected ranged parts");
        };
        assert!(!list.is_empty());
        assert!(list.iter().map(|p| p.how_much_proceed()).sum::<i64>() > 0);
        mgr.shutdown().await.unwrap();
        id
    };

    // Reload a brand-new DownloadManager from the exact same storage directory.
    let mgr2 = make_manager(&tmp, settings);
    mgr2.boot().await.unwrap();
    let loaded = mgr2.get_download(id).await.unwrap().unwrap();
    assert_eq!(loaded.status(), DownloadStatus::Paused);

    mgr2.resume(id).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), mgr2.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("resumed.bin")).unwrap()),
        expected
    );
    mgr2.shutdown().await.unwrap();
}

#[tokio::test]
async fn redirect_and_utf8_content_disposition_extraction() {
    let st = default_mock_state();
    let addr = start_mock_server(st).await;

    let tmp = TempDir::new().unwrap();
    let mgr = make_manager(&tmp, DownloadSettings::default());
    let creds = RequestCredentials::new(format!("http://{addr}/redirect"));
    let info = mgr.probe_url(&creds).await.unwrap();

    assert!(info.is_successful());
    assert!(info.final_url.ends_with("/final-utf8"));
    assert_eq!(info.file_name.as_deref(), Some("测试文件.zip"));
    assert_eq!(info.mime_type.as_deref(), Some("application/zip"));
    assert!(info.resume_support);
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn retries_on_transient_503_and_completes() {
    let st = default_mock_state();
    st.transient_fail_remaining.store(2, Ordering::Relaxed);
    let expected = sha256_hex(&st.data);
    let addr = start_mock_server(st.clone()).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 2,
        min_part_size: 16 * 1024,
        max_download_retry_count: 4,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };
    let mgr = make_manager(&tmp, settings);
    mgr.boot().await.unwrap();

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/flaky.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "flaky.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("flaky.bin")).unwrap()),
        expected
    );
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn etag_change_fails_with_file_changed_error() {
    let st = default_mock_state();
    let addr = start_mock_server(st.clone()).await;
    let url = format!("http://{addr}/slow-stream.bin");

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 1,
        max_download_retry_count: 2,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };
    let mgr = make_manager(&tmp, settings);
    mgr.boot().await.unwrap();

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(&url),
        0,
        out_dir.to_string_lossy().into_owned(),
        "etag.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(job) = mgr.get_job(id) {
            if job.downloaded_bytes() > 0 {
                break;
            }
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    mgr.pause(id).await.unwrap();

    // Change the ETag on the server before resuming.
    *st.etag.lock().unwrap() = "\"v2-modified\"".to_string();

    mgr.resume(id).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    match ev {
        DownloadManagerEvent::JobError { reason, .. } => {
            assert!(
                reason.to_ascii_lowercase().contains("etag"),
                "expected ETag error reason, got: {reason}"
            );
        }
        other => panic!("expected JobError on ETag change, got {other:?}"),
    }
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn speed_limiter_throttles_download() {
    let st = default_mock_state();
    let expected = sha256_hex(&st.data);
    let addr = start_mock_server(st.clone()).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    // 512 KiB file with 256 KiB/s limit (256 KiB initial burst => remaining 256 KiB takes ~1s).
    let settings = DownloadSettings {
        default_thread_count: 1,
        global_speed_limit: 256 * 1024,
        append_extension_to_incomplete_downloads: true,
        ..Default::default()
    };
    let mgr = make_manager(&tmp, settings);
    mgr.boot().await.unwrap();

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/file.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "throttled.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();
    let start = Instant::now();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    let elapsed = start.elapsed();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert!(
        elapsed >= Duration::from_millis(600),
        "expected throttled download to take >= 600ms, got {elapsed:?}"
    );
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("throttled.bin")).unwrap()),
        expected
    );
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn hls_master_playlist_downloads_best_variant_and_concatenates() {
    let st = default_mock_state();
    let mut expected_buf = Vec::new();
    expected_buf.extend_from_slice(&st.hls_init);
    for seg in st.hls_segments.iter() {
        expected_buf.extend_from_slice(seg);
    }
    let expected = sha256_hex(&expected_buf);
    let addr = start_mock_server(st.clone()).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mgr = make_manager(
        &tmp,
        DownloadSettings {
            default_thread_count: 3,
            ..Default::default()
        },
    );
    mgr.boot().await.unwrap();

    let mut headers = HashMap::new();
    headers.insert("x-custom-token".to_string(), "secret-123".to_string());
    let mut creds = HlsDownloadCredentials::new(format!("http://{addr}/hls/master.m3u8"));
    creds.headers = Some(headers);

    let item = HlsDownloadItem::from_credentials(
        creds,
        0,
        out_dir.to_string_lossy().into_owned(),
        "video.ts",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(ev, DownloadManagerEvent::JobCompleted { .. }),
        "expected HLS JobCompleted, got {ev:?}"
    );
    assert!(!st.hls_low_hit.load(Ordering::Relaxed));
    assert_eq!(
        st.seen_headers
            .lock()
            .unwrap()
            .get("x-custom-token")
            .map(String::as_str),
        Some("secret-123")
    );
    assert_eq!(
        st.seen_headers
            .lock()
            .unwrap()
            .get("seg-token")
            .map(String::as_str),
        Some("secret-123")
    );

    let actual = std::fs::read(out_dir.join("video.ts")).unwrap();
    assert_eq!(actual.len(), expected_buf.len());
    assert_eq!(sha256_hex(&actual), expected);
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn hls_encrypted_playlist_returns_clear_error() {
    let st = default_mock_state();
    let addr = start_mock_server(st).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();

    let item = HlsDownloadItem::from_credentials(
        HlsDownloadCredentials::new(format!("http://{addr}/hls/encrypted.m3u8")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "enc.ts",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(item)))
        .await
        .unwrap();
    mgr.start(id).await.unwrap();

    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();
    match ev {
        DownloadManagerEvent::JobError { reason, .. } => {
            assert!(
                reason.contains("AES-128"),
                "expected AES-128 error, got: {reason}"
            );
        }
        other => panic!("expected JobError for encrypted HLS, got {other:?}"),
    }
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn duplicate_filename_strategies() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();

    let make_props = |strategy: OnDuplicateStrategy| {
        let mut p =
            NewDownloadItemProps::new(DownloadItem::Http(HttpDownloadItem::from_credentials(
                HttpDownloadCredentials::new("http://127.0.0.1:9/dup.bin"),
                0,
                out_dir.to_string_lossy().into_owned(),
                "dup.bin",
            )));
        p.on_duplicate_strategy = strategy;
        p
    };

    let id1 = mgr
        .add_download(make_props(OnDuplicateStrategy::AddNumber))
        .await
        .unwrap();
    assert_eq!(
        mgr.get_download(id1).await.unwrap().unwrap().name(),
        "dup.bin"
    );

    // AddNumber should auto-rename to dup_1.bin
    let id2 = mgr
        .add_download(make_props(OnDuplicateStrategy::AddNumber))
        .await
        .unwrap();
    assert_eq!(
        mgr.get_download(id2).await.unwrap().unwrap().name(),
        "dup_1.bin"
    );

    // Abort should fail cleanly
    let err = mgr
        .add_download(make_props(OnDuplicateStrategy::Abort))
        .await
        .unwrap_err();
    assert!(matches!(err, EngineError::DuplicateAbort(_)));

    // Override should replace id1 and keep name dup.bin
    let id3 = mgr
        .add_download(make_props(OnDuplicateStrategy::Override))
        .await
        .unwrap();
    assert!(mgr.get_download(id1).await.unwrap().is_none());
    assert_eq!(
        mgr.get_download(id3).await.unwrap().unwrap().name(),
        "dup.bin"
    );

    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn monitor_reports_active_and_completed_states() {
    let st = default_mock_state();
    let addr = start_mock_server(st).await;

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();
    let monitor = DownloadMonitor::start(Arc::clone(&mgr), Duration::from_millis(50));

    let item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/file.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "mon.bin",
    );
    let id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
        .await
        .unwrap();

    let snap_before = monitor.refresh_now().await;
    assert_eq!(snap_before.active.len(), 1);
    assert_eq!(snap_before.completed.len(), 0);

    mgr.start(id).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(id))
        .await
        .unwrap()
        .unwrap();

    let snap_after = monitor.refresh_now().await;
    assert!(snap_after
        .completed
        .iter()
        .any(|c| c.id == id && c.name == "mon.bin"));

    // Calling wait_for_download on an already-completed item must return immediately without hanging.
    let again = tokio::time::timeout(Duration::from_secs(2), mgr.wait_for_download(id))
        .await
        .expect("wait_for_download hung on already-completed item")
        .unwrap();
    assert!(matches!(again, DownloadManagerEvent::JobCompleted { .. }));

    monitor.stop();
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn github_style_302_unquoted_content_disposition_probe() {
    let st = default_mock_state();
    let expected_len = st.data.len() as i64;
    let addr = start_mock_server(st).await;

    let tmp = TempDir::new().unwrap();
    let mgr = make_manager(&tmp, DownloadSettings::default());
    let creds = RequestCredentials::new(format!("http://{addr}/redirect-github"));
    let info = mgr.probe_url(&creds).await.unwrap();

    assert!(info.is_successful());
    assert!(info.final_url.ends_with("/final-github"));
    assert_eq!(
        info.file_name.as_deref(),
        Some("ABDownloadManager_1.12.0_windows_x64.exe")
    );
    assert_eq!(info.total_length, Some(expected_len));
    assert_eq!(info.etag.as_deref(), Some("\"0x8DF576C49F05609\""));
    assert!(info.resume_support);
    mgr.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_lists_preexisting_completed_items_after_boot() {
    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path().join("store"));
    paths.ensure_dirs().unwrap();

    // Seed two pre-existing Completed JSON items directly (matching real user storage).
    let raw_0 = r#"{
  "type": "http",
  "id": 0,
  "folder": "C:\\Downloads\\ABDM",
  "name": "ABDownloadManager_1.12.0_windows_x64.exe",
  "link": "https://example.com/app.exe",
  "serverETag": "\"0x8DF576C49F05609\"",
  "contentLength": 78746114,
  "dateAdded": 1797937312160,
  "startTime": 1797937312274,
  "completeTime": 1797937315588,
  "status": "Completed",
  "preferredConnectionCount": 8,
  "speedLimit": 0
}"#;
    let raw_1 = raw_0
        .replace("\"id\": 0", "\"id\": 1")
        .replace("windows_x64.exe", "windows_x64_1.exe");
    std::fs::write(paths.downloads_dir().join("1.json"), raw_1).unwrap();
    std::fs::write(paths.downloads_dir().join("0.json"), raw_0).unwrap();

    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();
    let monitor = DownloadMonitor::start(Arc::clone(&mgr), Duration::from_millis(200));

    // Seeded synchronously on multi-thread runtime so frame 1 already shows completed items.
    let snap = monitor.snapshot();
    assert!(snap.active.is_empty());
    assert_eq!(snap.completed.len(), 2);
    assert_eq!(snap.completed[0].id, 0);
    assert_eq!(
        snap.completed[0].name,
        "ABDownloadManager_1.12.0_windows_x64.exe"
    );
    assert_eq!(snap.completed[1].id, 1);
    assert_eq!(
        snap.completed[1].name,
        "ABDownloadManager_1.12.0_windows_x64_1.exe"
    );
    assert_eq!(snap.completed[0].content_length, 78_746_114);

    monitor.stop();
    mgr.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_drops_removed_completed_items_automatically() {
    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path().join("store"));
    paths.ensure_dirs().unwrap();

    let raw_0 = r#"{
  "type": "http",
  "id": 0,
  "folder": "C:\\Downloads\\ABDM",
  "name": "a.exe",
  "link": "https://example.com/a.exe",
  "contentLength": 100,
  "dateAdded": 1797937312160,
  "startTime": 1797937312274,
  "completeTime": 1797937315588,
  "status": "Completed",
  "preferredConnectionCount": 1,
  "speedLimit": 0
}"#;
    let raw_1 = raw_0
        .replace("\"id\": 0", "\"id\": 1")
        .replace("a.exe", "b.exe");
    std::fs::write(paths.downloads_dir().join("0.json"), raw_0).unwrap();
    std::fs::write(paths.downloads_dir().join("1.json"), raw_1).unwrap();

    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();
    let monitor = DownloadMonitor::start(Arc::clone(&mgr), Duration::from_millis(50));

    assert_eq!(monitor.snapshot().completed.len(), 2);

    mgr.remove(0, true).await.unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let s = monitor.snapshot();
        if s.completed.len() == 1 && s.completed[0].id == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "monitor did not drop removed item 0 within 500ms; got {:?}",
            s.completed.iter().map(|c| c.id).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    mgr.remove(1, true).await.unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let s = monitor.snapshot();
        if s.completed.is_empty() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "monitor did not drop removed item 1 within 500ms"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    monitor.stop();
    mgr.shutdown().await.unwrap();
}

async fn wait_until_job_active(mgr: &Arc<DownloadManager>, id: i64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = mgr.get_job_status(id) {
            if status.is_active() {
                break;
            }
        }
        assert!(Instant::now() < deadline, "job {id} never became active");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn manager_runtime_controls_pause_all_reset_credentials_config_and_remove() {
    let st = default_mock_state();
    let expected = st.data.clone();
    let addr = start_mock_server(st).await;
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();

    // Missing-id behavior for control APIs.
    assert!(mgr.pause(999).await.is_ok());
    assert!(matches!(
        mgr.reset(999).await,
        Err(EngineError::NotFound(999))
    ));
    assert!(matches!(
        mgr.wait_for_download(999).await,
        Err(EngineError::NotFound(999))
    ));
    assert!(mgr.remove(999, true).await.is_ok());
    assert!(mgr.get_download(999).await.unwrap().is_none());
    assert!(mgr.get_job_status(999).is_none());
    assert!(mgr.active_job_snapshots().is_empty());
    assert_eq!(mgr.get_active_count(), 0);

    // Two slow downloads so pause_all has multiple active jobs.
    let slow1 = {
        let item = HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(format!("http://{addr}/slow-stream.bin")),
            0,
            out_dir.to_string_lossy().into_owned(),
            "slow1.bin",
        );
        mgr.add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
            .await
            .unwrap()
    };
    let slow2 = {
        let item = HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(format!("http://{addr}/slow-stream.bin")),
            0,
            out_dir.to_string_lossy().into_owned(),
            "slow2.bin",
        );
        mgr.add_download(NewDownloadItemProps::new(DownloadItem::Http(item)))
            .await
            .unwrap()
    };
    mgr.start(slow1).await.unwrap();
    mgr.start(slow2).await.unwrap();
    wait_until_job_active(&mgr, slow1).await;
    wait_until_job_active(&mgr, slow2).await;
    assert!(mgr.get_active_count() >= 1);
    assert!(!mgr.active_job_snapshots().is_empty());

    // Runtime settings updates propagate without touching the active jobs' state.
    mgr.limit_global_speed(64 * 1024);
    mgr.update_settings(DownloadSettings {
        default_thread_count: 2,
        global_speed_limit: 0,
        ..Default::default()
    });
    mgr.reload_settings();

    mgr.pause_all().await.unwrap();
    for id in [slow1, slow2] {
        assert!(matches!(
            mgr.get_job_status(id),
            Some(DownloadJobStatus::Canceled {
                is_normal: true,
                ..
            })
        ));
        let stored = mgr.get_download(id).await.unwrap().unwrap();
        assert_eq!(stored.status(), DownloadStatus::Paused);
        assert!(matches!(
            mgr.wait_for_download(id).await.unwrap(),
            DownloadManagerEvent::JobPaused { .. }
        ));
    }
    assert_eq!(mgr.get_active_count(), 0);

    // Remove a paused (non-completed) item: partial/temp output is cleaned up.
    mgr.remove(slow2, false).await.unwrap();
    assert!(mgr.get_download(slow2).await.unwrap().is_none());
    assert!(mgr.get_job_status(slow2).is_none());
    assert!(!out_dir.join("slow2.bin").exists());

    // Reset a paused item back to Added, rename via change_config, then update credentials.
    mgr.reset(slow1).await.unwrap();
    let reset_item = mgr.get_download(slow1).await.unwrap().unwrap();
    assert_eq!(reset_item.status(), DownloadStatus::Added);
    let renamed = mgr
        .change_config(slow1, None, Box::new(|item| item.set_name("renamed.bin")))
        .await
        .unwrap();
    assert_eq!(renamed.name(), "renamed.bin");
    assert_eq!(
        mgr.get_download(slow1).await.unwrap().unwrap().name(),
        "renamed.bin"
    );

    // Invalid credentials are rejected before touching the stored item.
    let err = mgr
        .update_credentials(
            slow1,
            DownloadCredentials::Http(HttpDownloadCredentials::new("not a valid url")),
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().to_ascii_lowercase().contains("url"),
        "unexpected error: {err:?}"
    );
    assert_eq!(
        mgr.get_download(slow1).await.unwrap().unwrap().link(),
        format!("http://{addr}/slow-stream.bin")
    );

    // Valid credentials update the link; download completes to the renamed file.
    let updated = mgr
        .update_credentials(
            slow1,
            DownloadCredentials::Http(HttpDownloadCredentials::new(format!(
                "http://{addr}/file.bin"
            ))),
        )
        .await
        .unwrap();
    assert_eq!(updated.link(), format!("http://{addr}/file.bin"));
    mgr.start(slow1).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(slow1))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    let output_path = out_dir.join("renamed.bin");
    assert_eq!(std::fs::read(&output_path).unwrap(), *expected);
    assert_eq!(
        mgr.get_download(slow1).await.unwrap().unwrap().status(),
        DownloadStatus::Completed
    );

    // Removing a completed item honors also_remove_file=true.
    mgr.remove(slow1, true).await.unwrap();
    assert!(!output_path.exists());
    assert!(mgr.wait_for_download(slow1).await.is_err());

    // Shutdown is idempotent.
    mgr.shutdown().await.unwrap();
    mgr.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hls_pause_resume_rename_remove_and_reset_lifecycle() {
    let st = default_mock_state();
    let expected_quick = {
        let mut buf = Vec::new();
        buf.extend_from_slice(&st.hls_init);
        for seg in st.hls_segments.iter() {
            buf.extend_from_slice(seg);
        }
        buf
    };
    let expected_slow = {
        let mut buf = Vec::new();
        for i in 0..HLS_SLOW_SEGMENTS {
            buf.extend_from_slice(&hls_slow_segment_bytes(i));
        }
        buf
    };
    let addr = start_mock_server(st).await;
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mgr = make_manager(&tmp, DownloadSettings::default());
    mgr.boot().await.unwrap();

    // Slow HLS: pause mid-flight, rename while paused, resume and verify output.
    let slow_hls = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(
            HlsDownloadItem::from_credentials(
                HlsDownloadCredentials::new(format!("http://{addr}/hls/slow.m3u8")),
                0,
                out_dir.to_string_lossy().into_owned(),
                "slow.ts",
            ),
        )))
        .await
        .unwrap();
    mgr.start(slow_hls).await.unwrap();
    wait_until_job_active(&mgr, slow_hls).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    mgr.pause(slow_hls).await.unwrap();
    let paused_status = mgr.get_job_status(slow_hls);
    assert!(
        matches!(
            paused_status,
            Some(DownloadJobStatus::Canceled {
                is_normal: true,
                ..
            })
        ),
        "status after pause: {paused_status:?}, item: {:?}",
        mgr.get_download(slow_hls)
            .await
            .unwrap()
            .map(|i| i.status())
    );
    assert_eq!(
        mgr.get_download(slow_hls).await.unwrap().unwrap().status(),
        DownloadStatus::Paused
    );
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(3), mgr.wait_for_download(slow_hls))
            .await
            .unwrap()
            .unwrap(),
        DownloadManagerEvent::JobPaused { .. }
    ));

    let renamed = mgr
        .change_config(
            slow_hls,
            None,
            Box::new(|item| item.set_name("slow-renamed.ts")),
        )
        .await
        .unwrap();
    assert_eq!(renamed.name(), "slow-renamed.ts");
    mgr.start(slow_hls).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(slow_hls))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    let slow_path = out_dir.join("slow-renamed.ts");
    assert_eq!(
        sha256_hex(&std::fs::read(&slow_path).unwrap()),
        sha256_hex(&expected_slow)
    );
    assert_eq!(
        std::fs::read(&slow_path).unwrap().len(),
        expected_slow.len()
    );

    // Completed HLS remove with also_remove_file=true deletes concatenated output.
    mgr.remove(slow_hls, true).await.unwrap();
    assert!(!slow_path.exists());
    assert!(mgr.get_download(slow_hls).await.unwrap().is_none());

    // Quick HLS: complete, reset to Added, restart, complete again, then remove.
    let quick_hls = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(
            HlsDownloadItem::from_credentials(
                HlsDownloadCredentials::new(format!("http://{addr}/hls/master.m3u8")),
                0,
                out_dir.to_string_lossy().into_owned(),
                "quick.ts",
            ),
        )))
        .await
        .unwrap();
    mgr.start(quick_hls).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(quick_hls))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("quick.ts")).unwrap()),
        sha256_hex(&expected_quick)
    );

    mgr.reset(quick_hls).await.unwrap();
    let reset_item = mgr.get_download(quick_hls).await.unwrap().unwrap();
    assert_eq!(reset_item.status(), DownloadStatus::Added);
    assert_eq!(mgr.get_job_status(quick_hls), Some(DownloadJobStatus::Idle));
    assert_eq!(mgr.get_active_count(), 0);

    mgr.start(quick_hls).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(quick_hls))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        sha256_hex(&std::fs::read(out_dir.join("quick.ts")).unwrap()),
        sha256_hex(&expected_quick)
    );
    mgr.remove(quick_hls, true).await.unwrap();
    assert!(!out_dir.join("quick.ts").exists());

    mgr.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hls_active_update_credentials_restarts_and_preserves_segments() {
    let st = default_mock_state();
    let expected_slow = {
        let mut buf = Vec::new();
        for i in 0..HLS_SLOW_SEGMENTS {
            buf.extend_from_slice(&hls_slow_segment_bytes(i));
        }
        buf
    };
    let addr = start_mock_server(st).await;
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mgr = make_manager(
        &tmp,
        DownloadSettings {
            default_thread_count: 1,
            ..Default::default()
        },
    );
    mgr.boot().await.unwrap();

    let hls_id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(
            HlsDownloadItem::from_credentials(
                HlsDownloadCredentials::new(format!("http://{addr}/hls/slow.m3u8")),
                0,
                out_dir.to_string_lossy().into_owned(),
                "active-hls-edit.ts",
            ),
        )))
        .await
        .unwrap();

    mgr.start(hls_id).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if mgr
            .get_job(hls_id)
            .is_some_and(|j| j.status().is_active() && j.progress_snapshot().downloaded_bytes > 0)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for active HLS download progress"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let bytes_before = mgr
        .get_job(hls_id)
        .unwrap()
        .progress_snapshot()
        .downloaded_bytes;
    assert!(bytes_before > 0);

    // Updating the link on an active HLS download pauses, persists, and resumes without losing segments.
    let updated_link = format!("http://{addr}/hls/slow.m3u8?refreshed=1");
    let mut updated_creds = HlsDownloadCredentials::new(updated_link.clone());
    updated_creds.download_page = Some("https://example.com/watch".into());
    updated_creds.user_agent = Some("ABDM-Test-UA/1.0".into());

    let updated = mgr
        .update_credentials(hls_id, DownloadCredentials::Hls(updated_creds))
        .await
        .unwrap();
    assert_eq!(updated.link(), updated_link);
    assert_eq!(updated.download_page(), Some("https://example.com/watch"));
    assert_eq!(updated.user_agent(), Some("ABDM-Test-UA/1.0"));

    let ev = tokio::time::timeout(Duration::from_secs(15), mgr.wait_for_download(hls_id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));

    let out_path = out_dir.join("active-hls-edit.ts");
    assert_eq!(
        sha256_hex(&std::fs::read(&out_path).unwrap()),
        sha256_hex(&expected_slow)
    );
    mgr.shutdown().await.unwrap();
}

struct CountingDownloadListStorage {
    inner: FileDownloadListStorage,
    get_all_calls: Arc<AtomicUsize>,
}

impl CountingDownloadListStorage {
    fn new(inner: FileDownloadListStorage, get_all_calls: Arc<AtomicUsize>) -> Self {
        Self {
            inner,
            get_all_calls,
        }
    }
}

#[async_trait::async_trait]
impl DownloadListStorage for CountingDownloadListStorage {
    async fn get_all(&self) -> abdm_core::Result<Vec<DownloadItem>> {
        self.get_all_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.get_all().await
    }

    async fn get_by_id(&self, id: DownloadId) -> abdm_core::Result<Option<DownloadItem>> {
        self.inner.get_by_id(id).await
    }

    async fn add(&self, item: &DownloadItem) -> abdm_core::Result<()> {
        self.inner.add(item).await
    }

    async fn update(&self, item: &DownloadItem) -> abdm_core::Result<()> {
        self.inner.update(item).await
    }

    async fn remove_by_id(&self, id: DownloadId) -> abdm_core::Result<()> {
        self.inner.remove_by_id(id).await
    }

    async fn get_last_id(&self) -> abdm_core::Result<DownloadId> {
        self.inner.get_last_id().await
    }

    async fn next_id(&self) -> abdm_core::Result<DownloadId> {
        self.inner.next_id().await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_idle_pause_cached_index_and_lifecycle_updates() {
    let st = default_mock_state();
    let addr = start_mock_server(st).await;

    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path().join("store"));
    paths.ensure_dirs().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let saver = TransactionalFileSaver::new();
    let file_store = FileDownloadListStorage::new(paths.downloads_dir(), saver.clone());
    for id in 0..5i64 {
        let mut item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(format!("https://example.test/completed_{id}.bin")),
            1024 + id,
            out_dir.to_string_lossy().into_owned(),
            format!("completed_{id}.bin"),
        ));
        item.set_id(id);
        item.set_status(DownloadStatus::Completed);
        item.set_complete_time(Some(1_700_000_000_000 + id));
        file_store.add(&item).await.unwrap();
    }

    let get_all_calls = Arc::new(AtomicUsize::new(0));
    let counting_store: Arc<dyn DownloadListStorage> = Arc::new(CountingDownloadListStorage::new(
        file_store,
        Arc::clone(&get_all_calls),
    ));
    let part_store = Arc::new(FilePartListStorage::new(paths.parts_dir(), saver.clone()));
    let queue_store = Arc::new(FileQueueStorage::new(paths.queues_dir(), saver));
    let data_dir = paths.base_dir.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();

    let mgr = DownloadManager::new(
        counting_store,
        part_store,
        queue_store,
        DownloadSettings::default(),
        client,
        data_dir,
        Duration::from_millis(50),
    );
    mgr.boot().await.unwrap();
    assert_eq!(
        get_all_calls.load(Ordering::SeqCst),
        1,
        "boot should perform exactly one get_all scan"
    );

    let monitor = DownloadMonitor::start(Arc::clone(&mgr), Duration::from_millis(40));
    let initial = monitor.snapshot();
    assert!(initial.active.is_empty());
    assert_eq!(initial.completed.len(), 5);
    assert_eq!(
        get_all_calls.load(Ordering::SeqCst),
        1,
        "DownloadMonitor::start should reuse DownloadManager's cached index without extra get_all"
    );

    // While idle across multiple poll intervals, monitor must neither scan storage nor wake up.
    let mut rx = monitor.subscribe();
    let _ = rx.borrow_and_update();
    tokio::time::sleep(Duration::from_millis(240)).await;
    assert_eq!(
        get_all_calls.load(Ordering::SeqCst),
        1,
        "idle monitor must perform zero get_all scans"
    );
    assert!(
        !rx.has_changed().unwrap(),
        "idle monitor must not publish periodic snapshots while idle"
    );

    // Starting an active download must automatically resume periodic snapshots without extra get_all.
    let slow_item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/slow-stream.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "slow-mon.bin",
    );
    let slow_id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(slow_item)))
        .await
        .unwrap();
    assert_eq!(get_all_calls.load(Ordering::SeqCst), 1);

    mgr.start(slow_id).await.unwrap();
    let mut active_updates = 0usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    while active_updates < 3 && Instant::now() < deadline {
        if tokio::time::timeout(Duration::from_millis(500), rx.changed())
            .await
            .is_ok()
        {
            let snap = rx.borrow_and_update().clone();
            if snap.active_count >= 1 {
                active_updates += 1;
            }
        }
    }
    assert!(
        active_updates >= 3,
        "expected periodic monitor snapshots to resume during active download; got {active_updates}"
    );
    assert_eq!(
        get_all_calls.load(Ordering::SeqCst),
        1,
        "active download polling must reuse cached completed items with zero get_all calls"
    );

    mgr.remove(slow_id, true).await.unwrap();

    // Completing a new download updates MonitorSnapshot::completed with zero extra get_all calls.
    let fast_item = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(format!("http://{addr}/file.bin")),
        0,
        out_dir.to_string_lossy().into_owned(),
        "fast-mon.bin",
    );
    let fast_id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Http(fast_item)))
        .await
        .unwrap();
    mgr.start(fast_id).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(fast_id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let snap = monitor.snapshot();
        if snap.completed.len() == 6
            && snap
                .completed
                .iter()
                .any(|c| c.id == fast_id && c.name == "fast-mon.bin")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "monitor did not reflect completed item {fast_id} automatically"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert_eq!(get_all_calls.load(Ordering::SeqCst), 1);

    // Removing a completed item updates MonitorSnapshot::completed with zero extra get_all calls.
    mgr.remove(0, true).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let snap = monitor.snapshot();
        if snap.completed.len() == 5 && snap.completed.iter().all(|c| c.id != 0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "monitor did not drop removed completed item 0 automatically"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert_eq!(get_all_calls.load(Ordering::SeqCst), 1);

    // Once all downloads are inactive again, periodic polling pauses again.
    let _ = rx.borrow_and_update();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !rx.has_changed().unwrap(),
        "monitor should return to idle pause after downloads finish"
    );
    assert_eq!(get_all_calls.load(Ordering::SeqCst), 1);

    monitor.stop();
    mgr.shutdown().await.unwrap();
}

#[tokio::test]
async fn hls_strips_credentials_on_cross_origin_variants_init_map_and_segments() {
    type CapturedRequests = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

    fn capture_headers(path: &str, headers: &HeaderMap, log: &CapturedRequests) {
        let mut map = HashMap::new();
        for (k, v) in headers {
            if let Ok(s) = v.to_str() {
                map.insert(k.as_str().to_ascii_lowercase(), s.to_string());
            }
        }
        log.lock().unwrap().push((path.to_string(), map));
    }

    let origin_a_reqs: CapturedRequests = Arc::new(Mutex::new(Vec::new()));
    let origin_b_reqs: CapturedRequests = Arc::new(Mutex::new(Vec::new()));

    // Spawn Origin B (third-party host) serving cross-origin variant, init map, and segment.
    let b_reqs = Arc::clone(&origin_b_reqs);
    let b_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let b_addr = b_listener.local_addr().unwrap();
    let origin_b = format!("http://{b_addr}");

    let b_origin_clone = origin_b.clone();
    let b_app = Router::new()
        .route(
            "/variant.m3u8",
            get({
                let log = Arc::clone(&b_reqs);
                let origin_b = b_origin_clone.clone();
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    let origin_b = origin_b.clone();
                    async move {
                        capture_headers("/variant.m3u8", &headers, &log);
                        let body = format!(
                            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n\
                             #EXT-X-MAP:URI=\"{origin_b}/init.mp4\"\n\
                             #EXTINF:4.0,\n{origin_b}/seg0.ts\n#EXT-X-ENDLIST\n"
                        );
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
                            .body(Body::from(body))
                            .unwrap()
                    }
                }
            }),
        )
        .route(
            "/init.mp4",
            get({
                let log = Arc::clone(&b_reqs);
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    async move {
                        capture_headers("/init.mp4", &headers, &log);
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(b"INIT".to_vec()))
                            .unwrap()
                    }
                }
            }),
        )
        .route(
            "/seg0.ts",
            get({
                let log = Arc::clone(&b_reqs);
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    async move {
                        capture_headers("/seg0.ts", &headers, &log);
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(b"SEG0".to_vec()))
                            .unwrap()
                    }
                }
            }),
        );
    tokio::spawn(async move {
        axum::serve(b_listener, b_app).await.unwrap();
    });

    // Spawn Origin A serving master playlist pointing to Origin B variant, plus a same-origin media playlist.
    let a_reqs = Arc::clone(&origin_a_reqs);
    let a_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a_addr = a_listener.local_addr().unwrap();
    let origin_a = format!("http://{a_addr}");

    let a_app = Router::new()
        .route(
            "/master.m3u8",
            get({
                let log = Arc::clone(&a_reqs);
                let origin_b = origin_b.clone();
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    let origin_b = origin_b.clone();
                    async move {
                        capture_headers("/master.m3u8", &headers, &log);
                        let body = format!(
                            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000\n{origin_b}/variant.m3u8\n"
                        );
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
                            .body(Body::from(body))
                            .unwrap()
                    }
                }
            }),
        )
        .route(
            "/same-origin.m3u8",
            get({
                let log = Arc::clone(&a_reqs);
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    async move {
                        capture_headers("/same-origin.m3u8", &headers, &log);
                        let body = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg-same.ts\n#EXT-X-ENDLIST\n";
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
                            .body(Body::from(body))
                            .unwrap()
                    }
                }
            }),
        )
        .route(
            "/seg-same.ts",
            get({
                let log = Arc::clone(&a_reqs);
                move |headers: HeaderMap| {
                    let log = Arc::clone(&log);
                    async move {
                        capture_headers("/seg-same.ts", &headers, &log);
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(b"SAME".to_vec()))
                            .unwrap()
                    }
                }
            }),
        );
    tokio::spawn(async move {
        axum::serve(a_listener, a_app).await.unwrap();
    });

    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mgr = DownloadManager::from_config(DownloadManagerConfig {
        storage_paths: StoragePaths::new(tmp.path().join("data")),
        settings: DownloadSettings::default(),
        http_config: HttpClientConfig::default(),
        retry_base_delay: Duration::from_millis(20),
    })
    .unwrap();
    mgr.boot().await.unwrap();

    // 1. Cross-origin HLS download (Origin A master -> Origin B variant, init.mp4, seg0.ts).
    let mut cross_creds = HlsDownloadCredentials::new(format!("{origin_a}/master.m3u8"));
    cross_creds.headers = Some(HashMap::from([
        ("Cookie".into(), "session=INERT_COOKIE_MARKER".into()),
        ("Authorization".into(), "Bearer INERT_BEARER_MARKER".into()),
        ("X-Custom".into(), "keep-non-auth".into()),
    ]));
    cross_creds.username = Some("inert_user".into());
    cross_creds.password = Some("INERT_BASIC_MARKER".into());

    let cross_item = HlsDownloadItem::from_credentials(
        cross_creds,
        0,
        out_dir.to_string_lossy().into_owned(),
        "cross.ts",
    );
    let cross_id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(cross_item)))
        .await
        .unwrap();
    mgr.start(cross_id).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(cross_id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(
        std::fs::read(out_dir.join("cross.ts")).unwrap(),
        b"INITSEG0"
    );

    // Origin B must have served /variant.m3u8, /init.mp4, and /seg0.ts with ZERO auth/cookie headers.
    {
        let b_log = origin_b_reqs.lock().unwrap();
        let paths: Vec<&str> = b_log.iter().map(|(p, _)| p.as_str()).collect();
        assert!(
            paths.contains(&"/variant.m3u8"),
            "missing /variant.m3u8: {paths:?}"
        );
        assert!(paths.contains(&"/init.mp4"), "missing /init.mp4: {paths:?}");
        assert!(paths.contains(&"/seg0.ts"), "missing /seg0.ts: {paths:?}");
        for (path, hdrs) in b_log.iter() {
            for forbidden in ["cookie", "cookie2", "authorization", "proxy-authorization"] {
                assert!(
                    !hdrs.contains_key(forbidden),
                    "origin B {path} leaked {forbidden}: {hdrs:?}"
                );
            }
            assert_eq!(
                hdrs.get("x-custom").map(String::as_str),
                Some("keep-non-auth")
            );
        }
    }

    // 2. Same-origin HLS download retains Cookie and Basic Auth headers.
    let mut same_creds = HlsDownloadCredentials::new(format!("{origin_a}/same-origin.m3u8"));
    same_creds.headers = Some(HashMap::from([(
        "Cookie".into(),
        "session=INERT_COOKIE_MARKER".into(),
    )]));
    same_creds.username = Some("inert_user".into());
    same_creds.password = Some("INERT_BASIC_MARKER".into());

    let same_item = HlsDownloadItem::from_credentials(
        same_creds,
        0,
        out_dir.to_string_lossy().into_owned(),
        "same.ts",
    );
    let same_id = mgr
        .add_download(NewDownloadItemProps::new(DownloadItem::Hls(same_item)))
        .await
        .unwrap();
    mgr.start(same_id).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(10), mgr.wait_for_download(same_id))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DownloadManagerEvent::JobCompleted { .. }));
    assert_eq!(std::fs::read(out_dir.join("same.ts")).unwrap(), b"SAME");

    {
        let a_log = origin_a_reqs.lock().unwrap();
        let seg_same = a_log
            .iter()
            .find(|(p, _)| p == "/seg-same.ts")
            .expect("expected same-origin segment request");
        assert_eq!(
            seg_same.1.get("cookie").map(String::as_str),
            Some("session=INERT_COOKIE_MARKER")
        );
        assert!(
            seg_same
                .1
                .get("authorization")
                .is_some_and(|v| v.starts_with("Basic ")),
            "expected Basic auth on same-origin segment, got: {:?}",
            seg_same.1
        );
    }

    mgr.shutdown().await.unwrap();
}
