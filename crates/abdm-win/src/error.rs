use std::io;
use thiserror::Error;

/// Typed error for Windows platform operations in `abdm-win`.
#[derive(Debug, Error)]
pub enum WinError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("Win32 API `{api}` failed with code {code} (0x{code:08x}): {message}")]
    Win32 {
        api: &'static str,
        code: u32,
        message: String,
    },

    #[error("Registry error at `{path}`: {source}")]
    Registry {
        path: String,
        #[source]
        source: io::Error,
    },

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Path not found: {0}")]
    PathNotFound(String),

    #[error("Operation is only supported on Windows")]
    UnsupportedPlatform,

    #[error("Power action `{action}` is unavailable on this system: {reason}")]
    PowerActionUnavailable {
        action: &'static str,
        reason: String,
    },

    #[error("Another instance of the application is already running")]
    AlreadyRunning,
}

pub type WinResult<T> = Result<T, WinError>;

impl WinError {
    /// Construct a [`WinError::Win32`] from an explicit Win32 error code.
    pub fn from_code(api: &'static str, code: u32) -> Self {
        let message = io::Error::from_raw_os_error(code as i32).to_string();
        Self::Win32 { api, code, message }
    }

    /// Construct a [`WinError::Win32`] from a Win32 `HRESULT` value.
    pub fn from_hresult(api: &'static str, hr: i32) -> Self {
        let code = hr as u32;
        let message = io::Error::from_raw_os_error(hr).to_string();
        Self::Win32 { api, code, message }
    }

    /// Construct a [`WinError::Win32`] from the current thread's `GetLastError`.
    #[cfg(windows)]
    pub fn from_last_error(api: &'static str) -> Self {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        Self::from_code(api, code)
    }
}

/// Convert a UTF-8 `&str` to a NUL-terminated UTF-16 vector for Win32 `*W` APIs.
#[cfg(windows)]
pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Convert a `Path` to a NUL-terminated UTF-16 vector for Win32 `*W` APIs.
#[cfg(windows)]
pub(crate) fn path_to_wide_null(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
