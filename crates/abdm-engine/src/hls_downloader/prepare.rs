//! HLS playlist fetching, variant resolution, segment list construction, and
//! resume validation against on-disk segment files.

use crate::destination::SegmentedDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::hls_downloader::segment_worker::SegmentRuntime;
use crate::hls_parser::{
    is_hls_content_type, parse_m3u8, resolve_hls_url, HlsPlaylist, MediaPlaylist,
};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use abdm_core::{MediaSegment, PartDownloadStatus};
use parking_lot::RwLock;
use std::collections::HashSet;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_HLS_PLAYLIST_BYTES: usize = 4 * 1024 * 1024;
const MAX_MASTER_REDIRECT_DEPTH: usize = 4;

/// Fetch and resolve an M3U8 playlist (following master playlists to highest-bandwidth variant).
pub(super) async fn fetch_media_playlist(
    client: &HttpDownloaderClient,
    base_creds: &RequestCredentials,
    cancel: &CancellationToken,
) -> EngineResult<(String, MediaPlaylist)> {
    let mut current_url = base_creds.link.clone();
    for _depth in 0..MAX_MASTER_REDIRECT_DEPTH {
        let mut creds = base_creds.clone();
        creds.link = current_url.clone();
        let (resp, info) = tokio::select! {
            () = cancel.cancelled() => return Err(EngineError::Cancelled),
            r = client.connect(&creds, None, None) => r?,
        };
        info.expect_success()?;

        if let Some(ref ct) = info.mime_type {
            if !is_hls_content_type(ct) {
                if let Some(len) = info.content_length {
                    if len as usize > MAX_HLS_PLAYLIST_BYTES {
                        return Err(EngineError::BadHlsResponse(format!(
                            "unexpected content-type '{ct}' and body too large ({len} bytes)"
                        )));
                    }
                }
            }
        }

        let final_url = info.final_url.clone();
        let body_bytes = tokio::select! {
            () = cancel.cancelled() => return Err(EngineError::Cancelled),
            b = resp.bytes() => b?,
        };
        if body_bytes.len() > MAX_HLS_PLAYLIST_BYTES {
            return Err(EngineError::BadHlsResponse(format!(
                "HLS playlist exceeded max size ({} bytes)",
                body_bytes.len()
            )));
        }
        let text = String::from_utf8(body_bytes.to_vec()).map_err(|e| {
            EngineError::BadHlsResponse(format!("playlist is not valid UTF-8: {e}"))
        })?;

        let parsed = parse_m3u8(&text).map_err(|e| EngineError::BadHlsResponse(e.to_string()))?;

        match parsed {
            HlsPlaylist::Master(master) => {
                let best = master.best_variant().ok_or_else(|| {
                    EngineError::BadHlsResponse("master playlist has no variants".into())
                })?;
                current_url = resolve_hls_url(&final_url, &best.uri)?;
                continue;
            }
            HlsPlaylist::Media(media) => {
                if media.is_encrypted() {
                    let method = media.first_encryption_method().unwrap_or("unknown");
                    return Err(EngineError::UnsupportedHls(format!(
                        "encrypted HLS playlist (METHOD={method}) is not supported"
                    )));
                }
                if media.segments.is_empty() {
                    return Err(EngineError::BadHlsResponse(
                        "media playlist has no segments".into(),
                    ));
                }
                return Ok((final_url, media));
            }
        }
    }

    Err(EngineError::BadHlsResponse(
        "too many nested master playlist redirects".into(),
    ))
}

/// Convert a parsed [`MediaPlaylist`] into runtime segment entries (including optional `#EXT-X-MAP`).
pub(super) fn build_segments_from_playlist(
    playlist_url: &str,
    playlist: &MediaPlaylist,
) -> EngineResult<Vec<Arc<SegmentRuntime>>> {
    let mut list = Vec::with_capacity(playlist.segments.len() + 1);
    let base_seq = playlist.media_sequence as i64;
    let mut next_id = if playlist.init_map.is_some() {
        base_seq.saturating_sub(1)
    } else {
        base_seq
    };

    if let Some(init_map) = &playlist.init_map {
        let abs_uri = resolve_hls_url(playlist_url, &init_map.uri)?;
        list.push(Arc::new(SegmentRuntime::new(MediaSegment::new(
            next_id, abs_uri, 0.0,
        ))));
        next_id += 1;
    }

    for seg in &playlist.segments {
        let abs_uri = resolve_hls_url(playlist_url, &seg.uri)?;
        list.push(Arc::new(SegmentRuntime::new(MediaSegment::new(
            next_id,
            abs_uri,
            seg.duration,
        ))));
        next_id += 1;
    }

    Ok(list)
}

/// Reset any persisted completed segment whose temp file is missing from disk.
pub(super) async fn revalidate_existing_segments(
    destination: &RwLock<SegmentedDownloadDestination>,
    segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
) {
    let temp_dir = destination.read().temp_dir().to_path_buf();
    let present_files: HashSet<String> = tokio::task::spawn_blocking(move || {
        let mut present = HashSet::new();
        if let Ok(entries) = std::fs::read_dir(&temp_dir) {
            for entry in entries.flatten() {
                if let Ok(name) = entry.file_name().into_string() {
                    present.insert(name);
                }
            }
        }
        present
    })
    .await
    .unwrap_or_default();

    for s in segments.read().iter() {
        let mut guard = s.segment.lock();
        if guard.is_completed && !present_files.contains(&guard.segment_index.to_string()) {
            guard.reset_current();
            s.set_status(PartDownloadStatus::Idle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hls_parser::parse_m3u8;
    use crate::http_client::HttpClientConfig;
    use abdm_core::MediaSegment;
    use axum::body::Body;
    use axum::http::{header, StatusCode};
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use std::io::Write;
    use tokio::net::TcpListener;

    const HLS_CT: &str = "application/vnd.apple.mpegurl";

    fn m3u8_response(body: &'static str) -> Response {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, HLS_CT)
            .body(Body::from(body))
            .unwrap()
    }

    async fn serve_ok() -> Response {
        m3u8_response(
            "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\nseg0.ts\n#EXT-X-ENDLIST\n",
        )
    }

    async fn serve_master() -> Response {
        m3u8_response(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5000\nhigh.m3u8\n",
        )
    }

    async fn serve_bad() -> Response {
        m3u8_response("this is not an m3u8 playlist")
    }

    async fn serve_empty() -> Response {
        m3u8_response("#EXTM3U\n#EXT-X-ENDLIST\n")
    }

    async fn serve_novariant() -> Response {
        m3u8_response("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\n")
    }

    async fn serve_master_loop() -> Response {
        m3u8_response("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nloop.m3u8\n")
    }

    async fn serve_huge_hls() -> Response {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, HLS_CT)
            .body(Body::from(vec![b'#'; MAX_HLS_PLAYLIST_BYTES + 1]))
            .unwrap()
    }

    async fn serve_huge_octet() -> Response {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::from(vec![b'x'; MAX_HLS_PLAYLIST_BYTES + 1]))
            .unwrap()
    }

    async fn serve_not_found() -> Response {
        Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap()
    }

    async fn serve_hang() -> Response {
        std::future::pending::<Response>().await
    }

    async fn spawn_playlist_server() -> String {
        let app = Router::new()
            .route("/ok.m3u8", get(serve_ok))
            .route("/master.m3u8", get(serve_master))
            .route("/high.m3u8", get(serve_ok))
            .route("/bad.m3u8", get(serve_bad))
            .route("/empty.m3u8", get(serve_empty))
            .route("/novariant.m3u8", get(serve_novariant))
            .route("/loop.m3u8", get(serve_master_loop))
            .route("/huge-hls.m3u8", get(serve_huge_hls))
            .route("/huge-octet.m3u8", get(serve_huge_octet))
            .route("/notfound.m3u8", get(serve_not_found))
            .route("/hang.m3u8", get(serve_hang));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    async fn fetch(base: &str, path: &str) -> EngineResult<(String, MediaPlaylist)> {
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let creds = RequestCredentials::new(format!("{base}{path}"));
        fetch_media_playlist(&client, &creds, &CancellationToken::new()).await
    }

    #[tokio::test]
    async fn fetch_media_playlist_rejects_bad_responses_and_oversized_bodies() {
        let base = spawn_playlist_server().await;

        let err = fetch(&base, "/notfound.m3u8").await.unwrap_err();
        assert!(
            matches!(
                err,
                EngineError::HttpStatus {
                    status_code: 404,
                    ..
                }
            ),
            "got {err:?}"
        );

        let err = fetch(&base, "/bad.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("missing #EXTM3U")),
            "got {err:?}"
        );

        let err = fetch(&base, "/empty.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("no segments")),
            "got {err:?}"
        );

        let err = fetch(&base, "/novariant.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("no variants")),
            "got {err:?}"
        );

        let err = fetch(&base, "/loop.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("too many nested")),
            "got {err:?}"
        );

        let err = fetch(&base, "/huge-hls.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("exceeded max size")),
            "got {err:?}"
        );

        let err = fetch(&base, "/huge-octet.m3u8").await.unwrap_err();
        assert!(
            matches!(&err, EngineError::BadHlsResponse(m) if m.contains("unexpected content-type")),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn fetch_media_playlist_returns_cancelled_before_request() {
        let base = spawn_playlist_server().await;
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let creds = RequestCredentials::new(format!("{base}/hang.m3u8"));
        let cancel = CancellationToken::new();
        cancel.cancel();

        let res = fetch_media_playlist(&client, &creds, &cancel).await;
        assert!(matches!(res, Err(EngineError::Cancelled)), "got {res:?}");
    }

    #[tokio::test]
    async fn fetch_media_playlist_follows_master_to_highest_bandwidth_variant() {
        let base = spawn_playlist_server().await;

        let (final_url, media) = fetch(&base, "/master.m3u8").await.unwrap();

        assert_eq!(final_url, format!("{base}/high.m3u8"));
        assert_eq!(media.media_sequence, 3);
        assert_eq!(media.segments.len(), 1);
        assert_eq!(media.segments[0].uri, "seg0.ts");
    }

    #[test]
    fn build_segments_from_playlist_maps_init_map_byte_range_and_sequence() {
        let playlist = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:10\n#EXT-X-TARGETDURATION:4\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n#EXTINF:4,\n#EXT-X-BYTERANGE:1000@720\nseg0.ts\n\
#EXTINF:4,\n#EXT-X-BYTERANGE:500\nseg1.ts\n#EXT-X-ENDLIST\n";
        let HlsPlaylist::Media(media) = parse_m3u8(playlist).unwrap() else {
            panic!("expected media playlist");
        };
        assert_eq!(
            media.segments[0].byte_range.map(|b| (b.length, b.offset)),
            Some((1000, Some(720)))
        );
        assert_eq!(
            media.segments[1].byte_range.map(|b| (b.length, b.offset)),
            Some((500, Some(1720)))
        );

        let segs =
            build_segments_from_playlist("https://cdn.example.com/vod/index.m3u8", &media).unwrap();
        assert_eq!(segs.len(), 3);
        let init = segs[0].snapshot();
        assert_eq!(init.segment_index, 9);
        assert_eq!(init.link, "https://cdn.example.com/vod/init.mp4");
        assert_eq!(init.duration, 0.0);
        let s0 = segs[1].snapshot();
        assert_eq!(s0.segment_index, 10);
        assert_eq!(s0.link, "https://cdn.example.com/vod/seg0.ts");
        assert_eq!(s0.duration, 4.0);
        let s1 = segs[2].snapshot();
        assert_eq!(s1.segment_index, 11);
        assert_eq!(s1.link, "https://cdn.example.com/vod/seg1.ts");

        // Without EXT-X-MAP segment ids start at the media sequence.
        let HlsPlaylist::Media(plain) =
            parse_m3u8("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:2\n#EXTINF:1,\na.ts\n#EXT-X-ENDLIST\n")
                .unwrap()
        else {
            panic!("expected media playlist");
        };
        let segs =
            build_segments_from_playlist("https://cdn.example.com/vod/index.m3u8", &plain).unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].snapshot().segment_index, 2);
    }

    #[tokio::test]
    async fn revalidate_existing_segments_resets_missing_files_and_keeps_present_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = RwLock::new(SegmentedDownloadDestination::new(
            tmp.path().join("segments"),
            tmp.path().join("out.ts"),
            false,
        ));
        dest.read().ensure_temp_dir().unwrap();
        dest.read()
            .open_segment_writer(1)
            .unwrap()
            .write_all(b"ok")
            .unwrap();

        let present = Arc::new(SegmentRuntime::new(MediaSegment {
            is_completed: true,
            length: Some(2),
            current: 2,
            ..MediaSegment::new(1, "https://cdn.example.com/1.ts", 1.0)
        }));
        let missing = Arc::new(SegmentRuntime::new(MediaSegment {
            is_completed: true,
            length: Some(2),
            current: 2,
            ..MediaSegment::new(2, "https://cdn.example.com/2.ts", 1.0)
        }));
        let pending = Arc::new(SegmentRuntime::new(MediaSegment::new(
            3,
            "https://cdn.example.com/3.ts",
            1.0,
        )));
        let segments = RwLock::new(vec![present.clone(), missing.clone(), pending.clone()]);

        revalidate_existing_segments(&dest, &segments).await;

        assert!(present.is_completed());
        assert_eq!(present.status(), PartDownloadStatus::Completed);
        assert!(!missing.is_completed());
        assert_eq!(missing.snapshot().current, 0);
        assert_eq!(missing.status(), PartDownloadStatus::Idle);
        assert!(!pending.is_completed());
        assert_eq!(pending.status(), PartDownloadStatus::Idle);
    }

    #[tokio::test]
    async fn revalidate_existing_segments_handles_missing_temp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = RwLock::new(SegmentedDownloadDestination::new(
            tmp.path().join("nonexistent_segments"),
            tmp.path().join("out.ts"),
            false,
        ));
        let completed = Arc::new(SegmentRuntime::new(MediaSegment {
            is_completed: true,
            length: Some(4),
            current: 4,
            ..MediaSegment::new(10, "https://cdn.example.com/10.ts", 1.0)
        }));
        let segments = RwLock::new(vec![completed.clone()]);

        revalidate_existing_segments(&dest, &segments).await;

        assert!(!completed.is_completed());
        assert_eq!(completed.snapshot().current, 0);
        assert_eq!(completed.status(), PartDownloadStatus::Idle);
    }
}
