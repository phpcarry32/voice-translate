//! Uses the finished program the way a person does: real mouse clicks on the
//! real window, sound on the default microphone, text read back from the
//! target app. It moves the mouse and types, so run it on a test machine.
//!
//! `cargo run --example e2e -- <voice-translate.exe> <out folder> [<wav folder>]`
//!
//! Without a WAV folder only the window is tested. With one, `en.wav` and
//! `bn.wav` are played into a virtual audio cable and Google Translate is used.

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use std::{
        path::{Path, PathBuf},
        process::{Child, Command},
        thread::sleep,
        time::{Duration, Instant},
    };
    use voice_translate::{
        layout::{self, Hit},
        mode::Mode,
        settings::{DEFAULT_H, DEFAULT_W, PILL_W, SETTINGS_H, SETTINGS_W},
        win::{app::CLASS, browser, input::set_foreground, sys},
    };
    use windows::{
        core::{w, BOOL, PCWSTR},
        Win32::{
            Foundation::*,
            Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
            UI::{
                HiDpi::{
                    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                },
                Input::KeyboardAndMouse::*,
                WindowsAndMessaging::*,
            },
        },
    };

    fn ms(n: u64) {
        sleep(Duration::from_millis(n));
    }

    fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(v) = f() {
                return v;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            ms(50);
        }
    }

    struct Test {
        out: PathBuf,
        hwnd: HWND,
        failures: u32,
    }

    fn rect(h: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r).unwrap() };
        r
    }

    fn mouse(x: i32, y: i32, flags: MOUSE_EVENT_FLAGS) {
        unsafe {
            SetCursorPos(x, y).unwrap();
            let i = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            };
            SendInput(&[i], size_of::<INPUT>() as i32);
        }
        ms(60);
    }

    fn click(x: i32, y: i32) {
        mouse(x, y, MOUSEEVENTF_MOVE);
        mouse(x, y, MOUSEEVENTF_LEFTDOWN);
        mouse(x, y, MOUSEEVENTF_LEFTUP);
    }

    fn drag(from: (i32, i32), to: (i32, i32)) {
        mouse(from.0, from.1, MOUSEEVENTF_MOVE);
        mouse(from.0, from.1, MOUSEEVENTF_LEFTDOWN);
        for i in 1..=10 {
            let at = |a: i32, b: i32| a + (b - a) * i / 10;
            mouse(at(from.0, to.0), at(from.1, to.1), MOUSEEVENTF_MOVE);
        }
        mouse(to.0, to.1, MOUSEEVENTF_LEFTUP);
        ms(200);
    }

    fn key(vk: VIRTUAL_KEY, up: bool) {
        let i = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    ..Default::default()
                },
            },
        };
        unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
        ms(30);
    }

    fn text_of(h: HWND) -> String {
        let mut buf = vec![0u16; 4096];
        let n = unsafe {
            SendMessageW(
                h,
                WM_GETTEXT,
                Some(WPARAM(buf.len())),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            )
        };
        String::from_utf16_lossy(&buf[..n.0 as usize])
    }

    fn windows() -> Vec<HWND> {
        unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
            unsafe {
                if IsWindowVisible(h).as_bool() {
                    (*(p.0 as *mut Vec<HWND>)).push(h);
                }
            }
            true.into()
        }
        let mut v: Vec<HWND> = vec![];
        unsafe { EnumWindows(Some(each), LPARAM(&raw mut v as isize)).unwrap() };
        v
    }

    fn windows_of(pid: u32) -> Vec<HWND> {
        let owner = |h: &HWND| {
            let mut p = 0;
            unsafe { GetWindowThreadProcessId(*h, Some(&mut p)) };
            p == pid
        };
        windows().into_iter().filter(owner).collect()
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Light {
        Red,
        Mint,
        Amber,
        Other,
    }

    impl Test {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{} {what}", if ok { "PASS" } else { "FAIL" });
            self.failures += u32::from(!ok);
        }

        fn point(&self, hit: Hit) -> (i32, i32) {
            let hits = layout::panel(DEFAULT_W, DEFAULT_H, &[]).hits;
            let (x, y) = hits.iter().find(|h| h.0 == hit).unwrap().1.center();
            self.at(x, y)
        }

        /// Layout coordinates to screen pixels.
        fn at(&self, x: f32, y: f32) -> (i32, i32) {
            let r = rect(self.hwnd);
            let s = (r.right - r.left) as f32 / DEFAULT_W;
            (r.left + (x * s) as i32, r.top + (y * s) as i32)
        }

        fn click(&self, hit: Hit) {
            let (x, y) = self.point(hit);
            click(x, y);
        }

        /// The colour of the microphone button as it is on the screen.
        fn light(&self) -> Light {
            let m = layout::panel(DEFAULT_W, DEFAULT_H, &[]).mic;
            let (x, y) = self.at(m.x + m.w * 0.5, m.y + m.h * 0.86);
            let c = unsafe {
                let dc = GetDC(None);
                let c = GetPixel(dc, x, y).0;
                ReleaseDC(None, dc);
                c
            };
            let (r, g, b) = (c & 255, c >> 8 & 255, c >> 16 & 255);
            match () {
                _ if r > 180 && g < 120 => Light::Red,
                _ if g > 170 && r < 140 => Light::Mint,
                _ if r > 180 && g > 130 && b < 130 => Light::Amber,
                _ => Light::Other,
            }
        }

        fn wait_light(&self, l: Light, secs: u64) -> bool {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                if self.light() == l {
                    return true;
                }
                ms(40);
            }
            println!("  the button is {:?}, not {l:?}", self.light());
            self.shot("unexpected");
            false
        }

        fn shot(&self, name: &str) {
            let file = self.out.join(format!("{name}.png"));
            let script = format!(
                "Add-Type -A System.Windows.Forms,System.Drawing;\
                 $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;\
                 $i=New-Object Drawing.Bitmap $b.Width,$b.Height;\
                 $g=[Drawing.Graphics]::FromImage($i);\
                 $g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('{}')",
                file.display()
            );
            powershell(&script);
        }
    }

    fn powershell(script: &str) -> String {
        let o = Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }

    /// Notepad takes a moment to work through typed letters.
    fn settled_text(edit: HWND) -> String {
        let mut last = text_of(edit);
        loop {
            ms(400);
            let now = text_of(edit);
            if now == last {
                return now;
            }
            last = now;
        }
    }

    fn play(wav: &Path) {
        powershell(&format!(
            "(New-Object Media.SoundPlayer '{}').PlaySync()",
            wav.display()
        ));
    }

    fn memory(name: &str) {
        println!(
            "memory of {name}: {}",
            powershell(&format!(
                "Get-Process {name} | ForEach-Object {{ '{{0}}: private {{1:n1}} MB, working set {{2:n1}} MB, cpu {{3:n2}} s' \
                 -f $_.Id, ($_.PrivateMemorySize64/1MB), ($_.WorkingSet64/1MB), $_.CPU }}"
            ))
        );
    }

    struct Target {
        process: Child,
        window: HWND,
    }

    fn notepad() -> (Target, HWND) {
        let process = Command::new("notepad.exe").spawn().unwrap();
        let pid = process.id();
        let window = until("Notepad", 10, || windows_of(pid).first().copied());
        let edit = unsafe { FindWindowExW(Some(window), None, w!("Edit"), None) }.unwrap();
        unsafe { SetWindowPos(window, None, 40, 40, 560, 300, SWP_NOZORDER).unwrap() };
        (Target { process, window }, edit)
    }

    /// A page whose title always repeats what is in its text field.
    fn form(out: &Path) -> Target {
        let page = "data:text/html,<body style='background:linear-gradient(45deg,orange,teal)'>\
                    <textarea autofocus rows=6 cols=50 oninput='document.title=`form:`+value'>\
                    </textarea><title>form:</title>";
        let process = Command::new(browser::find().expect("Chrome is installed"))
            .arg(format!(
                "--user-data-dir={}",
                out.join("form-profile").display()
            ))
            .args(["--no-first-run", "--no-default-browser-check"])
            .args(["--window-position=40,360", "--window-size=700,380"])
            .arg(format!("--app={page}"))
            .spawn()
            .unwrap();
        let window = until("the form", 20, || {
            windows()
                .into_iter()
                .find(|h| text_of(*h).starts_with("form:"))
        });
        ms(1500);
        Target { process, window }
    }

    fn foreground() -> HWND {
        unsafe { GetForegroundWindow() }
    }

    pub fn run() {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        let exe = std::fs::canonicalize(&args[0]).unwrap();
        let _ = std::fs::create_dir_all(&args[1]);
        let out = PathBuf::from(
            std::fs::canonicalize(&args[1])
                .unwrap()
                .to_string_lossy()
                .trim_start_matches(r"\\?\"),
        );

        let (mut pad, edit) = notepad();
        set_foreground(pad.window);
        let mut app = Command::new(&exe).spawn().unwrap();
        let hwnd = until("the widget", 15, || {
            unsafe { FindWindowW(CLASS, PCWSTR::null()) }
                .ok()
                .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
        });
        let mut t = Test {
            out,
            hwnd,
            failures: 0,
        };
        ms(1200);
        window(&mut t, &pad);
        memory("voice-translate");
        if let Some(wavs) = args.get(2) {
            live(&mut t, &pad, edit, wavs);
        }

        unsafe { PostMessageW(Some(t.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
        let end = Instant::now() + Duration::from_secs(12);
        while app.try_wait().unwrap().is_none() && Instant::now() < end {
            ms(100);
        }
        let left = app.try_wait().unwrap();
        t.check("quits cleanly", left.is_some_and(|s| s.success()));
        let _ = app.kill();
        update(&mut t, &exe);
        let _ = pad.process.kill();
        println!("{} failures", t.failures);
        std::process::exit(i32::from(t.failures > 0));
    }

    fn window(t: &mut Test, pad: &Target) {
        t.shot("ready");
        t.check(
            "starting does not take the focus",
            foreground() == pad.window,
        );
        let light = t.wait_light(Light::Mint, 5);
        t.check("shows the ready state", light);

        let topmost = |t: &Test| unsafe {
            GetWindowLongPtrW(t.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
        };
        let before = topmost(t);
        t.click(Hit::Pin);
        let after = topmost(t);
        t.click(Hit::Pin);
        t.check("pin changes always on top", before && !after && topmost(t));

        let r = rect(t.hwnd);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        drag(
            (r.left + w / 2, r.top + 4 + h / 2),
            (r.left + w / 2 - 90, r.top + 4 + h / 2 - 70),
        );
        let m = rect(t.hwnd);
        t.check(
            "dragging moves it",
            (m.left, m.top) == (r.left - 90, r.top - 70) && m.right - m.left == w,
        );
        drag((m.left + 1, m.top + 1), (m.left - 99, m.top - 49));
        let b = rect(t.hwnd);
        t.check(
            "dragging a corner resizes it",
            (b.right, b.bottom) == (m.right, m.bottom)
                && (b.right - b.left, b.bottom - b.top) == (w + 100, h + 50),
        );
        t.shot("resized");
        drag((b.left + 1, b.top + 1), (b.left + 900, b.top + 900));
        let s = rect(t.hwnd);
        t.check(
            "it stops at the smallest size",
            (s.right, s.bottom) == (b.right, b.bottom) && s.right - s.left < w,
        );
        // Back to the standard size, which the other steps rely on.
        drag((s.left + 1, s.top + 1), (s.right - w + 1, s.bottom - h + 1));
        let r = rect(t.hwnd);
        t.check(
            "it returns to the standard size",
            (r.right - r.left, r.bottom - r.top) == (w, h),
        );

        t.click(Hit::Compact);
        ms(300);
        let c = rect(t.hwnd);
        t.shot("compact");
        t.check(
            "compact view",
            c.right - c.left == (PILL_W * w as f32 / DEFAULT_W).round() as i32,
        );
        let e = layout::pill().hits[1].1.center();
        let s = w as f32 / DEFAULT_W;
        click(c.left + (e.0 * s) as i32, c.top + (e.1 * s) as i32);
        ms(300);
        t.check("expands again", rect(t.hwnd).right - rect(t.hwnd).left == w);

        t.click(Hit::Settings);
        ms(300);
        t.shot("settings");
        let big = rect(t.hwnd);
        let s = (big.right - big.left) as f32 / SETTINGS_W;
        let page = layout::settings_page(SETTINGS_W, SETTINGS_H, 0).hits;
        let on_page = |hit: Hit| {
            let (x, y) = page.iter().find(|h| h.0 == hit).unwrap().1.center();
            click(big.left + (x * s) as i32, big.top + (y * s) as i32);
        };
        t.check("settings get more room", big.bottom - big.top > 2 * h);
        t.check("clicks never took the focus", foreground() == pad.window);

        // Change the finish shortcut to F8 and look for it in the file.
        let file = sys::settings_path();
        let saved = |what: &str| std::fs::read_to_string(&file).unwrap().contains(what);
        on_page(Hit::StopKey);
        ms(300);
        t.shot("shortcut");
        key(VK_F8, false);
        key(VK_F8, true);
        ms(300);
        t.check(
            "the finish shortcut can be changed",
            saved(r#""stop_key": "F8""#),
        );
        t.check(
            "the focus comes back afterwards",
            foreground() == pad.window,
        );
        on_page(Hit::StartKey);
        ms(300);
        key(VK_SPACE, false);
        key(VK_SPACE, true);
        ms(200);
        t.check(
            "a plain key cannot start",
            !saved(r#""start_key": "Space""#),
        );
        key(VK_F9, false);
        key(VK_F9, true);
        ms(300);
        t.check(
            "the start shortcut can be changed",
            saved(r#""start_key": "F9""#),
        );

        on_page(Hit::Microphone);
        ms(600);
        t.shot("microphones");
        println!("  microphones: {:?}", voice_translate::win::mic::list());
        // Second entry: a named device, when there is one.
        for k in [VK_DOWN, VK_DOWN, VK_RETURN] {
            key(k, false);
            key(k, true);
            ms(150);
        }
        ms(400);
        println!("  chosen: {}", std::fs::read_to_string(&file).unwrap());
        on_page(Hit::Back);
        ms(300);
        t.check("the menu gave the focus back", foreground() == pad.window);
        let r = rect(t.hwnd);
        t.check(
            "closing the settings shrinks it",
            (r.right - r.left, r.bottom - r.top) == (w, h),
        );
    }

    /// Installs "updates" into a copy of the program.
    fn update(t: &mut Test, exe: &Path) {
        use voice_translate::win::{sys, updater};
        println!("  release check: {:?}", updater::check());

        let was = sys::autostart();
        let on = sys::set_autostart(true) && sys::autostart();
        let off = sys::set_autostart(false) && !sys::autostart();
        t.check("start with Windows can be switched", !was && on && off);

        let dir = t.out.join("installed");
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("voice-translate.exe");
        let good = std::fs::read(exe).unwrap();
        std::fs::write(&copy, b"old version").unwrap();
        let sum = |data: &[u8]| {
            use sha2::Digest;
            let hash = sha2::Sha256::digest(data);
            hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let same = || std::fs::read(&copy).unwrap() == b"old version";

        let r = updater::replace(&copy, &good, &sum(b"something else"));
        println!("  wrong checksum: {r:?}");
        t.check("update: wrong checksum is refused", r.is_err() && same());
        let r = updater::replace(&copy, b"not a program", &sum(b"not a program"));
        println!("  broken program: {r:?}");
        t.check("update: a broken program is refused", r.is_err() && same());

        let r = updater::replace(&copy, &good, &sum(&good));
        println!("  good program: {r:?}");
        let h = until("the updated widget", 15, || {
            unsafe { FindWindowW(CLASS, PCWSTR::null()) }.ok()
        });
        ms(1500);
        t.check(
            "update: the new version replaces the old one and starts",
            r.is_ok()
                && std::fs::read(&copy).unwrap() == good
                && !dir.join("voice-translate.old.exe").exists()
                && !dir.join("voice-translate.new.exe").exists(),
        );
        unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
        ms(1500);
    }

    /// Records one sentence. Returns false when listening never began.
    fn record(t: &mut Test, name: &str, wav: &Path, target: HWND) -> bool {
        let start = Instant::now();
        t.click(Hit::Mic);
        let ok = t.wait_light(Light::Red, 30);
        println!(
            "  {name}: listening after {:.1} s",
            start.elapsed().as_secs_f32()
        );
        t.check(&format!("{name}: listens"), ok);
        t.check(
            &format!("{name}: target keeps the focus"),
            foreground() == target,
        );
        if ok {
            let player = {
                let wav = wav.to_owned();
                std::thread::spawn(move || play(&wav))
            };
            ms(3000);
            t.shot(&format!("{name}-listening"));
            let _ = player.join();
            ms(800);
        }
        ok
    }

    fn live(t: &mut Test, pad: &Target, edit: HWND, wavs: &Path) {
        let bangla = |s: &str| {
            s.chars()
                .filter(|c| ('\u{980}'..='\u{9FF}').contains(c))
                .count()
        };

        // English to Bangla, into Notepad.
        if record(t, "en-bn", &wavs.join("en.wav"), pad.window) {
            t.click(Hit::Mic);
            ms(150);
            t.shot("translating");
            let ok = t.wait_light(Light::Mint, 20);
            t.shot("added");
            let text = text_of(edit);
            println!("  Notepad: {text}");
            t.check("en-bn: Bangla text in Notepad", ok && bangla(&text) > 15);
            t.check("en-bn: inserted once", text.matches("সকাল").count() == 1);
        }
        memory("voice-translate");
        memory("chrome");
        ms(2500);

        // Bangla to English, into a form in a browser.
        let mut form = form(&t.out);
        set_foreground(form.window);
        t.click(Hit::Mode(Mode::BnEn));
        ms(300);
        if record(t, "bn-en", &wavs.join("bn.wav"), form.window) {
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Mint, 20);
            ms(300);
            let text = text_of(form.window);
            println!("  form: {text}");
            t.check(
                "bn-en: English text in the form",
                ok && text.to_lowercase().contains("tea") && bangla(&text) == 0,
            );
            t.shot("form");
        }
        ms(2500);

        // Bangla as spoken.
        t.click(Hit::Mode(Mode::BnBn));
        ms(300);
        let before = text_of(form.window);
        if record(t, "bn-bn", &wavs.join("bn.wav"), form.window) {
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Mint, 20);
            ms(300);
            let text = text_of(form.window);
            println!("  form: {text}");
            t.check(
                "bn-bn: recognised Bangla in the form",
                ok && bangla(&text) > 15 && text.len() > before.len(),
            );
        }
        ms(2500);

        // The user moves to another window: nothing may be typed anywhere.
        let (a, b) = (text_of(edit), text_of(form.window));
        if record(t, "moved", &wavs.join("bn.wav"), form.window) {
            set_foreground(pad.window);
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Amber, 20);
            t.shot("held");
            t.check("moved: the text is kept, not typed", ok);
            t.check(
                "moved: both windows are unchanged",
                (text_of(edit), text_of(form.window)) == (a.clone(), b.clone()),
            );
            // The microphone button now copies.
            t.click(Hit::Mic);
            let copied =
                powershell("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard");
            t.check("moved: copy works", bangla(&copied) > 15);
            t.click(Hit::Mode(Mode::EnBn));
        }

        // Escape while recording.
        if record(t, "escape", &wavs.join("en.wav"), pad.window) {
            key(VK_ESCAPE, false);
            key(VK_ESCAPE, true);
            let ok = t.wait_light(Light::Mint, 5);
            ms(4000);
            t.check("escape: cancels without typing", ok && text_of(edit) == a);
        }

        // Keyboard only: F9 starts, F8 finishes, twice in a row.
        let tap = |k| {
            key(k, false);
            key(k, true);
        };
        let stamp = |what: &str| {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
                % 1_000_000;
            println!("  T {t} {what}");
        };
        let _ = std::fs::remove_file("C:/vt-trace.txt");
        for round in 1..=8 {
            if round == 5 {
                std::fs::write("C:/vt-nodrain", "").unwrap();
            }
            let before = text_of(edit);
            tap(VK_F8);
            tap(VK_F9);
            let ok = t.wait_light(Light::Red, 30);
            t.check(&format!("keyboard {round}: starts"), ok);
            stamp("play");
            play(&wavs.join("en.wav"));
            stamp("played");
            ms(200);
            tap(VK_F8);
            stamp("finish");
            let end = Instant::now();
            let ok = t.wait_light(Light::Mint, 20);
            println!(
                "  typed {:.1} s after finishing",
                end.elapsed().as_secs_f32()
            );
            let text = settled_text(edit);
            let new = text.strip_prefix(before.as_str()).unwrap_or_default();
            println!("  Notepad: {new}");
            t.check(
                &format!("keyboard {round}: the first and the last words are typed"),
                ok && new.contains("সকাল")
                    && new.matches("সকাল").count() == 1
                    && new.contains("চা ")
                    && new.ends_with(' '),
            );
            ms(2500);
        }

        let mut last = String::new();
        for l in std::fs::read_to_string("C:/vt-trace.txt").unwrap().lines() {
            let (_, rest) = l.split_once(' ').unwrap();
            if rest != last {
                println!("  T {l}");
                last = rest.to_owned();
            }
        }
        // Silence.
        let before = text_of(edit);
        tap(VK_F9);
        let ok = t.wait_light(Light::Red, 30);
        t.check("silence: listens", ok);
        ms(1500);
        tap(VK_F8);
        ms(8000);
        t.shot("no-speech");
        t.check("silence: types nothing", text_of(edit) == before);
        let _ = form.process.kill();
    }
}
