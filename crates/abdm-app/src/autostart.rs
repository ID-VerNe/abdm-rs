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

#[cfg(any(windows, test))]
fn sync_with<B: StartupBackend + ?Sized>(backend: &B, enabled: bool) -> Result<(), String> {
    if !enabled {
        // Delete without pre-reading: the existing value may be a different
        // registry type or malformed, which must not prevent cleanup.
        return backend.unregister(ENTRY_NAME);
    }
    let exe = backend.current_exe()?;
    let desired = abdm_win::startup::format_startup_command(&exe, STARTUP_ARGS);
    // An unreadable/wrong-typed value is treated as a mismatch so `register`
    // overwrites it with a clean REG_SZ command.
    let current = backend.get_command(ENTRY_NAME).unwrap_or(None);
    if !entry_needs_write(current.as_deref(), &desired, enabled) {
        return Ok(());
    }
    backend.register(ENTRY_NAME, &exe, STARTUP_ARGS)
}

#[cfg(any(windows, test))]
trait StartupBackend {
    fn current_exe(&self) -> Result<std::path::PathBuf, String>;
    fn get_command(&self, name: &str) -> Result<Option<String>, String>;
    fn register(&self, name: &str, exe: &std::path::Path, args: &[&str]) -> Result<(), String>;
    fn unregister(&self, name: &str) -> Result<(), String>;
}

#[cfg(windows)]
struct WindowsStartupBackend;

#[cfg(windows)]
impl StartupBackend for WindowsStartupBackend {
    fn current_exe(&self) -> Result<std::path::PathBuf, String> {
        std::env::current_exe().map_err(|e| e.to_string())
    }

    fn get_command(&self, name: &str) -> Result<Option<String>, String> {
        abdm_win::startup::get_command(name).map_err(|e| e.to_string())
    }

    fn register(&self, name: &str, exe: &std::path::Path, args: &[&str]) -> Result<(), String> {
        abdm_win::startup::register(name, exe, args).map_err(|e| e.to_string())
    }

    fn unregister(&self, name: &str) -> Result<(), String> {
        abdm_win::startup::unregister(name)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Makes the HKCU `Run` entry match `enabled` for the current executable.
///
/// Returns `Ok(())` without touching the registry when it already matches.
#[cfg(windows)]
pub fn sync(enabled: bool) -> Result<(), String> {
    sync_with(&WindowsStartupBackend, enabled)
}

#[cfg(not(windows))]
pub fn sync(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(any(windows, test))]
fn reconcile_with<B: StartupBackend + ?Sized>(backend: &B, enabled: bool) -> Result<(), String> {
    sync_with(backend, enabled).inspect_err(|e| {
        tracing::warn!("Failed to reconcile auto-start entry: {e}");
    })
}

/// Aligns the registry entry with the persisted preference at GUI startup.
/// Failures are logged and never block app launch.
pub fn reconcile(enabled: bool) {
    #[cfg(windows)]
    let _ = reconcile_with(&WindowsStartupBackend, enabled);
    #[cfg(not(windows))]
    let _ = enabled;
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

    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    struct FakeBackend {
        exe: Result<PathBuf, String>,
        get: Result<Option<String>, String>,
        register_err: Option<String>,
        unregister_err: Option<String>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeBackend {
        fn new(get: Result<Option<String>, String>) -> Self {
            Self {
                exe: Ok(PathBuf::from(r"C:\Apps\abdm-rs.exe")),
                get,
                register_err: None,
                unregister_err: None,
                calls: RefCell::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl StartupBackend for FakeBackend {
        fn current_exe(&self) -> Result<PathBuf, String> {
            self.calls.borrow_mut().push("current_exe".into());
            self.exe.clone()
        }

        fn get_command(&self, name: &str) -> Result<Option<String>, String> {
            self.calls.borrow_mut().push(format!("get:{name}"));
            self.get.clone()
        }

        fn register(&self, name: &str, exe: &Path, args: &[&str]) -> Result<(), String> {
            self.calls.borrow_mut().push(format!(
                "register:{name}:{}:{}",
                exe.display(),
                args.join(" ")
            ));
            match &self.register_err {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }

        fn unregister(&self, name: &str) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("unregister:{name}"));
            match &self.unregister_err {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    #[test]
    fn sync_enable_writes_only_on_mismatch_and_repairs_unreadable_value() {
        let desired = r#""C:\Apps\abdm-rs.exe" --background"#;

        // Missing entry -> read + register.
        let fake = FakeBackend::new(Ok(None));
        sync_with(&fake, true).unwrap();
        assert_eq!(
            fake.calls(),
            vec![
                "current_exe",
                "get:ABDM-rs",
                r"register:ABDM-rs:C:\Apps\abdm-rs.exe:--background"
            ]
        );

        // Matching entry -> read only, no write.
        let fake = FakeBackend::new(Ok(Some(desired.to_string())));
        sync_with(&fake, true).unwrap();
        assert_eq!(fake.calls(), vec!["current_exe", "get:ABDM-rs"]);

        // Stale path -> overwrite.
        let fake = FakeBackend::new(Ok(Some(r#""D:\Old\abdm-rs.exe" --background"#.to_string())));
        sync_with(&fake, true).unwrap();
        assert!(fake.calls().iter().any(|c| c.starts_with("register:")));

        // Unreadable/wrong-typed value is treated as mismatch and overwritten.
        let fake = FakeBackend::new(Err("wrong registry type".into()));
        sync_with(&fake, true).unwrap();
        assert_eq!(
            fake.calls(),
            vec![
                "current_exe",
                "get:ABDM-rs",
                r"register:ABDM-rs:C:\Apps\abdm-rs.exe:--background"
            ]
        );
    }

    #[test]
    fn sync_disable_deletes_directly_without_reading_or_resolving_exe() {
        let mut fake = FakeBackend::new(Err("must not be read".into()));
        fake.exe = Err("must not resolve exe".into());
        sync_with(&fake, false).unwrap();
        assert_eq!(fake.calls(), vec!["unregister:ABDM-rs"]);
    }

    #[test]
    fn sync_propagates_backend_failures_and_reconcile_returns_err() {
        let mut fake = FakeBackend::new(Ok(None));
        fake.register_err = Some("access denied".into());
        assert_eq!(sync_with(&fake, true).unwrap_err(), "access denied");
        assert_eq!(reconcile_with(&fake, true).unwrap_err(), "access denied");

        let mut fake = FakeBackend::new(Ok(None));
        fake.unregister_err = Some("delete failed".into());
        assert_eq!(sync_with(&fake, false).unwrap_err(), "delete failed");
        assert_eq!(reconcile_with(&fake, false).unwrap_err(), "delete failed");

        let mut fake = FakeBackend::new(Ok(None));
        fake.exe = Err("exe missing".into());
        assert_eq!(sync_with(&fake, true).unwrap_err(), "exe missing");
        assert_eq!(fake.calls(), vec!["current_exe"]);
    }

    #[cfg(windows)]
    struct IsolatedRegistryBackend {
        subkey: String,
        exe: PathBuf,
    }

    #[cfg(windows)]
    impl StartupBackend for IsolatedRegistryBackend {
        fn current_exe(&self) -> Result<PathBuf, String> {
            Ok(self.exe.clone())
        }

        fn get_command(&self, name: &str) -> Result<Option<String>, String> {
            abdm_win::startup::get_command_in_key(&self.subkey, name).map_err(|e| e.to_string())
        }

        fn register(&self, name: &str, exe: &Path, args: &[&str]) -> Result<(), String> {
            abdm_win::startup::register_in_key(&self.subkey, name, exe, args)
                .map_err(|e| e.to_string())
        }

        fn unregister(&self, name: &str) -> Result<(), String> {
            abdm_win::startup::unregister_in_key(&self.subkey, name)
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
    }

    #[cfg(windows)]
    impl Drop for IsolatedRegistryBackend {
        fn drop(&mut self) {
            let _ =
                abdm_win::registry::delete_key_tree(abdm_win::RegRoot::CurrentUser, &self.subkey);
        }
    }

    #[cfg(windows)]
    #[test]
    fn sync_reconcile_writes_real_isolated_registry_subkey_and_cleans_up() {
        let subkey = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        let backend = IsolatedRegistryBackend {
            subkey: subkey.clone(),
            exe: PathBuf::from(r"C:\Portable\abdm-rs.exe"),
        };

        reconcile_with(&backend, true).unwrap();
        assert_eq!(
            abdm_win::startup::get_command_in_key(&subkey, ENTRY_NAME)
                .unwrap()
                .as_deref(),
            Some(r#""C:\Portable\abdm-rs.exe" --background"#)
        );

        // Reconciling again is idempotent.
        reconcile_with(&backend, true).unwrap();
        assert_eq!(
            abdm_win::startup::get_command_in_key(&subkey, ENTRY_NAME)
                .unwrap()
                .as_deref(),
            Some(r#""C:\Portable\abdm-rs.exe" --background"#)
        );

        // Disabling removes the real registry value.
        sync_with(&backend, false).unwrap();
        assert_eq!(
            abdm_win::startup::get_command_in_key(&subkey, ENTRY_NAME).unwrap(),
            None
        );
        sync_with(&backend, false).unwrap();
    }
}
