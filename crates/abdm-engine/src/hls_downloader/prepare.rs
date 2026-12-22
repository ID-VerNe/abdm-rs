//! HLS playlist fetching, variant resolution, segment list construction, and
//! resume validation against on-disk segment files.

use crate::destination::SegmentedDownloadDestination;
use crate::error::{EngineError, EngineResult};
use crate::hls_downloader::segment_worker::SegmentRuntime;
use crate::hls_parser::{is_hls_content_type, parse_m3u8, resolve_hls_url, HlsPlaylist, MediaPlaylist};
use crate::http_client::{HttpDownloaderClient, RequestCredentials};
use abdm_core::{MediaSegment, PartDownloadStatus};
use parking_lot::RwLock;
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
        let text = String::from_utf8(body_bytes.to_vec())
            .map_err(|e| EngineError::BadHlsResponse(format!("playlist is not valid UTF-8: {e}")))?;

        let parsed =
            parse_m3u8(&text).map_err(|e| EngineError::BadHlsResponse(e.to_string()))?;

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
pub(super) fn revalidate_existing_segments(
    destination: &RwLock<SegmentedDownloadDestination>,
    segments: &RwLock<Vec<Arc<SegmentRuntime>>>,
) {
    let dest = destination.read();
    for s in segments.read().iter() {
        let mut guard = s.segment.lock();
        if guard.is_completed && !dest.is_segment_valid(guard.segment_index) {
            guard.reset_current();
            s.set_status(PartDownloadStatus::Idle);
        }
    }
}
