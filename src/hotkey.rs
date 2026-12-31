//! Global hotkey text form, for example `Ctrl+Alt+Space`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows virtual-key code, on a Mac too.
    pub vk: u16,
}

const NAMED: &[(&str, u16)] = &[
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Tab", 0x09),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Insert", 0x2D),
    ("Pause", 0x13),
    ("ScrollLock", 0x91),
];

impl Hotkey {
    /// On a Mac, Ctrl+Option+Space already switches the keyboard language.
    pub const DEFAULT: Hotkey = Hotkey {
        ctrl: true,
        alt: cfg!(not(target_os = "macos")),
        shift: cfg!(target_os = "macos"),
        win: false,
        vk: 0x20,
    };

    /// Finishes a recording. Only taken from other apps while recording, so a
    /// plain key is fine.
    pub const DEFAULT_STOP: Hotkey = Hotkey {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        vk: 0x20,
    };

    /// For a key that is always active: a plain letter or the space bar must
    /// not be taken away from every other app.
    pub fn is_global(self) -> bool {
        let function_key = (0x70..=0x87).contains(&self.vk);
        self.is_known() && (function_key || self.ctrl || self.alt || self.win)
    }

    pub fn is_known(self) -> bool {
        key_name(self.vk).is_some()
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut k = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: 0,
        };
        for part in s.split('+').map(str::trim) {
            if k.vk != 0 {
                return None;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => k.ctrl = true,
                "alt" | "option" => k.alt = true,
                "shift" => k.shift = true,
                "win" | "cmd" => k.win = true,
                p => k.vk = key_code(p)?,
            }
        }
        k.is_known().then_some(k)
    }
}

fn key_code(lower: &str) -> Option<u16> {
    if let [c] = lower.as_bytes() {
        if c.is_ascii_alphanumeric() {
            return Some(u16::from(c.to_ascii_uppercase()));
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    NAMED
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(lower))
        .map(|&(_, vk)| vk)
}

fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(vk as u8).to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => NAMED
            .iter()
            .find(|&&(_, v)| v == vk)
            .map(|(n, _)| (*n).to_owned()),
    }
}

const ALT: &str = if cfg!(target_os = "macos") {
    "Option+"
} else {
    "Alt+"
};
const WIN: &str = if cfg!(target_os = "macos") {
    "Cmd+"
} else {
    "Win+"
};

impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, ALT),
            (self.shift, "Shift+"),
            (self.win, WIN),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(key_name(self.vk).as_deref().unwrap_or("?"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Modifier names differ, the rest is the same.
    fn native(s: &str) -> String {
        s.replace("Alt+", ALT).replace("Win+", WIN)
    }

    #[test]
    fn round_trips() {
        for s in ["Ctrl+Alt+Space", "Ctrl+Shift+V", "F9", "Win+F24", "Alt+7"] {
            assert_eq!(Hotkey::parse(s).unwrap().to_string(), native(s));
            assert_eq!(Hotkey::parse(&native(s)), Hotkey::parse(s));
        }
        let default = if cfg!(target_os = "macos") {
            "ctrl + shift + space"
        } else {
            "ctrl + alt + space"
        };
        assert_eq!(Hotkey::parse(default), Some(Hotkey::DEFAULT));
    }

    #[test]
    fn plain_keys_are_not_global() {
        for s in ["V", "Shift+V", "Space", "Enter"] {
            assert!(!Hotkey::parse(s).unwrap().is_global(), "{s}");
        }
        for s in ["F9", "Ctrl+V", "Win+Space"] {
            assert!(Hotkey::parse(s).unwrap().is_global(), "{s}");
        }
        assert_eq!(Hotkey::parse("Space"), Some(Hotkey::DEFAULT_STOP));
    }

    #[test]
    fn rejects_unknown() {
        for s in ["", "Ctrl", "Ctrl+", "Ctrl+A+B", "F0", "F25", "Ctrl+Nope"] {
            assert_eq!(Hotkey::parse(s), None, "{s}");
        }
    }
}
