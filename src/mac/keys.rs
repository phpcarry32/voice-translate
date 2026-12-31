//! Shortcuts that work in every app. They need no permission from the user.

use crate::hotkey::Hotkey;
use std::{cell::RefCell, ffi::c_void, ptr::null_mut};

/// Windows virtual-key code and the Mac key code of the same key.
const KEYS: &[(u16, u16)] = &[
    (0x20, 49), // Space
    (0x0D, 36),
    (0x09, 48),
    (0x1B, 53), // Escape
    (0x08, 51), // Backspace
    (0x2E, 117),
    (0x21, 116),
    (0x22, 121),
    (0x23, 119),
    (0x24, 115),
    (0x41, 0), // A
    (0x42, 11),
    (0x43, 8),
    (0x44, 2),
    (0x45, 14),
    (0x46, 3),
    (0x47, 5),
    (0x48, 4),
    (0x49, 34),
    (0x4A, 38),
    (0x4B, 40),
    (0x4C, 37),
    (0x4D, 46),
    (0x4E, 45),
    (0x4F, 31),
    (0x50, 35),
    (0x51, 12),
    (0x52, 15),
    (0x53, 1),
    (0x54, 17),
    (0x55, 32),
    (0x56, 9),
    (0x57, 13),
    (0x58, 7),
    (0x59, 16),
    (0x5A, 6),
    (0x30, 29), // 0
    (0x31, 18),
    (0x32, 19),
    (0x33, 20),
    (0x34, 21),
    (0x35, 23),
    (0x36, 22),
    (0x37, 26),
    (0x38, 28),
    (0x39, 25),
    (0x70, 122), // F1
    (0x71, 120),
    (0x72, 99),
    (0x73, 118),
    (0x74, 96),
    (0x75, 97),
    (0x76, 98),
    (0x77, 100),
    (0x78, 101),
    (0x79, 109),
    (0x7A, 103),
    (0x7B, 111),
    (0x7C, 105),
    (0x7D, 107),
    (0x7E, 113),
    (0x7F, 106),
    (0x80, 64),
    (0x81, 79),
    (0x82, 80),
    (0x83, 90),
];

pub fn to_mac(vk: u16) -> Option<u16> {
    KEYS.iter().find(|k| k.0 == vk).map(|k| k.1)
}

pub fn from_mac(code: u16) -> Option<u16> {
    KEYS.iter().find(|k| k.1 == code).map(|k| k.0)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        types: *const EventType,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        kind: u32,
        actual_kind: *mut u32,
        size: usize,
        actual_size: *mut usize,
        out: *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
}

const fn four(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SIGNATURE: u32 = four(b"VTrn");

thread_local! {
    static ACTIVE: RefCell<Vec<(u32, *mut c_void)>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn pressed(_: *mut c_void, event: *mut c_void, data: *mut c_void) -> i32 {
    let mut id = HotKeyId {
        signature: 0,
        id: 0,
    };
    let r = unsafe {
        GetEventParameter(
            event,
            four(b"----"),
            four(b"hkid"),
            null_mut(),
            size_of::<HotKeyId>(),
            null_mut(),
            (&raw mut id).cast(),
        )
    };
    if r == 0 && id.signature == SIGNATURE {
        // Handed in by `listen`, always a function of this type.
        let f: fn(u32) = unsafe { std::mem::transmute(data) };
        f(id.id);
    }
    0
}

/// Calls `f` on the main thread with the id of each shortcut that is pressed.
pub fn listen(f: fn(u32)) {
    let kind = EventType {
        class: four(b"keyb"),
        kind: 5,
    };
    unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            pressed,
            1,
            &kind,
            f as *mut c_void,
            null_mut(),
        );
    }
}

/// Registers a shortcut, or only removes the old one with this id.
pub fn bind(id: u32, key: Option<Hotkey>) -> bool {
    ACTIVE.with_borrow_mut(|a| {
        a.retain(|&(i, r)| {
            if i == id {
                unsafe { UnregisterEventHotKey(r) };
            }
            i != id
        });
        let Some(k) = key else { return true };
        let Some(code) = to_mac(k.vk) else {
            return false;
        };
        let modifiers = [(k.win, 8), (k.shift, 9), (k.alt, 11), (k.ctrl, 12)]
            .into_iter()
            .filter(|m| m.0)
            .fold(0, |all, m| all | 1 << m.1);
        let mut out = null_mut();
        let r = unsafe {
            RegisterEventHotKey(
                code.into(),
                modifiers,
                HotKeyId {
                    signature: SIGNATURE,
                    id,
                },
                GetApplicationEventTarget(),
                0,
                &mut out,
            )
        };
        if r == 0 {
            a.push((id, out));
        }
        r == 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_both_ways() {
        for &(vk, code) in KEYS {
            assert_eq!(to_mac(vk), Some(code));
            assert_eq!(from_mac(code), Some(vk), "{vk:#x} is listed once");
        }
        assert!(to_mac(Hotkey::DEFAULT.vk).is_some());
    }
}
