//! Windows platform APIs for ABDM-rs.

pub mod appearance;
pub mod audio;
pub mod clipboard;
pub mod console;
pub mod deeplink;
pub mod error;
pub mod keep_awake;
pub mod power;
pub mod proxy;
pub mod registry;
pub mod shell;
pub mod single_instance;
pub mod sparse_file;
pub mod startup;
pub mod taskbar;
pub mod tray;
pub mod window_icon;

pub use audio::SoundEvent;
pub use error::{WinError, WinResult};
pub use keep_awake::KeepAwakeGuard;
pub use power::SystemPowerAction;
pub use proxy::SystemProxySettings;
pub use registry::RegRoot;
pub use shell::DiskSpaceInfo;
pub use single_instance::SingleInstanceGuard;
pub use tray::{
    TrayCommand, TrayIcon, TrayLabels, TrayMenuState, TrayNotificationOptions,
    TrayNotificationSeverity,
};
