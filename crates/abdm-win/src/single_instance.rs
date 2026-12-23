//! Windows named mutex single-instance lock (`CreateMutexW`) and the named
//! wake event used by secondary launches to restore the primary window.

use std::time::{Duration, Instant};

use crate::error::{WinError, WinResult};

fn normalize_kernel_object_name(name: &str) -> WinResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(WinError::InvalidArgument(
            "Mutex name must not be empty".into(),
        ));
    }
    if let Some(rest) = trimmed
        .strip_prefix(r"Local\")
        .or_else(|| trimmed.strip_prefix(r"Global\"))
    {
        if rest.is_empty() || rest.contains('\\') {
            return Err(WinError::InvalidArgument(format!(
                "Invalid mutex name: {name}"
            )));
        }
        return Ok(trimmed.to_string());
    }
    if trimmed.contains('\\') {
        return Err(WinError::InvalidArgument(format!(
            "Mutex name must not contain backslashes: {name}"
        )));
    }
    Ok(format!(r"Local\{trimmed}"))
}

/// Normalize a mutex name into the current session namespace (`Local\...`)
/// unless an explicit `Local\` or `Global\` prefix was supplied.
pub fn normalize_mutex_name(name: &str) -> WinResult<String> {
    normalize_kernel_object_name(name)
}

/// RAII guard owning a Windows named mutex handle.
///
/// The mutex is released automatically when dropped.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    name: String,
}

// A Win32 mutex HANDLE created without ownership can be closed from any thread.
#[cfg(windows)]
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Acquire a named single-instance mutex, returning
    /// [`WinError::AlreadyRunning`] if another instance already holds it.
    pub fn acquire(name: &str) -> WinResult<Self> {
        let normalized = normalize_mutex_name(name)?;
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{
                CloseHandle, GetLastError, ERROR_ALREADY_EXISTS,
            };
            use windows_sys::Win32::System::Threading::CreateMutexW;

            let wide = crate::error::to_wide_null(&normalized);
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(WinError::from_last_error("CreateMutexW"));
            }
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe { CloseHandle(handle) };
                return Err(WinError::AlreadyRunning);
            }
            Ok(Self {
                handle,
                name: normalized,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = normalized;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Try to acquire a named single-instance mutex.
    /// Returns `Ok(None)` if another instance already holds it.
    pub fn try_acquire(name: &str) -> WinResult<Option<Self>> {
        match Self::acquire(name) {
            Ok(guard) => Ok(Some(guard)),
            Err(WinError::AlreadyRunning) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Return the normalized Win32 mutex name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

/// Check whether another instance currently holds the named mutex.
pub fn is_another_instance_running(name: &str) -> WinResult<bool> {
    let normalized = normalize_mutex_name(name)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND,
        };
        use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
        use windows_sys::Win32::System::Threading::OpenMutexW;

        let wide = crate::error::to_wide_null(&normalized);
        let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide.as_ptr()) };
        if handle.is_null() {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND {
                return Ok(false);
            }
            return Err(WinError::from_code("OpenMutexW", err));
        }
        unsafe { CloseHandle(handle) };
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let _ = normalized;
        Err(WinError::UnsupportedPlatform)
    }
}

/// Named auto-reset event used by a secondary launch to ask the running
/// primary instance to restore/focus its main window.
pub struct WakeEvent {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    name: String,
}

#[cfg(windows)]
unsafe impl Send for WakeEvent {}

impl WakeEvent {
    /// Create the named wake event (primary instance). If a stale event
    /// exists from an unclean shutdown, creating it yields a fresh handle;
    /// callers only create this while holding the single-instance mutex.
    pub fn create(name: &str) -> WinResult<Self> {
        let normalized = normalize_kernel_object_name(name)?;
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::CreateEventW;

            let wide = crate::error::to_wide_null(&normalized);
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(WinError::from_last_error("CreateEventW"));
            }
            Ok(Self {
                handle,
                name: normalized,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = normalized;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Open an existing wake event; returns `Ok(None)` when the primary has
    /// not created it (yet or anymore).
    pub fn open(name: &str) -> WinResult<Option<Self>> {
        let normalized = normalize_kernel_object_name(name)?;
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND};
            use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
            use windows_sys::Win32::System::Threading::{OpenEventW, EVENT_MODIFY_STATE};

            let wide = crate::error::to_wide_null(&normalized);
            let handle = unsafe {
                OpenEventW(
                    SYNCHRONIZE | EVENT_MODIFY_STATE,
                    0,
                    wide.as_ptr(),
                )
            };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                if err == ERROR_FILE_NOT_FOUND {
                    return Ok(None);
                }
                return Err(WinError::from_code("OpenEventW", err));
            }
            Ok(Some(Self {
                handle,
                name: normalized,
            }))
        }
        #[cfg(not(windows))]
        {
            let _ = normalized;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Return the normalized Win32 event name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Signal the event; an auto-reset event wakes exactly one wait.
    pub fn notify(&self) -> WinResult<()> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::SetEvent;
            let ok = unsafe { SetEvent(self.handle) };
            if ok == 0 {
                return Err(WinError::from_last_error("SetEvent"));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = &self.name;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Wait up to `timeout` for a wake signal; returns `true` when signaled
    /// (auto-reset consumes the signal).
    pub fn wait_timeout(&self, timeout: Duration) -> WinResult<bool> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
            use windows_sys::Win32::System::Threading::WaitForSingleObject;

            let millis = timeout.as_millis().min(u32::MAX as u128) as u32;
            let res = unsafe { WaitForSingleObject(self.handle, millis) };
            if res == WAIT_OBJECT_0 {
                Ok(true)
            } else if res == WAIT_TIMEOUT {
                Ok(false)
            } else {
                Err(WinError::from_last_error("WaitForSingleObject"))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = timeout;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Spawn a background thread that invokes `on_wake` whenever the primary
    /// is signaled. The returned listener stops the thread and closes the
    /// event handles when dropped.
    pub fn start_listener<F>(self, on_wake: F) -> WinResult<WakeListener>
    where
        F: Fn() + Send + 'static,
    {
        #[cfg(windows)]
        {
            use std::thread;
            use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
            use windows_sys::Win32::System::Threading::{
                CreateEventW, WaitForMultipleObjects,
            };

            let stop_handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if stop_handle.is_null() {
                let err = WinError::from_last_error("CreateEventW");
                // `self` drops here and closes the wake handle.
                return Err(err);
            }
            let wake = self.handle as usize;
            let stop = stop_handle as usize;
            let join = thread::Builder::new()
                .name("abdm-wake-listener".into())
                .spawn(move || {
                    use windows_sys::Win32::Foundation::HANDLE;
                    let handles: [HANDLE; 2] = [wake as HANDLE, stop as HANDLE];
                    loop {
                        let res = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) };
                        if res == WAIT_OBJECT_0 {
                            on_wake();
                        } else {
                            // Stop event, WAIT_FAILED or abandoned wait: exit.
                            break;
                        }
                    }
                });
            let join = match join {
                Ok(j) => j,
                Err(e) => {
                    unsafe {
                        CloseHandle(stop_handle);
                    }
                    return Err(WinError::Io(e));
                }
            };
            // Move ownership of self.handle to the listener; prevent self's
            // drop from closing it while the thread is still running.
            std::mem::forget(self);
            Ok(WakeListener {
                wake_handle: wake as windows_sys::Win32::Foundation::HANDLE,
                stop_handle,
                join: Some(join),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = self;
            let _ = on_wake;
            Err(WinError::UnsupportedPlatform)
        }
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

/// Owns the wake-listener thread and its Win32 event handles.
pub struct WakeListener {
    #[cfg(windows)]
    wake_handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    stop_handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for WakeListener {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Threading::SetEvent;
            if !self.stop_handle.is_null() {
                SetEvent(self.stop_handle);
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            if !self.wake_handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.wake_handle);
            }
            if !self.stop_handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.stop_handle);
            }
        }
    }
}

/// Secondary-instance helper: open the primary's wake event (retrying briefly
/// while the primary is still starting) and signal it. Returns `Ok(false)`
/// when no listener became available within `timeout`.
pub fn signal_wake(name: &str, timeout: Duration) -> WinResult<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(event) = WakeEvent::open(name)? {
            event.notify()?;
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_name_normalization() {
        assert_eq!(
            normalize_mutex_name("ABDM-rs").unwrap(),
            r"Local\ABDM-rs"
        );
        assert_eq!(
            normalize_mutex_name(r"Global\ABDM-rs").unwrap(),
            r"Global\ABDM-rs"
        );
        assert!(normalize_mutex_name("").is_err());
        assert!(normalize_mutex_name(r"bad\name").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn single_instance_mutex_lifecycle() {
        let name = format!("ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        assert!(!is_another_instance_running(&name).unwrap());

        let guard = SingleInstanceGuard::acquire(&name).unwrap();
        assert!(is_another_instance_running(&name).unwrap());
        assert!(matches!(
            SingleInstanceGuard::acquire(&name),
            Err(WinError::AlreadyRunning)
        ));
        assert!(SingleInstanceGuard::try_acquire(&name).unwrap().is_none());

        drop(guard);
        assert!(!is_another_instance_running(&name).unwrap());

        let guard2 = SingleInstanceGuard::try_acquire(&name).unwrap();
        assert!(guard2.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn wake_event_roundtrip_and_auto_reset() {
        let name = format!(r"Local\ABDM-rs-Wake-Test-{}", uuid::Uuid::new_v4());
        assert!(WakeEvent::open(&name).unwrap().is_none());

        let event = WakeEvent::create(&name).unwrap();
        assert!(!event.wait_timeout(Duration::from_millis(5)).unwrap());

        let sender = WakeEvent::open(&name).unwrap().unwrap();
        sender.notify().unwrap();
        assert!(event.wait_timeout(Duration::from_secs(1)).unwrap());
        // Auto-reset: a single notify wakes only one wait.
        assert!(!event.wait_timeout(Duration::from_millis(5)).unwrap());

        assert!(!signal_wake(
            &format!("ABDM-rs-Wake-Missing-{}", uuid::Uuid::new_v4()),
            Duration::from_millis(30)
        )
        .unwrap());
        assert!(signal_wake(&name, Duration::from_millis(50)).unwrap());
        assert!(event.wait_timeout(Duration::from_secs(1)).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn wake_listener_invokes_callback_and_stops_cleanly() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let name = format!("ABDM-rs-Wake-Listener-{}", uuid::Uuid::new_v4());
        let event = WakeEvent::create(&name).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hit_counter = Arc::clone(&hits);
        let listener = event
            .start_listener(move || {
                hit_counter.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();

        assert!(signal_wake(&name, Duration::from_secs(1)).unwrap());
        let deadline = Instant::now() + Duration::from_secs(2);
        while hits.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        drop(listener);
        // The named wake event is closed once the listener is dropped.
        assert!(WakeEvent::open(&name).unwrap().is_none());
    }
}
