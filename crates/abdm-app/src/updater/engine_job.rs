//! Runs updater installer downloads through the shared `abdm-engine` HTTP job.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use abdm_core::{
    DownloadItem, DownloadJobStatus, DownloadListStorage, DownloadSettings,
    FileDownloadListStorage, FilePartListStorage, HttpDownloadCredentials, HttpDownloadItem,
    PartListStorage, SpeedLimiter, TransactionalFileSaver,
};
use abdm_engine::{DownloadJob, HttpDownloadJob, HttpDownloaderClient, JobContext, JobEvent};
use parking_lot::RwLock;
use tokio::sync::mpsc;

const ENGINE_DIR: &str = ".engine";
const RETRY_BASE_DELAY: Duration = Duration::from_millis(500);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

/// Stable job id for one release asset so persisted engine parts can resume.
pub(crate) fn stable_job_id(version: &str, url: &str, asset_name: &str) -> i64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in version
        .bytes()
        .chain(std::iter::once(b'\n'))
        .chain(url.bytes())
        .chain(std::iter::once(b'\n'))
        .chain(asset_name.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash & 0x7fff_ffff_ffff_ffff) as i64
}

pub(crate) fn has_saved_parts(dir: &Path, job_id: i64) -> bool {
    dir.join(ENGINE_DIR)
        .join("parts")
        .join(format!("{job_id}.json"))
        .is_file()
}

/// Drops persisted engine metadata once the staged installer has been verified.
pub(crate) fn clear_job_state(dir: &Path, job_id: i64) {
    let root = dir.join(ENGINE_DIR);
    let _ = std::fs::remove_file(root.join("parts").join(format!("{job_id}.json")));
    let _ = std::fs::remove_file(root.join("downloads").join(format!("{job_id}.json")));
}

/// Downloads to `dir/part_name` using `HttpDownloadJob` with multi-connection
/// ranges, retries, persisted parts, and app download settings.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_engine_download<P>(
    client: &HttpDownloaderClient,
    dir: &Path,
    job_id: i64,
    url: &str,
    part_name: &str,
    expected_size: Option<u64>,
    user_agent: &str,
    settings: &DownloadSettings,
    on_progress: &P,
) -> anyhow::Result<PathBuf>
where
    P: Fn(u64, Option<u64>, u64) + Sync,
{
    let root = dir.join(ENGINE_DIR);
    let downloads_dir = root.join("downloads");
    let parts_dir = root.join("parts");
    let data_dir = root.join("data");
    tokio::fs::create_dir_all(&downloads_dir).await?;
    tokio::fs::create_dir_all(&parts_dir).await?;
    tokio::fs::create_dir_all(&data_dir).await?;

    let saver = TransactionalFileSaver::new();
    let download_storage: Arc<dyn DownloadListStorage> =
        Arc::new(FileDownloadListStorage::new(downloads_dir, saver.clone()));
    let part_storage: Arc<dyn PartListStorage> =
        Arc::new(FilePartListStorage::new(parts_dir, saver));

    let mut job_settings = settings.clone();
    // The updater stages into an explicit `.part` path and verifies SHA-256 itself.
    job_settings.append_extension_to_incomplete_downloads = false;
    let global_speed_limiter = SpeedLimiter::new(job_settings.global_speed_limit);
    let (event_tx, mut event_rx) = mpsc::unbounded_channel::<JobEvent>();
    let ctx = JobContext {
        download_storage: Arc::clone(&download_storage),
        part_storage,
        global_speed_limiter,
        download_data_folder: data_dir,
        settings: Arc::new(RwLock::new(job_settings)),
        retry_base_delay: RETRY_BASE_DELAY,
        event_tx,
    };

    let mut creds = HttpDownloadCredentials::new(url);
    creds.user_agent = Some(user_agent.to_string());
    let item = HttpDownloadItem::from_credentials(
        creds,
        job_id,
        dir.to_string_lossy().into_owned(),
        part_name,
    );
    download_storage
        .add(&DownloadItem::Http(item.clone()))
        .await?;

    let job = HttpDownloadJob::new(item, ctx, client.clone());
    job.boot().await?;
    job.resume().await?;

    let mut ticker = tokio::time::interval(PROGRESS_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_bytes = 0_u64;
    let mut last_instant = Instant::now();
    let mut speed_bps = 0_u64;

    loop {
        tokio::select! {
            event = event_rx.recv() => match event {
                Some(JobEvent::Completed(item)) => {
                    let snapshot = job.progress_snapshot();
                    let downloaded = snapshot.downloaded_bytes.max(0) as u64;
                    let total = total_from_size(item.content_length(), expected_size);
                    on_progress(downloaded, total, speed_bps);
                    return Ok(job.output_file());
                }
                Some(JobEvent::Failed { reason, .. }) => anyhow::bail!("{reason}"),
                Some(_) => {}
                None => anyhow::bail!("update download event channel closed unexpectedly"),
            },
            _ = ticker.tick() => {
                let snapshot = job.progress_snapshot();
                let downloaded = snapshot.downloaded_bytes.max(0) as u64;
                let total = total_from_size(snapshot.item.content_length(), expected_size);
                let elapsed = last_instant.elapsed();
                if elapsed >= PROGRESS_INTERVAL {
                    speed_bps = sample_speed(
                        speed_bps,
                        downloaded.saturating_sub(last_bytes),
                        elapsed,
                    );
                    last_bytes = downloaded;
                    last_instant = Instant::now();
                }
                on_progress(downloaded, total, speed_bps);
                if let DownloadJobStatus::Canceled {
                    is_normal: false,
                    reason,
                } = job.status()
                {
                    anyhow::bail!("{reason}");
                }
            }
        }
    }
}

fn total_from_size(content_length: i64, expected: Option<u64>) -> Option<u64> {
    let engine_total = u64::try_from(content_length).ok().filter(|&n| n > 0);
    engine_total.or(expected)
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
