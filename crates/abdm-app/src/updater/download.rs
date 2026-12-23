//! Installer staging: reuse verified files, run the engine download job, verify SHA-256, and rename.

use std::path::{Path, PathBuf};

use abdm_core::DownloadSettings;
use abdm_engine::HttpDownloaderClient;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use super::engine_job::{
    clear_job_state, has_saved_parts, run_engine_download, stable_job_id,
};
use super::feed::sanitize_asset_name;
use super::types::UpdateInfo;

/// Best-effort removal for stale staging files; failures are recorded so a
/// persistent lock or permission error is visible in the log.
async fn remove_stale_file(path: &Path) {
    if let Err(e) = tokio::fs::remove_file(path).await {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(
                path = %path.display(),
                "Failed to remove stale update file: {e}"
            );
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

/// Downloads `info.download_url` to `dir/asset_name` through `abdm-engine`.
///
/// Reuses a verified staged installer, runs `HttpDownloadJob` into `asset_name.part`, verifies
/// SHA-256, and atomically renames into place. `on_progress(downloaded, total, speed_bps)`
/// reports progress at most every ~120 ms.
pub(crate) async fn download_installer<P>(
    client: &HttpDownloaderClient,
    info: &UpdateInfo,
    dir: &Path,
    settings: &DownloadSettings,
    user_agent: &str,
    on_progress: &P,
) -> anyhow::Result<PathBuf>
where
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
        .map(sanitize_asset_name)
        .ok_or_else(|| anyhow::anyhow!("update has no installer asset name"))?;
    let expected_sha = info
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| anyhow::anyhow!("update manifest did not provide a SHA-256 checksum"))?;

    tokio::fs::create_dir_all(dir).await?;
    let dest = dir.join(&name);
    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        let meta = tokio::fs::metadata(&dest).await?;
        let size_ok = info.asset_size.is_none_or(|size| size == meta.len());
        if size_ok
            && sha256_file(&dest)
                .await
                .is_ok_and(|actual| actual == expected_sha)
        {
            return Ok(dest);
        }
        remove_stale_file(&dest).await;
    }

    let job_id = stable_job_id(&info.version, url, &name);
    let part_name = format!("{name}.part");
    let part = dir.join(&part_name);
    let saved_parts = has_saved_parts(dir, job_id);
    if let Ok(meta) = tokio::fs::metadata(&part).await {
        let too_large = info.asset_size.is_some_and(|size| meta.len() > size);
        let complete = info.asset_size.is_some_and(|size| meta.len() == size);
        if too_large {
            remove_stale_file(&part).await;
            clear_job_state(dir, job_id);
        } else if complete && !saved_parts {
            // A complete-sized file without engine part state may be a leftover old downloader
            // `.part` (whose size is real bytes) or an externally produced file.
            if sha256_file(&part)
                .await
                .is_ok_and(|actual| actual == expected_sha)
            {
                tokio::fs::rename(&part, &dest).await?;
                clear_job_state(dir, job_id);
                return Ok(dest);
            }
            remove_stale_file(&part).await;
        }
    }

    let engine_output = run_engine_download(
        client,
        dir,
        job_id,
        url,
        &part_name,
        info.asset_size,
        user_agent,
        settings,
        on_progress,
    )
    .await?;

    if let Some(expected_size) = info.asset_size {
        let actual_size = tokio::fs::metadata(&engine_output).await?.len();
        if actual_size != expected_size {
            remove_stale_file(&engine_output).await;
            clear_job_state(dir, job_id);
            anyhow::bail!(
                "downloaded installer size mismatch: expected {expected_size}, got {actual_size}"
            );
        }
    }
    let actual_sha = sha256_file(&engine_output).await?;
    if actual_sha != expected_sha {
        remove_stale_file(&engine_output).await;
        clear_job_state(dir, job_id);
        anyhow::bail!(
            "downloaded installer checksum mismatch: expected {expected_sha}, got {actual_sha}"
        );
    }
    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        remove_stale_file(&dest).await;
    }
    tokio::fs::rename(&engine_output, &dest).await?;
    clear_job_state(dir, job_id);
    Ok(dest)
}