//! Small helpers: folders, permissions, opening at login.

use objc2_foundation::{NSString, NSURL};
use std::{
    fs::{self, File},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from)
}

pub fn data_dir() -> PathBuf {
    home().join("Library/Application Support/VoiceTranslate")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn chrome_profile() -> PathBuf {
    data_dir().join("Chrome")
}

pub fn open_url(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        objc2_app_kit::NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

/// "Reduce motion" in the system settings.
pub fn reduced_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// The `.app` folder this program runs from.
pub fn bundle() -> Option<PathBuf> {
    bundle_of(&std::env::current_exe().ok()?)
}

fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_owned())
}

/// Removes the answer the user gave to an older version. macOS ties it to the
/// exact program, so it would look switched on without having any effect.
pub fn forget(permission: &str) {
    if bundle().is_some() {
        let _ = std::process::Command::new("/usr/bin/tccutil")
            .args(["reset", permission, "io.github.phpcarry32.voice-translate"])
            .stdout(std::process::Stdio::null())
            .status();
    }
}

/// Holds the lock that keeps a second copy from running. `None` when another
/// copy does not leave within `wait`.
pub fn only_instance(wait: Duration) -> Option<File> {
    fs::create_dir_all(data_dir()).ok()?;
    let f = File::create(data_dir().join("lock")).ok()?;
    let end = Instant::now() + wait;
    loop {
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Some(f);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn agent() -> PathBuf {
    home().join("Library/LaunchAgents/io.github.phpcarry32.voice-translate.plist")
}

pub fn autostart() -> bool {
    agent().is_file()
}

pub fn set_autostart(on: bool) -> bool {
    let path = agent();
    if !on {
        return fs::remove_file(path).is_ok();
    }
    let Some(app) = bundle() else { return false };
    let app = app
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>io.github.phpcarry32.voice-translate</string>
<key>ProgramArguments</key><array>
<string>/usr/bin/open</string><string>{app}</string><string>--args</string><string>--hidden</string>
</array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
    );
    path.parent().is_some_and(|d| fs::create_dir_all(d).is_ok()) && fs::write(path, text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_folder() {
        let exe = Path::new("/Applications/Voice Translate.app/Contents/MacOS/voice-translate");
        let app = Path::new("/Applications/Voice Translate.app");
        assert_eq!(bundle_of(exe).as_deref(), Some(app));
        assert_eq!(
            bundle_of(Path::new("/x/target/debug/voice-translate")),
            None
        );
    }
}
