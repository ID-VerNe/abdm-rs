use std::path::{Component, Path, PathBuf};

/// Canonical placeholder used to store paths inside the user's home directory.
pub const HOME_PATH_TOKEN: &str = "$HOME";

/// Canonical placeholder used to store paths inside the user's default
/// Downloads folder (the Windows known folder or XDG download directory).
pub const DOWNLOADS_PATH_TOKEN: &str = "$DOWNLOAD";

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

fn downloads_directory() -> Option<PathBuf> {
    dirs::download_dir()
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| home_directory().map(|home| home.join("Downloads")))
}

fn strip_named_token<'a>(input: &'a str, token: &str) -> Option<&'a str> {
    let head = input.get(..token.len())?;
    if !head.eq_ignore_ascii_case(token) {
        return None;
    }
    let rest = &input[token.len()..];
    if rest.is_empty() || rest.starts_with(['/', '\\']) {
        Some(rest.trim_start_matches(['/', '\\']))
    } else {
        None
    }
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
    [
        "${HOME}",
        "$HOME",
        "${USERPROFILE}",
        "$USERPROFILE",
        "%USERPROFILE%",
    ]
    .iter()
    .find_map(|token| strip_named_token(input, token))
}

fn strip_downloads_token(input: &str) -> Option<&str> {
    ["${DOWNLOAD}", "$DOWNLOAD", "${DOWNLOADS}", "$DOWNLOADS"]
        .iter()
        .find_map(|token| strip_named_token(input, token))
}

fn join_under(base: PathBuf, rest: &str) -> String {
    let mut expanded = base;
    for part in rest.split(['/', '\\']).filter(|part| !part.is_empty()) {
        expanded.push(part);
    }
    expanded.to_string_lossy().into_owned()
}

/// Expands a leading `$HOME`, `${HOME}`, `~`, `$USERPROFILE`,
/// `%USERPROFILE%`, `$DOWNLOAD` or `$DOWNLOADS` path token into an absolute
/// path. Inputs without a leading token are returned trimmed and otherwise
/// unchanged.
pub fn expand_path_vars(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = strip_home_token(trimmed) {
        return home_directory()
            .map(|home| join_under(home, rest))
            .unwrap_or_else(|| trimmed.to_string());
    }
    if let Some(rest) = strip_downloads_token(trimmed) {
        return downloads_directory()
            .map(|downloads| join_under(downloads, rest))
            .unwrap_or_else(|| trimmed.to_string());
    }
    trimmed.to_string()
}

fn contract_under(raw: &str, base: &Path, token: &str) -> Option<String> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return None;
    }
    let relative = strip_path_prefix(path, base)?;
    let mut contracted = PathBuf::from(token);
    for component in relative.components() {
        contracted.push(component.as_os_str());
    }
    Some(contracted.to_string_lossy().into_owned())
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
    contract_under(trimmed, &home, HOME_PATH_TOKEN).unwrap_or_else(|| trimmed.to_string())
}

/// Replaces the user's default Downloads folder prefix with the portable
/// `$DOWNLOAD` token. Paths outside Downloads are returned trimmed and
/// unchanged.
pub fn contract_downloads_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(downloads) = downloads_directory() else {
        return trimmed.to_string();
    };
    contract_under(trimmed, &downloads, DOWNLOADS_PATH_TOKEN)
        .unwrap_or_else(|| trimmed.to_string())
}

/// Canonicalizes user-entered paths for storage: accepts `$home`, `$download`,
/// `~` or absolute paths and yields the portable `$DOWNLOAD\...` form inside
/// the default Downloads folder, `$HOME\...` inside home, and leaves external
/// paths untouched.
pub fn normalize_portable_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let expanded = expand_path_vars(trimmed);
    let downloads = contract_downloads_path(&expanded);
    if downloads != expanded {
        return downloads;
    }
    contract_home_path(&expanded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_portable(token: &str, relative: &str) -> String {
        let mut path = PathBuf::from(token);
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
    fn expands_supported_downloads_tokens() {
        let downloads = downloads_directory().expect("tests require a downloads directory");
        let expected = downloads.join("ABDM").join("Programs");
        for raw in [
            "$DOWNLOAD/ABDM/Programs",
            "$download\\ABDM\\Programs",
            "${DOWNLOAD}/ABDM/Programs",
            "${DOWNLOADS}\\ABDM\\Programs",
            "$DOWNLOADS/ABDM/Programs",
        ] {
            let expanded = expand_path_vars(raw);
            assert_eq!(
                Path::new(&expanded),
                expected,
                "unexpected expansion for {raw}"
            );
        }
        assert_eq!(Path::new(&expand_path_vars("$DOWNLOAD")), downloads);
    }

    #[test]
    fn leaves_non_tokens_and_similar_names_unchanged() {
        for raw in [
            "D:/custom",
            "relative/no/ancestor",
            "$HOME2/Downloads",
            "$DOWNLOAD2/ABDM",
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
        let absolute = home.join("Documents").join("ABDM").join("Programs");
        assert_eq!(
            contract_home_path(&absolute.to_string_lossy()),
            expected_portable(HOME_PATH_TOKEN, "Documents/ABDM/Programs")
        );
        assert_eq!(contract_home_path(&home.to_string_lossy()), HOME_PATH_TOKEN);
        // Already portable and outside-home paths stay untouched.
        assert_eq!(contract_home_path("$HOME/Documents"), "$HOME/Documents");
        assert_eq!(contract_home_path("D:\\Media"), "D:\\Media");
        // A sibling whose name merely shares the home prefix must not contract.
        let sibling = format!("{}-other", home.display());
        assert_eq!(contract_home_path(&sibling), sibling);
    }

    #[test]
    fn contracts_default_downloads_paths() {
        let downloads = downloads_directory().expect("tests require a downloads directory");
        let absolute = downloads.join("ABDM").join("Programs");
        assert_eq!(
            contract_downloads_path(&absolute.to_string_lossy()),
            expected_portable(DOWNLOADS_PATH_TOKEN, "ABDM/Programs")
        );
        assert_eq!(
            contract_downloads_path(&downloads.to_string_lossy()),
            DOWNLOADS_PATH_TOKEN
        );
        assert_eq!(
            contract_downloads_path("$DOWNLOAD/ABDM"),
            "$DOWNLOAD/ABDM"
        );
        assert_eq!(contract_downloads_path("D:\\Media"), "D:\\Media");
        let sibling = format!("{}-other", downloads.display());
        assert_eq!(contract_downloads_path(&sibling), sibling);
    }

    #[test]
    fn normalizes_home_downloads_and_keeps_external_paths() {
        let home = dirs::home_dir().expect("tests require a home directory");
        let absolute = home.join("Documents").join("ABDM");
        let expected = expected_portable(HOME_PATH_TOKEN, "Documents/ABDM");
        assert_eq!(
            normalize_portable_path(&absolute.to_string_lossy()),
            expected
        );
        assert_eq!(normalize_portable_path(" $home/Documents/ABDM "), expected);
        assert_eq!(normalize_portable_path("~\\Documents\\ABDM"), expected);
        assert_eq!(normalize_portable_path("$HOME"), HOME_PATH_TOKEN);

        let downloads = downloads_directory().expect("tests require a downloads directory");
        let expected_downloads = expected_portable(DOWNLOADS_PATH_TOKEN, "ABDM");
        assert_eq!(
            normalize_portable_path(&downloads.join("ABDM").to_string_lossy()),
            expected_downloads
        );
        assert_eq!(
            normalize_portable_path(" $download/ABDM "),
            expected_downloads
        );
        assert_eq!(
            normalize_portable_path("${DOWNLOADS}\\ABDM"),
            expected_downloads
        );
        assert_eq!(
            normalize_portable_path(&downloads.to_string_lossy()),
            DOWNLOADS_PATH_TOKEN
        );

        assert_eq!(normalize_portable_path("D:/custom"), "D:/custom");
        assert_eq!(normalize_portable_path("   "), "");
    }
}
