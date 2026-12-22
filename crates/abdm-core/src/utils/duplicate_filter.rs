use crate::download_item::DownloadItem;
use std::path::{Path, PathBuf};

/// Predicate for identifying duplicate download items.
pub trait DuplicateDownloadFilter: Send + Sync {
    fn is_duplicate(&self, item: &DownloadItem) -> bool;
}

/// Checks if a download item targets the same file path (case-insensitive on Windows).
pub struct DuplicateFilterByPath {
    path: PathBuf,
}

impl DuplicateFilterByPath {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl DuplicateDownloadFilter for DuplicateFilterByPath {
    fn is_duplicate(&self, item: &DownloadItem) -> bool {
        paths_equal(&self.path, &item.file_path())
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        let a_str = a.to_string_lossy().replace('/', "\\").to_lowercase();
        let b_str = b.to_string_lossy().replace('/', "\\").to_lowercase();
        a_str == b_str
    } else {
        a == b
    }
}
