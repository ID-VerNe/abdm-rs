//! Main-window taskbar visibility helpers used by the "close to tray" flow.
//!
//! When the user closes the main window we keep it *minimized* rather than
//! hidden: iconic windows still receive `WM_PAINT`, which keeps the egui event
//! loop running so browser wake-ups can still open the Add Download window.
//! The taskbar button is removed separately through the shell `ITaskbarList`
//! COM interface, making the minimized window effectively live only in the
//! notification area.

use crate::error::WinResult;

/// Returns `true` when the window identified by `hwnd` is minimized (iconic).
pub fn is_minimized(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd as _) != 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// Removes the window's button from the taskbar while keeping the window alive.
pub fn remove_taskbar_button(hwnd: isize) -> WinResult<()> {
    #[cfg(windows)]
    {
        set_skip_taskbar(hwnd, true)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(crate::error::WinError::UnsupportedPlatform)
    }
}

/// Restores the taskbar button previously removed by [`remove_taskbar_button`].
pub fn restore_taskbar_button(hwnd: isize) -> WinResult<()> {
    #[cfg(windows)]
    {
        set_skip_taskbar(hwnd, false)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(crate::error::WinError::UnsupportedPlatform)
    }
}

/// Restores (if minimized) and brings the window to the foreground. Used when
/// a second launch asks the already-running instance to wake up.
pub fn focus_window(hwnd: isize) -> WinResult<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        if hwnd == 0 {
            return Err(crate::error::WinError::InvalidArgument(
                "window handle must not be null".into(),
            ));
        }
        let h = hwnd as _;
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            } else {
                ShowWindow(h, SW_SHOW);
            }
            if SetForegroundWindow(h) == 0 {
                return Err(crate::error::WinError::from_last_error("SetForegroundWindow"));
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(crate::error::WinError::UnsupportedPlatform)
    }
}

/// Best-effort: lets the process that handled the user's second launch hand
/// foreground permission to the running primary instance before waking it.
pub fn allow_foreground() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, ASFW_ANY,
        };
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    use windows_sys::core::{GUID, HRESULT};
    use windows_sys::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_TOOLWINDOW,
    };

    use crate::error::{WinError, WinResult};

    const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
    const IID_ITASKBAR_LIST: GUID = GUID::from_u128(0x56fdf342_fd6d_11d0_958a_006097c9a090);

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct TaskbarListVtbl {
        base: IUnknownVtbl,
        hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        add_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        delete_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        activate_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        set_active_alt: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    }

    /// Owning wrapper around a minimal `ITaskbarList` COM object.
    struct TaskbarList {
        ptr: *mut c_void,
    }

    impl TaskbarList {
        fn create() -> Result<Self, HRESULT> {
            let mut ptr: *mut c_void = std::ptr::null_mut();
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_TASKBAR_LIST,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_ITASKBAR_LIST,
                    &mut ptr,
                )
            };
            if hr != S_OK || ptr.is_null() {
                return Err(if hr == S_OK { 0x80004005u32 as i32 } else { hr });
            }
            let list = Self { ptr };
            let hr = unsafe { (list.vtbl().hr_init)(list.ptr) };
            if hr != S_OK {
                return Err(hr);
            }
            Ok(list)
        }

        fn vtbl(&self) -> &TaskbarListVtbl {
            unsafe { &*(*(self.ptr as *mut *const TaskbarListVtbl)) }
        }

        fn add_tab(&self, hwnd: HWND) -> HRESULT {
            unsafe { (self.vtbl().add_tab)(self.ptr, hwnd) }
        }

        fn delete_tab(&self, hwnd: HWND) -> HRESULT {
            unsafe { (self.vtbl().delete_tab)(self.ptr, hwnd) }
        }
    }

    impl Drop for TaskbarList {
        fn drop(&mut self) {
            unsafe {
                let release = self.vtbl().base.release;
                release(self.ptr);
            }
        }
    }

    /// Balances a successful `CoInitializeEx` call for the lifetime of the guard.
    struct ComGuard {
        should_uninitialize: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, HRESULT> {
            let hr = unsafe {
                CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32)
            };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninitialize: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                // Another library already initialized this thread with a
                // different apartment model; COM is still usable.
                Ok(Self {
                    should_uninitialize: false,
                })
            } else {
                Err(hr)
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninitialize {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Toggles `WS_EX_TOOLWINDOW` so the minimized window also disappears from
    /// Alt+Tab while it lives in the notification area.
    fn set_tool_window_style(hwnd: HWND, enable: bool) {
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let updated = if enable {
                style | WS_EX_TOOLWINDOW as isize
            } else {
                style & !(WS_EX_TOOLWINDOW as isize)
            };
            if updated == style {
                return;
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    pub(super) fn set_skip_taskbar(hwnd: isize, skip: bool) -> WinResult<()> {
        let _com = ComGuard::init().map_err(|hr| WinError::from_hresult("CoInitializeEx", hr))?;
        let list = TaskbarList::create()
            .map_err(|hr| WinError::from_hresult("CoCreateInstance(ITaskbarList)", hr))?;
        let hwnd = hwnd as HWND;
        set_tool_window_style(hwnd, skip);
        let (api, hr) = if skip {
            ("ITaskbarList::DeleteTab", list.delete_tab(hwnd))
        } else {
            ("ITaskbarList::AddTab", list.add_tab(hwnd))
        };
        if hr != S_OK {
            return Err(WinError::from_hresult(api, hr));
        }
        Ok(())
    }
}

#[cfg(windows)]
use imp::set_skip_taskbar;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_window_is_not_minimized() {
        assert!(!is_minimized(0));
    }

    #[cfg(not(windows))]
    #[test]
    fn taskbar_helpers_report_unsupported_platform() {
        assert!(matches!(
            remove_taskbar_button(1),
            Err(crate::error::WinError::UnsupportedPlatform)
        ));
        assert!(matches!(
            restore_taskbar_button(1),
            Err(crate::error::WinError::UnsupportedPlatform)
        ));
    }
}
