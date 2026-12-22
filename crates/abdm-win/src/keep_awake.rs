//! Windows sleep inhibition guard backed by `SetThreadExecutionState`.
//!
//! Because `SetThreadExecutionState` is scoped to the calling thread,
//! [`KeepAwakeGuard`] runs the set/reset calls on a dedicated thread so the
//! guard is `Send + Sync` and reliably releases sleep inhibition on `Drop`
//! regardless of which thread drops it.

use std::sync::mpsc;
use std::thread::JoinHandle;

use crate::error::{WinError, WinResult};

/// RAII guard preventing Windows from entering sleep while alive.
pub struct KeepAwakeGuard {
    stop_tx: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl KeepAwakeGuard {
    /// Prevent system sleep (display may still turn off).
    pub fn new() -> WinResult<Self> {
        Self::new_with_display(false)
    }

    /// Prevent system sleep, optionally keeping the display awake as well.
    pub fn new_with_display(keep_display_on: bool) -> WinResult<Self> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{
                SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
            };

            let mut flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
            if keep_display_on {
                flags |= ES_DISPLAY_REQUIRED;
            }

            let (ready_tx, ready_rx) = mpsc::sync_channel::<WinResult<()>>(1);
            let (stop_tx, stop_rx) = mpsc::channel::<()>();

            let handle = std::thread::Builder::new()
                .name("abdm-keep-awake".into())
                .spawn(move || {
                    let prev = unsafe { SetThreadExecutionState(flags) };
                    if prev == 0 {
                        let _ = ready_tx.send(Err(WinError::from_code(
                            "SetThreadExecutionState",
                            0,
                        )));
                        return;
                    }
                    let _ = ready_tx.send(Ok(()));
                    // Wait until dropped.
                    let _ = stop_rx.recv();
                    unsafe {
                        SetThreadExecutionState(ES_CONTINUOUS);
                    }
                })?;

            match ready_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    stop_tx: Some(stop_tx),
                    thread: Some(handle),
                }),
                Ok(Err(e)) => {
                    let _ = handle.join();
                    Err(e)
                }
                Err(_) => {
                    let _ = handle.join();
                    Err(WinError::Win32 {
                        api: "SetThreadExecutionState",
                        code: 0,
                        message: "keep-awake worker thread terminated unexpectedly".into(),
                    })
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = keep_display_on;
            Err(WinError::UnsupportedPlatform)
        }
    }

    /// Return `true` while the guard thread is active.
    pub fn is_active(&self) -> bool {
        self.thread.is_some()
    }

    /// Explicitly release sleep inhibition and join the background thread.
    pub fn release(mut self) {
        self.release_inner();
    }

    fn release_inner(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for KeepAwakeGuard {
    fn drop(&mut self) {
        self.release_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn keep_awake_guard_acquires_and_drops_cleanly() {
        let guard = KeepAwakeGuard::new().unwrap();
        assert!(guard.is_active());
        // Drop on another thread to verify Send safety.
        std::thread::spawn(move || {
            guard.release();
        })
        .join()
        .unwrap();
    }
}
