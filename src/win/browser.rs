//! Starting the installed Chrome with a private debugging pipe, and keeping
//! its window out of the way.

use super::{
    input::set_foreground,
    sys::{reg_string, wide},
};
use crate::chrome::{Launched, Process};
use std::{
    fs::File,
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        System::{
            Pipes::CreatePipe,
            Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
            Threading::*,
        },
        UI::WindowsAndMessaging::*,
    },
};

/// Process id of the Chrome we started, 0 when none is running.
static CHROME_PID: AtomicU32 = AtomicU32::new(0);

pub fn is_our_chrome(pid: u32) -> bool {
    pid != 0 && pid == CHROME_PID.load(Ordering::Relaxed)
}

pub fn find() -> Option<PathBuf> {
    const APP_PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe";
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| reg_string(root, APP_PATH, ""))
        .map(|s| PathBuf::from(s.trim_matches('"')))
        .chain(
            ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|d| PathBuf::from(d).join(r"Google\Chrome\Application\chrome.exe")),
        )
        .find(|p| p.is_file())
}

fn owned(h: HANDLE) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(h.0) }
}

pub fn launch(exe: &Path, args: &[String]) -> io::Result<Launched> {
    unsafe {
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            bInheritHandle: true.into(),
            ..Default::default()
        };
        let mut h = [HANDLE::default(); 4];
        let [chrome_in, to_chrome, from_chrome, chrome_out] = &mut h;
        CreatePipe(chrome_in, to_chrome, Some(&sa), 0)?;
        let _in = owned(*chrome_in);
        let to = owned(*to_chrome);
        CreatePipe(from_chrome, chrome_out, Some(&sa), 0)?;
        let from = owned(*from_chrome);
        let _out = owned(*chrome_out);
        // Our own ends must not leak into Chrome, or it never sees us leave.
        SetHandleInformation(*to_chrome, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;
        SetHandleInformation(*from_chrome, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;

        let mut cmd = format!(
            "\"{}\" --remote-debugging-pipe --remote-debugging-io-pipes={},{}",
            exe.display(),
            chrome_in.0 as usize,
            chrome_out.0 as usize
        );
        for a in args {
            // Values are ours: a folder and a URL, never with quotes in them.
            match a.split_once('=') {
                Some((k, v)) => cmd.push_str(&format!(" {k}=\"{v}\"")),
                None => cmd.push_str(&format!(" {a}")),
            }
        }
        let mut cmd = wide(&cmd);

        // Inherit exactly the two pipe ends.
        let mut size = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)?;
        let inherit = [*chrome_in, *chrome_out];
        let updated = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(inherit.as_ptr().cast()),
            size_of_val(&inherit),
            None,
            None,
        );
        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESHOWWINDOW;
        si.StartupInfo.wShowWindow = SW_SHOWNOACTIVATE.0 as u16;
        si.lpAttributeList = list;
        let mut pi = PROCESS_INFORMATION::default();
        let previous = GetForegroundWindow();
        let created = updated.and_then(|()| {
            CreateProcessW(
                &HSTRING::from(exe),
                Some(PWSTR(cmd.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR::null(),
                &raw const si.StartupInfo,
                &mut pi,
            )
        });
        DeleteProcThreadAttributeList(list);
        created?;
        drop(owned(pi.hThread));
        CHROME_PID.store(pi.dwProcessId, Ordering::Relaxed);
        Ok(Launched {
            to_chrome: Box::new(File::from(to)),
            from_chrome: Box::new(File::from(from)),
            process: Box::new(Chrome {
                pid: pi.dwProcessId,
                handle: owned(pi.hProcess),
                previous: previous.0 as isize,
            }),
        })
    }
}

struct Chrome {
    pid: u32,
    handle: OwnedHandle,
    /// The user's window, to give the focus back to.
    previous: isize,
}

fn hwnd(v: isize) -> HWND {
    HWND(v as *mut _)
}

impl Chrome {
    fn window(&self) -> Option<HWND> {
        struct Search {
            pid: u32,
            found: Option<HWND>,
        }
        unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
            let s = unsafe { &mut *(p.0 as *mut Search) };
            let mut pid = 0;
            let mut class = [0u16; 32];
            unsafe {
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid != s.pid || !IsWindowVisible(h).as_bool() {
                    return true.into();
                }
                let n = GetClassNameW(h, &mut class) as usize;
                if String::from_utf16_lossy(&class[..n]).starts_with("Chrome_WidgetWin_") {
                    s.found = Some(h);
                    return false.into();
                }
            }
            true.into()
        }
        let mut s = Search {
            pid: self.pid,
            found: None,
        };
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&raw mut s as isize));
        }
        s.found
    }

    fn style(h: HWND, tool: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let (t, a) = (WS_EX_TOOLWINDOW.0, WS_EX_APPWINDOW.0);
            let new = if tool { (ex | t) & !a } else { ex & !t };
            if new != ex {
                // The task bar only notices this on a hidden window.
                let _ = ShowWindow(h, SW_HIDE);
                SetWindowLongPtrW(h, GWL_EXSTYLE, new as isize);
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }
}

impl Process for Chrome {
    fn park(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        let h = loop {
            if let Some(h) = self.window() {
                break h;
            }
            if Instant::now() > deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        unsafe {
            let had_focus = GetForegroundWindow() == h;
            Self::style(h, true);
            let _ = SetWindowPos(
                h,
                Some(HWND_BOTTOM),
                -20000,
                0,
                900,
                700,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            if had_focus || GetForegroundWindow() == h {
                set_foreground(hwnd(self.previous));
            }
        }
    }

    fn reveal(&mut self) {
        let Some(h) = self.window() else { return };
        unsafe {
            let fg = GetForegroundWindow();
            if fg != h {
                self.previous = fg.0 as isize;
            }
            Self::style(h, false);
            let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let (w, hh) = (900.min(sw), 700.min(sh));
            let _ = SetWindowPos(
                h,
                Some(HWND_TOP),
                (sw - w) / 2,
                (sh - hh) / 2,
                w,
                hh,
                SWP_SHOWWINDOW,
            );
            set_foreground(h);
        }
    }

    fn finish(&mut self) {
        use std::os::windows::io::AsRawHandle;
        let h = HANDLE(self.handle.as_raw_handle());
        unsafe {
            if WaitForSingleObject(h, 3000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(h, 1);
            }
        }
        let _ = CHROME_PID.compare_exchange(self.pid, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}
