//! Windows user idle time detection via `GetLastInputInfo`.

use std::time::Duration;

use crate::error::{WinError, WinResult};

/// Return elapsed duration since the last system-wide keyboard or mouse input.
///
/// Uses unsigned 32-bit wrapping subtraction to handle the 49.7-day
/// `GetTickCount` rollover accurately, matching `WindowsIdleTimeProvider.kt`.
pub fn idle_duration() -> WinResult<Duration> {
    Ok(Duration::from_millis(idle_millis()?))
}

/// Return elapsed milliseconds since the last system-wide keyboard or mouse input.
pub fn idle_millis() -> WinResult<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let ok = unsafe { GetLastInputInfo(&mut info) };
        if ok == 0 {
            return Err(WinError::from_last_error("GetLastInputInfo"));
        }
        let now = unsafe { GetTickCount() };
        Ok(u64::from(now.wrapping_sub(info.dwTime)))
    }
    #[cfg(not(windows))]
    {
        Err(WinError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn idle_time_succeeds() {
        let d = idle_duration().unwrap();
        // Sanity check: should be less than 49.7 days (u32::MAX ms).
        assert!(d.as_millis() <= u128::from(u32::MAX));
    }
}
