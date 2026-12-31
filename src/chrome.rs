//! Finding, starting and stopping the user's installed Chrome.

use std::{
    io::{Read, Write},
    path::Path,
};

/// A running Chrome with its debugging pipe.
pub struct Launched {
    pub to_chrome: Box<dyn Write + Send>,
    pub from_chrome: Box<dyn Read + Send>,
    pub process: Box<dyn Process>,
}

pub trait Process: Send {
    /// Moves the window out of sight without hiding it from the page.
    fn park(&mut self);
    /// Brings the window in front of the user.
    fn reveal(&mut self);
    /// Waits a moment for a clean exit, then ends the process we started.
    fn finish(&mut self);
}

pub fn arguments(profile: &Path, url: &str) -> Vec<String> {
    let mut args: Vec<String> = vec![
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--lang=en-US".into(),
        "--window-size=900,700".into(),
        // The window is kept out of sight, so Chrome must not put it to sleep.
        "--window-position=-20000,0".into(),
        "--disable-backgrounding-occluded-windows".into(),
        "--disable-renderer-backgrounding".into(),
        "--disable-background-timer-throttling".into(),
        // Do not stay in the notification area after the window closes.
        "--disable-background-mode".into(),
    ];
    if cfg!(target_os = "macos") {
        // A window made at the start would take the focus. The engine opens
        // one in the background instead.
        args.push("--no-startup-window".into());
        // No search for TV sets, which macOS would ask the user about.
        args.push("--disable-features=MediaRouter".into());
    } else {
        args.push(format!("--app={url}"));
    }
    args
}

#[cfg(target_os = "macos")]
pub use crate::mac::browser::{find, launch};
#[cfg(windows)]
pub use crate::win::browser::{find, launch};
