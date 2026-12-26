//! Windows shell operations (reveal in Explorer, open file/folder/URL, disk space).

use std::path::Path;

use crate::error::{WinError, WinResult};

/// Disk space statistics returned by `GetDiskFreeSpaceExW`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpaceInfo {
    /// Bytes available to the calling user (respects disk quotas).
    pub free_bytes_available: u64,
    /// Total size of the volume in bytes.
    pub total_bytes: u64,
    /// Total free bytes on the volume.
    pub total_free_bytes: u64,
}

/// Reveal a file or folder in Windows Explorer (`explorer.exe /select,"<path>"`).
pub fn reveal_in_explorer(path: &Path) -> WinResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        let win_path = normalize_explorer_path(path)?;
        let raw_arg = format_explorer_select_arg(&win_path);
        Command::new("explorer.exe").raw_arg(raw_arg).spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(WinError::UnsupportedPlatform)
    }
}

#[cfg(any(windows, test))]
fn strip_verbatim_prefix(raw: &str) -> String {
    let normalized = raw.replace('/', "\\");
    if let Some(unc) = normalized.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        normalized
    }
}

#[cfg(any(windows, test))]
fn format_explorer_select_arg(win_path: &str) -> String {
    format!("/select,\"{win_path}\"")
}

#[cfg(windows)]
fn normalize_explorer_path(path: &Path) -> WinResult<String> {
    if !path.exists() {
        return Err(WinError::PathNotFound(path.to_string_lossy().to_string()));
    }
    let canonical = std::fs::canonicalize(path)?;
    Ok(strip_verbatim_prefix(&canonical.to_string_lossy()))
}

/// Open a file using its associated default Windows application (`ShellExecuteW`).
pub fn open_path(path: &Path) -> WinResult<()> {
    if !path.exists() {
        return Err(WinError::PathNotFound(path.to_string_lossy().to_string()));
    }
    shell_execute("open", &path.to_string_lossy())
}

/// Open a directory in Windows Explorer (`ShellExecuteW` with `"explore"`).
pub fn open_folder(path: &Path) -> WinResult<()> {
    if !path.exists() {
        return Err(WinError::PathNotFound(path.to_string_lossy().to_string()));
    }
    shell_execute("explore", &path.to_string_lossy())
}

/// Validate that `url` is a well-formed `http://` or `https://` URL with a non-empty host
/// and no ASCII/Unicode control characters.
fn validate_open_url(url: &str) -> WinResult<&str> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(WinError::InvalidArgument(format!("Invalid URL: {url}")));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|_| WinError::InvalidArgument(format!("Invalid URL: {url}")))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none_or(str::is_empty) {
        return Err(WinError::InvalidArgument(format!(
            "Unsupported URL scheme (only http and https are allowed): {url}"
        )));
    }
    Ok(trimmed)
}

/// Open a URL using the default handler (`ShellExecuteW`).
///
/// Only `http://` and `https://` URLs with a non-empty host are permitted.
pub fn open_url(url: &str) -> WinResult<()> {
    let validated = validate_open_url(url)?;
    shell_execute("open", validated)
}

#[cfg(windows)]
fn shell_execute(operation: &str, target: &str) -> WinResult<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let op_wide = crate::error::to_wide_null(operation);
    let target_wide = crate::error::to_wide_null(target);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_wide.as_ptr(),
            target_wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result as isize;
    if code <= 32 {
        return Err(WinError::Win32 {
            api: "ShellExecuteW",
            code: code as u32,
            message: format!("ShellExecuteW({operation}, {target}) failed with code {code}"),
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn shell_execute(operation: &str, target: &str) -> WinResult<()> {
    let _ = (operation, target);
    Err(WinError::UnsupportedPlatform)
}

/// Query free and total bytes on the volume containing `path` (or its nearest
/// existing ancestor directory).
pub fn disk_free_space(path: &Path) -> WinResult<DiskSpaceInfo> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let mut candidate = path;
        while !candidate.exists() {
            candidate = candidate
                .parent()
                .ok_or_else(|| WinError::PathNotFound(path.to_string_lossy().to_string()))?;
        }
        let dir = if candidate.is_dir() {
            candidate
        } else {
            candidate.parent().unwrap_or(candidate)
        };
        let wide = crate::error::path_to_wide_null(dir);

        let mut free_available: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_available,
                &mut total,
                &mut total_free,
            )
        };
        if ok == 0 {
            return Err(WinError::from_last_error("GetDiskFreeSpaceExW"));
        }
        Ok(DiskSpaceInfo {
            free_bytes_available: free_available,
            total_bytes: total,
            total_free_bytes: total_free,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(WinError::UnsupportedPlatform)
    }
}

/// Check whether at least `required_bytes` are available at `path`.
pub fn has_enough_space(path: &Path, required_bytes: u64) -> WinResult<bool> {
    Ok(disk_free_space(path)?.free_bytes_available >= required_bytes)
}

/// Return `true` if `path` resides on a removable drive (`DRIVE_REMOVABLE`).
pub fn is_removable_storage(path: &Path) -> WinResult<bool> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

        // Win32 DRIVE_REMOVABLE = 2.
        const DRIVE_REMOVABLE: u32 = 2;

        let mut candidate = path;
        while !candidate.exists() {
            candidate = candidate
                .parent()
                .ok_or_else(|| WinError::PathNotFound(path.to_string_lossy().to_string()))?;
        }
        let abs = std::fs::canonicalize(candidate)?;
        let abs_str = abs.to_string_lossy();
        let trimmed = abs_str.strip_prefix(r"\\?\").unwrap_or(&abs_str);
        let root = if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
            format!("{}\\", &trimmed[..2])
        } else {
            return Ok(false);
        };
        let wide = crate::error::to_wide_null(&root);
        let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
        Ok(drive_type == DRIVE_REMOVABLE)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(WinError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_url_rejects_non_http_and_allows_http_https() {
        for bad in [
            "",
            "   ",
            "file:///C:/inert/marker.txt",
            r"\\127.0.0.1\share\marker.txt",
            r"C:\Windows\System32\notepad.exe",
            "ms-msdt:inert-marker",
            "javascript:void(0)",
            "ftp://example.com/file.bin",
            "http://",
            "https://example.com/\r\nX-Injected: 1",
            "https://example.com/\0",
        ] {
            assert!(
                matches!(open_url(bad), Err(WinError::InvalidArgument(_))),
                "expected InvalidArgument for {bad:?}"
            );
        }

        for good in [
            "http://example.com",
            "https://example.com/path?a=1#frag",
            "  https://github.com/ID-VerNe/abdm-rs/releases  ",
            "http://127.0.0.1:8080/test",
        ] {
            assert_eq!(validate_open_url(good).unwrap(), good.trim());
        }
    }

    #[test]
    fn explorer_select_arg_formatting_and_prefix_stripping() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\C:\Users\demo\my file.bin"),
            r"C:\Users\demo\my file.bin"
        );
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\server\share\dir\file.bin"),
            r"\\server\share\dir\file.bin"
        );
        assert_eq!(
            strip_verbatim_prefix("C:/Users/demo/file.bin"),
            r"C:\Users\demo\file.bin"
        );
        assert_eq!(
            format_explorer_select_arg(r"C:\Users\demo\my file.bin"),
            r#"/select,"C:\Users\demo\my file.bin""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn normalize_explorer_path_canonicalizes_and_strips_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let file = dir.path().join("target file.bin");
        std::fs::write(&file, b"ok").unwrap();

        let non_canonical = sub.join("..").join("target file.bin");
        let resolved = normalize_explorer_path(&non_canonical).unwrap();
        assert!(
            !resolved.starts_with(r"\\?\"),
            "unexpected verbatim prefix: {resolved}"
        );
        assert!(
            !resolved.contains(".."),
            "path not canonicalized: {resolved}"
        );
        assert!(
            resolved.ends_with(r"\target file.bin"),
            "unexpected path: {resolved}"
        );

        let missing = dir.path().join("missing.bin");
        assert!(matches!(
            normalize_explorer_path(&missing),
            Err(WinError::PathNotFound(_))
        ));

        // Also test a genuine relative path (Cargo.toml in the crate directory).
        let rel = Path::new("Cargo.toml");
        if rel.exists() {
            let resolved_rel = normalize_explorer_path(rel).unwrap();
            assert!(!resolved_rel.starts_with(r"\\?\"));
            assert!(Path::new(&resolved_rel).is_absolute());
            assert!(resolved_rel.ends_with(r"\Cargo.toml"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn disk_space_query_works_for_existing_and_nonexistent_child() {
        let dir = tempfile::tempdir().unwrap();
        let info = disk_free_space(dir.path()).unwrap();
        assert!(info.total_bytes > 0);
        assert!(info.free_bytes_available <= info.total_bytes);

        let future_file = dir.path().join("nested").join("download.bin");
        assert!(has_enough_space(&future_file, 1024).unwrap());
        assert!(!has_enough_space(&future_file, u64::MAX).unwrap());

        // Just verify it executes without error.
        let _ = is_removable_storage(dir.path()).unwrap();
    }
}
