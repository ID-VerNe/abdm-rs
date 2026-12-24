use std::path::{Component, Path, PathBuf};

/// Canonical placeholder used to store paths inside the user's home directory.
pub const HOME_PATH_TOKEN: &str = "$HOME";

fn fs_component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

pub(crate) fn fs_str_eq(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.to_lowercase() == b.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Strips `root` from `path` component-by-component, matching Windows case
/// rules on Windows and exact casing elsewhere.
pub(crate) fn strip_path_prefix(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut path_components = path.components();
    for root_component in root.components() {
        let path_component = path_components.next()?;
        if !fs_component_eq(path_component, root_component) {
            return None;
        }
    }
    let mut relative = PathBuf::new();
    for component in path_components {
        relative.push(component.as_os_str());
    }
    Some(relative)
}

fn home_directory() -> Option<PathBuf> {
    dirs::home_dir().filter(|path| !path.as_os_str().is_empty())
}

fn strip_home_token(input: &str) -> Option<&str> {
    if input == "~" {
        return Some("");
    }
    if let Some(rest) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))
    {
        return Some(rest);
    }
    for token in [
        "${HOME}",
        "$HOME",
        "${USERPROFILE}",
        "$USERPROFILE",
        "%USERPROFILE%",
    ] {
        let Some(head) = input.get(..token.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(token) {
            continue;
        }
        let rest = &input[token.len()..];
        if rest.is_empty() || rest.starts_with(['/', '\\']) {
            return Some(rest.trim_start_matches(['/', '\\']));
        }
    }
    None
}

/// Expands a leading `$HOME`, `${HOME}`, `~`, `$USERPROFILE` or
/// `%USERPROFILE%` path token into an absolute path. Inputs without a leading
/// token are returned trimmed and otherwise unchanged.
pub fn expand_path_vars(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(rest) = strip_home_token(trimmed) else {
        return trimmed.to_string();
    };
    let Some(home) = home_directory() else {
        return trimmed.to_string();
    };
    let mut expanded = home;
    for part in rest.split(['/', '\\']).filter(|part| !part.is_empty()) {
        expanded.push(part);
    }
    expanded.to_string_lossy().into_owned()
}

/// Replaces a home-directory prefix with the portable `$HOME` token.
/// Paths outside the home directory (and already-tokenized paths) are
/// returned trimmed and unchanged.
pub fn contract_home_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(home) = home_directory() else {
        return trimmed.to_string();
    };
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return trimmed.to_string();
    }
    let Some(relative) = strip_path_prefix(path, &home) else {
        return trimmed.to_string();
    };
    let mut contracted = PathBuf::from(HOME_PATH_TOKEN);
    for component in relative.components() {
        contracted.push(component.as_os_str());
    }
    contracted.to_string_lossy().into_owned()
}

/// Canonicalizes user-entered paths for storage: accepts `$home`/`~`/absolute
/// home paths and yields the portable `$HOME\...` form when inside the home
/// directory.
pub fn normalize_portable_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    contract_home_path(&expand_path_vars(trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_portable(relative: &str) -> String {
        let mut path = PathBuf::from(HOME_PATH_TOKEN);
        for part in relative.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
        }
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn expands_supported_home_tokens() {
        let home = dirs::home_dir().expect("tests require a home directory");
        let expected = home.join("Downloads").join("ABDM");
        for raw in [
            "$HOME/Downloads/ABDM",
            "$home\\Downloads/ABDM",
            "${HOME}/Downloads/ABDM",
            "${userprofile}/Downloads/ABDM",
            "%USERPROFILE%\\Downloads\\ABDM",
            "~/Downloads/ABDM",
            "~\\Downloads\\ABDM",
        ] {
            let expanded = expand_path_vars(raw);
            assert_eq!(
                Path::new(&expanded),
                expected,
                "unexpected expansion for {raw}"
            );
        }
        assert_eq!(Path::new(&expand_path_vars("$HOME")), home);
        assert_eq!(Path::new(&expand_path_vars("~")), home);
    }

    #[test]
    fn leaves_non_tokens_and_similar_names_unchanged() {
        for raw in [
            "D:/custom",
            "relative/no/ancestor",
            "$HOME2/Downloads",
            "~other/Downloads",
            "C:/Users/VerNe-other/Downloads",
        ] {
            assert_eq!(expand_path_vars(raw), raw);
        }
        assert_eq!(expand_path_vars("  D:/custom  "), "D:/custom");
        assert_eq!(expand_path_vars("   "), "");
    }

    #[test]
    fn contracts_absolute_home_paths() {
        let home = dirs::home_dir().expect("tests require a home directory");
        let absolute = home.join("Downloads").join("ABDM").join("Programs");
        assert_eq!(
            contract_home_path(&absolute.to_string_lossy()),
            expected_portable("Downloads/ABDM/Programs")
        );
        assert_eq!(contract_home_path(&home.to_string_lossy()), HOME_PATH_TOKEN);
        // Already portable and outside-home paths stay untouched.
        assert_eq!(contract_home_path("$HOME/Downloads"), "$HOME/Downloads");
        assert_eq!(contract_home_path("D:\\Media"), "D:\\Media");
        // A sibling whose name merely shares the home prefix must not contract.
        let sibling = format!("{}-other", home.display());
        assert_eq!(contract_home_path(&sibling), sibling);
    }

    #[test]
    fn normalizes_home_and_keeps_external_paths() {
        let home = dirs::home_dir().expect("tests require a home directory");
        let absolute = home.join("Downloads").join("ABDM");
        let expected = expected_portable("Downloads/ABDM");
        assert_eq!(
            normalize_portable_path(&absolute.to_string_lossy()),
            expected
        );
        assert_eq!(normalize_portable_path(" $home/Downloads/ABDM "), expected);
        assert_eq!(normalize_portable_path("~\\Downloads\\ABDM"), expected);
        assert_eq!(normalize_portable_path("$HOME"), HOME_PATH_TOKEN);
        assert_eq!(normalize_portable_path("D:/custom"), "D:/custom");
        assert_eq!(normalize_portable_path("   "), "");
    }
}
