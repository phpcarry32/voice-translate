#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use voice_translate::{
        update,
        win::app::{self, Options},
    };
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    // The updater runs a new version once with this before it replaces the
    // old one.
    if has("--self-check") {
        return;
    }
    let options = Options {
        hidden: has("--hidden"),
        updated: has("--updated"),
    };
    let updated = options.updated;
    if let Err(e) = app::run(options) {
        // A freshly installed version that cannot start gives way again.
        if updated {
            if let Ok(exe) = std::env::current_exe() {
                if update::roll_back(&exe).is_ok() {
                    let _ = std::process::Command::new(&exe).spawn();
                    std::process::exit(1);
                }
            }
        }
        use windows::{
            core::{w, HSTRING},
            Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR},
        };
        let text = HSTRING::from(format!("Voice Translate could not start.\n\n{e}"));
        unsafe { MessageBoxW(None, &text, w!("Voice Translate"), MB_ICONERROR) };
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Voice Translate runs on Windows 10 and 11.");
}
