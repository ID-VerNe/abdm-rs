//! Signed, resilient GitHub Releases based update checker and installer downloader.
//!
//! Releases use timestamp versions (`yyyy.MMdd.HHmmss`, e.g. `2026.1222.201635`).
//! The release workflow injects `ABDM_RELEASE_VERSION` at compile time and publishes
//! the installer, portable zip, `SHA256SUMS`, `SHA256SUMS.sig`, and a signed
//! `update.json`. At runtime the app verifies the Ed25519 signature, downloads
//! installers through the shared `abdm-engine` HTTP job, and verifies SHA-256 before
//! staging. Scheduling, proxy routing, and persisted throttling live in [`UpdateService`].

mod download;
mod engine_job;
mod feed;
mod service;
mod state;
mod types;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use service::UpdateService;
pub use state::{unix_now, UpdateSchedule};
pub use types::{current_version, CheckTrigger, UpdateState};

/// Delay after app launch before the automatic startup update check runs.
pub const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(8);

/// Directory where downloaded installers are staged.
pub fn updates_dir() -> PathBuf {
    abdm_core::default_app_data_dir().join("updates")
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
mod p1_tests;
#[cfg(test)]
mod tests;
