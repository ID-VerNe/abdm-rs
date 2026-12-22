//! Windows custom URL protocol (deep-link) registration under `HKCU\Software\Classes\<scheme>`.

use std::path::Path;

use crate::error::{WinError, WinResult};
use crate::registry::{self, RegRoot};

/// Standard Windows per-user Classes registry subkey.
pub const CLASSES_KEY_PATH: &str = r"Software\Classes";

fn validate_scheme(scheme: &str) -> WinResult<()> {
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return Err(WinError::InvalidArgument(
            "URL scheme must not be empty".into(),
        ));
    };
    if !first.is_ascii_alphabetic() {
        return Err(WinError::InvalidArgument(format!(
            "URL scheme must start with an ASCII letter: {scheme}"
        )));
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return Err(WinError::InvalidArgument(format!(
            "URL scheme contains invalid characters: {scheme}"
        )));
    }
    Ok(())
}

/// Register a custom URL scheme under `<classes_root>\<scheme>` in HKCU,
/// matching Kotlin's `WindowsDeepLinkRegistration.kt`.
pub fn register_in_root(
    classes_root: &str,
    scheme: &str,
    display_name: &str,
    exe_path: &Path,
) -> WinResult<()> {
    validate_scheme(scheme)?;
    if exe_path.as_os_str().is_empty() {
        return Err(WinError::InvalidArgument(
            "Executable path must not be empty".into(),
        ));
    }
    let scheme_key = format!(r"{classes_root}\{scheme}");
    let command_key = format!(r"{scheme_key}\shell\open\command");
    let command = format!("\"{}\" \"%1\"", exe_path.to_string_lossy());

    registry::set_string(
        RegRoot::CurrentUser,
        &scheme_key,
        None,
        &format!("URL:{display_name}"),
    )?;
    registry::set_string(RegRoot::CurrentUser, &scheme_key, Some("URL Protocol"), "")?;
    registry::set_string(RegRoot::CurrentUser, &command_key, None, &command)?;
    Ok(())
}

/// Remove a custom URL scheme key tree under `<classes_root>\<scheme>` in HKCU.
pub fn unregister_in_root(classes_root: &str, scheme: &str) -> WinResult<bool> {
    validate_scheme(scheme)?;
    let scheme_key = format!(r"{classes_root}\{scheme}");
    registry::delete_key_tree(RegRoot::CurrentUser, &scheme_key)
}

/// Check whether `<classes_root>\<scheme>` has the `URL Protocol` marker and an open command.
pub fn is_registered_in_root(classes_root: &str, scheme: &str) -> WinResult<bool> {
    validate_scheme(scheme)?;
    let scheme_key = format!(r"{classes_root}\{scheme}");
    let has_protocol =
        registry::get_string(RegRoot::CurrentUser, &scheme_key, Some("URL Protocol"))?.is_some();
    let has_command = get_command_in_root(classes_root, scheme)?.is_some();
    Ok(has_protocol && has_command)
}

/// Read the registered open command for `<classes_root>\<scheme>`.
pub fn get_command_in_root(classes_root: &str, scheme: &str) -> WinResult<Option<String>> {
    validate_scheme(scheme)?;
    let command_key = format!(r"{classes_root}\{scheme}\shell\open\command");
    registry::get_string(RegRoot::CurrentUser, &command_key, None)
}

/// Register a custom URL scheme under `HKCU\Software\Classes\<scheme>`.
pub fn register(scheme: &str, display_name: &str, exe_path: &Path) -> WinResult<()> {
    register_in_root(CLASSES_KEY_PATH, scheme, display_name, exe_path)
}

/// Unregister a custom URL scheme from `HKCU\Software\Classes\<scheme>`.
pub fn unregister(scheme: &str) -> WinResult<bool> {
    unregister_in_root(CLASSES_KEY_PATH, scheme)
}

/// Check whether a custom URL scheme is registered under `HKCU\Software\Classes\<scheme>`.
pub fn is_registered(scheme: &str) -> WinResult<bool> {
    is_registered_in_root(CLASSES_KEY_PATH, scheme)
}

/// Read the registered open command from `HKCU\Software\Classes\<scheme>`.
pub fn get_command(scheme: &str) -> WinResult<Option<String>> {
    get_command_in_root(CLASSES_KEY_PATH, scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_validation() {
        assert!(validate_scheme("abdm").is_ok());
        assert!(validate_scheme("ab-dm+v2.0").is_ok());
        assert!(validate_scheme("").is_err());
        assert!(validate_scheme("1abdm").is_err());
        assert!(validate_scheme("abdm://").is_err());
        assert!(validate_scheme(r"abdm\evil").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn isolated_deeplink_round_trip() {
        let root = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = registry::delete_key_tree(RegRoot::CurrentUser, &self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());

        let scheme = "abdm-test";
        assert!(!is_registered_in_root(&root, scheme).unwrap());
        assert_eq!(get_command_in_root(&root, scheme).unwrap(), None);

        register_in_root(
            &root,
            scheme,
            "AB Download Manager",
            Path::new(r"C:\Apps\abdm-rs.exe"),
        )
        .unwrap();
        assert!(is_registered_in_root(&root, scheme).unwrap());
        assert_eq!(
            get_command_in_root(&root, scheme).unwrap().as_deref(),
            Some(r#""C:\Apps\abdm-rs.exe" "%1""#)
        );
        assert_eq!(
            registry::get_string(RegRoot::CurrentUser, &format!(r"{root}\{scheme}"), None)
                .unwrap()
                .as_deref(),
            Some("URL:AB Download Manager")
        );

        assert!(unregister_in_root(&root, scheme).unwrap());
        assert!(!unregister_in_root(&root, scheme).unwrap());
        assert!(!is_registered_in_root(&root, scheme).unwrap());
    }
}
