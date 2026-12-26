use crate::error::{CoreError, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use uuid::Uuid;

/// Atomically writes UTF-8 text or JSON objects by writing to a temp file,
/// flushing/syncing to disk, and renaming into place.
#[derive(Debug, Clone, Default)]
pub struct TransactionalFileSaver {
    pretty: bool,
}

impl TransactionalFileSaver {
    pub fn new() -> Self {
        Self { pretty: true }
    }

    pub fn compact() -> Self {
        Self { pretty: false }
    }

    /// Synchronously writes `text` to `file` via a temp file and atomic rename.
    ///
    /// Performs blocking disk I/O and retry sleeps; invoke from a blocking thread
    /// (e.g. `tokio::task::spawn_blocking`) when called from async code.
    pub fn write_text(&self, file: &Path, text: &str) -> Result<()> {
        self.write_text_inner(file, text, true)
    }

    /// Synchronously writes `text` to `file` via a temp file and atomic rename
    /// without calling `sync_all()` on the file handle.
    ///
    /// Callers writing a batch of files into the same directory should follow up
    /// with [`Self::sync_dir`] once after the batch completes.
    pub fn write_text_unsynced(&self, file: &Path, text: &str) -> Result<()> {
        self.write_text_inner(file, text, false)
    }

    fn write_text_inner(&self, file: &Path, text: &str, sync_file: bool) -> Result<()> {
        if let Some(parent) = file.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let tmp_name = format!(
            "{}.{}.tmp",
            file.file_name().and_then(|n| n.to_str()).unwrap_or("data"),
            Uuid::new_v4().simple()
        );
        let tmp_path = file.with_file_name(tmp_name);

        let write_result = (|| -> std::io::Result<()> {
            let mut tmp = File::create(&tmp_path)?;
            tmp.write_all(text.as_bytes())?;
            tmp.flush()?;
            if sync_file {
                tmp.sync_all()?;
            }
            drop(tmp);
            rename_atomic_with_retry(&tmp_path, file)
        })();

        if let Err(err) = write_result {
            if let Err(cleanup_err) = fs::remove_file(&tmp_path) {
                if cleanup_err.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        "Failed to remove temporary file {} after write error: {cleanup_err}",
                        tmp_path.display()
                    );
                }
            }
            return Err(CoreError::Io(err));
        }
        Ok(())
    }

    /// Flush directory metadata to disk on Unix; no-op on platforms where
    /// directory handles do not support `sync_all` (e.g. Windows).
    pub fn sync_dir(&self, dir: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            let handle = File::open(dir)?;
            handle.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
        }
        Ok(())
    }

    pub fn read_text(&self, file: &Path) -> Result<Option<String>> {
        match fs::read_to_string(file) {
            Ok(s) => Ok(Some(s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    pub fn write_object<T: Serialize>(&self, file: &Path, value: &T) -> Result<()> {
        let json = if self.pretty {
            serde_json::to_string_pretty(value)?
        } else {
            serde_json::to_string(value)?
        };
        self.write_text(file, &json)
    }

    pub fn write_object_unsynced<T: Serialize>(&self, file: &Path, value: &T) -> Result<()> {
        let json = if self.pretty {
            serde_json::to_string_pretty(value)?
        } else {
            serde_json::to_string(value)?
        };
        self.write_text_unsynced(file, &json)
    }

    pub fn read_object<T: DeserializeOwned>(&self, file: &Path) -> Result<Option<T>> {
        let Some(text) = self.read_text(file)? else {
            return Ok(None);
        };
        match serde_json::from_str::<T>(&text) {
            Ok(v) => Ok(Some(v)),
            Err(e) => {
                tracing::warn!("Failed to deserialize {}: {e}", file.display());
                Err(CoreError::Json(e))
            }
        }
    }
}

const RENAME_BACKOFF_MS: [u64; 5] = [20, 40, 80, 120, 200];

/// Atomically renames `from` to `to` with bounded retry backoff for transient
/// Windows AV/indexer sharing violations. Must be run on a blocking thread.
fn rename_atomic_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    rename_atomic_with_retry_impl(from, to, &RENAME_BACKOFF_MS, |src, dst| {
        fs::rename(src, dst)
    })
}

fn rename_atomic_with_retry_impl<F>(
    from: &Path,
    to: &Path,
    backoff_ms: &[u64],
    mut rename_fn: F,
) -> std::io::Result<()>
where
    F: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let total_attempts = backoff_ms.len() + 1;
    let mut last_err = None;
    for attempt in 0..total_attempts {
        match rename_fn(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // On Windows, brief sharing violations can occur when AV/indexers inspect the file.
                if let Some(&delay_ms) = backoff_ms.get(attempt) {
                    tracing::debug!(
                        "Atomic rename {} -> {} failed (attempt {}): {e}; retrying in {delay_ms}ms",
                        from.display(),
                        to.display(),
                        attempt + 1
                    );
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                last_err = Some(e);
            }
        }
    }
    Err(last_err.expect("at least one rename attempt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_atomic_retries_until_success() {
        let mut attempts = 0usize;
        let res =
            rename_atomic_with_retry_impl(Path::new("a"), Path::new("b"), &[1, 1, 1], |_, _| {
                attempts += 1;
                if attempts < 3 {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "locked",
                    ))
                } else {
                    Ok(())
                }
            });
        assert!(res.is_ok());
        assert_eq!(attempts, 3);
    }

    #[test]
    fn rename_atomic_exhausts_all_retries() {
        let mut attempts = 0usize;
        let res = rename_atomic_with_retry_impl(Path::new("a"), Path::new("b"), &[1, 1], |_, _| {
            attempts += 1;
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "still locked",
            ))
        });
        assert!(res.is_err());
        assert_eq!(attempts, 3);
    }
}
