//! Uses the finished Mac app the way a person does: real mouse clicks on the
//! real window, sound on the default microphone, text read back from the
//! target app. It moves the mouse and types, so run it on a test machine.
//!
//! `cargo run --example e2e_mac -- <Voice Translate.app> <out folder> [<wav folder>]`
//!
//! Without a WAV folder only the window is tested. With one, `en.wav` and
//! `bn.wav` are played into a virtual audio cable and Google Translate is used.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::AllocAnyThread;
    use objc2_app_kit::{NSBitmapImageRep, NSColorSpace, NSRunningApplication};
    use objc2_core_foundation::{
        CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
    };
    use objc2_core_graphics::*;
    use objc2_foundation::{NSData, NSDate, NSRunLoop};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        path::{Path, PathBuf},
        process::{Child, Command},
        ptr::NonNull,
        sync::{Arc, Mutex},
        thread::sleep,
        time::{Duration, Instant},
    };
    use voice_translate::{
        layout::{self, Hit},
        mac::{browser, input, mic, sys, updater},
        mode::Mode,
        settings::{DEFAULT_H, DEFAULT_W, PILL_W, SETTINGS_H, SETTINGS_W},
    };

    const F8: u16 = 100;
    const F9: u16 = 101;
    const ESCAPE: u16 = 53;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
        fn AXUIElementCopyAttributeValue(
            element: *const CFType,
            name: *const CFString,
            out: *mut *mut CFType,
        ) -> i32;
    }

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

    fn shell(program: &str, args: &[&str]) -> String {
        let o = Command::new(program).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    struct Window {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        layer: i64,
    }

    /// Windows of a process on the screen that are larger than an icon.
    fn windows_of(pid: i32) -> Vec<Window> {
        let list = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0).unwrap();
        let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> =
            unsafe { CFRetained::cast_unchecked(list) };
        let read = |w: &CFDictionary<CFString, CFType>| unsafe {
            let number = |key: &CFString| w.get(key)?.downcast_ref::<CFNumber>()?.as_i64();
            if number(kCGWindowOwnerPID)? != i64::from(pid) {
                return None;
            }
            let b = w.get(kCGWindowBounds)?;
            let mut r = CGRect::ZERO;
            CGRectMakeWithDictionaryRepresentation(b.downcast_ref::<CFDictionary>(), &mut r);
            Some(Window {
                x: r.origin.x as i32,
                y: r.origin.y as i32,
                w: r.size.width as i32,
                h: r.size.height as i32,
                layer: number(kCGWindowLayer)?,
            })
        };
        list.iter()
            .filter_map(|w| read(&w))
            .filter(|w| w.w > 60 && w.h > 40)
            .collect()
    }

    fn mouse(x: i32, y: i32, kind: CGEventType) {
        let p = CGPoint::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
        let e = CGEvent::new_mouse_event(None, kind, p, CGMouseButton::Left);
        CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
        ms(60);
    }

    fn click(x: i32, y: i32) {
        mouse(x, y, CGEventType::MouseMoved);
        mouse(x, y, CGEventType::LeftMouseDown);
        mouse(x, y, CGEventType::LeftMouseUp);
    }

    fn drag(from: (i32, i32), to: (i32, i32)) {
        mouse(from.0, from.1, CGEventType::MouseMoved);
        mouse(from.0, from.1, CGEventType::LeftMouseDown);
        for i in 1..=10 {
            let at = |a: i32, b: i32| a + (b - a) * i / 10;
            mouse(
                at(from.0, to.0),
                at(from.1, to.1),
                CGEventType::LeftMouseDragged,
            );
        }
        mouse(to.0, to.1, CGEventType::LeftMouseUp);
        ms(300);
    }

    fn tap(code: u16) {
        // A real keyboard marks its F keys like this.
        let f_key = matches!(code, F8 | F9);
        press(code, if f_key { 0x80_0000 } else { 0 });
    }

    fn press(code: u16, flags: u64) {
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(None, code, down);
            CGEvent::set_flags(e.as_deref(), CGEventFlags(flags));
            CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
            ms(40);
        }
    }

    /// What the focused text field of an app holds.
    fn field_text(pid: i32) -> Option<String> {
        unsafe {
            let get = |e: &CFType, name: &'static str| {
                let mut out = std::ptr::null_mut();
                let name = CFString::from_static_str(name);
                let r = AXUIElementCopyAttributeValue(e, &*name, &mut out);
                if r != 0 {
                    println!("  accessibility error {r} for {name}");
                }
                Some(CFRetained::from_raw(NonNull::new(out)?))
            };
            let app = CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid))?);
            let field = get(&app, "AXFocusedUIElement")?;
            let value = get(&field, "AXValue")?;
            Some(value.downcast_ref::<CFString>()?.to_string())
        }
    }

    /// Text that stopped changing: programs take a moment to work through
    /// typed letters.
    fn settled(f: impl Fn() -> String) -> String {
        let mut last = f();
        loop {
            ms(400);
            let now = f();
            if now == last {
                return now;
            }
            last = now;
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Light {
        Red,
        Mint,
        Amber,
        Other,
    }

    struct Test {
        out: PathBuf,
        pid: i32,
        failures: u32,
    }

    impl Test {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{} {what}", if ok { "PASS" } else { "FAIL" });
            self.failures += u32::from(!ok);
        }

        fn window(&self) -> Window {
            until("the widget", 15, || {
                windows_of(self.pid).into_iter().find(|w| w.layer < 25)
            })
        }

        /// The window once it stopped changing.
        fn settled(&self) -> Window {
            let mut last = self.window();
            loop {
                ms(500);
                let now = self.window();
                if now == last {
                    return now;
                }
                last = now;
            }
        }

        /// Checks something that may take the app a moment.
        fn soon(&mut self, what: &str, ok: impl Fn(&Self) -> bool) {
            let end = Instant::now() + Duration::from_secs(3);
            while !ok(self) && Instant::now() < end {
                ms(50);
            }
            let ok = ok(self);
            self.check(what, ok);
        }

        fn at(&self, x: f32, y: f32) -> (i32, i32) {
            let r = self.window();
            (r.x + x as i32, r.y + y as i32)
        }

        fn click(&self, hit: Hit) {
            let hits = layout::panel(DEFAULT_W, DEFAULT_H, &[]).hits;
            let (x, y) = hits.iter().find(|h| h.0 == hit).unwrap().1.center();
            let (x, y) = self.at(x, y);
            click(x, y);
        }

        /// The colour of the microphone button as it is on the screen.
        fn light(&self) -> Light {
            let m = layout::panel(DEFAULT_W, DEFAULT_H, &[]).mic;
            let (x, y) = self.at(m.x + m.w * 0.5, m.y + m.h * 0.86);
            let file = self.out.join("pixel.png");
            let part = format!("-R{x},{y},2,2");
            shell("screencapture", &["-x", &part, file.to_str().unwrap()]);
            let read = || {
                let data = NSData::with_bytes(&std::fs::read(&file).ok()?);
                let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &data)?;
                let c = rep.colorAtX_y(0, 0)?;
                c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
            };
            let Some(c) = read() else {
                return Light::Other;
            };
            let (r, g, b) = (c.redComponent(), c.greenComponent(), c.blueComponent());
            match () {
                _ if r > 0.7 && g < 0.47 => Light::Red,
                _ if g > 0.66 && r < 0.55 => Light::Mint,
                _ if r > 0.7 && g > 0.5 && b < 0.51 => Light::Amber,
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
            self.shot(&format!("unexpected-{l:?}"));
            false
        }

        fn shot(&self, name: &str) {
            let file = self.out.join(format!("{name}.png"));
            shell("screencapture", &["-x", file.to_str().unwrap()]);
        }
    }

    fn front() -> i32 {
        // The system only tells news to a program that listens.
        let now = NSDate::dateWithTimeIntervalSinceNow(0.05);
        NSRunLoop::currentRunLoop().runUntilDate(&now);
        input::front_pid().unwrap_or(0)
    }

    fn activate(pid: i32) {
        if let Some(a) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
            a.activateWithOptions(
                objc2_app_kit::NSApplicationActivationOptions::ActivateAllWindows,
            );
        }
        let end = Instant::now() + Duration::from_secs(5);
        while front() != pid && Instant::now() < end {
            ms(50);
        }
        ms(300);
    }

    fn pid_of(pattern: &str) -> Option<i32> {
        shell("pgrep", &["-n", "-f", pattern])
            .lines()
            .next()?
            .parse()
            .ok()
    }

    fn textedit(out: &Path) -> i32 {
        let file = out.join("notes.txt");
        std::fs::write(&file, "").unwrap();
        shell("open", &["-a", "TextEdit", file.to_str().unwrap()]);
        let pid = until("TextEdit", 20, || pid_of("MacOS/TextEdit"));
        until("its window", 20, || {
            windows_of(pid).into_iter().find(|w| w.layer == 0)
        });
        ms(1500);
        activate(pid);
        pid
    }

    /// A page that reports what is in its text field.
    struct Form {
        chrome: Child,
        text: Arc<Mutex<String>>,
    }

    fn form(out: &Path) -> Form {
        const PAGE: &str = "<!doctype html><meta charset=utf-8><title>form</title>\
             <body style='background:linear-gradient(45deg,orange,teal)'>\
             <textarea autofocus rows=6 cols=50 \
             oninput='fetch(\"/\",{method:\"POST\",body:value})'></textarea>";
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", server.local_addr().unwrap());
        let text = Arc::new(Mutex::new(String::new()));
        let shared = text.clone();
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
                let mut all = Vec::new();
                let mut buf = [0; 4096];
                while let Ok(n) = s.read(&mut buf) {
                    all.extend_from_slice(&buf[..n]);
                    let head = String::from_utf8_lossy(&all).to_lowercase();
                    let Some((head, _)) = head.split_once("\r\n\r\n") else {
                        if n == 0 {
                            break;
                        }
                        continue;
                    };
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
                        .unwrap_or(0);
                    if n == 0 || all.len() >= head.len() + 4 + length {
                        break;
                    }
                }
                let all = String::from_utf8_lossy(&all);
                let mut page = PAGE;
                if let Some((head, body)) = all.split_once("\r\n\r\n") {
                    if head.starts_with("POST") {
                        *shared.lock().unwrap() = body.to_owned();
                        page = "";
                    }
                }
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{page}",
                    page.len()
                );
            }
        });
        let chrome = Command::new(browser::find().expect("Chrome is installed"))
            .arg(format!(
                "--user-data-dir={}",
                out.join("form-profile").display()
            ))
            .args(["--no-first-run", "--no-default-browser-check"])
            .arg("--disable-features=MediaRouter")
            .args(["--window-position=20,400", "--window-size=600,300"])
            .arg(format!("--app={address}"))
            .spawn()
            .unwrap();
        let pid = chrome.id() as i32;
        until("the form", 30, || {
            windows_of(pid).into_iter().find(|w| w.layer == 0)
        });
        ms(2500);
        activate(pid);
        Form { chrome, text }
    }

    fn start(app: &Path) -> i32 {
        shell("open", &["-n", app.to_str().unwrap()]);
        until("the app", 15, || {
            pid_of(&format!("{}/Contents/MacOS", app.display()))
        })
    }

    pub fn run() {
        let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        let app = std::fs::canonicalize(&args[0]).unwrap();
        let _ = std::fs::create_dir_all(&args[1]);
        let out = std::fs::canonicalize(&args[1]).unwrap();
        println!(
            "  this test may use the keyboard: {}",
            input::may_type(false)
        );

        let pad = textedit(&out);
        let mut t = Test {
            out,
            pid: start(&app),
            failures: 0,
        };
        t.window();
        ms(2000);
        window(&mut t, pad);
        println!(
            "  memory and cpu: {}",
            shell("ps", &["-o", "rss=,time=", "-p", &t.pid.to_string()])
        );
        if let Some(wavs) = args.get(2) {
            live(&mut t, pad, wavs);
        }

        shell("kill", &["-0", &t.pid.to_string()]);
        if let Some(a) = NSRunningApplication::runningApplicationWithProcessIdentifier(t.pid) {
            a.terminate();
        }
        let end = Instant::now() + Duration::from_secs(12);
        let runs = |pid: i32| !shell("ps", &["-o", "pid=", "-p", &pid.to_string()]).is_empty();
        while runs(t.pid) && Instant::now() < end {
            ms(100);
        }
        let quit = !runs(t.pid);
        t.check("quits cleanly", quit);
        update(&mut t, &app);
        println!("{} failures", t.failures);
        std::process::exit(i32::from(t.failures > 0));
    }

    fn window(t: &mut Test, pad: i32) {
        t.shot("ready");
        t.check("starting does not take the focus", front() == pad);
        let light = t.wait_light(Light::Mint, 5);
        t.check("shows the ready state", light);

        t.soon("the widget is on top", |t| t.window().layer > 0);
        t.click(Hit::Pin);
        t.soon("pin: off", |t| t.window().layer == 0);
        t.click(Hit::Pin);
        t.soon("pin: on", |t| t.window().layer > 0);

        let r = t.window();
        let (w, h) = (r.w, r.h);
        t.check(
            "standard size",
            (w, h) == (DEFAULT_W as i32, DEFAULT_H as i32),
        );
        drag((r.x + 24, r.y + h - 30), (r.x + 24 - 90, r.y + h - 30 - 70));
        let m = t.settled();
        t.check(
            "dragging moves it",
            (m.x, m.y, m.w) == (r.x - 90, r.y - 70, w),
        );
        // The corner itself is round, and clicks go through where nothing is.
        drag((m.x + 9, m.y + 9), (m.x - 91, m.y - 41));
        let b = t.settled();
        println!("  {m:?} {b:?}");
        t.check(
            "dragging a corner resizes it",
            (b.x + b.w, b.y + b.h) == (m.x + m.w, m.y + m.h) && (b.w, b.h) == (w + 100, h + 50),
        );
        t.shot("resized");
        drag((b.x + 9, b.y + 9), (b.x + 109, b.y + 59));
        let r = t.settled();
        t.check("it returns to the standard size", (r.w, r.h) == (w, h));

        // Ctrl+Shift+Space, the shortcut of a new installation.
        press(49, 0x4_0000 | 0x2_0000);
        t.soon("the usual shortcut starts", |t| t.light() != Light::Mint);
        tap(ESCAPE);
        t.soon("Esc cancels it", |t| t.light() == Light::Mint);

        t.click(Hit::Compact);
        ms(400);
        let c = t.settled();
        t.shot("compact");
        t.check("compact view", c.w == PILL_W as i32);
        let e = layout::pill().hits[1].1.center();
        click(c.x + e.0 as i32, c.y + e.1 as i32);
        ms(400);
        t.soon("expands again", |t| t.window().w == w);

        t.click(Hit::Settings);
        ms(400);
        t.shot("settings");
        let big = t.settled();
        let page = layout::settings_page(SETTINGS_W, SETTINGS_H, 0).hits;
        let on_page = |hit: Hit| {
            let (x, y) = page.iter().find(|h| h.0 == hit).unwrap().1.center();
            click(big.x + x as i32, big.y + y as i32);
        };
        t.check("settings get more room", big.h > h);
        t.check("clicks never took the focus", front() == pad);

        let file = sys::settings_path();
        let saved = |what: &str| std::fs::read_to_string(&file).unwrap().contains(what);
        let typed = field_text(pad);
        on_page(Hit::StopKey);
        ms(400);
        t.shot("shortcut");
        tap(F8);
        ms(400);
        t.soon("the finish shortcut can be changed", |_| {
            saved(r#""stop_key": "F8""#)
        });
        on_page(Hit::StartKey);
        ms(400);
        tap(49);
        ms(200);
        t.check(
            "a plain key cannot start",
            !saved(r#""start_key": "Space""#),
        );
        tap(F9);
        ms(400);
        t.soon("the start shortcut can be changed", |_| {
            saved(r#""start_key": "F9""#)
        });
        tap(49);
        ms(400);
        let now = field_text(pad);
        println!("  TextEdit: {typed:?} then {now:?}");
        t.check(
            "the keyboard goes back to the target afterwards",
            front() == pad && now == typed.map(|s| s + " "),
        );

        println!("  microphones: {:?}", mic::list());
        on_page(Hit::Microphone);
        ms(700);
        t.shot("microphones");
        // The virtual audio cable when there is one, else any device.
        let all = mic::list();
        let cable = all.iter().position(|m| m.name.contains("BlackHole"));
        for _ in 0..cable.unwrap_or(0) + 2 {
            tap(125);
        }
        tap(36);
        ms(500);
        println!("  settings: {}", std::fs::read_to_string(&file).unwrap());
        if !mic::list().is_empty() {
            t.soon("a microphone can be chosen", |_| {
                !saved(r#""microphone": null"#)
            });
        }
        on_page(Hit::Back);
        ms(400);
        t.check("the menu left the focus alone", front() == pad);
        t.soon("closing the settings shrinks it", |t| {
            let r = t.window();
            (r.w, r.h) == (w, h)
        });
        t.soon("ready again", |t| t.light() == Light::Mint);
        press(F9, 0);
        ms(700);
        println!("  F9 without the mark: {:?}", t.light());
        tap(ESCAPE);
        ms(1000);
        tap(F9);
        t.soon("the new shortcut starts", |t| t.light() != Light::Mint);
        t.shot("starting");
        tap(ESCAPE);
        t.soon("Esc cancels", |t| t.light() == Light::Mint);
        tap(F9);
        t.soon("the shortcut starts again", |t| t.light() != Light::Mint);
        tap(ESCAPE);
        t.soon("Esc cancels again", |t| t.light() == Light::Mint);
    }

    /// Installs "updates" into a copy of the app.
    fn update(t: &mut Test, app: &Path) {
        println!("  release check: {:?}", updater::check());
        let dir = t.out.join("installed");
        let copy = dir.join("Voice Translate.app");
        let marker = copy.join("Contents/old-version");
        std::fs::create_dir_all(&dir).unwrap();
        shell("cp", &["-R", app.to_str().unwrap(), copy.to_str().unwrap()]);
        std::fs::write(&marker, "").unwrap();
        let zip = dir.join("new.zip");
        shell(
            "ditto",
            &[
                "-c",
                "-k",
                "--keepParent",
                app.to_str().unwrap(),
                zip.to_str().unwrap(),
            ],
        );
        let good = std::fs::read(&zip).unwrap();
        let sum = |data: &[u8]| {
            use sha2::Digest;
            let hash = sha2::Sha256::digest(data);
            hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let r = updater::replace(&copy, &good, &sum(b"something else"));
        println!("  wrong checksum: {r:?}");
        t.check(
            "update: wrong checksum is refused",
            r.is_err() && marker.exists(),
        );
        let r = updater::replace(&copy, b"not an app", &sum(b"not an app"));
        println!("  broken app: {r:?}");
        t.check(
            "update: a broken app is refused",
            r.is_err() && marker.exists(),
        );
        let r = updater::replace(&copy, &good, &sum(&good));
        println!("  good app: {r:?}");
        let pid = until("the updated app", 20, || {
            pid_of(&format!("{}/Contents/MacOS", copy.display()))
        });
        ms(4000);
        t.check(
            "update: the new version replaces the old one and starts",
            r.is_ok()
                && copy.exists()
                && !marker.exists()
                && !dir.join("Voice Translate.old.app").exists()
                && !dir.join("Voice Translate.new.app").exists()
                && !windows_of(pid).is_empty(),
        );
        shell("kill", &[&pid.to_string()]);
    }

    /// Records one sentence. Returns false when listening never began.
    fn record(t: &mut Test, name: &str, wav: &Path, target: i32) -> bool {
        let start = Instant::now();
        t.click(Hit::Mic);
        let ok = t.wait_light(Light::Red, 40);
        println!(
            "  {name}: listening after {:.1} s",
            start.elapsed().as_secs_f32()
        );
        t.check(&format!("{name}: listens"), ok);
        t.check(
            &format!("{name}: target keeps the focus"),
            front() == target,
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

    fn play(wav: &Path) {
        shell("afplay", &[wav.to_str().unwrap()]);
    }

    fn live(t: &mut Test, pad: i32, wavs: &Path) {
        let bangla = |s: &str| {
            s.chars()
                .filter(|c| ('\u{980}'..='\u{9FF}').contains(c))
                .count()
        };
        let notes = || settled(|| field_text(pad).unwrap_or_default());
        activate(pad);

        if record(t, "en-bn", &wavs.join("en.wav"), pad) {
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Mint, 20);
            t.shot("added");
            let text = notes();
            println!("  TextEdit: {text}");
            t.check("en-bn: Bangla text in TextEdit", ok && bangla(&text) > 15);
            t.check("en-bn: inserted once", text.matches("সকাল").count() == 1);
        } else {
            // The other steps would only wait for the same thing again.
            return;
        }
        ms(2500);

        // This Chrome makes macOS ask a question in the middle of the screen, in
        // the name of the program that runs the test. Keep the widget beside it.
        let r = t.window();
        drag(
            (r.x + 24, r.y + r.h - 30),
            (r.x + 24 + 655 - r.x, r.y + r.h - 30),
        );
        t.settled();
        let mut form = form(&t.out);
        let page = form.chrome.id() as i32;
        let shared = form.text.clone();
        let filled = || settled(|| shared.lock().unwrap().clone());
        t.click(Hit::Mode(Mode::BnEn));
        ms(300);
        if record(t, "bn-en", &wavs.join("bn.wav"), page) {
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Mint, 20);
            let text = filled();
            println!("  form: {text}");
            t.check(
                "bn-en: English text in the form",
                ok && text.to_lowercase().contains("tea") && bangla(&text) == 0,
            );
            t.shot("form");
        }
        ms(2500);

        t.click(Hit::Mode(Mode::BnBn));
        ms(300);
        if record(t, "bn-bn", &wavs.join("bn.wav"), page) {
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Mint, 20);
            let text = filled();
            println!("  form: {text}");
            t.check(
                "bn-bn: recognised Bangla in the form",
                ok && bangla(&text) > 15,
            );
        }
        ms(2500);

        // The user moves to another app: nothing may be typed anywhere.
        let (a, b) = (notes(), filled());
        if record(t, "moved", &wavs.join("bn.wav"), page) {
            activate(pad);
            t.click(Hit::Mic);
            let ok = t.wait_light(Light::Amber, 20);
            t.shot("held");
            t.check("moved: the text is kept, not typed", ok);
            t.check(
                "moved: both apps are unchanged",
                (notes(), filled()) == (a.clone(), b),
            );
            // The microphone button now copies.
            t.click(Hit::Mic);
            ms(300);
            let copied = Command::new("pbpaste")
                .env("LANG", "en_US.UTF-8")
                .output()
                .unwrap();
            let copied = String::from_utf8_lossy(&copied.stdout).into_owned();
            t.check("moved: copy works", bangla(&copied) > 15);
            t.click(Hit::Mode(Mode::EnBn));
        }
        let _ = form.chrome.kill();
        let _ = form.chrome.wait();
        activate(pad);

        if record(t, "escape", &wavs.join("en.wav"), pad) {
            tap(ESCAPE);
            let ok = t.wait_light(Light::Mint, 5);
            ms(4000);
            t.check("escape: cancels without typing", ok && notes() == a);
        }

        // Keyboard only: F9 starts, F8 finishes.
        for round in 1..=4 {
            let before = notes();
            tap(F9);
            let ok = t.wait_light(Light::Red, 40);
            t.check(&format!("keyboard {round}: starts"), ok);
            play(&wavs.join("en.wav"));
            ms(200);
            tap(F8);
            let end = Instant::now();
            let ok = t.wait_light(Light::Mint, 20);
            println!(
                "  typed {:.1} s after finishing",
                end.elapsed().as_secs_f32()
            );
            let text = notes();
            let new = text.strip_prefix(before.as_str()).unwrap_or_default();
            println!("  TextEdit: {new}");
            t.check(
                &format!("keyboard {round}: the first and the last words are typed"),
                ok && new.matches("সকাল").count() == 1 && new.contains("চা ") && new.ends_with(' '),
            );
            ms(2500);
        }

        let before = notes();
        tap(F9);
        let ok = t.wait_light(Light::Red, 40);
        t.check("silence: listens", ok);
        ms(1500);
        tap(F8);
        ms(8000);
        t.shot("no-speech");
        t.check("silence: types nothing", notes() == before);
    }
}
