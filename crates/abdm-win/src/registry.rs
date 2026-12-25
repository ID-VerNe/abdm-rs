//! Safe Windows Registry helpers wrapping `winreg`.
//!
//! Reusable by other workspace crates (e.g. `abdm-bridge` for browser
//! NativeMessagingHosts registration).

use crate::error::{WinError, WinResult};

/// Supported Windows Registry root hives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegRoot {
    CurrentUser,
    LocalMachine,
    ClassesRoot,
    Users,
    CurrentConfig,
}

impl RegRoot {
    /// Parse a registry root alias (case-insensitive), matching ABDownloadManager's
    /// `WindowsRegistry.kt` naming.
    pub fn parse(name: &str) -> WinResult<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "HKCU" | "HKEY_CURRENT_USER" => Ok(Self::CurrentUser),
            "HKLM" | "HKEY_LOCAL_MACHINE" => Ok(Self::LocalMachine),
            "HKCR" | "HKEY_CLASSES_ROOT" => Ok(Self::ClassesRoot),
            "HKU" | "HKEY_USERS" => Ok(Self::Users),
            "HKCC" | "HKEY_CURRENT_CONFIG" => Ok(Self::CurrentConfig),
            other => Err(WinError::InvalidArgument(format!(
                "Unknown registry root: {other}"
            ))),
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::CurrentUser => "HKCU",
            Self::LocalMachine => "HKLM",
            Self::ClassesRoot => "HKCR",
            Self::Users => "HKU",
            Self::CurrentConfig => "HKCC",
        }
    }

    #[cfg(windows)]
    fn as_hkey(self) -> winreg::HKEY {
        match self {
            Self::CurrentUser => winreg::enums::HKEY_CURRENT_USER,
            Self::LocalMachine => winreg::enums::HKEY_LOCAL_MACHINE,
            Self::ClassesRoot => winreg::enums::HKEY_CLASSES_ROOT,
            Self::Users => winreg::enums::HKEY_USERS,
            Self::CurrentConfig => winreg::enums::HKEY_CURRENT_CONFIG,
        }
    }
}

/// Split a full registry path (e.g. `HKCU\Software\MyApp` or
/// `HKEY_CURRENT_USER/Software/MyApp`) into `(RegRoot, subkey)`.
pub fn split_registry_path(path: &str) -> WinResult<(RegRoot, String)> {
    let normalized = path.replace('/', "\\");
    let Some(index) = normalized.find('\\') else {
        return Err(WinError::InvalidArgument(format!(
            "Registry path must include root key: {path}"
        )));
    };
    let root = RegRoot::parse(&normalized[..index])?;
    let subkey = normalized[index + 1..].trim_matches('\\').to_string();
    if subkey.is_empty() {
        return Err(WinError::InvalidArgument(format!(
            "Registry subkey path must not be empty: {path}"
        )));
    }
    Ok((root, subkey))
}

/// Set a `REG_SZ` string value. Pass `name = None` (or `Some("")`) to set the
/// key's `(Default)` value. Missing intermediate keys are created.
pub fn set_string(root: RegRoot, subkey: &str, name: Option<&str>, value: &str) -> WinResult<()> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let (key, _) = root_key
            .create_subkey(subkey)
            .map_err(|source| WinError::Registry {
                path: full.clone(),
                source,
            })?;
        key.set_value(name.unwrap_or(""), &value)
            .map_err(|source| WinError::Registry { path: full, source })?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey, name, value);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Read a `REG_SZ` / `REG_EXPAND_SZ` string value. Returns `Ok(None)` if the
/// key or value does not exist.
pub fn get_string(root: RegRoot, subkey: &str, name: Option<&str>) -> WinResult<Option<String>> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let key = match root_key.open_subkey(subkey) {
            Ok(k) => k,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(WinError::Registry { path: full, source }),
        };
        match key.get_value::<String, _>(name.unwrap_or("")) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(source) => Err(WinError::Registry { path: full, source }),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey, name);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Set a `REG_DWORD` (`u32`) value. Missing intermediate keys are created.
pub fn set_u32(root: RegRoot, subkey: &str, name: &str, value: u32) -> WinResult<()> {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let (key, _) = root_key
            .create_subkey(subkey)
            .map_err(|source| WinError::Registry {
                path: full.clone(),
                source,
            })?;
        key.set_value(name, &value)
            .map_err(|source| WinError::Registry { path: full, source })?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey, name, value);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Read a `REG_DWORD` (`u32`) value. Returns `Ok(None)` if the key or value
/// does not exist.
pub fn get_u32(root: RegRoot, subkey: &str, name: &str) -> WinResult<Option<u32>> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let key = match root_key.open_subkey(subkey) {
            Ok(k) => k,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(WinError::Registry { path: full, source }),
        };
        match key.get_value::<u32, _>(name) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(source) => Err(WinError::Registry { path: full, source }),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey, name);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Delete a named value (or the `(Default)` value if `name` is `None`).
/// Returns `Ok(true)` if deleted, `Ok(false)` if the key or value did not exist.
pub fn delete_value(root: RegRoot, subkey: &str, name: Option<&str>) -> WinResult<bool> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::enums::KEY_SET_VALUE;
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let key = match root_key.open_subkey_with_flags(subkey, KEY_SET_VALUE) {
            Ok(k) => k,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(source) => return Err(WinError::Registry { path: full, source }),
        };
        match key.delete_value(name.unwrap_or("")) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(source) => Err(WinError::Registry { path: full, source }),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey, name);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Recursively delete a registry key and all of its subkeys.
/// Returns `Ok(true)` if deleted, `Ok(false)` if the key did not exist.
pub fn delete_key_tree(root: RegRoot, subkey: &str) -> WinResult<bool> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        match root_key.delete_subkey_all(subkey) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(source) => Err(WinError::Registry { path: full, source }),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Check whether a registry key exists.
pub fn key_exists(root: RegRoot, subkey: &str) -> bool {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        RegKey::predef(root.as_hkey()).open_subkey(subkey).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey);
        false
    }
}

/// List direct child subkey names under `subkey`. Returns empty vector if missing.
pub fn list_subkeys(root: RegRoot, subkey: &str) -> WinResult<Vec<String>> {
    #[cfg(windows)]
    {
        use std::io::ErrorKind;
        use winreg::RegKey;
        let full = format!("{}\\{}", root.short_name(), subkey);
        let root_key = RegKey::predef(root.as_hkey());
        let key = match root_key.open_subkey(subkey) {
            Ok(k) => k,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(WinError::Registry { path: full, source }),
        };
        let mut names = Vec::new();
        for item in key.enum_keys() {
            names.push(item.map_err(|source| WinError::Registry {
                path: full.clone(),
                source,
            })?);
        }
        Ok(names)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, subkey);
        Err(WinError::UnsupportedPlatform)
    }
}

/// Set a `REG_SZ` value using a full path (e.g. `HKCU\Software\MyApp`).
pub fn set_value_at_path(path: &str, name: Option<&str>, value: &str) -> WinResult<()> {
    let (root, subkey) = split_registry_path(path)?;
    set_string(root, &subkey, name, value)
}

/// Read a `REG_SZ` value using a full path.
pub fn get_value_at_path(path: &str, name: Option<&str>) -> WinResult<Option<String>> {
    let (root, subkey) = split_registry_path(path)?;
    get_string(root, &subkey, name)
}

/// Delete a named value using a full path.
pub fn remove_value_at_path(path: &str, name: Option<&str>) -> WinResult<bool> {
    let (root, subkey) = split_registry_path(path)?;
    delete_value(root, &subkey, name)
}

/// Recursively delete a registry key using a full path.
pub fn remove_path(path: &str) -> WinResult<bool> {
    let (root, subkey) = split_registry_path(path)?;
    delete_key_tree(root, &subkey)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_registry_paths() {
        let (root, sub) = split_registry_path(r"HKCU\Software\ABDM\Test").unwrap();
        assert_eq!(root, RegRoot::CurrentUser);
        assert_eq!(sub, r"Software\ABDM\Test");

        let (root, sub) = split_registry_path("HKEY_CURRENT_USER/Software/ABDM/Test").unwrap();
        assert_eq!(root, RegRoot::CurrentUser);
        assert_eq!(sub, r"Software\ABDM\Test");

        assert!(split_registry_path("INVALID").is_err());
        assert!(split_registry_path(r"NOPE\Software").is_err());
        assert!(split_registry_path(r"HKCU\").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn isolated_registry_round_trip() {
        let root_subkey = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        let child_subkey = format!(r"{root_subkey}\Child");
        let full_child = format!(r"HKCU\{child_subkey}");

        // Ensure cleanup even on panic via Drop guard.
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = delete_key_tree(RegRoot::CurrentUser, &self.0);
            }
        }
        let _cleanup = Cleanup(root_subkey.clone());

        assert!(!key_exists(RegRoot::CurrentUser, &root_subkey));
        assert_eq!(
            get_string(RegRoot::CurrentUser, &child_subkey, None).unwrap(),
            None
        );

        set_value_at_path(&full_child, None, "default-val").unwrap();
        set_value_at_path(&full_child, Some("Greeting"), "你好世界").unwrap();
        set_u32(RegRoot::CurrentUser, &child_subkey, "Enabled", 1).unwrap();

        assert!(key_exists(RegRoot::CurrentUser, &child_subkey));
        assert_eq!(
            get_value_at_path(&full_child, None).unwrap().as_deref(),
            Some("default-val")
        );
        assert_eq!(
            get_value_at_path(&full_child, Some("Greeting"))
                .unwrap()
                .as_deref(),
            Some("你好世界")
        );
        assert_eq!(
            get_u32(RegRoot::CurrentUser, &child_subkey, "Enabled").unwrap(),
            Some(1)
        );
        assert_eq!(
            list_subkeys(RegRoot::CurrentUser, &root_subkey).unwrap(),
            vec!["Child".to_string()]
        );

        assert!(remove_value_at_path(&full_child, Some("Greeting")).unwrap());
        assert!(!remove_value_at_path(&full_child, Some("Greeting")).unwrap());
        assert_eq!(
            get_value_at_path(&full_child, Some("Greeting")).unwrap(),
            None
        );

        assert!(delete_key_tree(RegRoot::CurrentUser, &root_subkey).unwrap());
        assert!(!delete_key_tree(RegRoot::CurrentUser, &root_subkey).unwrap());
        assert!(!key_exists(RegRoot::CurrentUser, &root_subkey));
    }
}
