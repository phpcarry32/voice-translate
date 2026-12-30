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
    vec![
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
        format!("--app={url}"),
    ]
}

#[cfg(windows)]
pub use crate::win::browser::{find, launch};

#[cfg(not(windows))]
mod dev {
    //! Lets the engine be tested on Linux. The app itself is Windows only.
    use super::*;
    use std::{
        io,
        path::PathBuf,
        process::{Child, Command, Stdio},
    };

    pub fn find() -> Option<PathBuf> {
        std::env::var_os("VT_CHROME").map(PathBuf::from)
    }

    pub fn launch(exe: &Path, args: &[String]) -> io::Result<Launched> {
        let mut child = Command::new("sh")
            .args(["-c", "exec \"$0\" \"$@\" 3<&0 4>&1 1>/dev/null 2>&1"])
            .arg(exe)
            .arg("--remote-debugging-pipe")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Launched {
            to_chrome: Box::new(child.stdin.take().expect("piped")),
            from_chrome: Box::new(child.stdout.take().expect("piped")),
            process: Box::new(Dev(child)),
        })
    }

    struct Dev(Child);

    impl Process for Dev {
        fn park(&mut self) {}
        fn reveal(&mut self) {}
        fn finish(&mut self) {
            for _ in 0..30 {
                if matches!(self.0.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
#[cfg(not(windows))]
pub use dev::{find, launch};
