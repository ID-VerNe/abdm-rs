//! Download file destinations for HTTP single/multi-part and HLS segmented downloads.
//!
//! Mirrors Kotlin `IncompleteFileUtil.kt`, `SimpleDownloadDestination.kt`,
//! `EmptyFileCreator.kt`, and `SegmentedDownloadDestination.kt`.

use crate::error::{EngineError, EngineResult};
use abdm_core::{truncate_utf16_units, DownloadId};
use parking_lot::Mutex;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;

const WINDOWS_MAX_FULL_PATH_LEN: usize = 259;
const MAX_FILE_LEN: usize = 255;

/// Build a temp sibling path by appending `suffix`, truncating the filename component
/// to stay within Windows path/component UTF-16 length limits.
fn temp_path_with_suffix(output_file: &Path, suffix: &str, fallback_name: &str) -> PathBuf {
    let file_name = output_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(fallback_name);
    if file_name.ends_with(suffix) {
        return output_file.to_path_buf();
    }

    let parent = output_file.parent().unwrap_or_else(|| Path::new("."));
    let suffix_units = suffix.encode_utf16().count();
    let component_budget = MAX_FILE_LEN.saturating_sub(suffix_units);
    let budget = if cfg!(windows) {
        let parent_units = parent.as_os_str().to_string_lossy().encode_utf16().count() + 1;
        let path_budget = WINDOWS_MAX_FULL_PATH_LEN.saturating_sub(parent_units + suffix_units);
        component_budget.min(path_budget)
    } else {
        component_budget
    };
    let trimmed = truncate_utf16_units(file_name, budget);

    parent.join(format!("{trimmed}{suffix}"))
}

/// Compute the temp file path used during HLS segment assembly.
pub fn assembling_temp_path(output_file: &Path) -> PathBuf {
    temp_path_with_suffix(output_file, ".assembling.tmp", "hls_output")
}

/// Compute the incomplete temp file path matching Kotlin `IncompleteFileUtil.addIncompleteIndicator`.
pub fn incomplete_file_path(output_file: &Path, download_id: DownloadId) -> PathBuf {
    let ext = format!(".dl-{download_id}.abdm.part");
    temp_path_with_suffix(output_file, &ext, "download")
}

/// Atomically move `from` to `to`, replacing `to` if it already exists on Windows.
///
/// On platforms/filesystems where `rename(from, to)` fails because `to` already exists,
/// backs up `to` to a sibling temp file before renaming `from` into place, then removes
/// the backup on success or restores it if the replacement rename fails.
pub fn atomic_replace(from: &Path, to: &Path) -> io::Result<()> {
    atomic_replace_with(from, to, |src, dst| fs::rename(src, dst))
}

fn backup_path_for(to: &Path) -> PathBuf {
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let suffix = format!(".abdm.bak.{}", &nonce[..8]);
    temp_path_with_suffix(to, &suffix, "target")
}

fn atomic_replace_with<F>(from: &Path, to: &Path, mut rename_fn: F) -> io::Result<()>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
{
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut last_err = None;
    for attempt in 0..5 {
        match rename_fn(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // If target exists on older Windows semantics, back it up before replacing
                // so a failed second rename can restore the original file.
                if to.exists() {
                    let backup = backup_path_for(to);
                    match fs::rename(to, &backup) {
                        Ok(()) => match rename_fn(from, to) {
                            Ok(()) => {
                                if let Err(remove_err) = fs::remove_file(&backup) {
                                    if remove_err.kind() != io::ErrorKind::NotFound {
                                        tracing::warn!(
                                            path = %backup.display(),
                                            "Failed to remove backup after atomic replace: {remove_err}"
                                        );
                                    }
                                }
                                return Ok(());
                            }
                            Err(replace_err) => {
                                if let Err(restore_err) = fs::rename(&backup, to) {
                                    tracing::error!(
                                        backup = %backup.display(),
                                        target = %to.display(),
                                        "Failed to restore backup after failed atomic replace: {restore_err}"
                                    );
                                }
                                last_err = Some(replace_err);
                            }
                        },
                        Err(backup_err) => {
                            tracing::warn!(
                                path = %to.display(),
                                backup = %backup.display(),
                                "Failed to back up existing target during atomic replace: {backup_err}"
                            );
                            last_err = Some(e);
                        }
                    }
                } else {
                    last_err = Some(e);
                }
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(15 * (attempt + 1)));
                }
            }
        }
    }
    Err(last_err.expect("at least one rename attempt"))
}

/// Check available disk space in `dir` via `abdm_win::shell::disk_free_space`.
pub fn check_disk_space(dir: &Path, required_bytes: u64) -> EngineResult<()> {
    if required_bytes == 0 {
        return Ok(());
    }
    let check_dir = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or(dir)
    };
    if let Ok(info) = abdm_win::shell::disk_free_space(check_dir) {
        if info.free_bytes_available < required_bytes {
            return Err(EngineError::NoSpaceInStorage {
                available: info.free_bytes_available,
                required: required_bytes,
            });
        }
    }
    Ok(())
}

/// Thread-safe positioned writer backed by a shared `File` handle.
///
/// Uses lock-free OS-level positioned writes (`FileExt::seek_write` on Windows,
/// `FileExt::write_all_at` on Unix) so multiple part workers can write disjoint
/// byte ranges concurrently without clobbering each other's file cursor.
pub struct SimpleDownloadDestination {
    output_file: Mutex<PathBuf>,
    write_file: Mutex<PathBuf>,
    download_id: DownloadId,
    append_incomplete_ext: bool,
    use_sparse_file: bool,
    expected_size: Mutex<i64>,
    file_handle: Mutex<Option<Arc<File>>>,
    #[cfg(not(any(windows, unix)))]
    write_lock: Mutex<()>,
}

impl SimpleDownloadDestination {
    pub fn new(
        output_file: PathBuf,
        download_id: DownloadId,
        append_incomplete_ext: bool,
        use_sparse_file: bool,
    ) -> Self {
        let write_file = if append_incomplete_ext {
            incomplete_file_path(&output_file, download_id)
        } else {
            output_file.clone()
        };
        Self {
            output_file: Mutex::new(output_file),
            write_file: Mutex::new(write_file),
            download_id,
            append_incomplete_ext,
            use_sparse_file,
            expected_size: Mutex::new(-1),
            file_handle: Mutex::new(None),
            #[cfg(not(any(windows, unix)))]
            write_lock: Mutex::new(()),
        }
    }

    pub fn output_file(&self) -> PathBuf {
        self.output_file.lock().clone()
    }

    pub fn write_file(&self) -> PathBuf {
        self.write_file.lock().clone()
    }

    pub fn incomplete_file(&self) -> PathBuf {
        incomplete_file_path(&self.output_file.lock(), self.download_id)
    }

    pub fn set_expected_size(&self, size: i64) {
        *self.expected_size.lock() = size;
    }

    pub fn expected_size(&self) -> i64 {
        *self.expected_size.lock()
    }

    pub fn prepare_folder(&self) -> EngineResult<()> {
        let target = self.write_file();
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
            }
        }
        Ok(())
    }

    /// Returns `true` if the on-disk target file matches `expected_size` (used before resume).
    pub fn is_existing_file_valid(&self) -> bool {
        let expected = *self.expected_size.lock();
        let target = self.write_file();
        if !target.exists() {
            return false;
        }
        if expected < 0 {
            return true;
        }
        fs::metadata(&target)
            .map(|m| m.len() as i64 == expected)
            .unwrap_or(false)
    }

    /// Prepare/preallocate the destination file (using NTFS sparse file when enabled).
    pub fn prepare_file<F>(&self, mut on_progress: F) -> EngineResult<()>
    where
        F: FnMut(Option<i32>),
    {
        self.prepare_folder()?;
        self.close_handle();

        let target = self.write_file();
        let expected = *self.expected_size.lock();
        let parent = target.parent().unwrap_or_else(|| Path::new("."));

        on_progress(Some(0));

        if expected < 0 {
            let f = if self.append_incomplete_ext {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&target)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
                f.set_len(0)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
                f
            } else {
                match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&target)
                {
                    Ok(f) => f,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        let existing_len = fs::metadata(&target).map(|m| m.len()).unwrap_or(1);
                        if existing_len > 0 {
                            return Err(EngineError::PrepareDestinationFailed(format!(
                                "refusing to truncate existing non-empty file '{}' for unknown-size download",
                                target.display()
                            )));
                        }
                        OpenOptions::new()
                            .read(true)
                            .write(true)
                            .open(&target)
                            .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?
                    }
                    Err(e) => {
                        return Err(EngineError::PrepareDestinationFailed(e.to_string()));
                    }
                }
            };
            *self.file_handle.lock() = Some(Arc::new(f));
            on_progress(Some(100));
            return Ok(());
        }

        let target_len = expected as u64;

        if target.exists() {
            let current_len = fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
            if current_len == target_len {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&target)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
                *self.file_handle.lock() = Some(Arc::new(f));
                on_progress(Some(100));
                return Ok(());
            }

            if current_len > target_len {
                let f = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&target)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
                f.set_len(target_len)
                    .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
                *self.file_handle.lock() = Some(Arc::new(f));
                on_progress(Some(100));
                return Ok(());
            }

            let required = target_len.saturating_sub(current_len);
            check_disk_space(parent, required)?;
        } else {
            check_disk_space(parent, target_len)?;
        }

        let file = if self.use_sparse_file && abdm_win::sparse_file::can_create_sparse_file(parent)
        {
            on_progress(None);
            match abdm_win::sparse_file::create_sparse_file_if_supported(&target, Some(target_len))
            {
                Ok((f, _is_sparse)) => f,
                Err(_) => create_regular_preallocated(&target, target_len)?,
            }
        } else {
            create_regular_preallocated(&target, target_len)?
        };

        *self.file_handle.lock() = Some(Arc::new(file));
        on_progress(Some(100));
        Ok(())
    }

    fn ensure_handle(&self) -> EngineResult<Arc<File>> {
        let mut guard = self.file_handle.lock();
        if let Some(h) = guard.as_ref() {
            return Ok(Arc::clone(h));
        }
        let target = self.write_file();
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&target)?;
        let arc = Arc::new(f);
        *guard = Some(Arc::clone(&arc));
        Ok(arc)
    }

    /// Write `data` starting at byte offset `offset`. Thread-safe for concurrent part writes.
    pub fn write_at(&self, offset: u64, data: &[u8]) -> EngineResult<()> {
        if data.is_empty() {
            return Ok(());
        }
        let file = self.ensure_handle()?;

        #[cfg(windows)]
        {
            let mut written = 0usize;
            while written < data.len() {
                let n = file.seek_write(&data[written..], offset + written as u64)?;
                if n == 0 {
                    return Err(EngineError::Io(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "seek_write returned 0 bytes",
                    )));
                }
                written += n;
            }
            Ok(())
        }

        #[cfg(unix)]
        {
            file.write_all_at(data, offset)?;
            Ok(())
        }

        #[cfg(not(any(windows, unix)))]
        {
            use std::io::{Seek, SeekFrom};
            let _g = self.write_lock.lock();
            let mut f = &*file;
            f.seek(SeekFrom::Start(offset))?;
            f.write_all(data)?;
            Ok(())
        }
    }

    /// Flush buffered OS writes to disk.
    pub fn flush(&self) -> EngineResult<()> {
        let handle = self.file_handle.lock().clone();
        if let Some(f) = handle {
            f.sync_data()?;
        }
        Ok(())
    }

    /// Release the underlying OS file handle (important on Windows before rename/delete).
    pub fn close_handle(&self) {
        let mut guard = self.file_handle.lock();
        if let Some(f) = guard.take() {
            let _ = f.sync_data();
            drop(f);
        }
    }

    /// Finalize the download: flush, close file handle, and atomically rename `.part` to final output.
    pub fn finalize(&self) -> EngineResult<()> {
        self.flush()?;
        self.close_handle();

        if self.append_incomplete_ext {
            let incomplete = self.write_file();
            let output = self.output_file();
            if incomplete.exists() {
                atomic_replace(&incomplete, &output).map_err(|e| {
                    EngineError::Other(format!(
                        "failed to move incomplete file '{}' to '{}': {e}",
                        incomplete.display(),
                        output.display()
                    ))
                })?;
            }
        }
        Ok(())
    }

    /// Move the current output/incomplete file to a new destination path.
    pub fn move_output(&self, new_output: &Path) -> EngineResult<()> {
        self.close_handle();
        let old_output = self.output_file();
        let old_write = self.write_file();
        let new_write = if self.append_incomplete_ext {
            incomplete_file_path(new_output, self.download_id)
        } else {
            new_output.to_path_buf()
        };

        if self.append_incomplete_ext && old_write.exists() {
            atomic_replace(&old_write, &new_write)?;
        } else if old_output.exists() {
            atomic_replace(&old_output, new_output)?;
        }

        *self.output_file.lock() = new_output.to_path_buf();
        *self.write_file.lock() = new_write;
        Ok(())
    }

    /// Remove `.dl-{id}.abdm.part` temp file if present.
    pub fn cleanup_junk(&self) {
        self.close_handle();
        let incomplete = self.incomplete_file();
        if incomplete.exists() {
            let _ = fs::remove_file(&incomplete);
        }
    }

    /// Delete the final output file if present.
    pub fn delete_output(&self) {
        self.close_handle();
        let output = self.output_file();
        if output.exists() {
            let _ = fs::remove_file(&output);
        }
    }
}

fn create_regular_preallocated(path: &Path, len: u64) -> EngineResult<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
    f.set_len(len)
        .map_err(|e| EngineError::PrepareDestinationFailed(e.to_string()))?;
    Ok(f)
}

/// Destination for HLS segmented downloads: stores each segment under `temp_dir/{segment_index}`
/// and concatenates them cleanly into `output_file` on completion.
pub struct SegmentedDownloadDestination {
    temp_dir: PathBuf,
    output_file: Mutex<PathBuf>,
    append_mode: bool,
}

impl SegmentedDownloadDestination {
    pub fn new(temp_dir: PathBuf, output_file: PathBuf, append_mode: bool) -> Self {
        Self {
            temp_dir,
            output_file: Mutex::new(output_file),
            append_mode,
        }
    }

    pub fn temp_dir(&self) -> &Path {
        &self.temp_dir
    }

    pub fn append_mode(&self) -> bool {
        self.append_mode
    }

    pub fn output_file(&self) -> PathBuf {
        self.output_file.lock().clone()
    }

    pub fn segment_path(&self, segment_id: i64) -> PathBuf {
        self.temp_dir.join(segment_id.to_string())
    }

    pub fn ensure_temp_dir(&self) -> EngineResult<()> {
        fs::create_dir_all(&self.temp_dir)?;
        Ok(())
    }

    /// Asynchronously ensure `temp_dir` exists using `tokio::fs`.
    pub async fn ensure_temp_dir_async(temp_dir: &Path) -> EngineResult<()> {
        tokio::fs::create_dir_all(temp_dir).await?;
        Ok(())
    }

    /// Open a segment file for writing (truncates unless `append_mode` is true).
    pub fn open_segment_writer(&self, segment_id: i64) -> EngineResult<File> {
        self.ensure_temp_dir()?;
        let path = self.segment_path(segment_id);
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true);
        if self.append_mode {
            opts.append(true);
        } else {
            opts.truncate(true);
        }
        Ok(opts.open(path)?)
    }

    /// Asynchronously open a segment file for writing using `tokio::fs`.
    pub async fn open_segment_writer_async(
        temp_dir: &Path,
        segment_id: i64,
        append_mode: bool,
    ) -> EngineResult<tokio::fs::File> {
        Self::ensure_temp_dir_async(temp_dir).await?;
        let path = temp_dir.join(segment_id.to_string());
        let mut opts = tokio::fs::OpenOptions::new();
        opts.read(true).write(true).create(true);
        if append_mode {
            opts.append(true);
        } else {
            opts.truncate(true);
        }
        Ok(opts.open(path).await?)
    }

    pub fn is_segment_valid(&self, segment_id: i64) -> bool {
        self.segment_path(segment_id).exists()
    }

    pub fn segment_size(&self, segment_id: i64) -> Option<u64> {
        fs::metadata(self.segment_path(segment_id))
            .ok()
            .map(|m| m.len())
    }

    pub fn remove_segment(&self, segment_id: i64) {
        let p = self.segment_path(segment_id);
        if p.exists() {
            let _ = fs::remove_file(p);
        }
    }

    /// Asynchronously remove a segment file using `tokio::fs`, ignoring `NotFound`.
    pub async fn remove_segment_async(temp_dir: &Path, segment_id: i64) {
        let path = temp_dir.join(segment_id.to_string());
        if let Err(e) = tokio::fs::remove_file(&path).await {
            if e.kind() != io::ErrorKind::NotFound {
                tracing::warn!(
                    path = %path.display(),
                    "Failed to remove HLS segment file: {e}"
                );
            }
        }
    }

    /// Concatenate the ordered segment files into `output_file` (via a temp file + atomic rename)
    /// and remove `temp_dir`.
    pub fn assemble<F>(&self, ordered_segment_ids: &[i64], mut on_progress: F) -> EngineResult<u64>
    where
        F: FnMut(Option<i32>),
    {
        let output = self.output_file();
        if let Some(parent) = output.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let sources: Vec<PathBuf> = ordered_segment_ids
            .iter()
            .map(|id| self.segment_path(*id))
            .collect();

        let total_length: u64 = sources
            .iter()
            .map(|p| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
            .sum();

        let tmp_output = assembling_temp_path(&output);

        let mut dst = File::create(&tmp_output)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        let mut last_percent = -1i32;

        on_progress(Some(0));

        for src_path in &sources {
            let mut src = File::open(src_path).map_err(|e| {
                let _ = fs::remove_file(&tmp_output);
                EngineError::Other(format!("missing HLS segment '{}': {e}", src_path.display()))
            })?;
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n])?;
                written += n as u64;
                if total_length > 0 {
                    let pct = ((written as f64 / total_length as f64) * 100.0).min(100.0) as i32;
                    if pct != last_percent {
                        last_percent = pct;
                        on_progress(Some(pct));
                    }
                }
            }
        }

        dst.flush()?;
        dst.sync_all()?;
        drop(dst);

        atomic_replace(&tmp_output, &output).map_err(|e| {
            let _ = fs::remove_file(&tmp_output);
            EngineError::Io(e)
        })?;

        on_progress(Some(100));
        self.cleanup_junk();
        Ok(written)
    }

    pub fn move_output(&self, new_output: &Path) -> EngineResult<()> {
        let old = self.output_file();
        if old.exists() {
            atomic_replace(&old, new_output)?;
        }
        *self.output_file.lock() = new_output.to_path_buf();
        Ok(())
    }

    pub fn cleanup_junk(&self) {
        if self.temp_dir.exists() {
            let _ = fs::remove_dir_all(&self.temp_dir);
        }
    }

    pub fn delete_output(&self) {
        let output = self.output_file();
        if output.exists() {
            let _ = fs::remove_file(&output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembling_temp_path_keeps_normal_name() {
        let p = Path::new(r"C:\tmp\video.ts");
        let tmp = assembling_temp_path(p);
        assert_eq!(tmp, Path::new(r"C:\tmp\video.ts.assembling.tmp"));
    }

    #[test]
    fn assembling_temp_path_truncates_long_ascii_name() {
        let long_name = format!("{}.ts", "a".repeat(260));
        let p = PathBuf::from(r"C:\d").join(long_name);
        let tmp = assembling_temp_path(&p);
        let name = tmp.file_name().unwrap().to_str().unwrap();
        assert!(name.ends_with(".assembling.tmp"));
        assert!(name.encode_utf16().count() <= MAX_FILE_LEN);
        if cfg!(windows) {
            assert!(tmp.to_string_lossy().encode_utf16().count() <= WINDOWS_MAX_FULL_PATH_LEN);
        }
    }

    #[test]
    fn assembling_temp_path_truncates_utf16_surrogate_pairs_safely() {
        // Each emoji is 2 UTF-16 code units (4 UTF-8 bytes).
        let emojis = "🎬".repeat(140);
        let p = PathBuf::from(r"C:\v").join(format!("{emojis}.mp4"));
        let tmp = assembling_temp_path(&p);
        let name = tmp.file_name().unwrap().to_str().unwrap();
        assert!(name.ends_with(".assembling.tmp"));
        assert!(name.encode_utf16().count() <= MAX_FILE_LEN);
        if cfg!(windows) {
            assert!(tmp.to_string_lossy().encode_utf16().count() <= WINDOWS_MAX_FULL_PATH_LEN);
        }
    }

    #[test]
    fn temp_path_clamps_deep_windows_parent() {
        let deep_parent = format!(r"C:\{}", "dir\\".repeat(55));
        let p = PathBuf::from(deep_parent).join("movie_file_name.ts");
        let tmp = assembling_temp_path(&p);
        let name = tmp.file_name().unwrap().to_str().unwrap();
        assert!(name.ends_with(".assembling.tmp"));
        if cfg!(windows) {
            assert!(tmp.to_string_lossy().encode_utf16().count() <= WINDOWS_MAX_FULL_PATH_LEN);
        }
        let inc = incomplete_file_path(&p, 42);
        let inc_name = inc.file_name().unwrap().to_str().unwrap();
        assert!(inc_name.ends_with(".dl-42.abdm.part"));
        if cfg!(windows) {
            assert!(inc.to_string_lossy().encode_utf16().count() <= WINDOWS_MAX_FULL_PATH_LEN);
        }
    }

    #[test]
    fn atomic_replace_restores_backup_when_replacement_fails() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("new.part");
        let dst = dir.path().join("target.bin");
        fs::write(&src, b"new-data").unwrap();
        fs::write(&dst, b"old-data").unwrap();

        let res = atomic_replace_with(&src, &dst, |_from, _to| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "simulated failure",
            ))
        });
        assert!(res.is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"old-data");
        assert_eq!(fs::read(&src).unwrap(), b"new-data");
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(
            entries.len(),
            2,
            "backup file must be restored and not left behind"
        );
    }

    #[test]
    fn atomic_replace_succeeds_via_backup_fallback_and_cleans_backup() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("new.part");
        let dst = dir.path().join("target.bin");
        fs::write(&src, b"new-data").unwrap();
        fs::write(&dst, b"old-data").unwrap();

        let mut calls = 0usize;
        let res = atomic_replace_with(&src, &dst, |from, to| {
            calls += 1;
            if calls == 1 {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "simulate legacy windows",
                ))
            } else {
                fs::rename(from, to)
            }
        });
        assert!(res.is_ok());
        assert_eq!(fs::read(&dst).unwrap(), b"new-data");
        assert!(!src.exists());
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(
            entries.len(),
            1,
            "backup file must be deleted after successful replace"
        );
    }

    #[test]
    fn prepare_file_unknown_size_refuses_to_truncate_existing_final_file() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("existing.bin");
        fs::write(&output, b"important-existing-content").unwrap();

        let dest = SimpleDownloadDestination::new(output.clone(), 1, false, false);
        dest.set_expected_size(-1);

        let res = dest.prepare_file(|_| {});
        assert!(res.is_err());
        assert_eq!(fs::read(&output).unwrap(), b"important-existing-content");
    }

    #[test]
    fn prepare_file_unknown_size_allows_new_file_and_incomplete_part_truncate() {
        let dir = tempfile::tempdir().unwrap();
        let new_output = dir.path().join("fresh.bin");
        let dest_fresh = SimpleDownloadDestination::new(new_output.clone(), 2, false, false);
        dest_fresh.set_expected_size(-1);
        assert!(dest_fresh.prepare_file(|_| {}).is_ok());
        assert!(new_output.exists());
        dest_fresh.close_handle();

        let part_output = dir.path().join("with_part.bin");
        let part_path = incomplete_file_path(&part_output, 3);
        fs::write(&part_path, b"stale-partial").unwrap();
        let dest_part = SimpleDownloadDestination::new(part_output, 3, true, false);
        dest_part.set_expected_size(-1);
        assert!(dest_part.prepare_file(|_| {}).is_ok());
        assert_eq!(fs::read(&part_path).unwrap().len(), 0);
    }
}
