//! Is there a microphone, may we use it, and how loud is it right now.

use super::sys::reg_string;
use crate::state::Problem;
use windows::Win32::{
    Media::Audio::{
        eCapture, eConsole, Endpoints::IAudioMeterInformation, IMMDevice, IMMDeviceEnumerator,
        MMDeviceEnumerator,
    },
    System::{
        Com::{CoCreateInstance, CLSCTX_ALL},
        Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    },
};

fn device() -> windows::core::Result<IMMDevice> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        all.GetDefaultAudioEndpoint(eCapture, eConsole)
    }
}

/// Problems that can be known before Chrome is asked.
pub fn check() -> Option<Problem> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |root, key: &str| reg_string(root, key, "Value").as_deref() == Some("Deny");
    if denied(HKEY_LOCAL_MACHINE, KEY)
        || denied(HKEY_CURRENT_USER, KEY)
        || denied(HKEY_CURRENT_USER, &format!(r"{KEY}\NonPackaged"))
    {
        return Some(Problem::MicBlockedByWindows);
    }
    device().is_err().then_some(Problem::NoMicrophone)
}

/// Real input level of the default microphone, read from Windows. We never
/// open the microphone ourselves; Chrome does.
pub struct Meter(IAudioMeterInformation);

impl Meter {
    pub fn open() -> Option<Self> {
        unsafe { device().ok()?.Activate(CLSCTX_ALL, None).ok().map(Self) }
    }

    /// 0 to 1, spread so that normal speech uses most of the range.
    pub fn level(&self) -> f32 {
        let peak = unsafe { self.0.GetPeakValue() }.unwrap_or(0.0);
        let db = 20.0 * peak.max(1e-6).log10();
        ((db + 48.0) / 48.0).clamp(0.0, 1.0).powf(1.6)
    }
}
