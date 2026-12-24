use crate::download_item::DownloadId;
use crate::utils::wildcard_match;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

fn default_true() -> bool {
    true
}

/// Download category matching Kotlin `Category`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    pub path: String,
    #[serde(default = "default_true", rename = "usePath")]
    pub use_path: bool,
    #[serde(default, rename = "acceptedFileTypes")]
    pub accepted_file_types: Vec<String>,
    #[serde(default, rename = "acceptedUrlPatterns")]
    pub accepted_url_patterns: Vec<String>,
    #[serde(default)]
    pub items: Vec<DownloadId>,
}

impl Category {
    pub fn has_file_types(&self) -> bool {
        !self.accepted_file_types.is_empty()
    }

    pub fn has_url_patterns(&self) -> bool {
        !self.accepted_url_patterns.is_empty()
    }

    pub fn has_filters(&self) -> bool {
        self.has_file_types() || self.has_url_patterns()
    }

    pub fn accept_file_name(&self, file_name: &str) -> bool {
        if !self.has_file_types() {
            return true;
        }
        let lower = file_name.to_ascii_lowercase();
        self.accepted_file_types.iter().any(|ext| {
            let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
            !clean_ext.is_empty() && lower.ends_with(&format!(".{clean_ext}"))
        })
    }

    pub fn accept_url(&self, url: &str) -> bool {
        if !self.has_url_patterns() {
            return true;
        }
        self.accepted_url_patterns
            .iter()
            .any(|pattern| wildcard_match(pattern, url))
    }

    pub fn get_download_path(&self) -> Option<&str> {
        if self.use_path {
            Some(&self.path)
        } else {
            None
        }
    }

    pub fn add_item(&mut self, id: DownloadId) {
        if !self.items.contains(&id) {
            self.items.push(id);
        }
    }

    pub fn remove_item(&mut self, id: DownloadId) {
        self.items.retain(|x| *x != id);
    }
}

/// Returns the 6 default categories mirroring Kotlin `DefaultCategories`.
pub fn default_categories(default_download_folder: &Path) -> Vec<Category> {
    let rel = |sub: &str| default_download_folder.join(sub).to_string_lossy().into_owned();
    let exts = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

    vec![
        Category {
            id: 0,
            name: "Compressed".to_string(),
            icon: "zip".to_string(),
            path: rel("Compressed"),
            use_path: true,
            accepted_file_types: exts(&[
                "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso", "dmg", "tgz",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
        Category {
            id: 1,
            name: "Programs".to_string(),
            icon: "application".to_string(),
            path: rel("Programs"),
            use_path: true,
            accepted_file_types: exts(&[
                "apk", "exe", "msi", "msix", "bat", "sh", "jar", "app", "deb", "rpm",
                "appimage", "dmg", "pkg", "bin",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
        Category {
            id: 2,
            name: "Videos".to_string(),
            icon: "video".to_string(),
            path: rel("Videos"),
            use_path: true,
            accepted_file_types: exts(&[
                "mp4", "avi", "mkv", "mov", "wmv", "flv", "webm", "m4v", "3gp", "mpeg", "ts",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
        Category {
            id: 3,
            name: "Music".to_string(),
            icon: "music".to_string(),
            path: rel("Music"),
            use_path: true,
            accepted_file_types: exts(&[
                "mp3", "wav", "aac", "flac", "ogg", "aiff", "wma", "m4a",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
        Category {
            id: 4,
            name: "Pictures".to_string(),
            icon: "picture".to_string(),
            path: rel("Pictures"),
            use_path: true,
            accepted_file_types: exts(&[
                "jpg", "jpeg", "png", "gif", "bmp", "tiff", "tif", "svg", "webp", "heic",
                "ico", "raw", "psd",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
        Category {
            id: 5,
            name: "Documents".to_string(),
            icon: "document".to_string(),
            path: rel("Documents"),
            use_path: true,
            accepted_file_types: exts(&[
                "doc", "docx", "pdf", "txt", "rtf", "odt", "xls", "xlsx", "ppt", "pptx", "csv",
                "epub", "pages",
            ]),
            accepted_url_patterns: Vec::new(),
            items: Vec::new(),
        },
    ]
}

/// Compiled into `strip_path_prefix` to match Windows path case rules while
/// keeping Unix comparisons exact.
fn path_components_equal(a: Component<'_>, b: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str()
            .to_string_lossy()
            .to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn strip_path_prefix(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut path_components = path.components();
    for root_component in root.components() {
        let path_component = path_components.next()?;
        if !path_components_equal(path_component, root_component) {
            return None;
        }
    }
    let mut relative = PathBuf::new();
    for component in path_components {
        relative.push(component.as_os_str());
    }
    Some(relative)
}

/// Rebases `path` onto `current_root` when it is inside `previous_root`.
///
/// The check is component-aware (so `...\ABDM-old` does not match `...\ABDM`)
/// and case-insensitive on Windows. Returns `None` when the path is outside the
/// previous root or would not change.
pub fn rebase_path_from_prefix(
    path: &str,
    previous_root: &str,
    current_root: &str,
) -> Option<String> {
    let previous_root = previous_root.trim();
    let current_root = current_root.trim();
    let path = path.trim();
    if previous_root.is_empty() || current_root.is_empty() || path.is_empty() {
        return None;
    }
    let relative = strip_path_prefix(Path::new(path), Path::new(previous_root))?;
    let mut rebased = PathBuf::from(current_root);
    if !relative.as_os_str().is_empty() {
        rebased.push(relative);
    }
    let rebased = rebased.to_string_lossy().into_owned();
    (rebased != path).then_some(rebased)
}

/// Moves every category whose folder is inside `previous_root` to the
/// corresponding subfolder under `current_root`, returning the changed count.
/// Category folders outside the previous root are left untouched.
pub fn rebase_category_paths(
    categories: &mut [Category],
    previous_root: &str,
    current_root: &str,
) -> usize {
    let mut changed = 0;
    for category in categories {
        if let Some(path) = rebase_path_from_prefix(&category.path, previous_root, current_root) {
            category.path = path;
            changed += 1;
        }
    }
    changed
}

/// Same as [`rebase_category_paths`] but only touches the six built-in
/// categories (ids 0..=5), used when repairing legacy paths on startup without
/// overriding user-created categories.
pub fn rebase_default_category_paths(
    categories: &mut [Category],
    previous_root: &str,
    current_root: &str,
) -> usize {
    let mut changed = 0;
    for category in categories.iter_mut().filter(|c| (0..=5).contains(&c.id)) {
        if let Some(path) = rebase_path_from_prefix(&category.path, previous_root, current_root) {
            category.path = path;
            changed += 1;
        }
    }
    changed
}

/// Picks the first matching category based on file name and optional source URL.
/// Categories with explicit filters are preferred over unfiltered catch-all categories.
pub fn auto_categorize<'a>(
    categories: &'a [Category],
    file_name: &str,
    url: Option<&str>,
) -> Option<&'a Category> {
    categories
        .iter()
        .find(|c| {
            c.has_filters()
                && c.accept_file_name(file_name)
                && url.map_or(!c.has_url_patterns(), |u| c.accept_url(u))
        })
}
