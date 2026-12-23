//! Logging setup for GUI and CLI run modes.
//!
//! Release builds of the app use the Windows GUI subsystem (see `main.rs`),
//! so there is no console window to print diagnostics to. GUI mode therefore
//! writes to `<data_dir>\logs\abdm-rs.log` (rolling in place to keep the latest
//! 1000 lines), while CLI subcommands keep console output (`native-messaging
//! run` stays stderr-only so stdout carries the binary stdio framing protocol).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

/// Maximum number of lines kept in the GUI log file; older lines are dropped.
const MAX_LOG_LINES: usize = 1000;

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
/// to `log_file` (UTF-8 plain text without ANSI escapes, appended across runs
/// and rolled in place to keep at most [`MAX_LOG_LINES`] lines).
pub fn init_gui_logging(debug: bool, log_file: &Path) {
    let filter = base_filter(debug);
    if cfg!(debug_assertions) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .try_init();
        return;
    }
    match open_rolling_file(log_file, MAX_LOG_LINES) {
        Ok(state) => {
            let writer = LogFileWriter(Arc::new(Mutex::new(state)));
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(writer)
                .try_init();
        }
        Err(primary_err) => {
            // Release GUI has no console, so a failed primary log open must still
            // leave diagnostics somewhere and record why the fallback was used.
            let fallback = std::env::temp_dir().join("abdm-rs-last-resort.log");
            match open_rolling_file(&fallback, MAX_LOG_LINES) {
                Ok(state) => {
                    let writer = LogFileWriter(Arc::new(Mutex::new(state)));
                    if tracing_subscriber::fmt()
                        .with_env_filter(filter)
                        .with_ansi(false)
                        .with_writer(writer)
                        .try_init()
                        .is_ok()
                    {
                        tracing::warn!(
                            configured_log = %log_file.display(),
                            fallback_log = %fallback.display(),
                            error = %primary_err,
                            "Failed to open configured GUI log; using fallback log file"
                        );
                    }
                }
                Err(_) => {
                    let _ = tracing_subscriber::fmt()
                        .with_env_filter(filter)
                        .with_writer(NullWriter)
                        .try_init();
                }
            }
        }
    }
}

/// Opened log file plus the metadata needed to roll it in place.
struct RollingLogFile {
    file: File,
    path: PathBuf,
    max_lines: usize,
    line_count: usize,
}

impl RollingLogFile {
    fn compact(&mut self) -> io::Result<()> {
        let bytes = fs::read(&self.path)?;
        let kept = tail_lines(&bytes, self.max_lines).to_vec();
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&kept)?;
        self.file.seek(SeekFrom::End(0))?;
        self.line_count = count_newlines(&kept);
        Ok(())
    }
}

/// Opens `path` for appending, trimming any legacy oversized log down to the
/// latest `max_lines` lines and removing a leftover byte-rotated `.old` file.
/// Creates the parent directory on demand.
fn open_rolling_file(path: &Path, max_lines: usize) -> io::Result<RollingLogFile> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(rotated_old_path(path));

    let existing = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err),
    };
    let existing_lines = count_newlines(&existing);
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    let line_count = if existing_lines > max_lines {
        let kept = tail_lines(&existing, max_lines).to_vec();
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&kept)?;
        count_newlines(&kept)
    } else {
        existing_lines
    };
    file.seek(SeekFrom::End(0))?;
    Ok(RollingLogFile {
        file,
        path: path.to_path_buf(),
        max_lines,
        line_count,
    })
}

fn rotated_old_path(path: &Path) -> PathBuf {
    let mut rotated = path.as_os_str().to_os_string();
    rotated.push(".old");
    PathBuf::from(rotated)
}

fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte == b'\n').count()
}

/// Returns the tail containing at most the last `max_lines` newline-delimited
/// lines (a final partial line is kept as part of the tail).
fn tail_lines(bytes: &[u8], max_lines: usize) -> &[u8] {
    if max_lines == 0 {
        return &[];
    }
    let trimmed_end = if bytes.last() == Some(&b'\n') {
        bytes.len() - 1
    } else {
        bytes.len()
    };
    let mut cursor = trimmed_end;
    let mut kept = 0usize;
    while cursor > 0 {
        let prev_newline = bytes[..cursor]
            .iter()
            .rposition(|&byte| byte == b'\n');
        let line_start = prev_newline.map_or(0, |index| index + 1);
        kept += 1;
        if kept == max_lines {
            return &bytes[line_start..];
        }
        match prev_newline {
            Some(index) => cursor = index,
            None => break,
        }
    }
    bytes
}

/// Cloneable `MakeWriter` that appends each formatted event to one log file.
#[derive(Clone)]
struct LogFileWriter(Arc<Mutex<RollingLogFile>>);

impl Write for LogFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| io::Error::other("log file lock poisoned"))?;
        state.file.seek(SeekFrom::End(0))?;
        let written = state.file.write(buf)?;
        let added_lines = count_newlines(&buf[..written]);
        if added_lines > 0 {
            state.line_count = state.line_count.saturating_add(added_lines);
            if state.line_count > state.max_lines {
                state.compact()?;
            }
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self
            .0
            .lock()
            .map_err(|_| io::Error::other("log file lock poisoned"))?;
        state.file.flush()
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
    fn rolling_log_keeps_only_latest_lines_and_cleans_legacy_old() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("abdm-rs.log");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = rotated_old_path(&path);
        fs::write(&old, "legacy-old").unwrap();
        fs::write(&path, "1\n2\n3\n4\n5\n").unwrap();

        // Opening trims a pre-existing oversized log to the latest 3 lines and
        // removes the leftover byte-rotation file.
        let writer = LogFileWriter(Arc::new(Mutex::new(
            open_rolling_file(&path, 3).unwrap(),
        )));
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "3\n4\n5\n");

        // Appending past the limit keeps the newest lines, including multi-line writes.
        let mut w = writer.make_writer();
        w.write_all(b"6\n7\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "5\n6\n7\n");

        // Reopening preserves the tail and continues rolling in place.
        let mut w = LogFileWriter(Arc::new(Mutex::new(
            open_rolling_file(&path, 3).unwrap(),
        )))
        .make_writer();
        w.write_all(b"pa").unwrap();
        w.write_all(b"rtial\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "6\n7\npartial\n");

        w.write_all(b"8\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "7\npartial\n8\n");
    }

    #[test]
    fn writer_appends_through_shared_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abdm-rs.log");
        let writer = LogFileWriter(Arc::new(Mutex::new(
            open_rolling_file(&path, 10).unwrap(),
        )));
        let mut w1 = writer.make_writer();
        let mut w2 = writer.make_writer();
        w1.write_all(b"one ").unwrap();
        w2.write_all(b"two\n").unwrap();
        w1.flush().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one two\n");
    }

    #[test]
    fn base_filter_builds_for_both_levels() {
        let _ = base_filter(false);
        let _ = base_filter(true);
    }
}