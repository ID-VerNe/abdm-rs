//! NTFS/ReFS sparse file support via `DeviceIoControl(FSCTL_SET_SPARSE)`.

use std::fs::{File, OpenOptions};
use std::path::Path;

use crate::error::{WinError, WinResult};

/// Filesystem names supporting sparse files (matching `SparseFile.desktop.kt`).
const SPARSE_CAPABLE_FS: &[&str] = &["ntfs", "refs"];

/// Mark an already-open file handle as sparse using `FSCTL_SET_SPARSE`.
pub fn enable_sparse(file: &File) -> WinResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
        use windows_sys::Win32::System::IO::DeviceIoControl;

        let handle = file.as_raw_handle();
        let mut bytes_returned: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut bytes_returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(WinError::from_last_error(
                "DeviceIoControl(FSCTL_SET_SPARSE)",
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Err(WinError::UnsupportedPlatform)
    }
}

/// Check whether an open file currently has the `FILE_ATTRIBUTE_SPARSE_FILE` flag set.
pub fn is_sparse(file: &File) -> WinResult<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SPARSE_FILE;

        let attrs = file.metadata()?.file_attributes();
        Ok((attrs & FILE_ATTRIBUTE_SPARSE_FILE) != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Ok(false)
    }
}

/// Set the logical length of a file (preallocating cleanly on sparse files).
pub fn set_file_length(file: &File, length: u64) -> WinResult<()> {
    file.set_len(length)?;
    Ok(())
}

/// Create a new file (failing if it already exists), mark it sparse, and
/// optionally extend its logical length to `initial_len`.
pub fn create_sparse_file(path: &Path, initial_len: Option<u64>) -> WinResult<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    enable_sparse(&file)?;
    if let Some(len) = initial_len {
        file.set_len(len)?;
    }
    Ok(file)
}

/// Create a new file, attempting to enable NTFS sparse storage if the target
/// volume supports it. Returns `(file, sparse_enabled)`.
pub fn create_sparse_file_if_supported(
    path: &Path,
    initial_len: Option<u64>,
) -> WinResult<(File, bool)> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    let sparse_enabled = if can_create_sparse_file(path) {
        enable_sparse(&file).is_ok()
    } else {
        false
    };
    if let Some(len) = initial_len {
        file.set_len(len)?;
    }
    Ok((file, sparse_enabled))
}

/// Return `true` if the volume containing `path` (or its nearest existing
/// ancestor) supports sparse files (NTFS or ReFS).
pub fn can_create_sparse_file(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let Some(root) = find_volume_root(path) else {
            return false;
        };
        let Some(fs_name) = get_filesystem_name(&root) else {
            return false;
        };
        SPARSE_CAPABLE_FS.contains(&fs_name.to_ascii_lowercase().as_str())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
fn find_volume_root(path: &Path) -> Option<String> {
    use std::path::Component;

    let mut candidate = path;
    while !candidate.exists() {
        candidate = candidate.parent()?;
    }
    let abs = std::fs::canonicalize(candidate).ok()?;
    let abs_str = abs.to_string_lossy();
    // Strip verbatim prefix \\?\ for GetVolumeInformationW when simple drive letter.
    if let Some(rest) = abs_str.strip_prefix(r"\\?\") {
        if let Some(prefix) = Path::new(rest).components().next() {
            if matches!(prefix, Component::Prefix(_)) {
                let mut root = prefix.as_os_str().to_string_lossy().to_string();
                if !root.ends_with('\\') {
                    root.push('\\');
                }
                return Some(root);
            }
        }
    }
    let mut root = String::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => root.push_str(&p.as_os_str().to_string_lossy()),
            Component::RootDir => {
                root.push('\\');
                break;
            }
            _ => break,
        }
    }
    if root.is_empty() {
        None
    } else {
        if !root.ends_with('\\') {
            root.push('\\');
        }
        Some(root)
    }
}

#[cfg(windows)]
fn get_filesystem_name(root: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;

    let root_wide = crate::error::to_wide_null(root);
    let mut fs_name_buf = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationW(
            root_wide.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            fs_name_buf.as_mut_ptr(),
            fs_name_buf.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = fs_name_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(fs_name_buf.len());
    Some(String::from_utf16_lossy(&fs_name_buf[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn sparse_file_flag_and_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sparse.bin");
        let supported = can_create_sparse_file(&path);
        let (file, enabled) =
            create_sparse_file_if_supported(&path, Some(16 * 1024 * 1024)).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 16 * 1024 * 1024);
        if supported {
            assert!(enabled, "expected sparse flag to succeed on NTFS/ReFS");
            assert!(is_sparse(&file).unwrap());
        }
        // Extend again cleanly
        set_file_length(&file, 32 * 1024 * 1024).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 32 * 1024 * 1024);
    }

    #[cfg(windows)]
    #[test]
    fn sparse_file_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing.bin");
        std::fs::write(&path, b"hello").unwrap();
        assert!(create_sparse_file(&path, None).is_err());
    }
}
