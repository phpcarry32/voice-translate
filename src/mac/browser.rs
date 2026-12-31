//! Starting the installed Chrome with a private debugging pipe, and keeping
//! its window out of the way.

use super::input::front_pid;
use crate::chrome::{Launched, Process};
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_foundation::NSString;
use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

/// Process id of the Chrome we started, 0 when none is running.
static CHROME_PID: AtomicI32 = AtomicI32::new(0);

pub fn is_our_chrome(pid: i32) -> bool {
    pid != 0 && pid == CHROME_PID.load(Ordering::Relaxed)
}

pub fn find() -> Option<PathBuf> {
    const EXE: &str = "Contents/MacOS/Google Chrome";
    let id = NSString::from_str("com.google.Chrome");
    let known = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&id)
        .and_then(|u| u.path())
        .map(|p| PathBuf::from(p.to_string()));
    known
        .into_iter()
        .chain([PathBuf::from("/Applications/Google Chrome.app")])
        .map(|app| app.join(EXE))
        .find(|p| p.is_file())
}

/// A pipe whose ends stay out of the way of 3 and 4 and close in children.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut raw = [0; 2];
    if unsafe { libc::pipe(raw.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let [r, w] = raw.map(|f| unsafe { OwnedFd::from_raw_fd(f) });
    let high = |f: OwnedFd| {
        let new = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
        if new < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(new) })
    };
    Ok((high(r)?, high(w)?))
}

pub fn launch(exe: &Path, args: &[String]) -> io::Result<Launched> {
    let (chrome_in, to_chrome) = pipe()?;
    let (from_chrome, chrome_out) = pipe()?;
    let (i, o) = (chrome_in.as_raw_fd(), chrome_out.as_raw_fd());
    let previous = front_pid();
    let mut command = Command::new(exe);
    command
        // Chrome reads commands from 3 and answers on 4.
        .arg("--remote-debugging-pipe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(i, 3) < 0 || libc::dup2(o, 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    let pid = child.id() as i32;
    CHROME_PID.store(pid, Ordering::Relaxed);
    Ok(Launched {
        to_chrome: Box::new(File::from(to_chrome)),
        from_chrome: Box::new(File::from(from_chrome)),
        process: Box::new(Chrome {
            pid,
            child,
            previous,
        }),
    })
}

struct Chrome {
    pid: i32,
    child: Child,
    /// The user's app, to give the focus back to.
    previous: Option<i32>,
}

fn app(pid: i32) -> Option<objc2::rc::Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

impl Process for Chrome {
    /// Hiding the app also gives the focus back.
    fn park(&mut self) {
        let end = Instant::now() + Duration::from_secs(4);
        // Chrome comes to the front once its first window is ready.
        while Instant::now() < end {
            if let Some(a) = app(self.pid) {
                if a.isFinishedLaunching() && (a.isActive() || a.isHidden()) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        if let Some(a) = app(self.pid) {
            a.hide();
        }
        std::thread::sleep(Duration::from_millis(100));
        if front_pid() == Some(self.pid) {
            if let Some(p) = self.previous.and_then(app) {
                p.activateWithOptions(NSApplicationActivationOptions::empty());
            }
        }
    }

    fn reveal(&mut self) {
        let front = front_pid();
        if front != Some(self.pid) {
            self.previous = front;
        }
        if let Some(a) = app(self.pid) {
            a.unhide();
            a.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        }
    }

    fn finish(&mut self) {
        let end = Instant::now() + Duration::from_secs(3);
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() > end {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = CHROME_PID.compare_exchange(self.pid, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}
