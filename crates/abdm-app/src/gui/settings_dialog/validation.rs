//! Pure validation and normalization for the settings draft.
//!
//! Mirrors the Kotlin original's validators (`CommonSettings.kt`,
//! `FileUtils.canWriteInThisFolder`) while keeping every check independent
//! from egui so it can be unit-tested.

use std::path::Path;

use abdm_core::{expand_path_vars, normalize_portable_path, ProxyMode, ProxyRules, SpeedLimitMode};

use super::SettingsDraft;
use crate::i18n::Strings;

pub(super) struct SoundValidationErrors {
    pub success: Option<&'static str>,
    pub error: Option<&'static str>,
    pub general: Option<&'static str>,
}

impl SoundValidationErrors {
    pub(super) fn is_empty(&self) -> bool {
        self.success.is_none() && self.error.is_none() && self.general.is_none()
    }

    pub(super) fn first(&self) -> Option<&'static str> {
        self.success.or(self.error).or(self.general)
    }
}

pub(super) struct DraftValidation {
    pub folder_error: Option<&'static str>,
    pub proxy_errors: Vec<&'static str>,
    pub speed_error: Option<&'static str>,
    pub sound_errors: SoundValidationErrors,
}

impl DraftValidation {
    pub(super) fn is_valid(&self) -> bool {
        self.folder_error.is_none()
            && self.proxy_errors.is_empty()
            && self.speed_error.is_none()
            && self.sound_errors.is_empty()
    }

    pub(super) fn first_error(&self) -> Option<&'static str> {
        self.folder_error
            .or_else(|| self.proxy_errors.first().copied())
            .or(self.speed_error)
            .or_else(|| self.sound_errors.first())
    }
}

/// A folder is usable when its nearest existing ancestor is a directory.
///
/// Same rule as the Kotlin `FileUtils.canWriteInThisFolder`: paths that do not
/// exist yet are accepted as long as their nearest existing ancestor is a
/// directory (the folder is created on demand), while paths underneath an
/// existing *file* or relative paths with no existing ancestor are rejected.
pub(super) fn is_usable_folder_path(path: &str) -> bool {
    let expanded = expand_path_vars(path);
    let trimmed = expanded.trim();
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

pub(super) fn is_valid_pac_url(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return false;
    };
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.starts_with(':') && !authority.contains('@')
}

/// Custom notification sound paths may be empty (system default) or point to
/// an existing `.wav` file (after portable path variable expansion).
pub(super) fn is_valid_sound_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let expanded = expand_path_vars(trimmed);
    let path = Path::new(expanded.trim());
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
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
            let cfg = &self.proxy.proxy_with_rules.proxy;
            let auth_enabled = cfg.username.is_some() || cfg.password.is_some();
            if auth_enabled && cfg.username.as_deref().unwrap_or("").trim().is_empty() {
                proxy_errors.push(s.settings.proxy_username_required);
            }
        } else if self.proxy.proxy_mode == ProxyMode::Pac && !is_valid_pac_url(&self.proxy.pac.uri)
        {
            proxy_errors.push(s.settings.proxy_pac_invalid);
        }

        let speed_error = (self.settings.use_speed_limit != SpeedLimitMode::Disabled
            && self.speed_limit_kbps == 0)
            .then_some(s.settings.speed_limit_invalid);

        let sound_errors = SoundValidationErrors {
            success: (!is_valid_sound_path(&self.settings.success_notification_sound))
                .then_some(s.settings.sound_invalid),
            error: (!is_valid_sound_path(&self.settings.error_notification_sound))
                .then_some(s.settings.sound_invalid),
            general: (!is_valid_sound_path(&self.settings.general_notification_sound))
                .then_some(s.settings.sound_invalid),
        };

        DraftValidation {
            folder_error,
            proxy_errors,
            speed_error,
            sound_errors,
        }
    }

    /// Normalize validated fields so Apply converges to a clean draft (for
    /// example trimming the proxy host and canonicalizing `:08080` → `:8080`
    /// instead of leaving the form permanently dirty).
    pub(super) fn normalize(&mut self) {
        self.settings.default_download_folder =
            normalize_portable_path(&self.settings.default_download_folder);
        if self.proxy.proxy_mode == ProxyMode::Manual {
            let cfg = &mut self.proxy.proxy_with_rules.proxy;
            cfg.host = cfg.host.trim().to_string();
            if let Ok(port) = self.proxy_port_str.trim().parse::<u16>() {
                if port > 0 {
                    cfg.port = port;
                    self.proxy_port_str = port.to_string();
                }
            }
            if cfg.username.is_some() || cfg.password.is_some() {
                let username = cfg.username.as_deref().unwrap_or("").trim().to_string();
                if username.is_empty() {
                    cfg.username = None;
                    cfg.password = None;
                } else {
                    cfg.username = Some(username);
                    if cfg.password.as_deref() == Some("") {
                        cfg.password = None;
                    }
                }
            }
        }
        let rules = ProxyRules::from_whitespace_separated(&self.proxy_exclude_text);
        self.proxy_exclude_text = rules.to_whitespace_separated();
        self.proxy.proxy_with_rules.rules = rules;
        self.proxy.pac.uri = self.proxy.pac.uri.trim().to_string();
        self.settings.speed_limit = self.speed_limit_kbps.saturating_mul(1024);
        self.settings.success_notification_sound =
            self.settings.success_notification_sound.trim().to_string();
        self.settings.error_notification_sound =
            self.settings.error_notification_sound.trim().to_string();
        self.settings.general_notification_sound =
            self.settings.general_notification_sound.trim().to_string();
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
        assert!(is_usable_folder_path(&format!(
            " {} ",
            existing_dir.display()
        )));

        let existing_file = tmp.path().join("file.bin");
        std::fs::write(&existing_file, b"x").unwrap();
        assert!(!is_usable_folder_path(&existing_file.to_string_lossy()));
        let below_file = existing_file.join("child");
        assert!(!is_usable_folder_path(&below_file.to_string_lossy()));

        assert!(is_usable_folder_path("$HOME"));
        assert!(is_usable_folder_path("$home\\Downloads\\ABDM"));
        assert!(is_usable_folder_path("$DOWNLOAD\\ABDM"));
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
            proxy_exclude_text: String::new(),
            system_auto_config_url: None,
            speed_limit_kbps: 0,
            custom_extension_id: String::new(),
            manifest_statuses: Vec::new(),
            extension_statuses: Vec::new(),
            deeplink_registered: false,
            feedback: None,
            check_update_requested: false,
            open_per_host_rules_requested: false,
        };
        assert!(draft.validate(s).is_valid());

        // Enabled speed limit with 0 KB/s is rejected.
        draft.settings.use_speed_limit = SpeedLimitMode::Enabled;
        assert!(draft.validate(s).speed_error.is_some());
        draft.speed_limit_kbps = 1;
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
            assert!(
                draft.validate(s).proxy_errors.is_empty(),
                "{valid} should be valid"
            );
        }

        // Proxy auth requires a username; blank passwords are allowed and stored as
        // absent, and blank usernames are rejected before normalization runs.
        draft.proxy.proxy_with_rules.proxy.username = Some("  ".to_string());
        draft.proxy.proxy_with_rules.proxy.password = Some(String::new());
        assert!(!draft.validate(s).proxy_errors.is_empty());
        draft.proxy.proxy_with_rules.proxy.username = Some(" alice ".to_string());
        draft.proxy.proxy_with_rules.proxy.password = Some(String::new());
        draft.proxy_exclude_text = "  localhost   *.internal   192.168.*  ".to_string();
        assert!(draft.validate(s).is_valid());
        draft.normalize();
        assert_eq!(
            draft.proxy.proxy_with_rules.proxy.username.as_deref(),
            Some("alice")
        );
        assert_eq!(draft.proxy.proxy_with_rules.proxy.password, None);
        assert_eq!(
            draft.proxy.proxy_with_rules.rules.exclude_url_patterns,
            vec!["localhost", "*.internal", "192.168.*"]
        );
        assert_eq!(draft.proxy_exclude_text, "localhost *.internal 192.168.*");

        // PAC mode accepts only http/https URLs and trims the value on normalize.
        draft.proxy.proxy_mode = ProxyMode::Pac;
        for invalid in [
            "",
            "not-a-url",
            "ftp://example.com/proxy.pac",
            "http://exa mple.com/proxy.pac",
            "http:///proxy.pac",
            "http://",
        ] {
            draft.proxy.pac.uri = invalid.to_string();
            assert!(
                !draft.validate(s).proxy_errors.is_empty(),
                "{invalid} should be rejected"
            );
        }
        draft.proxy.pac.uri = "  http://localhost/proxy.pac  ".to_string();
        assert!(draft.validate(s).proxy_errors.is_empty());
        draft.normalize();
        assert_eq!(draft.proxy.pac.uri, "http://localhost/proxy.pac");

        // Invalid folder is surfaced.
        draft.settings.default_download_folder = "relative/no/ancestor".to_string();
        assert!(draft.validate(s).folder_error.is_some());
    }

    #[test]
    fn sound_path_validation_accepts_empty_and_existing_wav_only() {
        let tmp = tempfile::tempdir().unwrap();
        let wav = tmp.path().join("done.wav");
        let upper_wav = tmp.path().join("ALERT.WAV");
        let mp3 = tmp.path().join("done.mp3");
        std::fs::write(&wav, b"RIFF").unwrap();
        std::fs::write(&upper_wav, b"RIFF").unwrap();
        std::fs::write(&mp3, b"ID3").unwrap();

        assert!(is_valid_sound_path(""));
        assert!(is_valid_sound_path("   "));
        assert!(is_valid_sound_path(&wav.to_string_lossy()));
        assert!(is_valid_sound_path(&format!("  {}  ", wav.display())));
        assert!(is_valid_sound_path(&upper_wav.to_string_lossy()));
        assert!(!is_valid_sound_path(&mp3.to_string_lossy()));
        assert!(!is_valid_sound_path(&tmp.path().to_string_lossy()));
        assert!(!is_valid_sound_path(
            &tmp.path().join("missing.wav").to_string_lossy()
        ));
    }
}
