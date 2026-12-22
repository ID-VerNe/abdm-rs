//! Windows known folder lookups and application data directory helpers.

use std::path::PathBuf;

use crate::error::{WinError, WinResult};

/// Default application data folder name under `%LOCALAPPDATA%`.
pub const DEFAULT_APP_DIR_NAME: &str = "ABDM-rs";

/// Return the user's Windows Downloads folder via `SHGetKnownFolderPath(FOLDERID_Downloads)`.
pub fn downloads_dir() -> WinResult<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::FOLDERID_Downloads;
        known_folder_path(&FOLDERID_Downloads)
    }
    #[cfg(not(windows))]
    {
        dirs::download_dir().ok_or_else(|| WinError::PathNotFound("Downloads".into()))
    }
}

/// Return the user's Windows Local AppData folder (`FOLDERID_LocalAppData`).
pub fn local_app_data_dir() -> WinResult<PathBuf> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData;
        known_folder_path(&FOLDERID_LocalAppData)
    }
    #[cfg(not(windows))]
    {
        dirs::data_local_dir().ok_or_else(|| WinError::PathNotFound("LocalAppData".into()))
    }
}

/// Return the application data directory under Local AppData (`%LOCALAPPDATA%\<app_name>`).
pub fn app_data_dir(app_name: &str) -> WinResult<PathBuf> {
    if app_name.trim().is_empty() {
        return Err(WinError::InvalidArgument(
            "Application directory name must not be empty".into(),
        ));
    }
    Ok(local_app_data_dir()?.join(app_name))
}

/// Return the default application data directory (`%LOCALAPPDATA%\ABDM-rs`).
pub fn default_app_data_dir() -> WinResult<PathBuf> {
    app_data_dir(DEFAULT_APP_DIR_NAME)
}

#[cfg(windows)]
fn known_folder_path(folder_id: &windows_sys::core::GUID) -> WinResult<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    struct CoTaskMemGuard(*mut u16);
    impl Drop for CoTaskMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(self.0.cast()) };
            }
        }
    }

    let mut raw_ptr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(folder_id, 0, std::ptr::null_mut(), &mut raw_ptr) };
    let _guard = CoTaskMemGuard(raw_ptr);

    if hr != 0 {
        return Err(WinError::from_hresult("SHGetKnownFolderPath", hr));
    }
    if raw_ptr.is_null() {
        return Err(WinError::PathNotFound("SHGetKnownFolderPath returned null".into()));
    }

    let mut len = 0usize;
    unsafe {
        while *raw_ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw_ptr, len);
        Ok(PathBuf::from(String::from_utf16_lossy(slice)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn known_folders_resolve() {
        let dl = downloads_dir().unwrap();
        assert!(dl.is_absolute(), "expected absolute Downloads path, got {dl:?}");

        let local = local_app_data_dir().unwrap();
        assert!(local.is_absolute(), "expected absolute LocalAppData path, got {local:?}");
        assert!(local.exists());

        let app = default_app_data_dir().unwrap();
        assert_eq!(app, local.join(DEFAULT_APP_DIR_NAME));
    }
}
