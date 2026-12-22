use crate::error::{CoreError, Result};
use crate::utils::numbered_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Behavior when a download target file already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum OnDuplicateStrategy {
    #[default]
    #[serde(alias = "AddNumbered")]
    AddNumber,
    #[serde(alias = "OverrideDownload")]
    Override,
    Abort,
}

/// Resolves the output path given an `OnDuplicateStrategy`.
pub fn resolve_duplicate_path(path: &Path, strategy: OnDuplicateStrategy) -> Result<PathBuf> {
    if !path.exists() {
        return Ok(path.to_path_buf());
    }
    match strategy {
        OnDuplicateStrategy::AddNumber => Ok(numbered_path(path)),
        OnDuplicateStrategy::Override => Ok(path.to_path_buf()),
        OnDuplicateStrategy::Abort => Err(CoreError::DuplicateTarget(path.display().to_string())),
    }
}
