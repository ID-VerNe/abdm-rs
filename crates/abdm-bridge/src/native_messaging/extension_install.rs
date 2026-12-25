//! Windows external-extension registration for Chrome and Edge.
//!
//! Chrome/Edge scan `HKCU\SOFTWARE\<vendor>\Extensions\<id>` on startup and watch
//! it for live changes. An `update_url` value pointing at the Chrome Web Store
//! submits the official published extension for installation; the browser then
//! prompts the user to enable it. Unlike enterprise policies this stays reversible
//! and does not mark the browser as managed.

use crate::error::{BridgeError, Result};
use crate::{CHROME_WEB_STORE_UPDATE_URL, DEFAULT_CHROME_EXTENSION_ID};

use super::manifest::Browser;
use super::registry::{delete_hkcu_key, get_hkcu_string_value, set_hkcu_string_value};

/// Registry state for one browser's external-extension entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionRegistrationStatus {
    pub browser: Browser,
    pub extension_id: String,
    pub registry_key: String,
    pub update_url: Option<String>,
}

impl ExtensionRegistrationStatus {
    /// Returns `true` when the registry entry points at the Chrome Web Store.
    pub fn is_registered(&self) -> bool {
        self.update_url
            .as_deref()
            .map(|url| url.trim() == CHROME_WEB_STORE_UPDATE_URL)
            .unwrap_or(false)
    }
}

/// Validates a Chromium extension ID (`32` chars in `a..=p`).
pub fn validate_chrome_extension_id(extension_id: &str) -> Result<&str> {
    let id = extension_id.trim();
    if id.len() != 32 || !id.bytes().all(|b| (b'a'..=b'p').contains(&b)) {
        return Err(BridgeError::Config(format!(
            "invalid Chromium extension ID: {id:?}"
        )));
    }
    Ok(id)
}

/// Returns the `HKCU`-relative registry path for Chrome/Edge external extensions.
pub fn external_extension_subkey(
    browser: Browser,
    registry_root: &str,
    extension_id: &str,
) -> Result<String> {
    let id = validate_chrome_extension_id(extension_id)?;
    let vendor_path = match browser {
        Browser::Chrome => r"Google\Chrome\Extensions",
        Browser::Edge => r"Microsoft\Edge\Extensions",
        _ => {
            return Err(BridgeError::Config(format!(
                "{} does not support Chrome Web Store extension registration",
                browser.display_name()
            )));
        }
    };
    let root = registry_root.trim_matches('\\');
    Ok(format!(r"{root}\{vendor_path}\{id}"))
}

/// Registers the official Chrome Web Store extension for every browser in
/// `browsers` under the production `SOFTWARE` registry root.
pub fn install_store_extension(
    browsers: &[Browser],
    extension_id: &str,
) -> Result<Vec<ExtensionRegistrationStatus>> {
    install_store_extension_with_registry_root(browsers, "SOFTWARE", extension_id)
}

/// Same as [`install_store_extension`] with an explicit registry root for tests.
pub fn install_store_extension_with_registry_root(
    browsers: &[Browser],
    registry_root: &str,
    extension_id: &str,
) -> Result<Vec<ExtensionRegistrationStatus>> {
    if browsers.is_empty() {
        return Err(BridgeError::Config("no browsers specified".to_owned()));
    }
    let id = validate_chrome_extension_id(extension_id)?;
    for &browser in browsers {
        let subkey = external_extension_subkey(browser, registry_root, id)?;
        set_hkcu_string_value(&subkey, "update_url", CHROME_WEB_STORE_UPDATE_URL)?;
    }
    query_store_extension_with_registry_root(browsers, registry_root, id)
}

/// Removes only entries that point at the Chrome Web Store.
pub fn uninstall_store_extension(browsers: &[Browser], extension_id: &str) -> Result<()> {
    uninstall_store_extension_with_registry_root(browsers, "SOFTWARE", extension_id)
}

/// Same as [`uninstall_store_extension`] with an explicit registry root for tests.
pub fn uninstall_store_extension_with_registry_root(
    browsers: &[Browser],
    registry_root: &str,
    extension_id: &str,
) -> Result<()> {
    let id = validate_chrome_extension_id(extension_id)?;
    for &browser in browsers {
        let subkey = external_extension_subkey(browser, registry_root, id)?;
        if get_hkcu_string_value(&subkey, "update_url")?.as_deref()
            == Some(CHROME_WEB_STORE_UPDATE_URL)
        {
            delete_hkcu_key(&subkey)?;
        }
    }
    Ok(())
}

/// Queries external-extension registration state for `browsers`.
pub fn query_store_extension(
    browsers: &[Browser],
    extension_id: &str,
) -> Result<Vec<ExtensionRegistrationStatus>> {
    query_store_extension_with_registry_root(browsers, "SOFTWARE", extension_id)
}

/// Same as [`query_store_extension`] with an explicit registry root for tests.
pub fn query_store_extension_with_registry_root(
    browsers: &[Browser],
    registry_root: &str,
    extension_id: &str,
) -> Result<Vec<ExtensionRegistrationStatus>> {
    let id = validate_chrome_extension_id(extension_id)?;
    let mut statuses = Vec::with_capacity(browsers.len());
    for &browser in browsers {
        let subkey = external_extension_subkey(browser, registry_root, id)?;
        let update_url = get_hkcu_string_value(&subkey, "update_url")?;
        statuses.push(ExtensionRegistrationStatus {
            browser,
            extension_id: id.to_owned(),
            registry_key: format!(r"HKCU\{subkey}"),
            update_url,
        });
    }
    Ok(statuses)
}

/// Convenience helper for the official extension ID.
pub fn query_official_store_extension(
    browsers: &[Browser],
) -> Result<Vec<ExtensionRegistrationStatus>> {
    query_store_extension(browsers, DEFAULT_CHROME_EXTENSION_ID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_CHROME_EXTENSION_ORIGIN;

    #[test]
    fn official_extension_id_matches_origin() {
        assert_eq!(
            format!("chrome-extension://{DEFAULT_CHROME_EXTENSION_ID}/"),
            DEFAULT_CHROME_EXTENSION_ORIGIN
        );
    }

    #[test]
    fn external_extension_subkeys_match_chrome_and_edge() {
        assert_eq!(
            external_extension_subkey(Browser::Chrome, "SOFTWARE", DEFAULT_CHROME_EXTENSION_ID)
                .unwrap(),
            format!(r"SOFTWARE\Google\Chrome\Extensions\{DEFAULT_CHROME_EXTENSION_ID}")
        );
        assert_eq!(
            external_extension_subkey(Browser::Edge, "SOFTWARE", DEFAULT_CHROME_EXTENSION_ID)
                .unwrap(),
            format!(r"SOFTWARE\Microsoft\Edge\Extensions\{DEFAULT_CHROME_EXTENSION_ID}")
        );
        assert!(external_extension_subkey(
            Browser::Firefox,
            "SOFTWARE",
            DEFAULT_CHROME_EXTENSION_ID
        )
        .is_err());
        assert!(external_extension_subkey(Browser::Chrome, "SOFTWARE", "not-an-id").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn isolated_external_extension_install_query_uninstall_round_trip() {
        struct RegCleanup(String);
        impl Drop for RegCleanup {
            fn drop(&mut self) {
                let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
                let _ = hkcu.delete_subkey_all(&self.0);
            }
        }

        let test_root = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        let _cleanup = RegCleanup(test_root.clone());
        let browsers = [Browser::Chrome, Browser::Edge];

        let before = query_store_extension_with_registry_root(
            &browsers,
            &test_root,
            DEFAULT_CHROME_EXTENSION_ID,
        )
        .unwrap();
        assert!(before.iter().all(|st| !st.is_registered()));

        let installed = install_store_extension_with_registry_root(
            &browsers,
            &test_root,
            DEFAULT_CHROME_EXTENSION_ID,
        )
        .unwrap();
        for st in &installed {
            assert!(
                st.is_registered(),
                "expected registered for {:?}",
                st.browser
            );
            assert_eq!(st.update_url.as_deref(), Some(CHROME_WEB_STORE_UPDATE_URL));
            assert!(
                st.registry_key.contains(&test_root),
                "must stay isolated under test root: {}",
                st.registry_key
            );
        }

        uninstall_store_extension_with_registry_root(
            &browsers,
            &test_root,
            DEFAULT_CHROME_EXTENSION_ID,
        )
        .unwrap();
        let after = query_store_extension_with_registry_root(
            &browsers,
            &test_root,
            DEFAULT_CHROME_EXTENSION_ID,
        )
        .unwrap();
        assert!(after
            .iter()
            .all(|st| !st.is_registered() && st.update_url.is_none()));
    }
}
