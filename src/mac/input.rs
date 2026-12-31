//! The target window: remembering it, typing into it, and the clipboard.

use super::browser::is_our_chrome;
use crate::state::Target;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString, NSWorkspace};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    kCGNullWindowID, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID, CGEvent, CGEventFlags,
    CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGWindowListCopyWindowInfo,
    CGWindowListOption,
};
use objc2_foundation::NSString;
use std::{
    ffi::c_void,
    ptr::{null_mut, NonNull},
    time::{Duration, Instant},
};

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    fn AXUIElementCreateSystemWide() -> *mut CFType;
    fn AXUIElementCopyAttributeValue(
        element: *const CFType,
        name: *const CFString,
        out: *mut *mut CFType,
    ) -> i32;
    fn AXUIElementGetPid(element: *const CFType, pid: *mut i32) -> i32;
}

/// The process that gets the keys. This is not always the app in front: a
/// question from the system takes them without coming to the front.
fn keyboard_pid() -> Option<i32> {
    unsafe {
        let all = CFRetained::from_raw(NonNull::new(AXUIElementCreateSystemWide())?);
        let name = CFString::from_static_str("AXFocusedApplication");
        let mut out = null_mut();
        AXUIElementCopyAttributeValue(&*all, &*name, &mut out);
        let app = CFRetained::from_raw(NonNull::new(out)?);
        let mut pid = 0;
        (AXUIElementGetPid(&*app, &mut pid) == 0).then_some(pid)
    }
}

/// Whether macOS lets us type into other apps. With `ask`, macOS shows its own
/// question when the user has not answered yet.
pub fn may_type(ask: bool) -> bool {
    unsafe {
        let options =
            CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(ask)]);
        AXIsProcessTrustedWithOptions((&raw const *options).cast())
    }
}

pub fn front_pid() -> Option<i32> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    Some(app.processIdentifier())
}

/// Number of the frontmost normal window of a process.
fn front_window(pid: i32) -> Option<u32> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let all = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;
    // An array of dictionaries from strings to numbers and strings.
    let all: CFRetained<CFArray<CFDictionary<CFString, CFType>>> =
        unsafe { CFRetained::cast_unchecked(all) };
    all.iter().find_map(|w| {
        let number = |key: &CFString| w.get(key)?.downcast_ref::<CFNumber>()?.as_i64();
        unsafe {
            (number(kCGWindowOwnerPID)? == i64::from(pid) && number(kCGWindowLayer)? == 0)
                .then(|| number(kCGWindowNumber))?
                .and_then(|n| u32::try_from(n).ok())
        }
    })
}

/// The window that has the focus now, if text can go there.
pub fn target() -> Option<Target> {
    let pid = front_pid()?;
    if pid == std::process::id() as i32 || is_our_chrome(pid) {
        return None;
    }
    // An app without a normal window, such as a search field, still counts.
    let window = front_window(pid).unwrap_or(0);
    Some((pid as isize) << 32 | window as isize)
}

/// Types the text if the target still has the focus. Returns false, having
/// typed nothing, in every other case.
pub fn insert(text: &str, space_after: bool, wanted: Target) -> bool {
    let in_front = || {
        let elsewhere = |pid| pid as isize != wanted >> 32;
        target() == Some(wanted) && !keyboard_pid().is_some_and(elsewhere)
    };
    if !in_front() || !may_type(false) || !modifiers_released() || !in_front() {
        return false;
    }
    // A line break would send the message in most chat apps.
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if space_after {
        line.push(' ');
    }
    let source = CGEventSource::new(CGEventSourceStateID::Private);
    let mut events = Vec::new();
    for part in pieces(&line) {
        for down in [true, false] {
            let Some(e) = CGEvent::new_keyboard_event(source.as_deref(), 0, down) else {
                return false;
            };
            unsafe {
                CGEvent::keyboard_set_unicode_string(Some(&e), part.len() as _, part.as_ptr());
            }
            CGEvent::set_flags(Some(&e), CGEventFlags(0));
            events.push(e);
        }
    }
    for e in &events {
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(e));
        // Some apps lose letters that arrive all at once.
        std::thread::sleep(Duration::from_millis(3));
    }
    true
}

/// One key event carries at most 20 UTF-16 units. Bangla letters and their
/// signs stay together.
fn pieces(line: &str) -> Vec<Vec<u16>> {
    const MAX: usize = 20;
    let mut out: Vec<Vec<u16>> = Vec::new();
    for word in line.split_inclusive(' ') {
        let units: Vec<u16> = word.encode_utf16().collect();
        match out.last_mut() {
            Some(last) if last.len() + units.len() <= MAX => last.extend(units),
            _ if units.len() <= MAX => out.push(units),
            _ => {
                let mut part = Vec::new();
                for c in word.chars() {
                    if part.len() + c.len_utf16() > MAX {
                        out.push(std::mem::take(&mut part));
                    }
                    part.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                }
                out.push(part);
            }
        }
    }
    out
}

/// Held keys would turn the text into shortcuts, for example after the hotkey.
fn modifiers_released() -> bool {
    let held = CGEventFlags::MaskCommand
        | CGEventFlags::MaskControl
        | CGEventFlags::MaskAlternate
        | CGEventFlags::MaskShift;
    let deadline = Instant::now() + Duration::from_millis(1500);
    while CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState).intersects(held) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    true
}

pub fn copy(text: &str) -> bool {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_keep_everything_and_stay_short() {
        let long = "ক".repeat(50) + "😀 x";
        for s in ["শুভ সকাল তুমি কেমন আছো আজ আমি এক কাপ চা খেতে চাই ", "a", &long]
        {
            let p = pieces(s);
            assert!(p.iter().all(|p| !p.is_empty() && p.len() <= 20));
            // Every piece is valid on its own: no emoji is cut in half.
            let joined: String = p.iter().map(|p| String::from_utf16(p).unwrap()).collect();
            assert_eq!(joined, s);
        }
        assert!(pieces("").is_empty());
    }
}
