//! Core updater data types and version helpers.

use std::path::PathBuf;

/// Version compiled into this binary.
///
/// Release builds receive the tag version through `ABDM_RELEASE_VERSION` (a timestamp such as
/// `2026.1222.201635`); local builds fall back to the workspace package version.
pub fn current_version() -> &'static str {
    option_env!("ABDM_RELEASE_VERSION")
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// Numeric three-part version (`year.MMdd.HHmmss` for timestamp releases, also legacy `major.minor.patch`).
/// Zero-padded fields make `Ord` match chronological order across seconds, days and years.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// Parses `v2026.1222.201635`, `v1.2.3`, `1.2.3-beta`, or `1.2` into a comparable [`Version`].
pub fn parse_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some(Version {
        major,
        minor,
        patch,
    })
}

/// Returns `true` when `candidate` is strictly newer than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    matches!(
        (parse_version(candidate), parse_version(current)),
        (Some(candidate), Some(current)) if candidate > current
    )
}

/// Information about an available newer release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// Version without the leading `v`, e.g. `2026.1222.201635`.
    pub version: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    /// Lower-case hex SHA-256 from the signed manifest / signed SHA256SUMS.
    pub sha256: Option<String>,
    /// Release notes (Markdown) from the manifest or GitHub release body.
    pub notes: String,
}

/// Runtime update lifecycle shared between UI and background tasks.
#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading {
        info: UpdateInfo,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: u64,
    },
    Ready {
        info: UpdateInfo,
        installer: PathBuf,
    },
    Failed(String),
}

impl UpdateState {
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. })
    }
}

/// What caused an update check; controls throttling and whether downloads are forced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckTrigger {
    /// User clicked "Check for updates" or "Retry".
    Manual,
    /// Delayed automatic check shortly after app launch.
    Startup,
    /// Periodic 6-hour background check.
    Scheduled,
    /// Single automatic retry 30 minutes after a failed download.
    Retry,
}
