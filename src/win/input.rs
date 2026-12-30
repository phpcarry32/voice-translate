//! The target window: remembering it, typing into it, and the clipboard.

use super::browser::is_our_chrome;
use crate::state::Target;
use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::{
        DataExchange::*,
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        Ole::CF_UNICODETEXT,
        Threading::*,
    },
    UI::{
        Accessibility::{SetWinEventHook, HWINEVENTHOOK},
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

thread_local! {
    static LAST: Cell<isize> = const { Cell::new(0) };
}

/// Windows of the shell that take focus for a moment but are never a target.
const SHELL: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "Progman",
    "WorkerW",
    "#32768",
];

fn is_target(h: HWND) -> bool {
    if h.is_invalid() {
        return false;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid != std::process::id() && !is_our_chrome(pid) && !SHELL.contains(&class_of(h).as_str())
}

fn class_of(h: HWND) -> String {
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut class) } as usize;
    String::from_utf16_lossy(&class[..n])
}

/// Keeps track of the last real app window, for commands from the tray menu.
pub fn watch_foreground() {
    unsafe extern "system" fn changed(
        _: HWINEVENTHOOK,
        _: u32,
        h: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        if is_target(h) {
            LAST.set(h.0 as isize);
        }
    }
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
    remember_foreground();
}

fn remember_foreground() {
    let h = unsafe { GetForegroundWindow() };
    if is_target(h) {
        LAST.set(h.0 as isize);
    }
}

/// The window that has the focus now, if text can go there.
pub fn target() -> Option<Target> {
    let h = unsafe { GetForegroundWindow() };
    is_target(h).then_some(h.0 as isize)
}

/// Like [`target`], but when the task bar or one of our own windows has the
/// focus, the app the user came from gets it back first.
pub fn target_or_return() -> Option<Target> {
    target().or_else(|| {
        let class = class_of(unsafe { GetForegroundWindow() });
        // On the desktop the user has left the app on purpose.
        let desktop = matches!(class.as_str(), "Progman" | "WorkerW");
        (!desktop).then(return_to_last).flatten()
    })
}

/// Gives the focus back to the last app, after our tray menu had it.
pub fn return_to_last() -> Option<Target> {
    let h = LAST.get();
    let hwnd = HWND(h as *mut _);
    if h == 0 || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return None;
    }
    set_foreground(hwnd);
    target()
}

pub fn set_foreground(h: HWND) {
    unsafe {
        if h.is_invalid() || GetForegroundWindow() == h || SetForegroundWindow(h).as_bool() {
            return;
        }
        // Windows only lets the active app hand over the focus.
        let us = GetCurrentThreadId();
        let them = GetWindowThreadProcessId(GetForegroundWindow(), None);
        if them != 0 && them != us && AttachThreadInput(us, them, true).as_bool() {
            let _ = SetForegroundWindow(h);
            let _ = AttachThreadInput(us, them, false);
        }
    }
}

fn elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = OwnedHandle::from_raw_handle(token.0);
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        GetTokenInformation(
            HANDLE(token.as_raw_handle()),
            TokenElevation,
            Some((&raw mut e).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        )
        .ok()?;
        Some(e.TokenIsElevated != 0)
    }
}

/// Windows drops our keystrokes without an error when the target runs as
/// administrator and we do not.
fn refuses_input(h: HWND) -> bool {
    unsafe {
        if elevated(GetCurrentProcess()) == Some(true) {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(p) => {
                let p = OwnedHandle::from_raw_handle(p.0);
                elevated(HANDLE(p.as_raw_handle())).unwrap_or(true)
            }
            Err(_) => true,
        }
    }
}

/// Types the text if the target still has the focus. Returns false, having
/// typed nothing, in every other case.
pub fn insert(text: &str, space_after: bool, target: Target) -> bool {
    let h = HWND(target as *mut _);
    let in_front = || unsafe { IsWindow(Some(h)).as_bool() && GetForegroundWindow() == h };
    if !in_front() || refuses_input(h) || !modifiers_released() || !in_front() {
        return false;
    }
    let key = |unit: u16, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | flags,
                ..Default::default()
            },
        },
    };
    // A line break would send the message in most chat apps.
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if space_after {
        line.push(' ');
    }
    let inputs: Vec<INPUT> = line
        .encode_utf16()
        .flat_map(|u| [key(u, KEYBD_EVENT_FLAGS(0)), key(u, KEYEVENTF_KEYUP)])
        .collect();
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

/// Held keys would turn the text into shortcuts, for example after the hotkey.
fn modifiers_released() -> bool {
    let deadline = Instant::now() + Duration::from_millis(1500);
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0.into()) } < 0;
    while [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
    {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    true
}

pub fn copy(owner: HWND, text: &str) -> bool {
    let units = super::sys::wide(text);
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let done = (|| {
            EmptyClipboard()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
            let p = GlobalLock(mem).cast::<u16>();
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                return Err(windows::core::Error::from_thread());
            }
            p.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(mem);
            // The clipboard owns the memory from here on.
            SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(mem.0))).map(|_| ())
        })();
        let _ = CloseClipboard();
        done.is_ok()
    }
}
