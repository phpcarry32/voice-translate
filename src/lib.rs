//! Voice Translate: speak, and the text appears in the app you were using.

pub mod cdp;
#[cfg(any(windows, target_os = "macos"))]
pub mod chrome;
#[cfg(any(windows, target_os = "macos"))]
pub mod engine;
pub mod hotkey;
pub mod layout;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod mode;
pub mod page;
pub mod settings;
pub mod settle;
pub mod state;
pub mod ui;
pub mod update;
pub mod version;
#[cfg(windows)]
pub mod win;
