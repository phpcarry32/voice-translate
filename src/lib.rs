//! Voice Translate: speak, and the text appears in the app you were using.

pub mod cdp;
#[cfg(windows)]
pub mod chrome;
#[cfg(windows)]
pub mod engine;
pub mod hotkey;
pub mod layout;
pub mod mode;
pub mod page;
pub mod settings;
pub mod settle;
pub mod state;
pub mod update;
pub mod version;
#[cfg(windows)]
pub mod win;
