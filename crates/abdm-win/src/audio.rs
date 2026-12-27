//! Asynchronous Windows notification audio playback (`PlaySoundW` + `MessageBeep`).
//!
//! Plays a configured `.wav` file asynchronously via `PlaySoundW` (`SND_ASYNC`),
//! falling back to `MessageBeep` when no custom file is configured or the file
//! is missing/unreadable at runtime. Non-Windows builds compile with a no-op stub.

use std::path::{Path, PathBuf};

/// Semantic notification event type used to pick the fallback system chime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundEvent {
    General,
    Success,
    Error,
}

/// Returns `Some(PathBuf)` if `raw` points to an existing `.wav` file on disk.
pub fn resolve_custom_wav_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    let is_wav = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    if is_wav && path.is_file() {
        Some(path.to_path_buf())
    } else {
        None
    }
}

/// Plays a notification sound asynchronously without blocking the caller.
///
/// If `custom_path` is `Some` and points to an existing `.wav` file, `PlaySoundW`
/// plays it asynchronously. Otherwise (or if `PlaySoundW` fails), falls back to
/// `MessageBeep` for `event`.
#[cfg(windows)]
pub fn play_notification_sound(custom_path: Option<&str>, event: SoundEvent) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND, MB_OK};

    if let Some(raw) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(wav_path) = resolve_custom_wav_path(raw) {
            let wide = crate::error::to_wide_null(&wav_path.to_string_lossy());
            let ok = unsafe {
                PlaySoundW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                )
            };
            if ok != 0 {
                return;
            }
            tracing::debug!(
                path = %wav_path.display(),
                "PlaySoundW failed for custom WAV; falling back to system chime"
            );
        } else {
            tracing::debug!(
                path = raw,
                "Configured notification sound is missing or not a .wav file; falling back to system chime"
            );
        }
    }

    let beep_type = match event {
        SoundEvent::Error => MB_ICONHAND,
        SoundEvent::Success => MB_OK,
        SoundEvent::General => MB_ICONASTERISK,
    };
    unsafe {
        MessageBeep(beep_type);
    }
}

/// Non-Windows stub: logs at debug level and returns immediately.
#[cfg(not(windows))]
pub fn play_notification_sound(custom_path: Option<&str>, event: SoundEvent) {
    let _ = (custom_path, event);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_custom_wav_path_accepts_existing_wav_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let wav_lower = dir.path().join("done.wav");
        let wav_upper = dir.path().join("ALERT.WAV");
        let mp3 = dir.path().join("sound.mp3");
        std::fs::write(&wav_lower, b"RIFF").unwrap();
        std::fs::write(&wav_upper, b"RIFF").unwrap();
        std::fs::write(&mp3, b"ID3").unwrap();

        assert_eq!(
            resolve_custom_wav_path(&wav_lower.to_string_lossy()),
            Some(wav_lower.clone())
        );
        assert_eq!(
            resolve_custom_wav_path(&format!("  {}  ", wav_upper.display())),
            Some(wav_upper)
        );
        assert_eq!(resolve_custom_wav_path(&mp3.to_string_lossy()), None);
        assert_eq!(resolve_custom_wav_path(""), None);
        assert_eq!(resolve_custom_wav_path("   "), None);
        assert_eq!(
            resolve_custom_wav_path(&dir.path().join("missing.wav").to_string_lossy()),
            None
        );
        assert_eq!(resolve_custom_wav_path(&dir.path().to_string_lossy()), None);
    }

    #[test]
    fn play_notification_sound_stub_never_panics() {
        #[cfg(not(windows))]
        {
            play_notification_sound(None, SoundEvent::Success);
            play_notification_sound(Some("missing.wav"), SoundEvent::Error);
            play_notification_sound(Some(""), SoundEvent::General);
        }
    }
}
