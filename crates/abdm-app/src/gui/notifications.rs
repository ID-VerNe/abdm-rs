use std::path::PathBuf;
use std::time::{Duration, Instant};

use abdm_core::AppSettings;
use abdm_win::{SoundEvent, TrayNotificationOptions, TrayNotificationSeverity};

use crate::i18n::Strings;

const BURST_WINDOW: Duration = Duration::from_secs(2);

/// Action to take when the user clicks the most recent tray balloon notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayNotificationTarget {
    RevealFile(PathBuf),
    RestoreWindow,
}

/// Ready-to-display tray notification produced by [`NotificationDispatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTrayNotification {
    pub title: String,
    pub body: String,
    pub options: TrayNotificationOptions,
    pub target: TrayNotificationTarget,
}

/// Coalesces rapid bursts of download completion and error notifications so the
/// tray icon does not spam the desktop while keeping click targets accurate.
#[derive(Debug, Default)]
pub struct NotificationDispatcher {
    last_sent: Option<Instant>,
    last_target: Option<TrayNotificationTarget>,
    pending_completions: Vec<(String, PathBuf)>,
    pending_errors: Vec<(String, String)>,
}

impl NotificationDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_target(&self) -> Option<&TrayNotificationTarget> {
        self.last_target.as_ref()
    }

    pub fn next_flush_delay(&self, now: Instant) -> Option<Duration> {
        if self.pending_completions.is_empty() && self.pending_errors.is_empty() {
            return None;
        }
        match self.last_sent {
            Some(last) => Some(BURST_WINDOW.saturating_sub(now.saturating_duration_since(last))),
            None => Some(Duration::ZERO),
        }
    }

    pub fn on_download_completed(
        &mut self,
        now: Instant,
        name: String,
        file_path: PathBuf,
        s: &Strings,
        no_sound: bool,
    ) -> Option<PendingTrayNotification> {
        if self.can_send_immediately(now) {
            let target = TrayNotificationTarget::RevealFile(file_path);
            self.last_sent = Some(now);
            self.last_target = Some(target.clone());
            return Some(PendingTrayNotification {
                title: s.tray.notify_completed_title.to_string(),
                body: name,
                options: TrayNotificationOptions {
                    severity: TrayNotificationSeverity::Info,
                    no_sound,
                },
                target,
            });
        }
        self.pending_completions.push((name, file_path));
        None
    }

    pub fn on_download_error(
        &mut self,
        now: Instant,
        name: String,
        reason: String,
        s: &Strings,
        no_sound: bool,
    ) -> Option<PendingTrayNotification> {
        if self.can_send_immediately(now) {
            let target = TrayNotificationTarget::RestoreWindow;
            self.last_sent = Some(now);
            self.last_target = Some(target.clone());
            return Some(PendingTrayNotification {
                title: s.tray.notify_error_title.to_string(),
                body: s.fmt_notify_error_body(&name, &reason),
                options: TrayNotificationOptions {
                    severity: TrayNotificationSeverity::Error,
                    no_sound,
                },
                target,
            });
        }
        self.pending_errors.push((name, reason));
        None
    }

    pub fn flush_due(
        &mut self,
        now: Instant,
        s: &Strings,
        no_sound: bool,
    ) -> Vec<PendingTrayNotification> {
        if self.pending_completions.is_empty() && self.pending_errors.is_empty() {
            return Vec::new();
        }
        if !self.can_send_immediately(now) {
            return Vec::new();
        }

        let mut out = Vec::new();

        if !self.pending_completions.is_empty() {
            let items = std::mem::take(&mut self.pending_completions);
            let (body, target) = if items.len() == 1 {
                let (name, path) = items.into_iter().next().unwrap();
                (name, TrayNotificationTarget::RevealFile(path))
            } else {
                (
                    s.fmt_notify_completed_batch(items.len()),
                    TrayNotificationTarget::RestoreWindow,
                )
            };
            self.last_target = Some(target.clone());
            out.push(PendingTrayNotification {
                title: s.tray.notify_completed_title.to_string(),
                body,
                options: TrayNotificationOptions {
                    severity: TrayNotificationSeverity::Info,
                    no_sound,
                },
                target,
            });
        }

        if !self.pending_errors.is_empty() {
            let items = std::mem::take(&mut self.pending_errors);
            let body = if items.len() == 1 {
                let (name, reason) = items.into_iter().next().unwrap();
                s.fmt_notify_error_body(&name, &reason)
            } else {
                s.fmt_notify_error_batch(items.len())
            };
            let target = TrayNotificationTarget::RestoreWindow;
            self.last_target = Some(target.clone());
            out.push(PendingTrayNotification {
                title: s.tray.notify_error_title.to_string(),
                body,
                options: TrayNotificationOptions {
                    severity: TrayNotificationSeverity::Error,
                    no_sound,
                },
                target,
            });
        }

        if !out.is_empty() {
            self.last_sent = Some(now);
        }
        out
    }

    fn can_send_immediately(&self, now: Instant) -> bool {
        match self.last_sent {
            None => true,
            Some(last) => now.saturating_duration_since(last) >= BURST_WINDOW,
        }
    }
}

/// Resolves the audio path to pass to `abdm_win::audio::play_notification_sound`.
///
/// Returns `None` when notification sounds are disabled globally.
/// Returns `Some(path)` where an empty string indicates the default system beep.
pub fn resolve_sound_path(settings: &AppSettings, event: SoundEvent) -> Option<&str> {
    if !settings.notification_sound {
        return None;
    }
    let specific = match event {
        SoundEvent::Success => settings.success_notification_sound.trim(),
        SoundEvent::Error => settings.error_notification_sound.trim(),
        SoundEvent::General => settings.general_notification_sound.trim(),
    };
    if !specific.is_empty() {
        return Some(specific);
    }
    let fallback = settings.general_notification_sound.trim();
    if !fallback.is_empty() {
        return Some(fallback);
    }
    Some("")
}

/// Always pass `NIIF_NOSOUND` on tray balloons: when `notification_sound` is
/// disabled it silences the balloon, and when enabled we play our configured
/// `.wav` or system beep via `abdm_win::audio` so Windows does not double-chime.
pub fn should_suppress_balloon_sound(_settings: &AppSettings) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get as get_strings, Locale};

    #[test]
    fn dispatcher_sends_first_immediately_and_coalesces_burst() {
        let s = get_strings(Locale::En);
        let mut dispatcher = NotificationDispatcher::new();
        let t0 = Instant::now();

        let first = dispatcher
            .on_download_completed(
                t0,
                "a.zip".into(),
                PathBuf::from("C:\\Downloads\\a.zip"),
                s,
                true,
            )
            .expect("first notification should dispatch immediately");
        assert_eq!(first.title, s.tray.notify_completed_title);
        assert_eq!(first.body, "a.zip");
        assert_eq!(
            first.target,
            TrayNotificationTarget::RevealFile(PathBuf::from("C:\\Downloads\\a.zip"))
        );
        assert_eq!(
            dispatcher.last_target(),
            Some(&TrayNotificationTarget::RevealFile(PathBuf::from(
                "C:\\Downloads\\a.zip"
            )))
        );

        let t1 = t0 + Duration::from_millis(500);
        assert!(dispatcher
            .on_download_completed(
                t1,
                "b.zip".into(),
                PathBuf::from("C:\\Downloads\\b.zip"),
                s,
                true,
            )
            .is_none());
        assert!(dispatcher
            .on_download_completed(
                t1 + Duration::from_millis(100),
                "c.zip".into(),
                PathBuf::from("C:\\Downloads\\c.zip"),
                s,
                true,
            )
            .is_none());
        assert!(dispatcher
            .flush_due(t1 + Duration::from_millis(200), s, true)
            .is_empty());

        let flushed = dispatcher.flush_due(t0 + Duration::from_secs(2), s, true);
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].body, s.fmt_notify_completed_batch(2));
        assert_eq!(flushed[0].target, TrayNotificationTarget::RestoreWindow);
        assert_eq!(
            dispatcher.last_target(),
            Some(&TrayNotificationTarget::RestoreWindow)
        );
    }

    #[test]
    fn dispatcher_formats_single_and_batched_errors() {
        let s = get_strings(Locale::En);
        let mut dispatcher = NotificationDispatcher::new();
        let t0 = Instant::now();

        let first = dispatcher
            .on_download_error(t0, "a.iso".into(), "HTTP 404".into(), s, true)
            .expect("first error dispatches immediately");
        assert_eq!(first.options.severity, TrayNotificationSeverity::Error);
        assert_eq!(first.body, "a.iso: HTTP 404");
        assert_eq!(first.target, TrayNotificationTarget::RestoreWindow);

        let t1 = t0 + Duration::from_millis(200);
        assert!(dispatcher
            .on_download_error(t1, "b.iso".into(), "timeout".into(), s, true)
            .is_none());
        assert!(dispatcher
            .on_download_error(t1, "c.iso".into(), "reset".into(), s, true)
            .is_none());

        let flushed = dispatcher.flush_due(t0 + Duration::from_secs(2), s, true);
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].options.severity, TrayNotificationSeverity::Error);
        assert_eq!(flushed[0].body, s.fmt_notify_error_batch(2));
    }

    #[test]
    fn resolve_sound_path_respects_mute_and_general_fallback() {
        let mut settings = AppSettings {
            notification_sound: false,
            ..Default::default()
        };
        assert_eq!(resolve_sound_path(&settings, SoundEvent::Success), None);

        settings.notification_sound = true;
        settings.general_notification_sound = "C:\\Sounds\\general.wav".into();
        settings.success_notification_sound.clear();
        settings.error_notification_sound = "C:\\Sounds\\error.wav".into();

        assert_eq!(
            resolve_sound_path(&settings, SoundEvent::Success),
            Some("C:\\Sounds\\general.wav")
        );
        assert_eq!(
            resolve_sound_path(&settings, SoundEvent::Error),
            Some("C:\\Sounds\\error.wav")
        );
        assert_eq!(
            resolve_sound_path(&settings, SoundEvent::General),
            Some("C:\\Sounds\\general.wav")
        );

        settings.general_notification_sound.clear();
        assert_eq!(resolve_sound_path(&settings, SoundEvent::Success), Some(""));
    }
}
