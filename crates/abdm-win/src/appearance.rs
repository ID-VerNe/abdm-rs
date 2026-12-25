//! Windows system appearance (Light/Dark mode) and user locale detection.

#[cfg(windows)]
use crate::registry::{self, RegRoot};

/// Standard Windows Personalize registry subkey.
pub const PERSONALIZE_KEY_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// DWORD value controlling light (`1`) vs dark (`0`) app theme on Windows 10/11.
pub const APPS_USE_LIGHT_THEME_VALUE: &str = "AppsUseLightTheme";

/// Return whether Windows apps are configured to use dark mode.
///
/// Reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`.
/// Returns `Some(true)` for dark (`0`), `Some(false)` for light (non-zero),
/// and `None` if the value is absent, unreadable, or running on a non-Windows platform.
pub fn is_system_dark_mode() -> Option<bool> {
    is_system_dark_mode_in_key(PERSONALIZE_KEY_PATH)
}

/// Read `AppsUseLightTheme` from an arbitrary HKCU subkey (allows isolated testing).
pub fn is_system_dark_mode_in_key(subkey: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        registry::get_u32(RegRoot::CurrentUser, subkey, APPS_USE_LIGHT_THEME_VALUE)
            .ok()
            .flatten()
            .map(|v| v == 0)
    }
    #[cfg(not(windows))]
    {
        let _ = subkey;
        None
    }
}

/// Return the current user's preferred BCP-47 locale tag (e.g. `"zh-CN"`, `"en-US"`).
///
/// On Windows this calls `GetUserDefaultLocaleName`, falling back to
/// `LC_ALL` / `LANG` environment variables only if the Win32 call returns empty.
pub fn system_locale() -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

        // Win32 LOCALE_NAME_MAX_LENGTH is 85 UTF-16 code units (including NUL).
        const LOCALE_NAME_MAX_LENGTH: usize = 85;
        let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH];
        let written = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if written > 1 {
            let len = buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or((written as usize).saturating_sub(1));
            let tag = String::from_utf16_lossy(&buf[..len]);
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        locale_from_env()
    }
    #[cfg(not(windows))]
    {
        locale_from_env()
    }
}

fn locale_from_env() -> Option<String> {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(raw) = std::env::var(var) {
            if let Some(tag) = normalize_locale_tag(&raw) {
                return Some(tag);
            }
        }
    }
    None
}

fn normalize_locale_tag(raw: &str) -> Option<String> {
    let base = raw
        .trim()
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .replace('_', "-");
    if base.is_empty() || base.eq_ignore_ascii_case("C") || base.eq_ignore_ascii_case("POSIX") {
        None
    } else {
        Some(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_locale_env_values() {
        assert_eq!(
            normalize_locale_tag("zh_CN.UTF-8").as_deref(),
            Some("zh-CN")
        );
        assert_eq!(normalize_locale_tag("en_US@euro").as_deref(), Some("en-US"));
        assert_eq!(normalize_locale_tag("C"), None);
        assert_eq!(normalize_locale_tag("POSIX.UTF-8"), None);
        assert_eq!(normalize_locale_tag("   "), None);
    }

    #[cfg(windows)]
    #[test]
    fn isolated_dark_mode_registry_read() {
        let subkey = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = registry::delete_key_tree(RegRoot::CurrentUser, &self.0);
            }
        }
        let _cleanup = Cleanup(subkey.clone());

        assert_eq!(is_system_dark_mode_in_key(&subkey), None);

        registry::set_u32(RegRoot::CurrentUser, &subkey, APPS_USE_LIGHT_THEME_VALUE, 0).unwrap();
        assert_eq!(is_system_dark_mode_in_key(&subkey), Some(true));

        registry::set_u32(RegRoot::CurrentUser, &subkey, APPS_USE_LIGHT_THEME_VALUE, 1).unwrap();
        assert_eq!(is_system_dark_mode_in_key(&subkey), Some(false));
    }

    #[cfg(windows)]
    #[test]
    fn system_locale_returns_non_empty_bcp47_tag() {
        let locale = system_locale().expect("expected Windows user default locale");
        assert!(!locale.trim().is_empty());
        assert!(
            !locale.contains('_'),
            "expected BCP-47 hyphenated tag, got {locale}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn real_dark_mode_key_does_not_panic() {
        let _ = is_system_dark_mode();
    }
}
