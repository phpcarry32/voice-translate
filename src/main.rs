#![windows_subsystem = "windows"]

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("Voice Translate is a program for Windows and Mac");

#[cfg(target_os = "macos")]
fn main() {
    use voice_translate::{
        mac::{
            app::{self, Options},
            sys, updater,
        },
        update,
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
        eprintln!("Voice Translate could not start: {e}");
        // A freshly installed version that cannot start gives way again.
        if let Some(app) = sys::bundle().filter(|_| updated) {
            if update::roll_back(&app).is_ok() {
                updater::start(&app);
            }
        }
        std::process::exit(1);
    }
}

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
