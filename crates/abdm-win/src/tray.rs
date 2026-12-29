//! Windows notification-area (system tray) icon backed by `Shell_NotifyIconW`.
//!
//! The icon is owned by a hidden top-level window created on the calling
//! (GUI) thread, so tray callbacks are dispatched by the host event loop's
//! message pump without an extra thread. User interaction is forwarded to a
//! callback supplied at creation time:
//!
//! - left click / double click → [`TrayCommand::ShowMainWindow`]
//! - right click → context menu ("show window", "add from clipboard", "pause all", "resume all", "speed limit", "settings", "exit")
//! - balloon notification click → [`TrayCommand::NotificationClicked`]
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
    /// Open the add-download dialog prefilled from the clipboard.
    AddFromClipboard,
    /// Pause all active and waiting downloads.
    PauseAll,
    /// Resume all paused/idle downloads.
    ResumeAll,
    /// Toggle the global speed limiter.
    ToggleSpeedLimit,
    /// Restore the window and open Settings.
    OpenSettings,
    /// User clicked the most recent tray balloon notification.
    NotificationClicked,
    /// Fully exit the application.
    Exit,
}

/// Localized text used by the tray tooltip and context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub tooltip: String,
    pub show_window: String,
    pub add_from_clipboard: String,
    pub pause_all: String,
    pub resume_all: String,
    pub speed_limit: String,
    pub settings: String,
    pub exit: String,
}

impl Default for TrayLabels {
    fn default() -> Self {
        Self {
            tooltip: "ABDM-rs".to_string(),
            show_window: "Show main window".to_string(),
            add_from_clipboard: "Add from Clipboard".to_string(),
            pause_all: "Pause All".to_string(),
            resume_all: "Resume All".to_string(),
            speed_limit: "Speed Limit".to_string(),
            settings: "Settings".to_string(),
            exit: "Exit".to_string(),
        }
    }
}

/// Dynamic enabled/checked flags applied when constructing the static tray popup menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayMenuState {
    pub can_pause_all: bool,
    pub can_resume_all: bool,
    pub speed_limit_enabled: bool,
}

/// Severity icon shown on a Windows tray balloon notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayNotificationSeverity {
    #[default]
    Info,
    Error,
}

/// Options controlling a Windows tray balloon notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayNotificationOptions {
    pub severity: TrayNotificationSeverity,
    pub no_sound: bool,
}

#[cfg(any(windows, test))]
const MENU_ID_SHOW: u32 = 1;
#[cfg(any(windows, test))]
const MENU_ID_ADD_FROM_CLIPBOARD: u32 = 2;
#[cfg(any(windows, test))]
const MENU_ID_PAUSE_ALL: u32 = 3;
#[cfg(any(windows, test))]
const MENU_ID_RESUME_ALL: u32 = 4;
#[cfg(any(windows, test))]
const MENU_ID_TOGGLE_SPEED_LIMIT: u32 = 5;
#[cfg(any(windows, test))]
const MENU_ID_OPEN_SETTINGS: u32 = 6;
#[cfg(any(windows, test))]
const MENU_ID_EXIT: u32 = 7;

/// Maps a context-menu command id to its [`TrayCommand`].
#[cfg(any(windows, test))]
fn command_for_menu_id(id: u32) -> Option<TrayCommand> {
    match id {
        MENU_ID_SHOW => Some(TrayCommand::ShowMainWindow),
        MENU_ID_ADD_FROM_CLIPBOARD => Some(TrayCommand::AddFromClipboard),
        MENU_ID_PAUSE_ALL => Some(TrayCommand::PauseAll),
        MENU_ID_RESUME_ALL => Some(TrayCommand::ResumeAll),
        MENU_ID_TOGGLE_SPEED_LIMIT => Some(TrayCommand::ToggleSpeedLimit),
        MENU_ID_OPEN_SETTINGS => Some(TrayCommand::OpenSettings),
        MENU_ID_EXIT => Some(TrayCommand::Exit),
        _ => None,
    }
}

/// Computes `NOTIFYICONDATAW::dwInfoFlags` for `options` (Win32 `NIIF_*` constants).
#[cfg(any(windows, test))]
const fn notification_info_flags(options: TrayNotificationOptions) -> u32 {
    const NIIF_INFO_VAL: u32 = 0x0000_0001;
    const NIIF_ERROR_VAL: u32 = 0x0000_0003;
    const NIIF_NOSOUND_VAL: u32 = 0x0000_0010;

    let base = match options.severity {
        TrayNotificationSeverity::Info => NIIF_INFO_VAL,
        TrayNotificationSeverity::Error => NIIF_ERROR_VAL,
    };
    if options.no_sound {
        base | NIIF_NOSOUND_VAL
    } else {
        base
    }
}

/// Computes `AppendMenuW` item flags (`MF_STRING`, `MF_GRAYED`, `MF_CHECKED`).
#[cfg(any(windows, test))]
const fn menu_item_flags(enabled: bool, checked: bool) -> u32 {
    const MF_STRING_VAL: u32 = 0x0000_0000;
    const MF_GRAYED_VAL: u32 = 0x0000_0001;
    const MF_CHECKED_VAL: u32 = 0x0000_0008;

    let mut flags = MF_STRING_VAL;
    if !enabled {
        flags |= MF_GRAYED_VAL;
    }
    if checked {
        flags |= MF_CHECKED_VAL;
    }
    flags
}

/// Copies `text` into a fixed-size Win32 wide buffer, truncating on a char
/// boundary and always NUL-terminating.
#[cfg(any(windows, test))]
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
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        GetCursorPos, GetWindowLongPtrW, LoadIconW, PostMessageW, RegisterClassW,
        RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu, HICON,
        IDI_APPLICATION, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW,
        WS_OVERLAPPED,
    };

    use super::{
        command_for_menu_id, menu_item_flags, notification_info_flags, write_wide_fixed,
        TrayCommand, TrayIcon, TrayLabels, TrayMenuState, TrayNotificationOptions,
        TrayNotificationSeverity, MENU_ID_ADD_FROM_CLIPBOARD, MENU_ID_EXIT, MENU_ID_OPEN_SETTINGS,
        MENU_ID_PAUSE_ALL, MENU_ID_RESUME_ALL, MENU_ID_SHOW, MENU_ID_TOGGLE_SPEED_LIMIT,
    };
    use crate::error::{to_wide_null, WinError, WinResult};

    const TRAY_ICON_ID: u32 = 1;
    const WM_TRAY_CALLBACK: u32 = WM_USER + 1;
    const WINDOW_CLASS_NAME: &str = "AbdmRsTrayIconHost";
    const WINDOW_TITLE: &str = "ABDM-rs Tray";

    struct TrayState {
        icon: HICON,
        labels: TrayLabels,
        menu_state: TrayMenuState,
        on_command: Box<dyn Fn(TrayCommand)>,
        taskbar_created_msg: u32,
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
        let add_clip_label = to_wide_null(&state.labels.add_from_clipboard);
        let pause_all_label = to_wide_null(&state.labels.pause_all);
        let resume_all_label = to_wide_null(&state.labels.resume_all);
        let speed_limit_label = to_wide_null(&state.labels.speed_limit);
        let settings_label = to_wide_null(&state.labels.settings);
        let exit_label = to_wide_null(&state.labels.exit);

        AppendMenuW(menu, MF_STRING, MENU_ID_SHOW as usize, show_label.as_ptr());
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_ID_ADD_FROM_CLIPBOARD as usize,
            add_clip_label.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            menu_item_flags(state.menu_state.can_pause_all, false),
            MENU_ID_PAUSE_ALL as usize,
            pause_all_label.as_ptr(),
        );
        AppendMenuW(
            menu,
            menu_item_flags(state.menu_state.can_resume_all, false),
            MENU_ID_RESUME_ALL as usize,
            resume_all_label.as_ptr(),
        );
        AppendMenuW(
            menu,
            menu_item_flags(true, state.menu_state.speed_limit_enabled),
            MENU_ID_TOGGLE_SPEED_LIMIT as usize,
            speed_limit_label.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_ID_OPEN_SETTINGS as usize,
            settings_label.as_ptr(),
        );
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
        let state_ptr = GetWindowLongPtrW(
            hwnd,
            windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
        ) as *const TrayState;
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
                NIN_BALLOONUSERCLICK => {
                    (state.on_command)(TrayCommand::NotificationClicked);
                }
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
                    menu_state: TrayMenuState::default(),
                    on_command: Box::new(on_command),
                    taskbar_created_msg,
                }));
                SetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                    state as isize,
                );

                let nid = notify_icon_data(hwnd, &*state);
                if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                    let code = GetLastError();
                    SetWindowLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                        0,
                    );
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
            let Some(icon) = crate::window_icon::icon_from_window(window_hwnd) else {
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

        /// Updates enabled/checked flags used on the next tray context-menu open.
        pub fn set_menu_state(&mut self, menu_state: TrayMenuState) {
            unsafe {
                let state_ptr = GetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                ) as *mut TrayState;
                if state_ptr.is_null() {
                    return;
                }
                (*state_ptr).menu_state = menu_state;
            }
        }

        /// Shows an informational balloon notification anchored to the tray icon.
        pub fn notify(&self, title: &str, body: &str) {
            self.notify_with_options(
                title,
                body,
                TrayNotificationOptions {
                    severity: TrayNotificationSeverity::Info,
                    no_sound: false,
                },
            );
        }

        /// Shows a balloon notification with explicit severity and sound suppression.
        pub fn notify_with_options(
            &self,
            title: &str,
            body: &str,
            options: TrayNotificationOptions,
        ) {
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
                nid.dwInfoFlags = notification_info_flags(options);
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
                SetWindowLongPtrW(
                    self.hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                    0,
                );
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

    pub fn set_menu_state(&mut self, _menu_state: TrayMenuState) {}

    pub fn notify(&self, _title: &str, _body: &str) {}

    pub fn notify_with_options(
        &self,
        _title: &str,
        _body: &str,
        _options: TrayNotificationOptions,
    ) {
    }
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
        assert_eq!(
            command_for_menu_id(MENU_ID_ADD_FROM_CLIPBOARD),
            Some(TrayCommand::AddFromClipboard)
        );
        assert_eq!(
            command_for_menu_id(MENU_ID_PAUSE_ALL),
            Some(TrayCommand::PauseAll)
        );
        assert_eq!(
            command_for_menu_id(MENU_ID_RESUME_ALL),
            Some(TrayCommand::ResumeAll)
        );
        assert_eq!(
            command_for_menu_id(MENU_ID_TOGGLE_SPEED_LIMIT),
            Some(TrayCommand::ToggleSpeedLimit)
        );
        assert_eq!(
            command_for_menu_id(MENU_ID_OPEN_SETTINGS),
            Some(TrayCommand::OpenSettings)
        );
        assert_eq!(command_for_menu_id(MENU_ID_EXIT), Some(TrayCommand::Exit));
        assert_eq!(command_for_menu_id(0), None);
        assert_eq!(command_for_menu_id(999), None);
    }

    #[test]
    fn menu_item_flags_combine_grayed_and_checked() {
        assert_eq!(menu_item_flags(true, false), 0x0000);
        assert_eq!(menu_item_flags(false, false), 0x0001);
        assert_eq!(menu_item_flags(true, true), 0x0008);
        assert_eq!(menu_item_flags(false, true), 0x0009);
    }

    #[test]
    fn notification_info_flags_combine_severity_and_nosound() {
        assert_eq!(
            notification_info_flags(TrayNotificationOptions {
                severity: TrayNotificationSeverity::Info,
                no_sound: false,
            }),
            0x01
        );
        assert_eq!(
            notification_info_flags(TrayNotificationOptions {
                severity: TrayNotificationSeverity::Info,
                no_sound: true,
            }),
            0x11
        );
        assert_eq!(
            notification_info_flags(TrayNotificationOptions {
                severity: TrayNotificationSeverity::Error,
                no_sound: false,
            }),
            0x03
        );
        assert_eq!(
            notification_info_flags(TrayNotificationOptions {
                severity: TrayNotificationSeverity::Error,
                no_sound: true,
            }),
            0x13
        );
    }

    #[test]
    fn write_wide_fixed_nul_terminates_and_truncates_on_char_boundary() {
        let mut buf = [0xFFFFu16; 5];
        write_wide_fixed(&mut buf, "ab😀cd");
        // "ab" + surrogate pair fills 4 units; the trailing NUL uses the last slot.
        assert_eq!(&buf, &[b'a' as u16, b'b' as u16, 0xD83D, 0xDE00, 0]);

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
