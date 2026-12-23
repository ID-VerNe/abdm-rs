//! Signed, resilient GitHub Releases based update checker and installer downloader.
//!
//! Releases use timestamp versions (`yyyy.MMdd.HHmmss`, e.g. `2026.1222.201635`).
//! The release workflow injects `ABDM_RELEASE_VERSION` at compile time and publishes
//! the installer, portable zip, `SHA256SUMS`, `SHA256SUMS.sig`, and a signed
//! `update.json`. At runtime the app verifies the Ed25519 signature and SHA-256
//! before staging the installer, with Range resume/retry on unreliable networks.

mod download;
mod feed;
mod types;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::Client;

pub use feed::{embedded_public_key, fetch_latest_update_with, UpdateEndpoints};
pub use types::{current_version, UpdateInfo, UpdateState};

use download::{download_installer, DownloadTuning};

pub type SharedUpdateState = Arc<Mutex<UpdateState>>;

fn user_agent() -> String {
    format!("abdm-rs/{}", current_version())
}

/// HTTP client for manifest/API/checksum requests (30 s total timeout, explicit direct mode).
fn feed_client(_url: &str) -> anyhow::Result<Client> {
    Ok(Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()?)
}

/// HTTP client for installer downloads; overall timeout is replaced by per-chunk stall handling.
fn download_client(_url: &str, http1_only: bool) -> anyhow::Result<Client> {
    let mut builder = Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(10))
        .no_proxy();
    if http1_only {
        builder = builder.http1_only();
    }
    Ok(builder.build()?)
}

/// Queries the latest signed release and compares it with `current`.
pub async fn fetch_latest_update(current: &str) -> anyhow::Result<Option<UpdateInfo>> {
    let key = embedded_public_key()?;
    let endpoints = UpdateEndpoints::default();
    fetch_latest_update_with(&endpoints, &key, current, feed_client).await
}

/// Directory where downloaded installers are staged.
pub fn updates_dir() -> PathBuf {
    abdm_core::default_app_data_dir().join("updates")
}

/// Runs a full update check and, when enabled, downloads the verified installer automatically.
pub async fn check_and_update(shared: SharedUpdateState, auto_download: bool, ctx: egui::Context) {
    match fetch_latest_update(current_version()).await {
        Ok(Some(info)) => {
            if auto_download && info.download_url.is_some() && info.sha256.is_some() {
                download_and_stage(shared, info, ctx).await;
            } else {
                *shared.lock() = UpdateState::Available(info);
                ctx.request_repaint();
            }
        }
        Ok(None) => {
            *shared.lock() = UpdateState::UpToDate;
            ctx.request_repaint();
        }
        Err(e) => {
            tracing::warn!("update check failed: {e}");
            *shared.lock() = UpdateState::Failed(e.to_string());
            ctx.request_repaint();
        }
    }
}

/// Downloads the installer for a known available update and marks it ready.
pub async fn start_download(shared: SharedUpdateState, info: UpdateInfo, ctx: egui::Context) {
    if info.download_url.is_none() || info.asset_name.is_none() || info.sha256.is_none() {
        tracing::warn!("update download skipped: signed manifest is missing URL/name/checksum");
        *shared.lock() = UpdateState::Available(info);
        ctx.request_repaint();
        return;
    }
    download_and_stage(shared, info, ctx).await;
}

async fn download_and_stage(shared: SharedUpdateState, info: UpdateInfo, ctx: egui::Context) {
    *shared.lock() = UpdateState::Downloading {
        info: info.clone(),
        downloaded: 0,
        total: info.asset_size,
        speed_bps: 0,
    };
    ctx.request_repaint();

    let progress_shared = Arc::clone(&shared);
    let progress_ctx = ctx.clone();
    let progress_info = info.clone();
    let on_progress = move |downloaded: u64, total: Option<u64>, speed_bps: u64| {
        *progress_shared.lock() = UpdateState::Downloading {
            info: progress_info.clone(),
            downloaded,
            total,
            speed_bps,
        };
        progress_ctx.request_repaint();
    };
    let make_client = |url: &str, http1_only: bool| download_client(url, http1_only);
    let dir = updates_dir();
    let tuning = DownloadTuning::default();
    match download_installer(&info, &dir, &tuning, &make_client, &on_progress).await {
        Ok(installer) => {
            *shared.lock() = UpdateState::Ready { info, installer };
            ctx.request_repaint();
        }
        Err(e) => {
            tracing::warn!("update download failed: {e}");
            *shared.lock() = UpdateState::Failed(e.to_string());
            ctx.request_repaint();
        }
    }
}

/// Launches the downloaded installer silently and restarts the app after installation.
pub fn launch_installer(installer: &Path) -> anyhow::Result<()> {
    if !installer.is_file() {
        anyhow::bail!("installer not found: {}", installer.display());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new(installer)
            .args([
                "/VERYSILENT",
                "/SP-",
                "/CLOSEAPPLICATIONS",
                "/RESTARTAPPLICATIONS",
                "/NORESTART",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = installer;
        anyhow::bail!("self-update installer is only supported on Windows")
    }
}

#[cfg(test)]
mod tests;