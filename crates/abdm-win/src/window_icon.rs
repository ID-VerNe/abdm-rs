//! Propagates the application icon across top-level windows of this process.
//!
//! eframe/winit assigns the app icon to the root window only; secondary
//! viewports (standalone dialog windows such as Add Download or the progress
//! window) are created with a blank title-bar icon. [`apply_icon_to_process_windows`]
//! copies the root window's icon onto every other visible top-level window of
//! the current process, skipping windows that already carry an icon.

/// Copies the icon assigned to `source_hwnd` onto every other visible
/// top-level window owned by the current process.
///
/// Returns how many windows were updated during this call (0 when no source
/// icon is available, or on non-Windows targets). Already-configured windows
/// — including the source itself — are skipped, so it is cheap to call once
/// per frame to catch windows that appear later.
pub fn apply_icon_to_process_windows(source_hwnd: isize) -> usize {
    #[cfg(windows)]
    {
        imp::apply_icon_to_process_windows(source_hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = source_hwnd;
        0
    }
}

#[cfg(windows)]
pub(crate) fn icon_from_window(
    window_hwnd: isize,
) -> Option<windows_sys::Win32::UI::WindowsAndMessaging::HICON> {
    imp::icon_from_window(window_hwnd)
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassLongPtrW, GetWindowThreadProcessId, IsWindowVisible, SendMessageW,
        GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2, WM_GETICON, WM_SETICON,
    };

    #[derive(Clone, Copy)]
    struct IconSet {
        small: HICON,
        big: HICON,
    }

    /// Retrieves the icon currently assigned to `window_hwnd` (the title-bar /
    /// taskbar icon), preferring the small variant.
    pub(super) fn icon_from_window(window_hwnd: isize) -> Option<HICON> {
        if window_hwnd == 0 {
            return None;
        }
        let hwnd = window_hwnd as HWND;
        unsafe {
            for kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
                let icon = SendMessageW(hwnd, WM_GETICON, kind as usize, 0) as HICON;
                if !icon.is_null() {
                    return Some(icon);
                }
            }
            for index in [GCLP_HICONSM, GCLP_HICON] {
                let icon = GetClassLongPtrW(hwnd, index) as HICON;
                if !icon.is_null() {
                    return Some(icon);
                }
            }
        }
        None
    }

    /// Resolves both small and big icon handles from `hwnd`, falling back to
    /// the window class icons when no explicit `WM_SETICON` value is set.
    fn icon_set_from_window(hwnd: HWND) -> Option<IconSet> {
        unsafe {
            let query = |kinds: [u32; 3]| {
                kinds
                    .iter()
                    .map(|&kind| SendMessageW(hwnd, WM_GETICON, kind as usize, 0) as HICON)
                    .find(|icon| !icon.is_null())
            };
            let class_icon = |index: i32| {
                let icon = GetClassLongPtrW(hwnd, index) as HICON;
                (!icon.is_null()).then_some(icon)
            };
            let small = query([ICON_SMALL2, ICON_SMALL, ICON_BIG])
                .or_else(|| class_icon(GCLP_HICONSM))
                .or_else(|| class_icon(GCLP_HICON))?;
            let big = query([ICON_BIG, ICON_SMALL, ICON_SMALL2])
                .or_else(|| class_icon(GCLP_HICON))
                .or_else(|| class_icon(GCLP_HICONSM))
                .unwrap_or(small);
            Some(IconSet { small, big })
        }
    }

    struct ApplyContext {
        source: HWND,
        icons: IconSet,
        updated: usize,
    }

    unsafe extern "system" fn apply_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut ApplyContext);
        if hwnd == ctx.source || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() {
            return 1;
        }
        let small = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
        let big = SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0) as HICON;
        if !small.is_null() && !big.is_null() {
            return 1;
        }
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as usize,
            ctx.icons.small as isize,
        );
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, ctx.icons.big as isize);
        ctx.updated += 1;
        1
    }

    pub(super) fn apply_icon_to_process_windows(source_hwnd: isize) -> usize {
        if source_hwnd == 0 {
            return 0;
        }
        let source = source_hwnd as HWND;
        let Some(icons) = icon_set_from_window(source) else {
            return 0;
        };
        let mut ctx = ApplyContext {
            source,
            icons,
            updated: 0,
        };
        unsafe {
            EnumWindows(Some(apply_proc), &mut ctx as *mut ApplyContext as LPARAM);
        }
        ctx.updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_icon_returns_zero_for_null_source() {
        assert_eq!(apply_icon_to_process_windows(0), 0);
    }

    #[cfg(windows)]
    #[test]
    fn icon_from_window_returns_none_for_null_hwnd() {
        assert!(icon_from_window(0).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn icon_from_window_reads_icon_assigned_to_window() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, LoadIconW, SendMessageW, ICON_SMALL, IDI_APPLICATION,
            WM_SETICON, WS_OVERLAPPED,
        };

        let class = crate::error::to_wide_null("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "probe window creation failed");
        unsafe {
            let icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
            assert!(!icon.is_null());
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icon as isize);
            assert_eq!(icon_from_window(hwnd as isize), Some(icon));
            DestroyWindow(hwnd);
        }
    }

    #[cfg(windows)]
    #[test]
    fn apply_icon_copies_icon_to_visible_sibling_window() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, LoadIconW, SendMessageW, ICON_BIG, ICON_SMALL,
            IDI_APPLICATION, WM_GETICON, WM_SETICON, WS_OVERLAPPED, WS_VISIBLE,
        };

        let class = crate::error::to_wide_null("STATIC");
        let make_window = |visible: bool| unsafe {
            let style = WS_OVERLAPPED | if visible { WS_VISIBLE } else { 0 };
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                style,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };

        let source = make_window(false);
        let target = make_window(true);
        assert!(!source.is_null() && !target.is_null());
        unsafe {
            let icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
            assert!(!icon.is_null());
            SendMessageW(source, WM_SETICON, ICON_SMALL as usize, icon as isize);
            SendMessageW(source, WM_SETICON, ICON_BIG as usize, icon as isize);

            // The target starts without an icon and receives the source icon.
            assert_eq!(
                SendMessageW(target, WM_GETICON, ICON_SMALL as usize, 0) as isize,
                0
            );
            assert!(apply_icon_to_process_windows(source as isize) >= 1);
            assert_eq!(
                SendMessageW(target, WM_GETICON, ICON_SMALL as usize, 0) as isize,
                icon as isize
            );
            assert_eq!(
                SendMessageW(target, WM_GETICON, ICON_BIG as usize, 0) as isize,
                icon as isize
            );
            // Second pass is a no-op because the target already has both icons.
            assert_eq!(apply_icon_to_process_windows(source as isize), 0);

            DestroyWindow(target);
            DestroyWindow(source);
        }
    }
}
