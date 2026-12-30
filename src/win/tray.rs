//! The icon in the notification area and its menu.

use super::{glass::Gpu, sys::copy_wide, ui};
use crate::{mode::Mode, settings::Microphone, state::Phase};
use windows::{
    core::{Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::{CreateBitmap, DeleteObject},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    ShowHide,
    Listen,
    Mode(Mode),
    Microphone,
    OnTop,
    Compact,
    Autostart,
    Settings,
    Update,
    Quit,
}

const COMMANDS: [Command; 12] = [
    Command::ShowHide,
    Command::Listen,
    Command::Mode(Mode::BnBn),
    Command::Mode(Mode::EnBn),
    Command::Mode(Mode::BnEn),
    Command::Microphone,
    Command::OnTop,
    Command::Compact,
    Command::Autostart,
    Command::Settings,
    Command::Update,
    Command::Quit,
];

pub struct MenuState {
    pub visible: bool,
    pub active: bool,
    pub mode: Mode,
    pub on_top: bool,
    pub compact: bool,
    pub autostart: bool,
    /// Version that can be installed.
    pub update: Option<String>,
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    phase: Phase,
}

fn make_icon(gpu: &Gpu, phase: Phase) -> Result<HICON> {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
        let mut px = gpu.pixels(size, size, 96.0, || {
            let _ = ui::draw_icon(gpu, phase, size as f32);
        })?;
        // Icons want straight, not premultiplied, alpha.
        for p in px.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                let straight = (u32::from(*c) * 255).checked_div(a).unwrap_or(0);
                *c = straight.min(255) as u8;
            }
        }
        let n = size as i32;
        let color = CreateBitmap(n, n, 1, 32, Some(px.as_ptr().cast()));
        let zeros = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
        let mask = CreateBitmap(n, n, 1, 1, Some(zeros.as_ptr().cast()));
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmColor: color,
            hbmMask: mask,
            ..Default::default()
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

impl Tray {
    pub fn new(hwnd: HWND, gpu: &Gpu, message: u32) -> Result<Self> {
        let t = Self {
            hwnd,
            icon: make_icon(gpu, Phase::Ready)?,
            phase: Phase::Ready,
        };
        t.add(message);
        Ok(t)
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    /// Also needed again after Explorer was restarted.
    pub fn add(&self, message: u32) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
        d.uCallbackMessage = message;
        d.hIcon = self.icon;
        copy_wide(&mut d.szTip, "Voice Translate – Ready");
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    pub fn show(&mut self, gpu: &Gpu, phase: Phase, status: &str) {
        if phase == self.phase {
            return;
        }
        let Ok(icon) = make_icon(gpu, phase) else {
            return;
        };
        let old = std::mem::replace(&mut self.icon, icon);
        self.phase = phase;
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.hIcon = icon;
        copy_wide(&mut d.szTip, &format!("Voice Translate – {status}"));
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
            let _ = DestroyIcon(old);
        }
    }

    pub fn notify(&self, title: &str, text: &str) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_NONE | NIIF_NOSOUND;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Shows the menu and waits for a choice. Runs a message loop of its own, so
/// nothing may be borrowed while it is open.
pub fn menu(hwnd: HWND, at: POINT, s: &MenuState) -> Option<Command> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let modes = CreatePopupMenu().ok()?;
        let id = |c: Command| COMMANDS.iter().position(|x| *x == c).unwrap_or(0) + 1;
        let add = |m: HMENU, c: Command, label: &str, checked: bool, on: bool| {
            let mut f = MF_STRING;
            if checked {
                f |= MF_CHECKED;
            }
            if !on {
                f |= MF_GRAYED;
            }
            let _ = AppendMenuW(m, f, id(c), &HSTRING::from(label));
        };
        let line = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        };
        let label = if s.visible { "Hide" } else { "Show" };
        add(menu, Command::ShowHide, label, false, true);
        let label = if s.active {
            "Stop listening"
        } else {
            "Start listening"
        };
        add(menu, Command::Listen, label, false, true);
        line();
        for m in Mode::ALL {
            add(modes, Command::Mode(m), m.label(), m == s.mode, !s.active);
        }
        let _ = AppendMenuW(
            menu,
            MF_POPUP,
            modes.0 as usize,
            &HSTRING::from("Language mode"),
        );
        add(menu, Command::Microphone, "Microphone…", false, !s.active);
        add(menu, Command::OnTop, "Always on top", s.on_top, true);
        add(menu, Command::Compact, "Compact view", s.compact, true);
        add(
            menu,
            Command::Autostart,
            "Start with Windows",
            s.autostart,
            true,
        );
        line();
        add(menu, Command::Settings, "Settings", false, true);
        let label = match &s.update {
            Some(v) => format!("Update to {v}"),
            None => "Check for updates".into(),
        };
        add(menu, Command::Update, &label, false, true);
        line();
        add(menu, Command::Quit, "Quit", false, true);

        COMMANDS.get(track(menu, hwnd, at)?).copied()
    }
}

/// Shows a menu and returns the position of the chosen item (its id minus 1).
unsafe fn track(menu: HMENU, hwnd: HWND, at: POINT) -> Option<usize> {
    unsafe {
        // Without this the menu would not close on a click elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let r = TrackPopupMenuEx(menu, flags.0, at.x, at.y, hwnd, None).0;
        let _ = DestroyMenu(menu);
        (r as usize).checked_sub(1)
    }
}

/// Lets the user choose a microphone. `Some(None)` is the Windows default.
pub fn microphones(
    hwnd: HWND,
    at: POINT,
    all: &[Microphone],
    current: Option<&Microphone>,
) -> Option<Option<Microphone>> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let add = |id: usize, label: &str, checked: bool| {
            let f = if checked { MF_CHECKED } else { MF_UNCHECKED };
            // A single & would underline the next letter.
            let label = HSTRING::from(label.replace('&', "&&"));
            let _ = AppendMenuW(menu, MF_STRING | f, id, &label);
        };
        add(1, "Windows default", current.is_none());
        for (i, m) in all.iter().enumerate() {
            add(i + 2, &m.name, current.is_some_and(|c| c.id == m.id));
        }
        let i = track(menu, hwnd, at)?;
        Some(i.checked_sub(1).and_then(|i| all.get(i)).cloned())
    }
}
