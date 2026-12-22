//! GitHub Releases based update checker and installer downloader.
//!
//! Releases use timestamp versions (`yyyy.MMdd.HHmmss`, e.g. `2026.1222.201635`).
//! The release workflow injects `ABDM_RELEASE_VERSION` at compile time and publishes
//! `abdm-rs-<version>-setup.exe`. At runtime the app queries the latest GitHub Release,
//! compares it with the compiled version, and can download the installer in the background.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

/// GitHub repository that hosts releases for this app.
const GITHUB_REPO: &str = "ID-VerNe/abdm-rs";

fn latest_release_api() -> String {
    format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest")
}

fn releases_page() -> String {
    format!("https://github.com/{GITHUB_REPO}/releases")
}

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

pub type SharedUpdateState = Arc<Mutex<UpdateState>>;

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Extracts update info from the GitHub "latest release" JSON payload.
pub fn evaluate_latest_release(json: &str, current: &str) -> anyhow::Result<Option<UpdateInfo>> {
    let release: GithubRelease = serde_json::from_str(json)?;
    Ok(evaluate_release(release, current))
}

fn evaluate_release(release: GithubRelease, current: &str) -> Option<UpdateInfo> {
    let tag = release.tag_name.trim().to_string();
    if tag.is_empty() || !is_newer_version(&tag, current) {
        return None;
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let asset = select_installer_asset(&release.assets);
    let html_url = release
        .html_url
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("{}/tag/{tag}", releases_page()));
    Some(UpdateInfo {
        version,
        html_url,
        download_url: asset.map(|a| a.browser_download_url.clone()),
        asset_name: asset.map(|a| sanitize_asset_name(&a.name)),
        asset_size: asset.and_then(|a| (a.size > 0).then_some(a.size)),
    })
}

/// Prefers the Inno Setup installer (`*setup*.exe`), then any `.exe` asset.
fn select_installer_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".exe") && lower.contains("setup")
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
}

/// Restricts asset names to a safe single path segment.
fn sanitize_asset_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.len() >= 5 && trimmed.to_ascii_lowercase().ends_with(".exe") {
        trimmed.to_string()
    } else {
        "abdm-rs-setup.exe".to_string()
    }
}

fn api_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("abdm-rs/{}", current_version()))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?)
}

fn download_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("abdm-rs/{}", current_version()))
        .connect_timeout(Duration::from_secs(15))
        .build()?)
}

/// Queries GitHub Releases for the latest version and compares it with `current`.
pub async fn fetch_latest_update(current: &str) -> anyhow::Result<Option<UpdateInfo>> {
    let client = api_client()?;
    let resp = client
        .get(latest_release_api())
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let resp = resp.error_for_status()?;
    let body = resp.text().await?;
    evaluate_latest_release(&body, current)
}

/// Directory where downloaded installers are staged.
pub fn updates_dir() -> PathBuf {
    abdm_core::default_app_data_dir().join("updates")
}

/// Runs a full update check and, when enabled, downloads the installer automatically.
pub async fn check_and_update(shared: SharedUpdateState, auto_download: bool, ctx: egui::Context) {
    match fetch_latest_update(current_version()).await {
        Ok(Some(info)) => {
            if auto_download && info.download_url.is_some() {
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
    if info.download_url.is_none() || info.asset_name.is_none() {
        *shared.lock() = UpdateState::Available(info);
        ctx.request_repaint();
        return;
    }
    download_and_stage(shared, info, ctx).await;
}

async fn download_and_stage(shared: SharedUpdateState, info: UpdateInfo, ctx: egui::Context) {
    let (Some(url), Some(name)) = (info.download_url.clone(), info.asset_name.clone()) else {
        *shared.lock() = UpdateState::Available(info);
        ctx.request_repaint();
        return;
    };
    *shared.lock() = UpdateState::Downloading {
        info: info.clone(),
        downloaded: 0,
        total: info.asset_size,
    };
    ctx.request_repaint();

    match download_installer(&url, &name, &info, &shared, &ctx).await {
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

async fn download_installer(
    url: &str,
    name: &str,
    info: &UpdateInfo,
    shared: &SharedUpdateState,
    ctx: &egui::Context,
) -> anyhow::Result<PathBuf> {
    let dir = updates_dir();
    tokio::fs::create_dir_all(&dir).await?;
    let dest = dir.join(name);
    if let Ok(meta) = tokio::fs::metadata(&dest).await {
        if meta.len() > 0 && info.asset_size.is_some_and(|size| size == meta.len()) {
            return Ok(dest);
        }
    }

    let client = download_client()?;
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let total = info.asset_size.or(resp.content_length());
    let part = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&part).await?;
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();

    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(120) {
            *shared.lock() = UpdateState::Downloading {
                info: info.clone(),
                downloaded,
                total,
            };
            ctx.request_repaint();
            last_emit = Instant::now();
        }
    }
    file.flush().await?;
    drop(file);
    if let Some(expected) = total {
        if expected > 0 && downloaded != expected {
            let _ = tokio::fs::remove_file(&part).await;
            anyhow::bail!("downloaded size mismatch: expected {expected}, got {downloaded}");
        }
    }
    tokio::fs::rename(&part, &dest).await?;
    Ok(dest)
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
mod tests {
    use super::*;

    #[test]
    fn version_parsing_and_ordering() {
        assert_eq!(
            parse_version("v0.1.2"),
            Some(Version {
                major: 0,
                minor: 1,
                patch: 2
            })
        );
        assert_eq!(parse_version("1.2"), Some(Version { major: 1, minor: 2, patch: 0 }));
        assert_eq!(parse_version("nope"), None);
        assert!(is_newer_version("v0.1.2", "0.1.1"));
        assert!(!is_newer_version("v0.1.1", "0.1.1"));
        assert!(!is_newer_version("v0.1.0", "0.1.1"));
        assert!(!is_newer_version("garbage", "0.1.0"));
    }

    #[test]
    fn timestamp_versions_compare_chronologically() {
        assert_eq!(
            parse_version("v2026.1222.201635"),
            Some(Version {
                major: 2026,
                minor: 1222,
                patch: 201635
            })
        );
        assert!(is_newer_version("v2026.1222.201636", "2026.1222.201635"));
        assert!(is_newer_version("v2026.1222.210000", "2026.1222.201635"));
        assert!(is_newer_version("v2026.1223.000001", "2026.1222.235959"));
        assert!(is_newer_version("v2027.0101.000000", "2026.1231.235959"));
        assert!(is_newer_version("v2026.1222.201635", "0.1.0"));
        assert!(!is_newer_version("v2026.1222.201635", "2026.1222.201635"));
        assert!(!is_newer_version("v2026.1222.201634", "2026.1222.201635"));
        assert!(!is_newer_version("v2026.1221.235959", "2026.1222.201635"));

        let json = r#"{
            "tag_name": "v2026.1222.201635",
            "assets": [
                { "name": "abdm-rs-2026.1222.201635-setup.exe", "browser_download_url": "https://example.test/setup.exe", "size": 200 }
            ]
        }"#;
        let info = evaluate_latest_release(json, "2026.1222.120000")
            .unwrap()
            .expect("newer timestamp release");
        assert_eq!(info.version, "2026.1222.201635");
        assert_eq!(
            info.asset_name.as_deref(),
            Some("abdm-rs-2026.1222.201635-setup.exe")
        );
    }

    #[test]
    fn evaluates_release_and_selects_setup_asset() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/ID-VerNe/abdm-rs/releases/tag/v0.2.0",
            "assets": [
                { "name": "abdm-rs-0.2.0-portable-x64.zip", "browser_download_url": "https://example.test/portable.zip", "size": 100 },
                { "name": "abdm-rs-0.2.0-setup.exe", "browser_download_url": "https://example.test/setup.exe", "size": 200 }
            ]
        }"#;
        let info = evaluate_latest_release(json, "0.1.0")
            .unwrap()
            .expect("newer release");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.download_url.as_deref(), Some("https://example.test/setup.exe"));
        assert_eq!(info.asset_name.as_deref(), Some("abdm-rs-0.2.0-setup.exe"));
        assert_eq!(info.asset_size, Some(200));
    }

    #[test]
    fn same_or_older_release_is_not_an_update() {
        let json = r#"{"tag_name":"v0.1.0","assets":[]}"#;
        assert!(evaluate_latest_release(json, "0.1.0").unwrap().is_none());
        assert!(evaluate_latest_release(json, "0.2.0").unwrap().is_none());
    }

    #[test]
    fn release_without_installer_falls_back_to_release_page() {
        let json = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://example.test/release",
            "assets": [{ "name": "notes.txt", "browser_download_url": "https://example.test/notes.txt" }]
        }"#;
        let info = evaluate_latest_release(json, "0.1.0")
            .unwrap()
            .expect("newer release");
        assert!(info.download_url.is_none());
        assert_eq!(info.html_url, "https://example.test/release");
    }

    #[test]
    fn asset_name_sanitization_blocks_path_traversal() {
        assert_eq!(sanitize_asset_name("../../evil.exe"), "evil.exe");
        assert_eq!(sanitize_asset_name("setup.zip"), "abdm-rs-setup.exe");
        assert_eq!(
            sanitize_asset_name("abdm-rs-0.2.0-setup.exe"),
            "abdm-rs-0.2.0-setup.exe"
        );
    }

    #[test]
    fn update_state_busy_flags() {
        assert!(UpdateState::Checking.is_busy());
        assert!(UpdateState::Downloading {
            info: UpdateInfo {
                version: "0.2.0".into(),
                html_url: String::new(),
                download_url: None,
                asset_name: None,
                asset_size: None,
            },
            downloaded: 0,
            total: None,
        }
        .is_busy());
        assert!(!UpdateState::UpToDate.is_busy());
        assert!(!UpdateState::Idle.is_busy());
    }
}
