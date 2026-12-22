//! Native Messaging manifest generation and Windows `HKCU` registry installation.
//!
//! Matches Kotlin `NativeMessaging.kt` and `NativeMessagingManifestApplier.kt`,
//! extending Windows browser registry support to Chrome, Edge, Brave, Opera,
//! Vivaldi, Chromium, and Firefox. Supports custom base directory and custom
//! registry root prefix for isolated unit testing.

use crate::error::{BridgeError, Result};
use crate::{
    DEFAULT_CHROME_EXTENSION_ORIGIN, DEFAULT_FIREFOX_EXTENSION_ID, NATIVE_MESSAGING_DESCRIPTION,
    NATIVE_MESSAGING_HOST_NAME,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Supported browsers for Windows Native Messaging host registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Browser {
    Chrome,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    Chromium,
    Firefox,
}

impl Browser {
    /// All supported browsers.
    pub const ALL: &'static [Browser] = &[
        Browser::Chrome,
        Browser::Edge,
        Browser::Brave,
        Browser::Opera,
        Browser::Vivaldi,
        Browser::Chromium,
        Browser::Firefox,
    ];

    /// Short lowercase identifier matching CLI flags (`chrome`, `edge`, ...).
    pub fn code(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Brave => "brave",
            Self::Opera => "opera",
            Self::Vivaldi => "vivaldi",
            Self::Chromium => "chromium",
            Self::Firefox => "firefox",
        }
    }

    /// Human-readable browser name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Opera => "Opera",
            Self::Vivaldi => "Vivaldi",
            Self::Chromium => "Chromium",
            Self::Firefox => "Mozilla Firefox",
        }
    }

    /// `true` if this browser uses the Firefox `allowed_extensions` manifest format.
    pub fn is_firefox(self) -> bool {
        matches!(self, Self::Firefox)
    }

    /// Relative registry path under the HKCU root prefix (default root: `SOFTWARE`).
    pub fn registry_subkey(self, registry_root: &str, host_name: &str) -> String {
        let vendor_path = match self {
            Self::Chrome => r"Google\Chrome\NativeMessagingHosts",
            Self::Edge => r"Microsoft\Edge\NativeMessagingHosts",
            Self::Brave => r"BraveSoftware\Brave-Browser\NativeMessagingHosts",
            Self::Opera => r"Opera Software\Opera Stable\NativeMessagingHosts",
            Self::Vivaldi => r"Vivaldi\NativeMessagingHosts",
            Self::Chromium => r"Chromium\NativeMessagingHosts",
            Self::Firefox => r"Mozilla\NativeMessagingHosts",
        };
        let root = registry_root.trim_matches('\\');
        format!(r"{root}\{vendor_path}\{host_name}")
    }

    /// Manifest JSON path inside `base_dir`.
    ///
    /// Matches Kotlin layout: `<base_dir>\chrome\<host>.json` for Chromium browsers
    /// and `<base_dir>\firefox\<host>.json` for Firefox.
    pub fn manifest_path(self, base_dir: &Path, host_name: &str) -> PathBuf {
        let subdir = if self.is_firefox() {
            "firefox"
        } else {
            "chrome"
        };
        base_dir.join(subdir).join(format!("{host_name}.json"))
    }
}

/// Chrome/Chromium-family Native Messaging manifest JSON schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChromeNativeMessagingManifest {
    pub name: String,
    pub description: String,
    pub path: String,
    #[serde(rename = "type")]
    pub host_type: String,
    pub allowed_origins: Vec<String>,
}

/// Firefox Native Messaging manifest JSON schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirefoxNativeMessagingManifest {
    pub name: String,
    pub description: String,
    pub path: String,
    #[serde(rename = "type")]
    pub host_type: String,
    pub allowed_extensions: Vec<String>,
}

/// Configuration for generating and installing Native Messaging manifests.
#[derive(Debug, Clone)]
pub struct ManifestConfig {
    pub host_name: String,
    pub description: String,
    pub executable_path: PathBuf,
    pub allowed_origins: Vec<String>,
    pub allowed_extensions: Vec<String>,
    pub base_dir: PathBuf,
    /// HKCU subkey root prefix (default `"SOFTWARE"`). Override in tests!
    pub registry_root: String,
    pub browsers: Vec<Browser>,
}

impl ManifestConfig {
    /// Creates a config with AB Download Manager's exact defaults targeting Chrome & Firefox
    /// (plus Edge/Brave/Opera/Vivaldi/Chromium if desired via [`Self::with_browsers`]).
    pub fn new(executable_path: impl Into<PathBuf>) -> Self {
        Self {
            host_name: NATIVE_MESSAGING_HOST_NAME.to_owned(),
            description: NATIVE_MESSAGING_DESCRIPTION.to_owned(),
            executable_path: executable_path.into(),
            allowed_origins: vec![DEFAULT_CHROME_EXTENSION_ORIGIN.to_owned()],
            allowed_extensions: vec![DEFAULT_FIREFOX_EXTENSION_ID.to_owned()],
            base_dir: default_manifest_base_dir(),
            registry_root: "SOFTWARE".to_owned(),
            browsers: Browser::ALL.to_vec(),
        }
    }

    pub fn with_browsers(mut self, browsers: Vec<Browser>) -> Self {
        self.browsers = browsers;
        self
    }

    pub fn with_base_dir(mut self, base_dir: impl Into<PathBuf>) -> Self {
        self.base_dir = base_dir.into();
        self
    }

    pub fn with_registry_root(mut self, registry_root: impl Into<String>) -> Self {
        self.registry_root = registry_root.into();
        self
    }

    /// Normalizes a raw Chrome extension ID (e.g. `bbobopahenonfdgjgaleledndnnfhooj`)
    /// or full origin (`chrome-extension://<id>/`) into an origin entry and adds it.
    pub fn add_chrome_extension_id(mut self, id_or_origin: &str) -> Self {
        let origin = normalize_chrome_origin(id_or_origin);
        if !self.allowed_origins.contains(&origin) {
            self.allowed_origins.push(origin);
        }
        self
    }

    pub fn chrome_manifest(&self) -> ChromeNativeMessagingManifest {
        ChromeNativeMessagingManifest {
            name: self.host_name.clone(),
            description: self.description.clone(),
            path: self.executable_path.to_string_lossy().into_owned(),
            host_type: "stdio".to_owned(),
            allowed_origins: self.allowed_origins.clone(),
        }
    }

    pub fn firefox_manifest(&self) -> FirefoxNativeMessagingManifest {
        FirefoxNativeMessagingManifest {
            name: self.host_name.clone(),
            description: self.description.clone(),
            path: self.executable_path.to_string_lossy().into_owned(),
            host_type: "stdio".to_owned(),
            allowed_extensions: self.allowed_extensions.clone(),
        }
    }

    pub fn chrome_manifest_path(&self) -> PathBuf {
        Browser::Chrome.manifest_path(&self.base_dir, &self.host_name)
    }

    pub fn firefox_manifest_path(&self) -> PathBuf {
        Browser::Firefox.manifest_path(&self.base_dir, &self.host_name)
    }
}

/// Normalizes a Chrome extension ID into `chrome-extension://<id>/`.
pub fn normalize_chrome_origin(id_or_origin: &str) -> String {
    let trimmed = id_or_origin.trim();
    if trimmed.starts_with("chrome-extension://") {
        if trimmed.ends_with('/') {
            trimmed.to_owned()
        } else {
            format!("{trimmed}/")
        }
    } else {
        format!("chrome-extension://{}/", trimmed.trim_matches('/'))
    }
}

/// Default manifest directory matching Kotlin (`%USERPROFILE%\.abdm\native_messaging`).
pub fn default_manifest_base_dir() -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        return home.join(".abdm").join("native_messaging");
    }
    PathBuf::from(".abdm").join("native_messaging")
}

/// Installed state for a single browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestStatus {
    pub browser: Browser,
    pub manifest_path: PathBuf,
    pub manifest_exists: bool,
    pub registry_key: String,
    pub registry_value: Option<String>,
}

impl ManifestStatus {
    /// Returns `true` when both the manifest file exists and the registry key points to it.
    pub fn is_installed(&self) -> bool {
        self.manifest_exists
            && self
                .registry_value
                .as_deref()
                .map(|v| Path::new(v) == self.manifest_path.as_path())
                .unwrap_or(false)
    }
}

fn write_json_file<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(value)?;
    fs::write(path, content)?;
    Ok(())
}

/// Writes manifest JSON file(s) and registers `HKCU` NativeMessagingHosts keys
/// for every browser in `config.browsers`.
pub fn install_manifests(config: &ManifestConfig) -> Result<Vec<ManifestStatus>> {
    if config.browsers.is_empty() {
        return Err(BridgeError::Config("no browsers specified".to_owned()));
    }

    let need_chrome = config.browsers.iter().any(|b| !b.is_firefox());
    let need_firefox = config.browsers.iter().any(|b| b.is_firefox());

    let chrome_path = config.chrome_manifest_path();
    let firefox_path = config.firefox_manifest_path();

    if need_chrome {
        write_json_file(&chrome_path, &config.chrome_manifest())?;
    }
    if need_firefox {
        write_json_file(&firefox_path, &config.firefox_manifest())?;
    }

    for &browser in &config.browsers {
        let subkey = browser.registry_subkey(&config.registry_root, &config.host_name);
        let target_path = if browser.is_firefox() {
            &firefox_path
        } else {
            &chrome_path
        };
        set_hkcu_default_value(&subkey, &target_path.to_string_lossy())?;
    }

    query_manifest_status(config)
}

/// Removes `HKCU` NativeMessagingHosts keys for `config.browsers` and deletes
/// manifest JSON files when no remaining selected browser needs them.
pub fn uninstall_manifests(config: &ManifestConfig) -> Result<()> {
    let mut remove_chrome = false;
    let mut remove_firefox = false;

    for &browser in &config.browsers {
        let subkey = browser.registry_subkey(&config.registry_root, &config.host_name);
        delete_hkcu_key(&subkey)?;
        if browser.is_firefox() {
            remove_firefox = true;
        } else {
            remove_chrome = true;
        }
    }

    if remove_chrome {
        let chrome_path = config.chrome_manifest_path();
        let still_referenced = Browser::ALL
            .iter()
            .filter(|b| !b.is_firefox())
            .any(|b| {
                let subkey = b.registry_subkey(&config.registry_root, &config.host_name);
                matches!(
                    get_hkcu_default_value(&subkey),
                    Ok(Some(v)) if Path::new(&v) == chrome_path.as_path()
                )
            });
        if !still_referenced && chrome_path.exists() {
            fs::remove_file(&chrome_path)?;
        }
    }
    if remove_firefox {
        let firefox_path = config.firefox_manifest_path();
        if firefox_path.exists() {
            fs::remove_file(&firefox_path)?;
        }
    }
    Ok(())
}

/// Queries manifest file existence and `HKCU` registry values for `config.browsers`.
pub fn query_manifest_status(config: &ManifestConfig) -> Result<Vec<ManifestStatus>> {
    let mut statuses = Vec::with_capacity(config.browsers.len());
    for &browser in &config.browsers {
        let manifest_path = browser.manifest_path(&config.base_dir, &config.host_name);
        let registry_key = browser.registry_subkey(&config.registry_root, &config.host_name);
        let registry_value = get_hkcu_default_value(&registry_key)?;
        statuses.push(ManifestStatus {
            browser,
            manifest_exists: manifest_path.exists(),
            manifest_path,
            registry_key: format!(r"HKCU\{registry_key}"),
            registry_value,
        });
    }
    Ok(statuses)
}

#[cfg(windows)]
fn set_hkcu_default_value(subkey: &str, value: &str) -> Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _disp) = hkcu
        .create_subkey(subkey)
        .map_err(|source| BridgeError::Registry {
            path: format!(r"HKCU\{subkey}"),
            source,
        })?;
    key.set_value("", &value)
        .map_err(|source| BridgeError::Registry {
            path: format!(r"HKCU\{subkey}"),
            source,
        })?;
    Ok(())
}

#[cfg(windows)]
fn get_hkcu_default_value(subkey: &str) -> Result<Option<String>> {
    use std::io::ErrorKind;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey(subkey) {
        Ok(k) => k,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(BridgeError::Registry {
                path: format!(r"HKCU\{subkey}"),
                source,
            });
        }
    };
    match key.get_value::<String, _>("") {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(source) => Err(BridgeError::Registry {
            path: format!(r"HKCU\{subkey}"),
            source,
        }),
    }
}

#[cfg(windows)]
fn delete_hkcu_key(subkey: &str) -> Result<()> {
    use std::io::ErrorKind;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.delete_subkey_all(subkey) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(BridgeError::Registry {
            path: format!(r"HKCU\{subkey}"),
            source,
        }),
    }
}

#[cfg(not(windows))]
fn set_hkcu_default_value(_subkey: &str, _value: &str) -> Result<()> {
    Err(BridgeError::UnsupportedPlatform)
}

#[cfg(not(windows))]
fn get_hkcu_default_value(_subkey: &str) -> Result<Option<String>> {
    Err(BridgeError::UnsupportedPlatform)
}

#[cfg(not(windows))]
fn delete_hkcu_key(_subkey: &str) -> Result<()> {
    Err(BridgeError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_json_matches_chrome_and_firefox_schemas() {
        let cfg = ManifestConfig::new(r"C:\Apps\ABDM\abdm-native.exe")
            .add_chrome_extension_id("abcdefghijklmnop");

        let chrome = serde_json::to_value(cfg.chrome_manifest()).unwrap();
        assert_eq!(chrome["name"], "com.abdownloadmanager");
        assert_eq!(chrome["description"], "AB Download Manager");
        assert_eq!(chrome["type"], "stdio");
        assert_eq!(chrome["path"], r"C:\Apps\ABDM\abdm-native.exe");
        assert_eq!(
            chrome["allowed_origins"],
            serde_json::json!([
                "chrome-extension://bbobopahenonfdgjgaleledndnnfhooj/",
                "chrome-extension://abcdefghijklmnop/"
            ])
        );
        assert!(chrome.get("allowed_extensions").is_none());

        let firefox = serde_json::to_value(cfg.firefox_manifest()).unwrap();
        assert_eq!(firefox["name"], "com.abdownloadmanager");
        assert_eq!(firefox["type"], "stdio");
        assert_eq!(
            firefox["allowed_extensions"],
            serde_json::json!(["firefox-integration@abdownloadmanager.com"])
        );
        assert!(firefox.get("allowed_origins").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn isolated_registry_install_query_uninstall_round_trip() {
        struct RegCleanup(String);
        impl Drop for RegCleanup {
            fn drop(&mut self) {
                let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
                let _ = hkcu.delete_subkey_all(&self.0);
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let test_root = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        let _cleanup = RegCleanup(test_root.clone());
        let cfg = ManifestConfig::new(r"C:\Dummy\abdm-host.exe")
            .with_base_dir(tmp.path())
            .with_registry_root(&test_root);

        let installed = install_manifests(&cfg).unwrap();
        assert_eq!(installed.len(), Browser::ALL.len());
        for st in &installed {
            assert!(st.is_installed(), "expected installed for {:?}", st.browser);
            assert!(
                st.registry_key.contains(&test_root),
                "must stay isolated under test root: {}",
                st.registry_key
            );
        }

        // Verify manifest files parse cleanly
        let chrome_json: ChromeNativeMessagingManifest =
            serde_json::from_str(&fs::read_to_string(cfg.chrome_manifest_path()).unwrap()).unwrap();
        assert_eq!(chrome_json.name, NATIVE_MESSAGING_HOST_NAME);

        let firefox_json: FirefoxNativeMessagingManifest =
            serde_json::from_str(&fs::read_to_string(cfg.firefox_manifest_path()).unwrap())
                .unwrap();
        assert_eq!(firefox_json.allowed_extensions, vec![DEFAULT_FIREFOX_EXTENSION_ID]);

        // Uninstall removes files and registry values
        uninstall_manifests(&cfg).unwrap();
        let after = query_manifest_status(&cfg).unwrap();
        for st in &after {
            assert!(!st.is_installed());
            assert!(st.registry_value.is_none());
        }
    }
}
