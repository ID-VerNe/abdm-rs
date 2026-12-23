//! Pure validation and normalization for the settings draft.
//!
//! Mirrors the Kotlin original's validators (`CommonSettings.kt`,
//! `FileUtils.canWriteInThisFolder`, `ApiKeyUtil.isValidKey`) while keeping
//! every check independent from egui so it can be unit-tested.

use std::path::Path;

use abdm_core::{ProxyMode, SpeedLimitMode};

use super::SettingsDraft;
use crate::i18n::Strings;

pub(super) struct DraftValidation {
    pub folder_error: Option<&'static str>,
    pub proxy_errors: Vec<&'static str>,
    pub speed_error: Option<&'static str>,
    pub browser_auth_error: Option<&'static str>,
}

impl DraftValidation {
    pub(super) fn is_valid(&self) -> bool {
        self.folder_error.is_none()
            && self.proxy_errors.is_empty()
            && self.speed_error.is_none()
            && self.browser_auth_error.is_none()
    }

    pub(super) fn first_error(&self) -> Option<&'static str> {
        self.folder_error
            .or_else(|| self.proxy_errors.first().copied())
            .or(self.speed_error)
            .or(self.browser_auth_error)
    }
}

/// A folder is usable when its nearest existing ancestor is a directory.
///
/// Same rule as the Kotlin `FileUtils.canWriteInThisFolder`: paths that do not
/// exist yet are accepted as long as their nearest existing ancestor is a
/// directory (the folder is created on demand), while paths underneath an
/// existing *file* or relative paths with no existing ancestor are rejected.
pub(super) fn is_usable_folder_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut candidate: Option<&Path> = Some(Path::new(trimmed));
    while let Some(cur) = candidate {
        if cur.exists() {
            return cur.is_dir();
        }
        candidate = cur.parent();
    }
    false
}

/// Accepts a bare hostname, IPv4 address, or bracketed IPv6 literal.
/// Rejects empty values, whitespace, schemes/paths, credentials and bare IPv6
/// with a port suffix, which would otherwise build a malformed proxy URL that
/// only fails on the first download.
pub(super) fn is_valid_proxy_host(host: &str) -> bool {
    let host = host.trim();
    if host.is_empty()
        || host.chars().any(char::is_whitespace)
        || host.contains("://")
        || host.contains(['/', '\\', '@', '#', '?'])
    {
        return false;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    }
    !host.contains(['[', ']', ':'])
}

impl SettingsDraft {
    pub(super) fn validate(&self, s: &Strings) -> DraftValidation {
        let folder_error = (!is_usable_folder_path(&self.settings.default_download_folder))
            .then_some(s.settings.default_folder_invalid);

        let mut proxy_errors = Vec::new();
        if self.proxy.proxy_mode == ProxyMode::Manual {
            let host = &self.proxy.proxy_with_rules.proxy.host;
            if host.trim().is_empty() {
                proxy_errors.push(s.settings.proxy_host_empty);
            } else if !is_valid_proxy_host(host) {
                proxy_errors.push(s.settings.proxy_host_invalid);
            }
            match self.proxy_port_str.trim().parse::<u16>() {
                Ok(port) if port > 0 => {}
                _ => proxy_errors.push(s.settings.proxy_port_invalid),
            }
        }

        let speed_error = (self.settings.use_speed_limit != SpeedLimitMode::Disabled
            && self.speed_limit_kbps == 0)
            .then_some(s.settings.speed_limit_invalid);

        let browser_auth_error = (self.settings.api_auth_enabled
            && self.settings.api_auth_key.trim().is_empty())
        .then_some(s.settings.browser_auth_key_required);

        DraftValidation {
            folder_error,
            proxy_errors,
            speed_error,
            browser_auth_error,
        }
    }

    /// Normalize validated fields so Apply converges to a clean draft (for
    /// example trimming the proxy host and canonicalizing `:08080` → `:8080`
    /// instead of leaving the form permanently dirty).
    pub(super) fn normalize(&mut self) {
        self.settings.default_download_folder = self.settings.default_download_folder.trim().to_string();
        if self.proxy.proxy_mode == ProxyMode::Manual {
            let cfg = &mut self.proxy.proxy_with_rules.proxy;
            cfg.host = cfg.host.trim().to_string();
            if let Ok(port) = self.proxy_port_str.trim().parse::<u16>() {
                if port > 0 {
                    cfg.port = port;
                    self.proxy_port_str = port.to_string();
                }
            }
        }
        self.settings.speed_limit = self.speed_limit_kbps.saturating_mul(1024);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;

    #[test]
    fn folder_validation_matches_kotlin_nearest_existing_ancestor_rule() {
        let tmp = tempfile::tempdir().unwrap();
        let existing_dir = tmp.path().join("downloads");
        std::fs::create_dir_all(&existing_dir).unwrap();
        let nested_new = existing_dir.join("nested").join("new");
        assert!(is_usable_folder_path(&existing_dir.to_string_lossy()));
        assert!(is_usable_folder_path(&nested_new.to_string_lossy()));
        assert!(is_usable_folder_path(&format!(" {} ", existing_dir.display())));

        let existing_file = tmp.path().join("file.bin");
        std::fs::write(&existing_file, b"x").unwrap();
        assert!(!is_usable_folder_path(&existing_file.to_string_lossy()));
        let below_file = existing_file.join("child");
        assert!(!is_usable_folder_path(&below_file.to_string_lossy()));

        assert!(!is_usable_folder_path(""));
        assert!(!is_usable_folder_path("   "));
        assert!(!is_usable_folder_path("relative/no/ancestor"));
    }

    #[test]
    fn validation_and_normalization_cover_edge_values() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Locale::En.strings();
        let settings = abdm_core::AppSettings {
            default_download_folder: tmp.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut draft = SettingsDraft {
            tab: super::super::SettingsTab::General,
            settings,
            proxy: abdm_core::ProxyData::default(),
            proxy_port_str: "8080".to_string(),
            speed_limit_kbps: 0,
            custom_extension_id: String::new(),
            manifest_statuses: Vec::new(),
            deeplink_registered: false,
            feedback: None,
            check_update_requested: false,
        };
        assert!(draft.validate(s).is_valid());

        // Enabled speed limit with 0 KB/s is rejected.
        draft.settings.use_speed_limit = SpeedLimitMode::Enabled;
        assert!(draft.validate(s).speed_error.is_some());
        draft.speed_limit_kbps = 1;
        assert!(draft.validate(s).is_valid());

        // Auth enabled with blank key is rejected.
        draft.settings.api_auth_enabled = true;
        assert!(draft.validate(s).browser_auth_error.is_some());
        draft.settings.api_auth_key = "  ".to_string();
        assert!(draft.validate(s).browser_auth_error.is_some());
        draft.settings.api_auth_key = "secret".to_string();
        assert!(draft.validate(s).is_valid());

        // Proxy host is trimmed and leading-zero port canonicalizes.
        draft.proxy.proxy_mode = ProxyMode::Manual;
        draft.proxy.proxy_with_rules.proxy.host = "  127.0.0.1  ".to_string();
        draft.proxy_port_str = " 08080 ".to_string();
        draft.settings.default_download_folder =
            format!(" {} ", draft.settings.default_download_folder);
        assert!(draft.validate(s).is_valid());
        draft.normalize();
        assert_eq!(draft.proxy.proxy_with_rules.proxy.host, "127.0.0.1");
        assert_eq!(draft.proxy.proxy_with_rules.proxy.port, 8080);
        assert_eq!(draft.proxy_port_str, "8080");
        assert!(!draft.settings.default_download_folder.starts_with(' '));

        // Port 0 and non-numeric ports are rejected.
        draft.proxy_port_str = "0".to_string();
        assert!(!draft.validate(s).proxy_errors.is_empty());
        draft.proxy_port_str = "abc".to_string();
        assert!(!draft.validate(s).proxy_errors.is_empty());
        draft.proxy_port_str = "8080".to_string();

        // Malformed hosts such as a pasted scheme or bare IPv6 with port fail.
        draft.proxy.proxy_with_rules.proxy.host = "http://127.0.0.1".to_string();
        assert!(!draft.validate(s).proxy_errors.is_empty());
        draft.proxy.proxy_with_rules.proxy.host = "bad host".to_string();
        assert!(!draft.validate(s).proxy_errors.is_empty());
        draft.proxy.proxy_with_rules.proxy.host = "::1".to_string();
        assert!(!draft.validate(s).proxy_errors.is_empty());
        for valid in ["127.0.0.1", "localhost", "proxy.local", "[::1]"] {
            draft.proxy.proxy_with_rules.proxy.host = valid.to_string();
            assert!(draft.validate(s).proxy_errors.is_empty(), "{valid} should be valid");
        }

        // Invalid folder is surfaced.
        draft.settings.default_download_folder = "relative/no/ancestor".to_string();
        assert!(draft.validate(s).folder_error.is_some());
    }
}