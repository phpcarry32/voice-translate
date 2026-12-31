//! Is there a microphone, may we use it, and how loud is it right now.

use crate::{settings::Microphone, state::Problem};
use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_core_foundation::{CFRetained, CFString};
use std::{
    ffi::c_void,
    ptr::{null, null_mut, NonNull},
};

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[repr(C)]
#[derive(Default)]
struct Format {
    rate: f64,
    format: u32,
    flags: u32,
    packet_bytes: u32,
    packet_frames: u32,
    frame_bytes: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Level {
    average_db: f32,
    peak_db: f32,
}

type Queue = *mut c_void;
type Filled = extern "C" fn(*mut c_void, Queue, *mut c_void, *const c_void, u32, *const c_void);

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        out: *mut c_void,
    ) -> i32;
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewInput(
        format: *const Format,
        filled: Filled,
        data: *mut c_void,
        run_loop: *mut c_void,
        mode: *const c_void,
        flags: u32,
        out: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(q: Queue, bytes: u32, out: *mut *mut c_void) -> i32;
    fn AudioQueueEnqueueBuffer(q: Queue, b: *mut c_void, n: u32, p: *const c_void) -> i32;
    fn AudioQueueSetProperty(q: Queue, id: u32, data: *const c_void, size: u32) -> i32;
    fn AudioQueueGetProperty(q: Queue, id: u32, data: *mut c_void, size: *mut u32) -> i32;
    fn AudioQueueStart(q: Queue, at: *const c_void) -> i32;
    fn AudioQueueDispose(q: Queue, now: u8) -> i32;
}

const fn four(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SYSTEM: u32 = 1;
const GLOBAL: u32 = four(b"glob");
const INPUT: u32 = four(b"inpt");

fn at(selector: &[u8; 4], scope: u32) -> Address {
    Address {
        selector: four(selector),
        scope,
        element: 0,
    }
}

fn numbers(object: u32, a: &Address) -> Vec<u32> {
    unsafe {
        let mut size = 0;
        if AudioObjectGetPropertyDataSize(object, a, 0, null(), &mut size) != 0 {
            return Vec::new();
        }
        let mut v = vec![0u32; size as usize / 4];
        let r = AudioObjectGetPropertyData(object, a, 0, null(), &mut size, v.as_mut_ptr().cast());
        v.truncate(if r == 0 { size as usize / 4 } else { 0 });
        v
    }
}

fn string(object: u32, selector: &[u8; 4]) -> Option<String> {
    let mut s: *mut CFString = null_mut();
    let mut size = size_of::<*mut CFString>() as u32;
    unsafe {
        let a = at(selector, GLOBAL);
        let r = AudioObjectGetPropertyData(object, &a, 0, null(), &mut size, (&raw mut s).cast());
        if r != 0 {
            return None;
        }
        // The caller owns the string.
        Some(CFRetained::from_raw(NonNull::new(s)?).to_string())
    }
}

/// Microphones that are connected and switched on.
pub fn list() -> Vec<Microphone> {
    numbers(SYSTEM, &at(b"dev#", GLOBAL))
        .into_iter()
        .filter(|&d| !numbers(d, &at(b"stm#", INPUT)).is_empty())
        .filter_map(|d| {
            Some(Microphone {
                id: string(d, b"uid ")?,
                name: string(d, b"lnam")?,
            })
        })
        .collect()
}

fn present(chosen: Option<&Microphone>) -> bool {
    match chosen {
        Some(m) => list().iter().any(|l| l.id == m.id),
        None => numbers(SYSTEM, &at(b"dIn ", GLOBAL))
            .first()
            .is_some_and(|&d| d != 0),
    }
}

/// Lets macOS ask the user, unless they have answered before. Chrome is
/// started by us, so the answer counts for it too. `then` runs on some thread
/// once there is an answer.
pub fn ask(then: fn()) {
    let done = RcBlock::new(move |_: Bool| then());
    unsafe {
        if let Some(audio) = AVMediaTypeAudio {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &done);
        }
    }
}

/// Problems that can be known before Chrome is asked.
pub fn check(chosen: Option<&Microphone>) -> Option<Problem> {
    let status =
        unsafe { AVMediaTypeAudio.map(|a| AVCaptureDevice::authorizationStatusForMediaType(a)) };
    if status != Some(AVAuthorizationStatus::Authorized) {
        ask(|| {});
        return Some(Problem::MicBlockedBySystem);
    }
    let missing = match chosen {
        Some(_) => Problem::ChosenMicMissing,
        None => Problem::NoMicrophone,
    };
    (!present(chosen)).then_some(missing)
}

/// Real input level of the microphone in use. macOS has no level to read
/// without listening, so the sound is measured by the system and thrown away.
pub struct Meter(Queue);

extern "C" fn filled(
    _: *mut c_void,
    q: Queue,
    buffer: *mut c_void,
    _: *const c_void,
    _: u32,
    _: *const c_void,
) {
    unsafe { AudioQueueEnqueueBuffer(q, buffer, 0, null()) };
}

impl Meter {
    pub fn open(chosen: Option<&Microphone>) -> Option<Self> {
        let format = Format {
            rate: 16000.0,
            format: four(b"lpcm"),
            // Signed and packed.
            flags: 4 | 8,
            packet_bytes: 2,
            packet_frames: 1,
            frame_bytes: 2,
            channels: 1,
            bits: 16,
            reserved: 0,
        };
        let mut q = null_mut();
        unsafe {
            if AudioQueueNewInput(&format, filled, null_mut(), null_mut(), null(), 0, &mut q) != 0 {
                return None;
            }
            let m = Self(q);
            if let Some(c) = chosen {
                let id = CFString::from_str(&c.id);
                let p: *const CFString = &*id;
                let size = size_of::<*const CFString>() as u32;
                if AudioQueueSetProperty(q, four(b"aqcd"), (&raw const p).cast(), size) != 0 {
                    return None;
                }
            }
            for _ in 0..3 {
                let mut b = null_mut();
                if AudioQueueAllocateBuffer(q, 1600, &mut b) != 0 {
                    return None;
                }
                AudioQueueEnqueueBuffer(q, b, 0, null());
            }
            let on = 1u32;
            AudioQueueSetProperty(q, four(b"aqme"), (&raw const on).cast(), 4);
            (AudioQueueStart(q, null()) == 0).then_some(m)
        }
    }

    /// 0 to 1, spread so that normal speech uses most of the range.
    pub fn level(&self) -> f32 {
        let mut l = Level {
            average_db: -160.0,
            peak_db: -160.0,
        };
        let mut size = size_of::<Level>() as u32;
        unsafe { AudioQueueGetProperty(self.0, four(b"aqmd"), (&raw mut l).cast(), &mut size) };
        ((l.peak_db + 48.0) / 48.0).clamp(0.0, 1.0).powf(1.6)
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        unsafe { AudioQueueDispose(self.0, 1) };
    }
}
