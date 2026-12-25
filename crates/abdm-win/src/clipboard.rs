//! Clipboard text reader used to pre-fill the Add Download dialog.

use crate::error::WinResult;

/// Read Unicode text from the Windows clipboard.
///
/// Returns `Ok(None)` when the clipboard holds no text or is temporarily
/// locked by another process.
#[cfg(windows)]
pub fn read_text() -> WinResult<Option<String>> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    unsafe {
        if IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT)) == 0 {
            return Ok(None);
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            // Another process holds the clipboard open; treat as no text.
            return Ok(None);
        }
        let _guard = ClipboardGuard;

        let handle = GetClipboardData(u32::from(CF_UNICODETEXT));
        if handle.is_null() {
            return Ok(None);
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Ok(None);
        }
        let byte_len = GlobalSize(handle);
        let wide = std::slice::from_raw_parts(ptr as *const u16, byte_len / 2);
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        let text = String::from_utf16_lossy(&wide[..end]);
        GlobalUnlock(handle);
        Ok(Some(text))
    }
}

/// Non-Windows builds have no clipboard integration.
#[cfg(not(windows))]
pub fn read_text() -> WinResult<Option<String>> {
    Err(crate::error::WinError::UnsupportedPlatform)
}

#[cfg(test)]
mod tests {
    #[test]
    fn read_text_never_panics() {
        let res = super::read_text();
        #[cfg(windows)]
        assert!(res.is_ok());
        #[cfg(not(windows))]
        assert!(matches!(
            res,
            Err(crate::error::WinError::UnsupportedPlatform)
        ));
    }
}
