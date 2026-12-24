//! Shared Windows `HKCU` registry helpers for browser integration setup.

use crate::error::Result;

#[cfg(windows)]
fn registry_error(subkey: &str, source: std::io::Error) -> crate::error::BridgeError {
    crate::error::BridgeError::Registry {
        path: format!(r"HKCU\{subkey}"),
        source,
    }
}

#[cfg(windows)]
pub(super) fn set_hkcu_string_value(
    subkey: &str,
    value_name: &str,
    value: &str,
) -> Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _disp) = hkcu
        .create_subkey(subkey)
        .map_err(|source| registry_error(subkey, source))?;
    key.set_value(value_name, &value)
        .map_err(|source| registry_error(subkey, source))
}

#[cfg(windows)]
pub(super) fn get_hkcu_string_value(subkey: &str, value_name: &str) -> Result<Option<String>> {
    use std::io::ErrorKind;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey(subkey) {
        Ok(k) => k,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(registry_error(subkey, source)),
    };
    match key.get_value::<String, _>(value_name) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(source) => Err(registry_error(subkey, source)),
    }
}

#[cfg(windows)]
pub(super) fn delete_hkcu_key(subkey: &str) -> Result<()> {
    use std::io::ErrorKind;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.delete_subkey_all(subkey) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(registry_error(subkey, source)),
    }
}

#[cfg(not(windows))]
pub(super) fn set_hkcu_string_value(
    _subkey: &str,
    _value_name: &str,
    _value: &str,
) -> Result<()> {
    Err(crate::error::BridgeError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub(super) fn get_hkcu_string_value(
    _subkey: &str,
    _value_name: &str,
) -> Result<Option<String>> {
    Err(crate::error::BridgeError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub(super) fn delete_hkcu_key(_subkey: &str) -> Result<()> {
    Err(crate::error::BridgeError::UnsupportedPlatform)
}