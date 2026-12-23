//! "Start with Windows" integration.
//!
//! `AppSettings::auto_start_on_boot` is the single source of truth; the HKCU
//! `Run` entry is only a projection of that setting:
//!
//! * toggling the checkbox edits the settings draft — nothing touches the
//!   registry until the user clicks Save/Apply, so Cancel leaves no leftovers;
//! * [`sync`] writes/removes the entry idempotently and repairs a stale
//!   executable path (e.g. after moving the portable build);
//! * [`reconcile`] runs once at GUI startup so the registry always matches the
//!   saved preference, including entries left behind by older builds.
//!
//! The entry launches `abdm-rs.exe --background`, which starts minimized and
//! hidden in the system tray without any console window.

/// HKCU `Run` value name owned by this app.
pub const ENTRY_NAME: &str = "ABDM-rs";
/// Arguments registered alongside the executable path.
pub const STARTUP_ARGS: &[&str] = &["--background"];

/// Whether the registered command needs to be written/removed.
pub fn entry_needs_write(current: Option<&str>, desired: &str, enabled: bool) -> bool {
    if enabled {
        current != Some(desired)
    } else {
        current.is_some()
    }
}

/// Makes the HKCU `Run` entry match `enabled` for the current executable.
///
/// Returns `Ok(())` without touching the registry when it already matches.
#[cfg(windows)]
pub fn sync(enabled: bool) -> Result<(), String> {
    if !enabled {
        // Delete without pre-reading: the existing value may be a different
        // registry type or malformed, which must not prevent cleanup.
        return abdm_win::startup::unregister(ENTRY_NAME)
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let desired = abdm_win::startup::format_startup_command(&exe, STARTUP_ARGS);
    // An unreadable/wrong-typed value is treated as a mismatch so `register`
    // overwrites it with a clean REG_SZ command.
    let current = abdm_win::startup::get_command(ENTRY_NAME).unwrap_or(None);
    if !entry_needs_write(current.as_deref(), &desired, enabled) {
        return Ok(());
    }
    abdm_win::startup::register(ENTRY_NAME, &exe, STARTUP_ARGS).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn sync(_enabled: bool) -> Result<(), String> {
    Ok(())
}

/// Aligns the registry entry with the persisted preference at GUI startup.
/// Failures are logged and never block app launch.
pub fn reconcile(enabled: bool) {
    if let Err(e) = sync(enabled) {
        tracing::warn!("Failed to reconcile auto-start entry: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_needed_only_when_state_differs() {
        let desired = r#""C:\Apps\abdm-rs.exe" --background"#;
        assert!(entry_needs_write(None, desired, true));
        assert!(!entry_needs_write(Some(desired), desired, true));
        assert!(entry_needs_write(
            Some(r#""D:\Old\abdm-rs.exe" --background"#),
            desired,
            true
        ));
        assert!(!entry_needs_write(None, desired, false));
        assert!(entry_needs_write(Some(desired), desired, false));
    }

    #[test]
    fn startup_args_request_background_launch() {
        assert_eq!(STARTUP_ARGS, &["--background"]);
    }
}