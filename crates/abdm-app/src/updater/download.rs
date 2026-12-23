//! Resilient installer download: Range resume, retry/backoff, stall timeout and SHA-256.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::types::UpdateInfo;

/// Production retry delays after each failed attempt (6 attempts total).
pub(super) const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
];

/// Per-chunk read timeout; a stalled body is aborted and resumed.
pub(super) const STALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct DownloadTuning {
    pub stall_timeout: Duration,
    pub retry_delays: Vec<Duration>,
}

impl Default for DownloadTuning {
    fn default() -> Self {
        Self {
            stall_timeout: STALL_TIMEOUT,
            retry_delays: RETRY_DELAYS.to_vec(),
        }
    }
}

struct AttemptError {
    message: String,
    retryable: bool,
}

impl AttemptError {
    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

pub(crate) async fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Downloads `info.download_url` to `dir/asset_name`, resuming a `.part` file across retries.
///
/// `make_client(url, http1_only)` builds a proxied client for each attempt; after the first
/// failure retries downgrade to HTTP/1.1. `on_progress(downloaded, total, speed_bps)` reports
/// progress at most every ~120 ms.
pub(crate) async fn download_installer<F, P>(
    info: &UpdateInfo,
    dir: &Path,
    tuning: &DownloadTuning,
    make_client: &F,
    on_progress: &P,
) -> anyhow::Result<PathBuf>
where
    F: Fn(&str, bool) -> anyhow::Result<reqwest::Client> + Sync,
    P: Fn(u64, Option<u64>, u64) + Sync,
{
    let url = info
        .download_url
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("update has no installer download URL"))?;
    let name = info
        .asset_name
        .as_deref()
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("update has no installer asset name"))?;
    let expected_sha = info
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| anyhow::anyhow!("update manifest did not provide a SHA-256 checksum"))?;

    tokio::fs::create_dir_all(dir).await?;
    let dest = dir.join(name);
    if let Ok(meta) = tokio::fs::metadata(&dest).await {
        let size_ok = info.asset_size.is_none_or(|size| size == meta.len());
        if size_ok
            && sha256_file(&dest)
                .await
                .is_ok_and(|actual| actual == expected_sha)
        {
            return Ok(dest);
        }
        let _ = tokio::fs::remove_file(&dest).await;
    }

    let part = dest.with_extension("part");
    if let Ok(meta) = tokio::fs::metadata(&part).await {
        let too_large = info.asset_size.is_some_and(|size| meta.len() > size);
        let complete = info
            .asset_size
            .is_some_and(|size| meta.len() == size);
        if too_large {
            let _ = tokio::fs::remove_file(&part).await;
        } else if complete {
            if sha256_file(&part)
                .await
                .is_ok_and(|actual| actual == expected_sha)
            {
                tokio::fs::rename(&part, &dest).await?;
                return Ok(dest);
            }
            let _ = tokio::fs::remove_file(&part).await;
        }
    }

    let delays = &tuning.retry_delays;
    let attempts = delays.len() + 1;
    let mut http1_only = false;
    for attempt in 0..attempts {
        if attempt > 0 {
            tokio::time::sleep(delays[attempt - 1]).await;
        }
        match download_attempt(
            url,
            &part,
            info.asset_size,
            &expected_sha,
            tuning.stall_timeout,
            http1_only,
            make_client,
            on_progress,
        )
        .await
        {
            Ok(()) => {
                let actual = sha256_file(&part).await?;
                if actual != expected_sha {
                    let _ = tokio::fs::remove_file(&part).await;
                    anyhow::bail!(
                        "downloaded installer checksum mismatch: expected {expected_sha}, got {actual}"
                    );
                }
                tokio::fs::rename(&part, &dest).await?;
                return Ok(dest);
            }
            Err(err) if err.retryable && attempt + 1 < attempts => {
                tracing::warn!(
                    "update download attempt {}/{} failed ({}); retrying via HTTP/1.1 with Range resume",
                    attempt + 1,
                    attempts,
                    err.message
                );
                http1_only = true;
            }
            Err(err) => anyhow::bail!("{}", err.message),
        }
    }
    anyhow::bail!("update download failed after {attempts} attempts")
}

#[allow(clippy::too_many_arguments)]
async fn download_attempt<F, P>(
    url: &str,
    part: &Path,
    expected_size: Option<u64>,
    expected_sha: &str,
    stall_timeout: Duration,
    http1_only: bool,
    make_client: &F,
    on_progress: &P,
) -> Result<(), AttemptError>
where
    F: Fn(&str, bool) -> anyhow::Result<reqwest::Client> + Sync,
    P: Fn(u64, Option<u64>, u64) + Sync,
{
    let mut offset = tokio::fs::metadata(part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if let Some(expected_total) = expected_size {
        if offset == expected_total {
            if sha256_file(part)
                .await
                .is_ok_and(|actual| actual == expected_sha)
            {
                return Ok(());
            }
            let _ = tokio::fs::remove_file(part).await;
            offset = 0;
        } else if offset > expected_total {
            let _ = tokio::fs::remove_file(part).await;
            offset = 0;
        }
    }

    let client = make_client(url, http1_only)
        .map_err(|e| AttemptError::fatal(format!("build HTTP client failed: {e}")))?;
    let mut request = client.get(url);
    if offset > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
    }
    let mut resp = match tokio::time::timeout(stall_timeout, request.send()).await {
        Err(_) => {
            return Err(AttemptError::retryable(format!(
                "download stalled waiting for response ({}s)",
                stall_timeout.as_secs()
            )));
        }
        Ok(Err(e)) => return Err(AttemptError::retryable(format!("request failed: {e}"))),
        Ok(Ok(resp)) => resp,
    };
    let status = resp.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        let _ = tokio::fs::remove_file(part).await;
        return Err(AttemptError::retryable("server rejected resume range"));
    }
    if status == StatusCode::PARTIAL_CONTENT {
        // Append the remaining bytes to the existing partial file.
    } else if status.is_success() {
        // Server ignored Range or this is a fresh attempt: start from zero.
        offset = 0;
    } else if status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
    {
        return Err(AttemptError::retryable(format!("HTTP {status}")));
    } else {
        return Err(AttemptError::fatal(format!("HTTP {status}")));
    }

    let content_length = resp.content_length();
    let total = expected_size.or_else(|| {
        content_length.map(|len| {
            if status == StatusCode::PARTIAL_CONTENT {
                offset.saturating_add(len)
            } else {
                len
            }
        })
    });

    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true);
    if offset > 0 && status == StatusCode::PARTIAL_CONTENT {
        options.append(true);
    } else {
        options.truncate(true);
    }
    let mut file = options
        .open(part)
        .await
        .map_err(|e| AttemptError::fatal(format!("open partial file failed: {e}")))?;

    let mut downloaded = offset;
    let mut last_emit = Instant::now();
    let mut last_emit_bytes = downloaded;
    let mut speed_bps = 0u64;
    on_progress(downloaded, total, 0);

    loop {
        let next = tokio::time::timeout(stall_timeout, resp.chunk()).await;
        let chunk = match next {
            Err(_) => {
                let _ = file.flush().await;
                return Err(AttemptError::retryable(format!(
                    "download stalled for {}s",
                    stall_timeout.as_secs()
                )));
            }
            Ok(Err(e)) => {
                let _ = file.flush().await;
                return Err(AttemptError::retryable(format!("stream error: {e}")));
            }
            Ok(Ok(None)) => break,
            Ok(Ok(Some(bytes))) => bytes,
        };
        if let Err(e) = file.write_all(&chunk).await {
            let _ = file.flush().await;
            return Err(AttemptError::retryable(format!("write failed: {e}")));
        }
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(120) {
            speed_bps = sample_speed(
                speed_bps,
                downloaded.saturating_sub(last_emit_bytes),
                last_emit.elapsed(),
            );
            on_progress(downloaded, total, speed_bps);
            last_emit = Instant::now();
            last_emit_bytes = downloaded;
        }
    }
    if let Err(e) = file.flush().await {
        return Err(AttemptError::retryable(format!("flush failed: {e}")));
    }
    drop(file);
    on_progress(downloaded, total, speed_bps);

    if let Some(expected_total) = expected_size {
        if downloaded != expected_total {
            return Err(AttemptError::retryable(format!(
                "incomplete download: expected {expected_total}, got {downloaded}"
            )));
        }
    } else if let Some(total) = total {
        if downloaded != total {
            return Err(AttemptError::retryable(format!(
                "downloaded size mismatch: expected {total}, got {downloaded}"
            )));
        }
    }
    Ok(())
}

fn sample_speed(previous: u64, delta_bytes: u64, elapsed: Duration) -> u64 {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 {
        return previous;
    }
    let instant = (delta_bytes as f64 / secs) as u64;
    if previous == 0 {
        instant
    } else {
        (previous.saturating_mul(2).saturating_add(instant)) / 3
    }
}