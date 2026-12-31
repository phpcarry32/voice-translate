//! Downloading and installing updates from this project's GitHub releases.

use super::sys;
pub use crate::update::Status;
use crate::{
    update::{self, Release},
    version::Version,
};
use std::{fs, path::Path, process::Command};

const MAX_ZIP: usize = 64 << 20;
const EXE: &str = "Contents/MacOS/voice-translate";

/// HTTPS only, also after a redirect. `curl` is part of macOS and checks
/// certificates.
fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let out = Command::new("/usr/bin/curl")
        .args(["--silent", "--location", "--proto", "=https"])
        .args(["--proto-redir", "=https", "--connect-timeout", "10"])
        .args(["--max-time", "120", "--user-agent", "voice-translate"])
        .arg("--max-filesize")
        .arg(limit.to_string())
        // The status goes behind the data.
        .args(["--write-out", "%{http_code}", "--", url])
        .output()
        .map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => {}
        Some(63) => return Err("The download is too large".into()),
        _ => return Err("No connection to GitHub".into()),
    }
    let mut data = out.stdout;
    let status = data.split_off(data.len().saturating_sub(3));
    match status.as_slice() {
        b"200" => Ok(data),
        b"404" => Err("No release published yet".into()),
        b"403" | b"429" => Err("GitHub is busy, try again later".into()),
        s => Err(format!(
            "GitHub answered with error {}",
            String::from_utf8_lossy(s)
        )),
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
    let result = sys::bundle()
        .ok_or("This is not the installed app".to_owned())
        .and_then(|app| {
            // macOS runs a freshly downloaded app from a read-only copy.
            if app.to_string_lossy().contains("/AppTranslocation/") {
                return Err("Move the app to Applications first".into());
            }
            let sum = get(&release.checksum_url, 4096)?;
            let data = get(&release.exe_url, MAX_ZIP)?;
            replace(&app, &data, &String::from_utf8_lossy(&sum))
        });
    match result {
        Ok(()) => Status::Restarting,
        Err(e) => Status::Failed(e),
    }
}

/// Verifies, unpacks, tries out and swaps in the new app, then starts it. The
/// running version stays in place whenever a step fails.
pub fn replace(app: &Path, zip: &[u8], checksum: &str) -> Result<(), String> {
    if !update::verify_checksum(zip, checksum) {
        return Err("The download is damaged and was not installed".into());
    }
    let work = app.with_extension("update");
    let _ = fs::remove_dir_all(&work);
    let staged = unpack(app, &work, zip);
    let _ = fs::remove_dir_all(&work);
    staged?;
    let staged = update::staged_path(app);
    // A program that cannot even start must not replace one that works.
    let starts = Command::new(staged.join(EXE))
        .arg("--self-check")
        .status()
        .is_ok_and(|s| s.success());
    if !starts {
        let _ = update::remove(&staged);
        return Err("The new version does not run on this computer".into());
    }
    update::swap(app).map_err(|_| "The app could not be replaced")?;
    if !start(app) {
        update::roll_back(app).map_err(|_| "The update failed; please download it again")?;
        return Err("The new version could not be started".into());
    }
    Ok(())
}

pub fn start(app: &Path) -> bool {
    Command::new("/usr/bin/open")
        .arg("-n")
        .arg(app)
        .args(["--args", "--updated"])
        .status()
        .is_ok_and(|s| s.success())
}

fn unpack(app: &Path, work: &Path, zip: &[u8]) -> Result<(), String> {
    let folder = |_| "This folder cannot be written to".to_owned();
    fs::create_dir_all(work).map_err(folder)?;
    let file = work.join("update.zip");
    fs::write(&file, zip).map_err(folder)?;
    let unpacked = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .args([&file, &work.join("new")])
        .status()
        .is_ok_and(|s| s.success());
    let new = work.join("new/Voice Translate.app");
    if !unpacked || !new.join(EXE).is_file() {
        return Err("The download is damaged and was not installed".into());
    }
    let staged = update::staged_path(app);
    let _ = update::remove(&staged);
    fs::rename(new, staged).map_err(folder)
}
