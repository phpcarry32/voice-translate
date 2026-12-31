//! Update logic that does not touch the network: reading release data,
//! checking the checksum and swapping the executable with a way back.

use crate::version::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const REPOSITORY: &str = "phpcarry32/voice-translate";
pub const LATEST_RELEASE: &str =
    "https://api.github.com/repos/phpcarry32/voice-translate/releases/latest";
const DOWNLOADS: &str = "https://github.com/phpcarry32/voice-translate/releases/download/";
#[cfg(not(target_os = "macos"))]
const EXE: &str = "voice-translate.exe";
#[cfg(not(target_os = "macos"))]
const CHECKSUM: &str = "voice-translate.exe.sha256";
#[cfg(target_os = "macos")]
const EXE: &str = "voice-translate-mac.zip";
#[cfg(target_os = "macos")]
const CHECKSUM: &str = "voice-translate-mac.zip.sha256";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub exe_url: String,
    pub checksum_url: String,
}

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

/// Returns the release when it is newer than `current` and complete.
pub fn newer_release(json: &[u8], current: &Version) -> Result<Option<Release>, String> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
    }
    #[derive(Deserialize)]
    struct Raw {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        assets: Vec<Asset>,
    }
    let raw: Raw = serde_json::from_slice(json).map_err(|_| "Unexpected reply from GitHub")?;
    let version = Version::parse(&raw.tag_name).ok_or("Release has no valid version")?;
    if raw.draft || raw.prerelease || version <= *current {
        return Ok(None);
    }
    let url = |name: &str| {
        let asset = raw.assets.iter().find(|a| a.name == name);
        let url = asset
            .ok_or("The release is not complete yet")?
            .browser_download_url
            .clone();
        // Exactly the asset of this tag in this repository, nothing else.
        if url != format!("{DOWNLOADS}{}/{name}", raw.tag_name) {
            return Err("The release points to an unexpected address");
        }
        Ok(url)
    };
    Ok(Some(Release {
        exe_url: url(EXE)?,
        checksum_url: url(CHECKSUM)?,
        version,
    }))
}

/// Verifies data against the content of a `sha256sum` style file.
pub fn verify_checksum(data: &[u8], checksum_file: &str) -> bool {
    let expected = checksum_file
        .trim_start_matches('\u{feff}')
        .split_whitespace()
        .next()
        .unwrap_or_default();
    let actual: String = Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    expected.len() == 64 && expected.eq_ignore_ascii_case(&actual)
}

pub fn staged_path(exe: &Path) -> PathBuf {
    exe.with_extension(if cfg!(target_os = "macos") {
        "new.app"
    } else {
        "new.exe"
    })
}

pub fn backup_path(exe: &Path) -> PathBuf {
    exe.with_extension(if cfg!(target_os = "macos") {
        "old.app"
    } else {
        "old.exe"
    })
}

/// A program is a file on Windows and a folder on a Mac.
pub fn remove(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Puts the staged file in place of `exe`. Windows lets a running program be
/// renamed, so the old file is kept as a backup and restored on failure.
pub fn swap(exe: &Path) -> io::Result<()> {
    let (staged, backup) = (staged_path(exe), backup_path(exe));
    if !staged.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    if backup.exists() {
        remove(&backup)?;
    }
    fs::rename(exe, &backup)?;
    fs::rename(&staged, exe).inspect_err(|_| {
        let _ = fs::rename(&backup, exe);
    })
}

/// Undoes [`swap`].
pub fn roll_back(exe: &Path) -> io::Result<()> {
    let backup = backup_path(exe);
    if !backup.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    // A running program can be renamed but not deleted.
    let failed = staged_path(exe);
    let _ = remove(&failed);
    if exe.exists() {
        fs::rename(exe, &failed)?;
    }
    fs::rename(backup, exe)?;
    let _ = remove(&failed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str, base: &str, names: &[&str]) -> Vec<u8> {
        let assets: Vec<_> = names
            .iter()
            .map(|n| serde_json::json!({"name": n, "browser_download_url": format!("{base}{tag}/{n}")}))
            .collect();
        serde_json::to_vec(&serde_json::json!({"tag_name": tag, "assets": assets})).unwrap()
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn finds_only_newer_releases() {
        let j = json("v0.2.0", DOWNLOADS, &[EXE, CHECKSUM]);
        let r = newer_release(&j, &v("0.1.0")).unwrap().unwrap();
        assert_eq!(r.version, v("0.2.0"));
        assert!(r.exe_url.ends_with("/v0.2.0/voice-translate.exe"));
        assert_eq!(newer_release(&j, &v("0.2.0")), Ok(None));
        assert_eq!(newer_release(&j, &v("0.3.0")), Ok(None));
    }

    #[test]
    fn refuses_foreign_or_incomplete_releases() {
        let foreign = json(
            "v9.0.0",
            "https://github.com/someone/else/releases/download/",
            &[EXE, CHECKSUM],
        );
        assert!(newer_release(&foreign, &v("0.1.0")).is_err());
        let plain = json(
            "v9.0.0",
            &DOWNLOADS.replace("https", "http"),
            &[EXE, CHECKSUM],
        );
        assert!(newer_release(&plain, &v("0.1.0")).is_err());
        let no_sum = json("v9.0.0", DOWNLOADS, &[EXE]);
        assert!(newer_release(&no_sum, &v("0.1.0")).is_err());
        assert!(newer_release(b"<html>", &v("0.1.0")).is_err());
    }

    #[test]
    fn checksum() {
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_checksum(b"abc", sum));
        assert!(verify_checksum(
            b"abc",
            &format!("{}  voice-translate.exe\r\n", sum.to_uppercase())
        ));
        assert!(!verify_checksum(b"abd", sum));
        assert!(!verify_checksum(b"abc", ""));
        assert!(!verify_checksum(b"abc", &sum[..63]));
    }

    #[test]
    fn swap_and_roll_back() {
        let dir = std::env::temp_dir().join(format!("vt-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("voice-translate.exe");
        fs::write(&exe, "old").unwrap();
        assert!(swap(&exe).is_err(), "nothing staged");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        fs::write(staged_path(&exe), "new").unwrap();
        fs::write(backup_path(&exe), "ancient").unwrap();
        swap(&exe).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(fs::read_to_string(backup_path(&exe)).unwrap(), "old");
        roll_back(&exe).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        fs::remove_dir_all(dir).unwrap();
    }
}
