//! Windows auto-start registration under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use std::path::Path;

use crate::error::{WinError, WinResult};
use crate::registry::{self, RegRoot};

/// Standard Windows per-user Run registry subkey.
pub const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Format executable path and arguments for the Run registry entry, matching
/// Kotlin's `AbstractDesktopStartupManager.getExecutableWithArgs`.
pub fn format_startup_command(exe_path: &Path, args: &[&str]) -> String {
    let mut parts = Vec::with_capacity(1 + args.len());
    parts.push(format!("\"{}\"", exe_path.to_string_lossy()));
    for arg in args {
        if arg.contains(char::is_whitespace) && !(arg.starts_with('"') && arg.ends_with('"')) {
            parts.push(format!("\"{arg}\""));
        } else {
            parts.push((*arg).to_string());
        }
    }
    parts.join(" ")
}

fn validate_entry_name(name: &str) -> WinResult<()> {
    if name.trim().is_empty() {
        return Err(WinError::InvalidArgument(
            "Startup entry name must not be empty".into(),
        ));
    }
    Ok(())
}

/// Register a startup command under the given HKCU subkey (allows isolated tests).
pub fn register_in_key(subkey: &str, name: &str, exe_path: &Path, args: &[&str]) -> WinResult<()> {
    validate_entry_name(name)?;
    if exe_path.as_os_str().is_empty() {
        return Err(WinError::InvalidArgument(
            "Executable path must not be empty".into(),
        ));
    }
    let command = format_startup_command(exe_path, args);
    registry::set_string(RegRoot::CurrentUser, subkey, Some(name), &command)
}

/// Unregister a startup entry from the given HKCU subkey.
/// Returns `Ok(true)` if removed, `Ok(false)` if it was not present.
pub fn unregister_in_key(subkey: &str, name: &str) -> WinResult<bool> {
    validate_entry_name(name)?;
    registry::delete_value(RegRoot::CurrentUser, subkey, Some(name))
}

/// Check whether a startup entry exists in the given HKCU subkey.
pub fn is_enabled_in_key(subkey: &str, name: &str) -> WinResult<bool> {
    Ok(get_command_in_key(subkey, name)?.is_some())
}

/// Retrieve the registered command string for a startup entry in the given HKCU subkey.
pub fn get_command_in_key(subkey: &str, name: &str) -> WinResult<Option<String>> {
    validate_entry_name(name)?;
    registry::get_string(RegRoot::CurrentUser, subkey, Some(name))
}

/// Register an auto-start entry in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn register(name: &str, exe_path: &Path, args: &[&str]) -> WinResult<()> {
    register_in_key(RUN_KEY_PATH, name, exe_path, args)
}

/// Remove an auto-start entry from `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn unregister(name: &str) -> WinResult<bool> {
    unregister_in_key(RUN_KEY_PATH, name)
}

/// Check whether an auto-start entry exists in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn is_enabled(name: &str) -> WinResult<bool> {
    is_enabled_in_key(RUN_KEY_PATH, name)
}

/// Retrieve the registered command string from `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn get_command(name: &str) -> WinResult<Option<String>> {
    get_command_in_key(RUN_KEY_PATH, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_formatting() {
        let cmd = format_startup_command(
            Path::new(r"C:\Program Files\ABDM\abdm-rs.exe"),
            &["--minimized", "--profile", "my profile"],
        );
        assert_eq!(
            cmd,
            r#""C:\Program Files\ABDM\abdm-rs.exe" --minimized --profile "my profile""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn isolated_startup_round_trip() {
        let subkey = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = registry::delete_key_tree(RegRoot::CurrentUser, &self.0);
            }
        }
        let _cleanup = Cleanup(subkey.clone());

        let name = "ABDM-rs-UnitTest";
        assert!(!is_enabled_in_key(&subkey, name).unwrap());
        assert_eq!(get_command_in_key(&subkey, name).unwrap(), None);

        register_in_key(
            &subkey,
            name,
            Path::new(r"C:\Apps\abdm-rs.exe"),
            &["--background"],
        )
        .unwrap();
        assert!(is_enabled_in_key(&subkey, name).unwrap());
        assert_eq!(
            get_command_in_key(&subkey, name).unwrap().as_deref(),
            Some(r#""C:\Apps\abdm-rs.exe" --background"#)
        );

        assert!(unregister_in_key(&subkey, name).unwrap());
        assert!(!unregister_in_key(&subkey, name).unwrap());
        assert!(!is_enabled_in_key(&subkey, name).unwrap());
    }
}
