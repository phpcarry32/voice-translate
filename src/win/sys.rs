//! Small helpers: strings, registry, folders, system preferences.

use std::path::PathBuf;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::*,
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNORMAL,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
            },
        },
    },
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Copies text into a fixed, zero terminated buffer.
pub fn copy_wide<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut n = 0;
    for c in s.chars() {
        let mut b = [0; 2];
        let units = c.encode_utf16(&mut b);
        if n + units.len() >= N {
            break;
        }
        dst[n..n + units.len()].copy_from_slice(units);
        n += units.len();
    }
    dst[n] = 0;
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("VoiceTranslate")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn chrome_profile() -> PathBuf {
    data_dir().join("Chrome")
}

pub fn open_url(url: &str) {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn reg_string(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS)
        .then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

fn reg_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4;
    let r = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS).then_some(v)
}

/// "Transparency effects" in Windows settings.
pub fn transparency_on() -> bool {
    reg_dword(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "EnableTransparency",
    ) != Some(0)
}

/// "Animation effects" in Windows settings.
pub fn reduced_motion() -> bool {
    let mut on = windows::core::BOOL(1);
    let r = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    r.is_ok() && !on.as_bool()
}

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("VoiceTranslate");

pub fn autostart() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            RUN_NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(on: bool) -> bool {
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME) == ERROR_SUCCESS;
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let value = wide(&format!("\"{}\" --hidden", exe.display()));
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            RUN_NAME,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}
