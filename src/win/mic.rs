//! Is there a microphone, may we use it, and how loud is it right now.

use super::sys::reg_string;
use crate::{settings::Microphone, state::Problem};
use windows::{
    core::{Result, HSTRING},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::ERROR_NOT_FOUND,
        Media::Audio::{
            eCapture, eConsole, Endpoints::IAudioMeterInformation, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ},
            Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        },
    },
};

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device(chosen: Option<&Microphone>) -> Result<IMMDevice> {
    unsafe {
        match chosen {
            Some(m) => {
                let d = enumerator()?.GetDevice(&HSTRING::from(&m.id))?;
                // Windows remembers devices that are unplugged.
                if d.GetState()? != DEVICE_STATE_ACTIVE {
                    return Err(ERROR_NOT_FOUND.into());
                }
                Ok(d)
            }
            None => enumerator()?.GetDefaultAudioEndpoint(eCapture, eConsole),
        }
    }
}

/// Microphones that are connected and switched on.
pub fn list() -> Vec<Microphone> {
    let read = || -> Result<Vec<Microphone>> {
        unsafe {
            let all = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut found = Vec::new();
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                let id = d.GetId()?;
                let text = id.to_string();
                CoTaskMemFree(Some(id.0.cast()));
                let name = d
                    .OpenPropertyStore(STGM_READ)?
                    .GetValue(&PKEY_Device_FriendlyName)?;
                if let Ok(id) = text {
                    found.push(Microphone {
                        id,
                        name: name.to_string(),
                    });
                }
            }
            Ok(found)
        }
    };
    read().unwrap_or_default()
}

/// Problems that can be known before Chrome is asked.
pub fn check(chosen: Option<&Microphone>) -> Option<Problem> {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let denied = |root, key: &str| reg_string(root, key, "Value").as_deref() == Some("Deny");
    if denied(HKEY_LOCAL_MACHINE, KEY)
        || denied(HKEY_CURRENT_USER, KEY)
        || denied(HKEY_CURRENT_USER, &format!(r"{KEY}\NonPackaged"))
    {
        return Some(Problem::MicBlockedByWindows);
    }
    let missing = match chosen {
        Some(_) => Problem::ChosenMicMissing,
        None => Problem::NoMicrophone,
    };
    device(chosen).is_err().then_some(missing)
}

/// Real input level of the microphone in use, read from Windows. We never
/// open the microphone ourselves; Chrome does.
pub struct Meter(IAudioMeterInformation);

impl Meter {
    pub fn open(chosen: Option<&Microphone>) -> Option<Self> {
        unsafe {
            device(chosen)
                .ok()?
                .Activate(CLSCTX_ALL, None)
                .ok()
                .map(Self)
        }
    }

    /// 0 to 1, spread so that normal speech uses most of the range.
    pub fn level(&self) -> f32 {
        let peak = unsafe { self.0.GetPeakValue() }.unwrap_or(0.0);
        let db = 20.0 * peak.max(1e-6).log10();
        ((db + 48.0) / 48.0).clamp(0.0, 1.0).powf(1.6)
    }
}
