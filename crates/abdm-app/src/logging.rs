//! Logging setup for GUI and CLI run modes.
//!
//! Release builds of the app use the Windows GUI subsystem (see `main.rs`),
//! so there is no console window to print diagnostics to. GUI mode therefore
//! writes to `<data_dir>\logs\abdm-rs.log` (rotated once past 2 MiB), while CLI
//! subcommands keep console output (`native-messaging run` stays stderr-only so
//! stdout carries the binary stdio framing protocol).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

/// GUI log files rotate once they reach this size (previous file kept as `.old`).
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

fn base_filter(debug: bool) -> EnvFilter {
    let level = if debug { "debug" } else { "info" };
    EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        // The binary target is named `abdm-rs`, so its crate/module log target
        // is `abdm_rs`, not the package name `abdm_app`.
        EnvFilter::new(format!(
            "abdm_rs={level},abdm_engine={level},abdm_bridge={level},abdm_win={level},warn"
        ))
    })
}

/// Console logging for CLI subcommands.
///
/// `to_stderr_only` is used by `native-messaging run`, where stdout carries the
/// strict 4-byte length-prefixed JSON frames read by the browser.
pub fn init_cli_logging(debug: bool, to_stderr_only: bool) {
    let filter = base_filter(debug);
    if to_stderr_only {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(io::stderr)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .try_init();
    }
}

/// Logging for GUI mode.
///
/// Debug builds keep writing to the console for local development. Release
/// builds are Windows GUI-subsystem binaries with no console, so diagnostics go
/// to `log_file` (UTF-8 plain text without ANSI escapes, appended across runs).
pub fn init_gui_logging(debug: bool, log_file: &Path) {
    let filter = base_filter(debug);
    if cfg!(debug_assertions) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .try_init();
        return;
    }
    match open_rotating_file(log_file, MAX_LOG_BYTES) {
        Ok(file) => {
            let writer = LogFileWriter(Arc::new(Mutex::new(file)));
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(writer)
                .try_init();
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_writer(NullWriter)
                .try_init();
        }
    }
}

/// Opens `path` for appending, rotating it to `<path>.old` first when it has
/// reached `max_bytes`. Creates the parent directory on demand.
fn open_rotating_file(path: &Path, max_bytes: u64) -> io::Result<File> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let oversized = fs::metadata(path)
        .map(|meta| meta.len() >= max_bytes)
        .unwrap_or(false);
    if oversized {
        let mut rotated = path.as_os_str().to_os_string();
        rotated.push(".old");
        let rotated = PathBuf::from(rotated);
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(path, &rotated);
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Cloneable `MakeWriter` that appends each formatted event to one log file.
#[derive(Clone)]
struct LogFileWriter(Arc<Mutex<File>>);

impl Write for LogFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut file = self
            .0
            .lock()
            .map_err(|_| io::Error::other("log file lock poisoned"))?;
        file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut file = self
            .0
            .lock()
            .map_err(|_| io::Error::other("log file lock poisoned"))?;
        file.flush()
    }
}

impl<'a> MakeWriter<'a> for LogFileWriter {
    type Writer = LogFileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Fallback sink used when the log file cannot be opened.
struct NullWriter;

impl Write for NullWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for NullWriter {
    type Writer = NullWriter;

    fn make_writer(&'a self) -> Self::Writer {
        NullWriter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_log_file_when_limit_reached() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("abdm-rs.log");
        {
            let mut f = open_rotating_file(&path, 8).unwrap();
            f.write_all(b"12345678").unwrap();
        }
        {
            let mut f = open_rotating_file(&path, 8).unwrap();
            f.write_all(b"new").unwrap();
        }
        let rotated = dir.path().join("logs").join("abdm-rs.log.old");
        assert_eq!(fs::read_to_string(&rotated).unwrap(), "12345678");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");

        // Below the limit the existing file is appended, not rotated again.
        {
            let mut f = open_rotating_file(&path, 8).unwrap();
            f.write_all(b"er").unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "newer");
    }

    #[test]
    fn writer_appends_through_shared_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abdm-rs.log");
        let file = open_rotating_file(&path, 1024).unwrap();
        let writer = LogFileWriter(Arc::new(Mutex::new(file)));
        let mut w1 = writer.make_writer();
        let mut w2 = writer.make_writer();
        w1.write_all(b"one ").unwrap();
        w2.write_all(b"two").unwrap();
        w1.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one two");
    }

    #[test]
    fn base_filter_builds_for_both_levels() {
        let _ = base_filter(false);
        let _ = base_filter(true);
    }
}