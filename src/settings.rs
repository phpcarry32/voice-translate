//! User settings and window geometry.

use crate::{hotkey::Hotkey, mode::Mode};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

pub const MIN_W: f32 = 300.0;
pub const MIN_H: f32 = 340.0;
pub const MAX_W: f32 = 680.0;
pub const MAX_H: f32 = 760.0;
pub const DEFAULT_W: f32 = 360.0;
pub const DEFAULT_H: f32 = 420.0;
pub const PILL_W: f32 = 268.0;
pub const PILL_H: f32 = 64.0;
pub const MIN_OPACITY: f32 = 0.35;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub always_on_top: bool,
    pub compact: bool,
    /// Top left corner in physical screen pixels.
    pub position: Option<(i32, i32)>,
    /// Full panel size in device independent pixels.
    pub size: (f32, f32),
    /// Strength of the dark tint, 0.35 to 1.
    pub opacity: f32,
    /// Empty turns the hotkey off.
    pub hotkey: String,
    pub check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            always_on_top: true,
            compact: false,
            position: None,
            size: (DEFAULT_W, DEFAULT_H),
            opacity: 0.72,
            hotkey: Hotkey::DEFAULT.to_string(),
            check_updates: true,
        }
    }
}

impl Settings {
    /// Reads settings. A missing or damaged file gives the defaults.
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default()
            .sanitized()
    }

    /// Writes through a temporary file so a crash cannot truncate the settings.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&tmp, path)
    }

    fn sanitized(mut self) -> Self {
        self.size = clamp_size(self.size.0, self.size.1);
        self.opacity = self.opacity.clamp(MIN_OPACITY, 1.0);
        if !self.hotkey.is_empty() && Hotkey::parse(&self.hotkey).is_none() {
            self.hotkey = Hotkey::DEFAULT.to_string();
        }
        self
    }
}

pub fn clamp_size(w: f32, h: f32) -> (f32, f32) {
    (w.clamp(MIN_W, MAX_W), h.clamp(MIN_H, MAX_H))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    fn overlap(self, o: Area) -> i64 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        i64::from(w.max(0)) * i64::from(h.max(0))
    }
}

/// Keeps a window reachable. A window that is mostly on some monitor keeps its
/// place; otherwise it is moved fully into the nearest work area.
pub fn keep_on_screen(win: Area, monitors: &[Area]) -> Area {
    let visible: i64 = monitors.iter().map(|m| win.overlap(*m)).sum();
    if visible * 2 >= i64::from(win.w) * i64::from(win.h) {
        return win;
    }
    let distance = |m: &Area| {
        let d = |a: i32, al: i32, b: i32, bl: i32| {
            (i64::from(a) + i64::from(al / 2)) - (i64::from(b) + i64::from(bl / 2))
        };
        let (dx, dy) = (d(win.x, win.w, m.x, m.w), d(win.y, win.h, m.y, m.h));
        dx * dx + dy * dy
    };
    let Some(m) = monitors.iter().min_by_key(|m| distance(m)) else {
        return win;
    };
    Area {
        x: win.x.min(m.x + m.w - win.w).max(m.x),
        y: win.y.min(m.y + m.h - win.h).max(m.y),
        ..win
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Area = Area {
        x: 0,
        y: 0,
        w: 1920,
        h: 1040,
    };

    fn at(x: i32, y: i32) -> Area {
        Area {
            x,
            y,
            w: 360,
            h: 420,
        }
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("vt-settings-{}", std::process::id()));
        let path = dir.join("a/settings.json");
        let s = Settings {
            mode: Mode::BnEn,
            position: Some((-500, 20)),
            always_on_top: false,
            ..Settings::default()
        };
        s.save(&path).unwrap();
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        fs::write(&path, "{ broken").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        fs::write(
            &path,
            r#"{"mode":"bn-bn","size":[9,9999],"opacity":0,"hotkey":"V","future":1}"#,
        )
        .unwrap();
        let s = Settings::load(&path);
        assert_eq!(s.mode, Mode::BnBn);
        assert_eq!(s.size, (MIN_W, MAX_H));
        assert_eq!(s.opacity, MIN_OPACITY);
        assert_eq!(s.hotkey, "Ctrl+Alt+Space");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn visible_window_stays() {
        assert_eq!(keep_on_screen(at(100, 100), &[HD]), at(100, 100));
        // Slightly over the edge is the user's choice.
        assert_eq!(keep_on_screen(at(-50, 100), &[HD]), at(-50, 100));
        let left = Area { x: -1920, ..HD };
        // Straddling two monitors is fine too.
        assert_eq!(keep_on_screen(at(-180, 9), &[HD, left]), at(-180, 9));
    }

    #[test]
    fn lost_window_returns() {
        // The left monitor was unplugged.
        assert_eq!(keep_on_screen(at(-1500, 300), &[HD]), at(0, 300));
        assert_eq!(keep_on_screen(at(5000, 5000), &[HD]), at(1560, 620));
        let right = Area { x: 1920, ..HD };
        assert_eq!(keep_on_screen(at(9000, 0), &[HD, right]), at(3480, 0));
    }
}
