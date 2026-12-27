//! "Close to tray" behaviour for the main window and tray command handling.
//!
//! Clicking the main window's close button keeps the process alive: the
//! window is minimized and its taskbar button is removed, while a notification
//! area icon lets the user restore the window or exit for real.

use std::sync::Arc;
use std::time::Duration;

use abdm_core::SpeedLimitMode;
use abdm_win::taskbar;
use abdm_win::tray::{TrayCommand, TrayIcon, TrayLabels, TrayMenuState};
use eframe::egui;
use parking_lot::Mutex;

use super::notifications::{PendingTrayNotification, TrayNotificationTarget};
use super::AbdmApp;
use crate::i18n::Strings;

/// Builds the localized tray tooltip / menu labels for the current locale.
pub(super) fn tray_labels(strings: &Strings) -> TrayLabels {
    TrayLabels {
        tooltip: strings.tray.tooltip.to_string(),
        show_window: strings.tray.show_window.to_string(),
        add_from_clipboard: strings.tray.add_from_clipboard.to_string(),
        pause_all: strings.tray.pause_all.to_string(),
        resume_all: strings.tray.resume_all.to_string(),
        speed_limit: strings.tray.speed_limit.to_string(),
        settings: strings.tray.settings.to_string(),
        exit: strings.tray.exit.to_string(),
    }
}

/// Creates the tray icon, forwarding interactions into `commands`.
pub(super) fn create_tray_icon(
    ctx: &egui::Context,
    strings: &Strings,
    commands: Arc<Mutex<Vec<TrayCommand>>>,
) -> Option<TrayIcon> {
    let repaint_ctx = ctx.clone();
    match TrayIcon::new(tray_labels(strings), move |command| {
        commands.lock().push(command);
        repaint_ctx.request_repaint();
    }) {
        Ok(icon) => Some(icon),
        Err(e) => {
            tracing::warn!("System tray icon unavailable: {e}");
            None
        }
    }
}

impl AbdmApp {
    /// Creates the tray icon once the main window handle is known, then keeps
    /// adopting the main window's icon (eframe assigns it after window creation).
    pub(super) fn ensure_tray_icon(&mut self, ctx: &egui::Context) {
        let Some(hwnd) = self.root_hwnd else {
            return;
        };
        if !self.tray_init_attempted {
            self.tray_init_attempted = true;
            self.tray_icon = create_tray_icon(ctx, self.strings, Arc::clone(&self.tray_commands));
            if let Some(tray) = &mut self.tray_icon {
                tray.set_menu_state(self.last_tray_menu_state);
            }
        }
        if let Some(tray) = &mut self.tray_icon {
            tray.set_icon_from_window(hwnd);
        }
    }

    /// Synchronizes dynamic tray menu enablement and speed-limit checkmark state.
    pub(super) fn sync_tray_menu_state(&mut self, can_pause_all: bool, can_resume_all: bool) {
        let next = TrayMenuState {
            can_pause_all,
            can_resume_all,
            speed_limit_enabled: self.settings.use_speed_limit != SpeedLimitMode::Disabled,
        };
        if next != self.last_tray_menu_state {
            self.last_tray_menu_state = next;
            if let Some(tray) = &mut self.tray_icon {
                tray.set_menu_state(next);
            }
        }
    }

    /// Dispatches a ready tray notification through the system tray icon.
    pub(super) fn send_tray_notification(&self, note: &PendingTrayNotification) {
        if let Some(tray) = &self.tray_icon {
            tray.notify_with_options(&note.title, &note.body, note.options);
        }
    }

    /// Flushes any coalesced tray notifications whose throttle window has elapsed.
    pub(super) fn flush_pending_notifications(&mut self) {
        let no_sound = super::notifications::should_suppress_balloon_sound(&self.settings);
        let due = self
            .notifications
            .flush_due(std::time::Instant::now(), self.strings, no_sound);
        for note in due {
            self.send_tray_notification(&note);
        }
    }

    /// Handles commands produced by clicks on the tray icon / its menu.
    pub(super) fn handle_tray_commands(&mut self, ctx: &egui::Context) {
        let commands: Vec<TrayCommand> = std::mem::take(&mut *self.tray_commands.lock());
        for command in commands {
            match command {
                TrayCommand::ShowMainWindow => self.restore_main_window(ctx),
                TrayCommand::AddFromClipboard => {
                    self.restore_main_window(ctx);
                    self.open_add_dialog_from_clipboard();
                }
                TrayCommand::PauseAll => self.spawn_pause_all(),
                TrayCommand::ResumeAll => self.spawn_resume_all(),
                TrayCommand::ToggleSpeedLimit => self.toggle_speed_limit(),
                TrayCommand::OpenSettings => {
                    self.restore_main_window(ctx);
                    self.open_settings_dialog();
                }
                TrayCommand::NotificationClicked => match self.notifications.last_target().cloned()
                {
                    Some(TrayNotificationTarget::RevealFile(path)) if path.exists() => {
                        if let Err(e) = abdm_win::shell::reveal_in_explorer(&path) {
                            tracing::warn!(
                                path = %path.display(),
                                "Failed to reveal completed download from tray notification: {e}"
                            );
                            self.restore_main_window(ctx);
                        }
                    }
                    _ => self.restore_main_window(ctx),
                },
                TrayCommand::Exit => self.begin_quit(ctx),
            }
        }
    }

    /// Intercepts root-window close requests and hides to the tray instead.
    ///
    /// Only a close initiated through [`Self::begin_quit`] (tray "Exit", or
    /// the updater restarting the app) is allowed to terminate the process.
    pub(super) fn handle_close_request(&mut self, ctx: &egui::Context) {
        if self.allow_close || self.tray_icon.is_none() {
            return;
        }
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.hide_to_tray(ctx);
    }

    /// Minimizes the main window and schedules removal of its taskbar button.
    pub(super) fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.pending_hide_to_tray = true;
        self.tray_balloon_pending = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        ctx.request_repaint();
    }

    /// Completes a pending "hide to tray" once the window is actually iconic.
    pub(super) fn sync_tray_state(&mut self, ctx: &egui::Context) {
        if !self.pending_hide_to_tray {
            return;
        }
        if self.tray_icon.is_none() {
            self.pending_hide_to_tray = false;
            self.tray_balloon_pending = false;
            return;
        }
        let Some(hwnd) = self.root_hwnd else {
            self.pending_hide_to_tray = false;
            return;
        };
        if !taskbar::is_minimized(hwnd) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }

        if !self.tray_hidden {
            if let Err(e) = taskbar::remove_taskbar_button(hwnd) {
                tracing::warn!("Failed to hide main window from taskbar: {e}");
            }
            self.tray_hidden = true;
            if self.tray_balloon_pending && !self.tray_hint_shown {
                self.tray_hint_shown = true;
                if let Some(tray) = &self.tray_icon {
                    let t = self.strings.tray;
                    tray.notify(t.balloon_title, t.balloon_body);
                }
            }
        }
        self.tray_balloon_pending = false;
        self.pending_hide_to_tray = false;
    }

    /// Restores and focuses the main window, including its taskbar button.
    pub(super) fn restore_main_window(&mut self, ctx: &egui::Context) {
        self.pending_hide_to_tray = false;
        self.tray_balloon_pending = false;
        if self.tray_hidden {
            self.tray_hidden = false;
            if let Some(hwnd) = self.root_hwnd {
                if let Err(e) = taskbar::restore_taskbar_button(hwnd) {
                    tracing::warn!("Failed to restore main window taskbar button: {e}");
                }
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        if let Some(hwnd) = self.root_hwnd {
            if let Err(e) = taskbar::focus_window(hwnd) {
                tracing::debug!("Failed to bring main window to foreground: {e}");
            }
        }
        ctx.request_repaint();
    }

    /// Requests a real application exit (bypasses close-to-tray interception).
    pub(super) fn begin_quit(&mut self, ctx: &egui::Context) {
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }

    /// Refreshes tray tooltip and context-menu labels after a locale change.
    pub(super) fn refresh_tray_labels(&mut self) {
        if let Some(tray) = &mut self.tray_icon {
            tray.set_labels(tray_labels(self.strings));
        }
    }
}

/// Extracts the main window's Win32 `HWND` from the eframe frame.
pub(super) fn root_window_hwnd(frame: &eframe::Frame) -> Option<isize> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = frame.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = frame;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get, Locale};

    #[test]
    fn tray_labels_follow_selected_locale() {
        for locale in [Locale::En, Locale::ZhCn] {
            let strings = get(locale);
            let labels = tray_labels(strings);
            assert_eq!(labels.tooltip, strings.tray.tooltip);
            assert_eq!(labels.show_window, strings.tray.show_window);
            assert_eq!(labels.add_from_clipboard, strings.tray.add_from_clipboard);
            assert_eq!(labels.pause_all, strings.tray.pause_all);
            assert_eq!(labels.resume_all, strings.tray.resume_all);
            assert_eq!(labels.speed_limit, strings.tray.speed_limit);
            assert_eq!(labels.settings, strings.tray.settings);
            assert_eq!(labels.exit, strings.tray.exit);
            assert!(!labels.tooltip.trim().is_empty());
        }
    }
}
