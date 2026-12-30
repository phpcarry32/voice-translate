//! Downloading and installing updates from this project's GitHub releases.

use crate::update::{self, Release};
use crate::version::Version;
use std::{fs, path::Path, process::Command};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::*,
};

const MAX_EXE: usize = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing,
    /// The new version is in place and has been started.
    Restarting,
    Failed(String),
}

struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(h: *mut core::ffi::c_void) -> Result<Self, String> {
        if h.is_null() {
            return Err("No connection to GitHub".into());
        }
        Ok(Self(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// HTTPS only. WinHTTP checks certificates and refuses to follow a redirect
/// from HTTPS to HTTP.
fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("Not an HTTPS address")?;
    let (host, path) = rest.split_once('/').ok_or("Bad address")?;
    let offline = |_| "No connection to GitHub".to_owned();
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("voice-translate"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000).map_err(offline)?;
        let conn = Handle::new(WinHttpConnect(
            session.0,
            &HSTRING::from(host),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let req = Handle::new(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            &HSTRING::from(format!("/{path}")),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(offline)?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(offline)?;
        match status {
            200 => {}
            404 => return Err("No release published yet".into()),
            403 | 429 => return Err("GitHub is busy, try again later".into()),
            s => return Err(format!("GitHub answered with error {s}")),
        }
        let mut data = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let mut n = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(|_| "The download was interrupted")?;
            if n == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&buf[..n as usize]);
            if data.len() > limit {
                return Err("The download is too large".into());
            }
        }
    }
}

pub fn check() -> Status {
    let found = get(update::LATEST_RELEASE, 4 << 20)
        .and_then(|json| update::newer_release(&json, &Version::current()));
    match found {
        Ok(Some(r)) => Status::Available(r),
        Ok(None) => Status::UpToDate,
        Err(e) => Status::Failed(e),
    }
}

pub fn install(release: &Release) -> Status {
    let result = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| {
            let sum = get(&release.checksum_url, 4096)?;
            let data = get(&release.exe_url, MAX_EXE)?;
            replace(&exe, &data, &String::from_utf8_lossy(&sum))
        });
    match result {
        Ok(()) => Status::Restarting,
        Err(e) => Status::Failed(e),
    }
}

/// Verifies, stages, tries out and swaps in the new program, then starts it.
/// The running version stays in place whenever a step fails.
pub fn replace(exe: &Path, data: &[u8], checksum: &str) -> Result<(), String> {
    if !update::verify_checksum(data, checksum) {
        return Err("The download is damaged and was not installed".into());
    }
    let staged = update::staged_path(exe);
    fs::write(&staged, data).map_err(|_| "This folder cannot be written to")?;
    // A program that cannot even start must not replace one that works.
    let starts = Command::new(&staged)
        .arg("--self-check")
        .status()
        .is_ok_and(|s| s.success());
    if !starts {
        let _ = fs::remove_file(&staged);
        return Err("The new version does not run on this computer".into());
    }
    update::swap(exe).map_err(|_| "The program file could not be replaced")?;
    if Command::new(exe).arg("--updated").spawn().is_err() {
        update::roll_back(exe).map_err(|_| "The update failed; please download it again")?;
        return Err("The new version could not be started".into());
    }
    Ok(())
}
