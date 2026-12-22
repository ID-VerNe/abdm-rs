//! Windows notification-area (system tray) icon backed by `Shell_NotifyIconW`.
//!
//! The icon is owned by a hidden top-level window created on the calling
//! (GUI) thread, so tray callbacks are dispatched by the host event loop's
//! message pump without an extra thread. User interaction is forwarded to a
//! callback supplied at creation time:
//!
//! - left click / double click → [`TrayCommand::ShowMainWindow`]
//! - right click → context menu with "show window" and "exit"
//!
//! Dropping [`TrayIcon`] removes the icon from the notification area and
//! destroys the host window.

#[cfg(not(windows))]
use crate::error::WinResult;

/// Commands produced by user interaction with the tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    /// Bring the main window back from the tray.
    ShowMainWindow,
    /// Fully exit the application.
    Exit,
}

/// Localized text used by the tray tooltip and context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub tooltip: String,
    pub show_window: String,
    pub exit: String,
}

impl Default for TrayLabels {
    fn default() -> Self {
        Self {
            tooltip: "ABDM-rs".to_string(),
            show_window: "Show main window".to_string(),
            exit: "Exit".to_string(),
        }
    }
}

const MENU_ID_SHOW: u32 = 1;
const MENU_ID_EXIT: u32 = 2;

/// Maps a context-menu command id to its [`TrayCommand`].
fn command_for_menu_id(id: u32) -> Option<TrayCommand> {
    match id {
        MENU_ID_SHOW => Some(TrayCommand::ShowMainWindow),
        MENU_ID_EXIT => Some(TrayCommand::Exit),
        _ => None,
    }
}

/// Copies `text` into a fixed-size Win32 wide buffer, truncating on a char
/// boundary and always NUL-terminating.
fn write_wide_fixed(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let mut written = 0usize;
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        let encoded = ch.encode_utf16(&mut buf);
        if written + encoded.len() >= dst.len() {
            break;
        }
        dst[written..written + encoded.len()].copy_from_slice(encoded);
        written += encoded.len();
    }
    dst[written] = 0;
}

/// System tray icon handle. Must be created and dropped on the same thread.
pub struct TrayIcon {
    #[cfg(windows)]
    hwnd: windows_sys::Win32::Foundation::HWND,
    #[cfg(not(windows))]
    _private: (),
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;

    use windows_sys::Win32::Foundation::{
        GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM, ERROR_CLASS_ALREADY_EXISTS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD,
        NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        GetClassLongPtrW, GetCursorPos, GetWindowLongPtrW, LoadIconW, PostMessageW, RegisterClassW,
        RegisterWindowMessageW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
        TrackPopupMenu, GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2,
        IDI_APPLICATION, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WM_GETICON, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER,
        WNDCLASSW, WS_OVERLAPPED,
    };

    use super::{
        command_for_menu_id, write_wide_fixed, TrayCommand, TrayIcon, TrayLabels, MENU_ID_EXIT,
        MENU_ID_SHOW,
    };
    use crate::error::{to_wide_null, WinError, WinResult};

    const TRAY_ICON_ID: u32 = 1;
    const WM_TRAY_CALLBACK: u32 = WM_USER + 1;
    const WINDOW_CLASS_NAME: &str = "AbdmRsTrayIconHost";
    const WINDOW_TITLE: &str = "ABDM-rs Tray";

    struct TrayState {
        icon: HICON,
        labels: TrayLabels,
        on_command: Box<dyn Fn(TrayCommand)>,
        taskbar_created_msg: u32,
    }

    /// Retrieves the icon currently assigned to `window_hwnd` (the title-bar /
    /// taskbar icon), preferring the small variant suitable for the tray.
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

    fn base_icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid
    }

    fn notify_icon_data(hwnd: HWND, state: &TrayState) -> NOTIFYICONDATAW {
        let mut nid = base_icon_data(hwnd);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = state.icon;
        write_wide_fixed(&mut nid.szTip, &state.labels.tooltip);
        nid
    }

    unsafe fn show_context_menu(hwnd: HWND, state: &TrayState) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let show_label = to_wide_null(&state.labels.show_window);
        let exit_label = to_wide_null(&state.labels.exit);
        AppendMenuW(menu, MF_STRING, MENU_ID_SHOW as usize, show_label.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_ID_EXIT as usize, exit_label.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Required so the popup menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as u32;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        if let Some(command) = command_for_menu_id(selected) {
            (state.on_command)(command);
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let state_ptr = GetWindowLongPtrW(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA)
            as *const TrayState;
        if state_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &*state_ptr;

        if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
            // Explorer restarted; re-register the icon.
            let nid = notify_icon_data(hwnd, state);
            Shell_NotifyIconW(NIM_ADD, &nid);
            return 0;
        }

        if msg == WM_TRAY_CALLBACK {
            match lparam as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    (state.on_command)(TrayCommand::ShowMainWindow);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => show_context_menu(hwnd, state),
                _ => {}
            }
            return 0;
        }

        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    impl TrayIcon {
        /// Creates the tray icon on the current thread.
        pub fn new<F>(labels: TrayLabels, on_command: F) -> WinResult<Self>
        where
            F: Fn(TrayCommand) + 'static,
        {
            unsafe {
                let hinstance = GetModuleHandleW(std::ptr::null());
                if hinstance.is_null() {
                    return Err(WinError::from_last_error("GetModuleHandleW"));
                }

                let class_name = to_wide_null(WINDOW_CLASS_NAME);
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(tray_wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                if RegisterClassW(&wc) == 0 {
                    let code = GetLastError();
                    if code != ERROR_CLASS_ALREADY_EXISTS {
                        return Err(WinError::from_code("RegisterClassW", code));
                    }
                }

                let window_title = to_wide_null(WINDOW_TITLE);
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    window_title.as_ptr(),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinstance,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return Err(WinError::from_last_error("CreateWindowExW"));
                }

                let icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
                let taskbar_created_name = to_wide_null("TaskbarCreated");
                let taskbar_created_msg = RegisterWindowMessageW(taskbar_created_name.as_ptr());

                let state = Box::into_raw(Box::new(TrayState {
                    icon,
                    labels,
                    on_command: Box::new(on_command),
                    taskbar_created_msg,
                }));
                SetWindowLongPtrW(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA, state as isize);

                let nid = notify_icon_data(hwnd, &*state);
                if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                    let code = GetLastError();
                    SetWindowLongPtrW(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA, 0);
                    DestroyWindow(hwnd);
                    drop(Box::from_raw(state));
                    return Err(WinError::from_code("Shell_NotifyIconW", code));
                }

                Ok(Self { hwnd })
            }
        }

        /// Adopts the icon of `window_hwnd` as the tray icon.
        ///
        /// Returns `true` once a window icon was found and applied; returns
        /// `false` while the window has no icon yet (callers can retry on later
        /// frames, or keep the stock fallback icon).
        pub fn set_icon_from_window(&mut self, window_hwnd: isize) -> bool {
            let Some(icon) = icon_from_window(window_hwnd) else {
                return false;
            };
            unsafe {
                let state_ptr = GetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                ) as *mut TrayState;
                if state_ptr.is_null() {
                    return false;
                }
                if (*state_ptr).icon == icon {
                    return true;
                }
                (*state_ptr).icon = icon;
                let nid = notify_icon_data(self.hwnd, &*state_ptr);
                if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
                    tracing::warn!("Shell_NotifyIconW(NIM_MODIFY) failed to update tray icon");
                }
            }
            true
        }

        /// Replaces tooltip / menu labels, refreshing the live tooltip.
        pub fn set_labels(&mut self, labels: TrayLabels) {
            unsafe {
                let state_ptr = GetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                ) as *mut TrayState;
                if state_ptr.is_null() {
                    return;
                }
                (*state_ptr).labels = labels;
                let nid = notify_icon_data(self.hwnd, &*state_ptr);
                if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
                    tracing::warn!("Shell_NotifyIconW(NIM_MODIFY) failed to refresh tray tooltip");
                }
            }
        }

        /// Shows a balloon notification anchored to the tray icon.
        pub fn notify(&self, title: &str, body: &str) {
            unsafe {
                let state_ptr = GetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                ) as *const TrayState;
                if state_ptr.is_null() {
                    return;
                }
                let mut nid = base_icon_data(self.hwnd);
                nid.uFlags = NIF_INFO;
                nid.dwInfoFlags = NIIF_INFO;
                nid.Anonymous.uTimeout = 5_000;
                write_wide_fixed(&mut nid.szInfoTitle, title);
                write_wide_fixed(&mut nid.szInfo, body);
                if Shell_NotifyIconW(NIM_MODIFY, &nid) == 0 {
                    tracing::debug!("Shell_NotifyIconW(NIF_INFO) balloon notification failed");
                }
            }
        }
    }

    impl Drop for TrayIcon {
        fn drop(&mut self) {
            unsafe {
                let mut nid = base_icon_data(self.hwnd);
                nid.uFlags = 0;
                Shell_NotifyIconW(NIM_DELETE, &nid);

                let state_ptr = GetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                ) as *mut TrayState;
                SetWindowLongPtrW(self.hwnd, windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
                if !state_ptr.is_null() {
                    drop(Box::from_raw(state_ptr));
                }
            }
        }
    }
}

#[cfg(not(windows))]
impl TrayIcon {
    /// Non-Windows builds have no notification area integration.
    pub fn new<F>(_labels: TrayLabels, _on_command: F) -> WinResult<Self>
    where
        F: Fn(TrayCommand) + 'static,
    {
        Err(crate::error::WinError::UnsupportedPlatform)
    }

    pub fn set_icon_from_window(&mut self, _window_hwnd: isize) -> bool {
        false
    }

    pub fn set_labels(&mut self, _labels: TrayLabels) {}

    pub fn notify(&self, _title: &str, _body: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_map_to_expected_commands() {
        assert_eq!(
            command_for_menu_id(MENU_ID_SHOW),
            Some(TrayCommand::ShowMainWindow)
        );
        assert_eq!(command_for_menu_id(MENU_ID_EXIT), Some(TrayCommand::Exit));
        assert_eq!(command_for_menu_id(0), None);
        assert_eq!(command_for_menu_id(999), None);
    }

    #[cfg(windows)]
    #[test]
    fn icon_from_window_returns_none_for_null_hwnd() {
        assert!(super::imp::icon_from_window(0).is_none());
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
            assert_eq!(super::imp::icon_from_window(hwnd as isize), Some(icon));
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn write_wide_fixed_nul_terminates_and_truncates_on_char_boundary() {
        let mut buf = [0xFFFFu16; 5];
        write_wide_fixed(&mut buf, "ab😀cd");
        // "ab" + surrogate pair fills 4 units; the trailing NUL uses the last slot.
        assert_eq!(
            &buf,
            &[b'a' as u16, b'b' as u16, 0xD83D, 0xDE00, 0]
        );

        // Never splits a surrogate pair: only 2 slots remain after "a" (one is
        // reserved for NUL), so the emoji must be dropped as a whole.
        let mut narrow = [0xFFFFu16; 3];
        write_wide_fixed(&mut narrow, "a😀b");
        assert_eq!(&narrow, &[b'a' as u16, 0, 0xFFFF]);

        let mut small = [0xFFFFu16; 4];
        write_wide_fixed(&mut small, "hello");
        assert_eq!(&small, &[b'h' as u16, b'e' as u16, b'l' as u16, 0]);

        let mut empty = [0xFFFFu16; 1];
        write_wide_fixed(&mut empty, "x");
        assert_eq!(empty, [0]);

        let mut zero_len: [u16; 0] = [];
        write_wide_fixed(&mut zero_len, "ignored");
    }
}
