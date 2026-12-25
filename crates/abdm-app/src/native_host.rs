use std::path::{Path, PathBuf};
use std::sync::Arc;

use abdm_bridge::client::{BridgeClient, HttpBackendAdapter};
use abdm_bridge::native_messaging::extension_install::{
    install_store_extension, query_official_store_extension, uninstall_store_extension,
    ExtensionRegistrationStatus,
};
use abdm_bridge::native_messaging::manifest::{
    default_manifest_base_dir, install_manifests, query_manifest_status, uninstall_manifests,
    Browser, ManifestConfig, ManifestStatus,
};
use abdm_bridge::native_messaging::NativeMessagingHost;
use abdm_bridge::DEFAULT_CHROME_EXTENSION_ID;
use anyhow::{Context, Result};

use crate::cli::BrowserTarget;

pub fn resolve_browsers(target: BrowserTarget) -> Vec<Browser> {
    match target {
        BrowserTarget::All => Browser::ALL.to_vec(),
        BrowserTarget::Chrome => vec![Browser::Chrome],
        BrowserTarget::Edge => vec![Browser::Edge],
        BrowserTarget::Brave => vec![Browser::Brave],
        BrowserTarget::Opera => vec![Browser::Opera],
        BrowserTarget::Vivaldi => vec![Browser::Vivaldi],
        BrowserTarget::Chromium => vec![Browser::Chromium],
        BrowserTarget::Firefox => vec![Browser::Firefox],
    }
}

const NATIVE_HOST_WRAPPER_NAME: &str = "abdm-rs-native-host.cmd";

pub fn native_host_wrapper_path(base_dir: &Path) -> PathBuf {
    base_dir.join(NATIVE_HOST_WRAPPER_NAME)
}

/// Write a tiny Windows `.cmd` launcher invoking `abdm-rs.exe native-messaging run`
/// so Chrome/Edge/Firefox can launch the stdio host directly from the manifest `path`.
pub fn ensure_native_host_wrapper(base_dir: &Path, exe_path: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(base_dir)
        .with_context(|| format!("creating native messaging dir {}", base_dir.display()))?;
    let wrapper_path = native_host_wrapper_path(base_dir);
    let script = format!(
        "@echo off\r\n\"{}\" native-messaging run\r\n",
        exe_path.display()
    );
    std::fs::write(&wrapper_path, script)
        .with_context(|| format!("writing native host wrapper {}", wrapper_path.display()))?;
    Ok(wrapper_path)
}

/// Remove the generated `.cmd` launcher once no Chromium/Firefox manifest references remain.
pub fn remove_native_host_wrapper_if_unused(
    base_dir: &Path,
    chrome_manifest: &Path,
    firefox_manifest: &Path,
) -> Result<bool> {
    if chrome_manifest.exists() || firefox_manifest.exists() {
        return Ok(false);
    }
    let wrapper_path = native_host_wrapper_path(base_dir);
    match std::fs::remove_file(&wrapper_path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e)
            .with_context(|| format!("removing native host wrapper {}", wrapper_path.display())),
    }
}

pub fn build_manifest_config(
    browsers: Vec<Browser>,
    extension_id: Option<&str>,
) -> Result<ManifestConfig> {
    let exe_path = std::env::current_exe().context("locating current executable path")?;
    let base_dir = default_manifest_base_dir();
    let wrapper = ensure_native_host_wrapper(&base_dir, &exe_path)?;
    let mut cfg = ManifestConfig::new(wrapper)
        .with_base_dir(base_dir)
        .with_browsers(browsers);
    if let Some(id) = extension_id {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            cfg = cfg.add_chrome_extension_id(trimmed);
        }
    }
    Ok(cfg)
}

pub fn install_native_messaging(
    browsers: Vec<Browser>,
    extension_id: Option<&str>,
) -> Result<Vec<ManifestStatus>> {
    let cfg = build_manifest_config(browsers, extension_id)?;
    let statuses = install_manifests(&cfg)?;
    Ok(statuses)
}

pub fn uninstall_native_messaging(browsers: Vec<Browser>) -> Result<()> {
    let exe_path = std::env::current_exe().context("locating current executable path")?;
    let base_dir = default_manifest_base_dir();
    let cfg = ManifestConfig::new(exe_path)
        .with_base_dir(&base_dir)
        .with_browsers(browsers);
    uninstall_manifests(&cfg)?;
    let _ = remove_native_host_wrapper_if_unused(
        &base_dir,
        &cfg.chrome_manifest_path(),
        &cfg.firefox_manifest_path(),
    )?;
    Ok(())
}

pub fn query_all_manifest_statuses() -> Result<Vec<ManifestStatus>> {
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("abdm-rs.exe"));
    let cfg = ManifestConfig::new(exe_path)
        .with_base_dir(default_manifest_base_dir())
        .with_browsers(Browser::ALL.to_vec());
    let statuses = query_manifest_status(&cfg)?;
    Ok(statuses)
}

/// One-click extension setup: registers the native host and submits the
/// official Chrome Web Store extension to Chrome/Edge via HKCU external
/// extension registration. Chrome/Edge then prompt the user to enable it.
pub fn install_browser_extension(
    browsers: Vec<Browser>,
    extra_extension_id: Option<&str>,
) -> Result<Vec<ExtensionRegistrationStatus>> {
    if browsers.is_empty() {
        anyhow::bail!("no browsers specified");
    }
    if let Some(unsupported) = browsers
        .iter()
        .find(|b| !matches!(b, Browser::Chrome | Browser::Edge))
    {
        anyhow::bail!(
            "{} does not support Chrome Web Store extension registration",
            unsupported.display_name()
        );
    }
    install_native_messaging(browsers.clone(), extra_extension_id)?;
    install_store_extension(&browsers, DEFAULT_CHROME_EXTENSION_ID).map_err(Into::into)
}

/// Removes the HKCU Chrome Web Store external-extension registration for
/// Chrome and Edge without touching native host registration.
pub fn uninstall_browser_extension_registration() -> Result<()> {
    uninstall_store_extension(
        &[Browser::Chrome, Browser::Edge],
        DEFAULT_CHROME_EXTENSION_ID,
    )
    .map_err(Into::into)
}

pub fn query_all_extension_statuses() -> Result<Vec<ExtensionRegistrationStatus>> {
    query_official_store_extension(&[Browser::Chrome, Browser::Edge]).map_err(Into::into)
}

pub async fn run_native_messaging_host(port: u16) -> Result<()> {
    let client = BridgeClient::new(port)?;
    let adapter = Arc::new(HttpBackendAdapter::new(client));
    let host = NativeMessagingHost::with_backend(adapter);
    host.run_stdio().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_removed_only_when_no_manifests_remain() {
        let tmp = tempfile::tempdir().unwrap();
        let base_dir = tmp.path();
        let exe = Path::new(r"C:\Apps\abdm-rs.exe");
        let wrapper = ensure_native_host_wrapper(base_dir, exe).unwrap();
        assert!(wrapper.exists());

        let chrome_manifest = base_dir.join("chrome").join("com.abdownloadmanager.json");
        let firefox_manifest = base_dir.join("firefox").join("com.abdownloadmanager.json");
        std::fs::create_dir_all(chrome_manifest.parent().unwrap()).unwrap();
        std::fs::write(&chrome_manifest, "{}").unwrap();

        // Still referenced by Chrome manifest -> keep wrapper.
        assert!(!remove_native_host_wrapper_if_unused(
            base_dir,
            &chrome_manifest,
            &firefox_manifest
        )
        .unwrap());
        assert!(wrapper.exists());

        // Manifest removed -> wrapper deleted.
        std::fs::remove_file(&chrome_manifest).unwrap();
        assert!(remove_native_host_wrapper_if_unused(
            base_dir,
            &chrome_manifest,
            &firefox_manifest
        )
        .unwrap());
        assert!(!wrapper.exists());

        // Idempotent when already missing.
        assert!(!remove_native_host_wrapper_if_unused(
            base_dir,
            &chrome_manifest,
            &firefox_manifest
        )
        .unwrap());
    }

    #[test]
    fn one_click_extension_rejects_unsupported_browsers_before_touching_registry() {
        for browsers in [
            vec![],
            vec![Browser::Firefox],
            vec![Browser::Chrome, Browser::Brave],
        ] {
            assert!(install_browser_extension(browsers, None).is_err());
        }
    }
}
