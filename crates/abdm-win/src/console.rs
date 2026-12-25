//! Console attachment for GUI-subsystem release builds.
//!
//! Release binaries use the Windows GUI subsystem (`windows_subsystem =
//! "windows"`) so launching the app never creates a console window. CLI
//! subcommands still need their parent terminal: when the process was started
//! from `cmd.exe` / PowerShell, [`attach_parent_console`] re-attaches to that
//! console so `println!`/clap output stays visible. Launching from Explorer
//! (no parent console) stays silent.
//!
//! `AttachConsole` replaces a GUI process's standard handles with the console
//! handles. If stdin/stdout/stderr were redirected to pipes or files (Native
//! Messaging host launched through a `.cmd` wrapper, `> file`, pipelines),
//! attaching would silently discard those redirections — [`attach_parent_console`]
//! therefore leaves them untouched.

/// Returns `true` if any standard handle is already a valid redirected handle
/// (pipe/file), meaning `AttachConsole` must not replace it with console handles.
#[cfg(windows)]
fn has_redirected_standard_handle() -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .into_iter()
        .any(|std_handle| {
            // SAFETY: both calls are simple kernel32 queries without pointer
            // dereferences; failure yields NULL/INVALID_HANDLE_VALUE or
            // FILE_TYPE_UNKNOWN.
            let handle = unsafe { GetStdHandle(std_handle) };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return false;
            }
            unsafe { GetFileType(handle) != FILE_TYPE_UNKNOWN }
        })
}

/// Attach to the parent process's console, if there is one.
///
/// Returns `true` when the process is now attached to a console. This is a
/// no-op returning `false` on non-Windows targets or when a standard handle is
/// redirected.
#[cfg(windows)]
pub fn attach_parent_console() -> bool {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    if has_redirected_standard_handle() {
        return false;
    }
    // SAFETY: AttachConsole only associates the calling process with the
    // parent's console; failure (e.g. no parent console or already attached)
    // simply returns 0.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

#[cfg(not(windows))]
pub fn attach_parent_console() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn attach_parent_console_is_safe_to_call() {
        // Test runners launched from a terminal may already own a console;
        // either outcome is fine as long as it never panics.
        let _ = attach_parent_console();
        let _ = attach_parent_console();
    }
}
