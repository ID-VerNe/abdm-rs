//! Windows system power actions (shutdown, sleep, hibernate).
//!
//! All public entry points return [`WinError::UnsupportedPlatform`] on
//! non-Windows targets. On Windows, sleep and hibernate check hardware/policy
//! capability via `IsPwrSuspendAllowed` / `IsPwrHibernateAllowed` before
//! invoking `SetSuspendState`, and shutdown invokes
//! `%SystemRoot%\System32\shutdown.exe /s /t 0` without opening a console
//! window.

use crate::error::{WinError, WinResult};

/// OS power transition supported by `abdm-win`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemPowerAction {
    Shutdown,
    Sleep,
    Hibernate,
}

impl SystemPowerAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shutdown => "shutdown",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
        }
    }
}

/// Platform abstraction for testing power-action logic without triggering
/// real host transitions.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
trait PowerBackend {
    fn is_suspend_allowed(&self) -> bool;
    fn is_hibernate_allowed(&self) -> bool;
    fn suspend(&self, hibernate: bool) -> WinResult<()>;
    fn shutdown(&self) -> WinResult<()>;
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn check_available_with(action: SystemPowerAction, backend: &dyn PowerBackend) -> WinResult<()> {
    match action {
        SystemPowerAction::Shutdown => Ok(()),
        SystemPowerAction::Sleep => {
            if backend.is_suspend_allowed() {
                Ok(())
            } else {
                Err(WinError::PowerActionUnavailable {
                    action: action.as_str(),
                    reason: "sleep is disabled or unsupported by system firmware/power policy"
                        .to_string(),
                })
            }
        }
        SystemPowerAction::Hibernate => {
            if backend.is_hibernate_allowed() {
                Ok(())
            } else {
                Err(WinError::PowerActionUnavailable {
                    action: action.as_str(),
                    reason: "hibernation is disabled or unsupported on this system (enable it via `powercfg /h on`)"
                        .to_string(),
                })
            }
        }
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn execute_with(action: SystemPowerAction, backend: &dyn PowerBackend) -> WinResult<()> {
    check_available_with(action, backend)?;
    match action {
        SystemPowerAction::Shutdown => backend.shutdown(),
        SystemPowerAction::Sleep => backend.suspend(false),
        SystemPowerAction::Hibernate => backend.suspend(true),
    }
}

/// Checks whether `action` is supported on the current host before tearing
/// down application state.
pub fn check_available(action: SystemPowerAction) -> WinResult<()> {
    #[cfg(windows)]
    {
        check_available_with(action, &WindowsPowerBackend)
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        Err(WinError::UnsupportedPlatform)
    }
}

/// Executes the requested OS power action.
///
/// Callers MUST release all [`crate::KeepAwakeGuard`] instances and flush
/// persisted state to disk before invoking this function.
pub fn execute(action: SystemPowerAction) -> WinResult<()> {
    #[cfg(windows)]
    {
        execute_with(action, &WindowsPowerBackend)
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        Err(WinError::UnsupportedPlatform)
    }
}

#[cfg(windows)]
struct WindowsPowerBackend;

#[cfg(windows)]
impl PowerBackend for WindowsPowerBackend {
    fn is_suspend_allowed(&self) -> bool {
        unsafe { windows_sys::Win32::System::Power::IsPwrSuspendAllowed() != 0 }
    }

    fn is_hibernate_allowed(&self) -> bool {
        unsafe { windows_sys::Win32::System::Power::IsPwrHibernateAllowed() != 0 }
    }

    fn suspend(&self, hibernate: bool) -> WinResult<()> {
        let ok = unsafe {
            windows_sys::Win32::System::Power::SetSuspendState(u8::from(hibernate), 0, 0)
        };
        if ok == 0 {
            Err(WinError::from_last_error("SetSuspendState"))
        } else {
            Ok(())
        }
    }

    fn shutdown(&self) -> WinResult<()> {
        use std::os::windows::process::CommandExt;
        use std::path::PathBuf;
        use std::process::Command;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let exe = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("SYSTEMROOT"))
            .map(|root| PathBuf::from(root).join("System32").join("shutdown.exe"))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("shutdown.exe"));

        let output = Command::new(&exe)
            .args(["/s", "/t", "0"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;

        if output.status.success() {
            Ok(())
        } else {
            let code = output.status.code().unwrap_or(1) as u32;
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                format!("shutdown.exe exited with status {}", output.status)
            };
            Err(WinError::Win32 {
                api: "shutdown.exe",
                code,
                message: detail,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakePowerBackend {
        suspend_allowed: bool,
        hibernate_allowed: bool,
        suspend_error: Option<u32>,
        shutdown_error: Option<&'static str>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl FakePowerBackend {
        fn new() -> Self {
            Self {
                suspend_allowed: true,
                hibernate_allowed: true,
                suspend_error: None,
                shutdown_error: None,
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl PowerBackend for FakePowerBackend {
        fn is_suspend_allowed(&self) -> bool {
            self.suspend_allowed
        }

        fn is_hibernate_allowed(&self) -> bool {
            self.hibernate_allowed
        }

        fn suspend(&self, hibernate: bool) -> WinResult<()> {
            self.calls
                .borrow_mut()
                .push(if hibernate { "hibernate" } else { "sleep" });
            if let Some(code) = self.suspend_error {
                return Err(WinError::from_code("SetSuspendState", code));
            }
            Ok(())
        }

        fn shutdown(&self) -> WinResult<()> {
            self.calls.borrow_mut().push("shutdown");
            if let Some(msg) = self.shutdown_error {
                return Err(WinError::Win32 {
                    api: "shutdown.exe",
                    code: 5,
                    message: msg.to_string(),
                });
            }
            Ok(())
        }
    }

    #[test]
    fn execute_with_dispatches_all_actions_when_supported() {
        let backend = FakePowerBackend::new();
        execute_with(SystemPowerAction::Sleep, &backend).unwrap();
        execute_with(SystemPowerAction::Hibernate, &backend).unwrap();
        execute_with(SystemPowerAction::Shutdown, &backend).unwrap();
        assert_eq!(
            *backend.calls.borrow(),
            vec!["sleep", "hibernate", "shutdown"]
        );
    }

    #[test]
    fn unavailable_sleep_and_hibernate_return_actionable_errors_without_executing() {
        let mut backend = FakePowerBackend::new();
        backend.suspend_allowed = false;
        backend.hibernate_allowed = false;

        let sleep_err = execute_with(SystemPowerAction::Sleep, &backend).unwrap_err();
        assert!(matches!(
            sleep_err,
            WinError::PowerActionUnavailable {
                action: "sleep",
                ..
            }
        ));

        let hib_err = execute_with(SystemPowerAction::Hibernate, &backend).unwrap_err();
        assert!(matches!(
            hib_err,
            WinError::PowerActionUnavailable {
                action: "hibernate",
                ..
            }
        ));
        assert!(hib_err.to_string().contains("powercfg /h on"));
        assert!(backend.calls.borrow().is_empty());
    }

    #[test]
    fn backend_failures_propagate_as_win32_errors() {
        let mut backend = FakePowerBackend::new();
        backend.suspend_error = Some(5);
        backend.shutdown_error = Some("Access is denied");

        let suspend_err = execute_with(SystemPowerAction::Sleep, &backend).unwrap_err();
        assert!(matches!(
            suspend_err,
            WinError::Win32 {
                api: "SetSuspendState",
                code: 5,
                ..
            }
        ));

        let shutdown_err = execute_with(SystemPowerAction::Shutdown, &backend).unwrap_err();
        assert!(matches!(
            shutdown_err,
            WinError::Win32 {
                api: "shutdown.exe",
                code: 5,
                ..
            }
        ));
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_targets_return_unsupported_platform() {
        for action in [
            SystemPowerAction::Shutdown,
            SystemPowerAction::Sleep,
            SystemPowerAction::Hibernate,
        ] {
            assert!(matches!(
                check_available(action),
                Err(WinError::UnsupportedPlatform)
            ));
            assert!(matches!(
                execute(action),
                Err(WinError::UnsupportedPlatform)
            ));
        }
    }
}
