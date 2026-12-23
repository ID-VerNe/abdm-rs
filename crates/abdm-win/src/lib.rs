//! Windows platform APIs for ABDM-rs.

pub mod appearance;
pub mod clipboard;
pub mod console;
pub mod deeplink;
pub mod error;
pub mod idle_time;
pub mod keep_awake;
pub mod paths;
pub mod proxy;
pub mod registry;
pub mod shell;
pub mod single_instance;
pub mod sparse_file;
pub mod startup;
pub mod taskbar;
pub mod tray;
pub mod window_icon;

pub use error::{WinError, WinResult};
pub use keep_awake::KeepAwakeGuard;
pub use proxy::SystemProxySettings;
pub use registry::RegRoot;
pub use shell::DiskSpaceInfo;
pub use tray::{TrayCommand, TrayIcon, TrayLabels};
pub use single_instance::SingleInstanceGuard;
