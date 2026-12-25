//! Console attachment for GUI-subsystem release builds.
//!
//! Release binaries use the Windows GUI subsystem (`windows_subsystem =
//! "windows"`) so launching the app never creates a console window. CLI
//! subcommands still need their parent terminal: when the process was started
//! from `cmd.exe` / PowerShell, [`attach_parent_console`] re-attaches to that
//! console so `println!`/clap output stays visible. Launching from Explorer
//! (no parent console) and redirected stdout pipes used by the browser
//! extension / Native Messaging host are left untouched.

/// Attach to the parent process's console, if there is one.
///
/// Returns `true` when the process is now attached to a console. This is a
/// no-op returning `false` on non-Windows targets.
#[cfg(windows)]
pub fn attach_parent_console() -> bool {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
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
