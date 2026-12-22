//! Windows named mutex single-instance lock (`CreateMutexW`).

use crate::error::{WinError, WinResult};

/// Normalize a mutex name into the current session namespace (`Local\...`)
/// unless an explicit `Local\` or `Global\` prefix was supplied.
pub fn normalize_mutex_name(name: &str) -> WinResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(WinError::InvalidArgument(
            "Mutex name must not be empty".into(),
        ));
    }
    if let Some(rest) = trimmed
        .strip_prefix(r"Local\")
        .or_else(|| trimmed.strip_prefix(r"Global\"))
    {
        if rest.is_empty() || rest.contains('\\') {
            return Err(WinError::InvalidArgument(format!(
                "Invalid mutex name: {name}"
            )));
        }
        return Ok(trimmed.to_string());
    }
    if trimmed.contains('\\') {
        return Err(WinError::InvalidArgument(format!(
            "Mutex name must not contain backslashes: {name}"
        )));
    }
    Ok(format!(r"Local\{trimmed}"))
}

/// RAII guard owning a Windows named mutex handle.
///
/// The mutex is released automatically when dropped.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    name: String,
}

// A Win32 mutex HANDLE created without ownership can be closed from any thread.
#[cfg(windows)]
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Acquire a named single-instance mutex, returning
    /// [`WinError::AlreadyRunning`] if another instance already holds it.
    pub fn acquire(name: &str) -> WinResult<Self> {
        let normalized = normalize_mutex_name(name)?;
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{
                CloseHandle, GetLastError, ERROR_ALREADY_EXISTS,
            };
            use windows_sys::Win32::System::Threading::CreateMutexW;

            let wide = crate::error::to_wide_null(&normalized);
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(WinError::from_last_error("CreateMutexW"));
            }
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe { CloseHandle(handle) };
                return Err(WinError::AlreadyRunning);
            }
            Ok(Self {
                handle,
                name: normalized,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = normalized;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Try to acquire a named single-instance mutex.
    /// Returns `Ok(None)` if another instance already holds it.
    pub fn try_acquire(name: &str) -> WinResult<Option<Self>> {
        match Self::acquire(name) {
            Ok(guard) => Ok(Some(guard)),
            Err(WinError::AlreadyRunning) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Return the normalized Win32 mutex name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

/// Check whether another instance currently holds the named mutex.
pub fn is_another_instance_running(name: &str) -> WinResult<bool> {
    let normalized = normalize_mutex_name(name)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND,
        };
        use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
        use windows_sys::Win32::System::Threading::OpenMutexW;

        let wide = crate::error::to_wide_null(&normalized);
        let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND {
                return Ok(false);
            }
            return Err(WinError::from_code("OpenMutexW", err));
        }
        unsafe { CloseHandle(handle) };
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let _ = normalized;
        Err(WinError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_name_normalization() {
        assert_eq!(
            normalize_mutex_name("ABDM-rs").unwrap(),
            r"Local\ABDM-rs"
        );
        assert_eq!(
            normalize_mutex_name(r"Global\ABDM-rs").unwrap(),
            r"Global\ABDM-rs"
        );
        assert!(normalize_mutex_name("").is_err());
        assert!(normalize_mutex_name(r"bad\name").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn single_instance_mutex_lifecycle() {
        let name = format!("ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        assert!(!is_another_instance_running(&name).unwrap());

        let guard = SingleInstanceGuard::acquire(&name).unwrap();
        assert!(is_another_instance_running(&name).unwrap());
        assert!(matches!(
            SingleInstanceGuard::acquire(&name),
            Err(WinError::AlreadyRunning)
        ));
        assert!(SingleInstanceGuard::try_acquire(&name).unwrap().is_none());

        drop(guard);
        assert!(!is_another_instance_running(&name).unwrap());

        let guard2 = SingleInstanceGuard::try_acquire(&name).unwrap();
        assert!(guard2.is_some());
    }
}
