//! Drives the Google Translate page on its own thread.

use crate::{
    cdp::{CdpError, Client},
    chrome,
    mode::Mode,
    page::{self, Kind, Mic, Snapshot},
    settle::{Page, Settler},
    state::{EngineEvent, Problem},
};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_millis(120);
const LOAD_TIMEOUT: Duration = Duration::from_secs(25);
const MIC_TIMEOUT: Duration = Duration::from_secs(8);
const CLICK_AGAIN: Duration = Duration::from_millis(2500);
const FINISH_TIMEOUT: Duration = Duration::from_secs(15);
/// The last words may arrive a little after voice input was switched off.
const LATE_WORDS: Duration = Duration::from_millis(2500);
/// Recognised text that stays the same this long is complete.
const CAUGHT_UP: Duration = Duration::from_millis(800);
/// The same, while Chrome says that it is still working on the last words.
const CAUGHT_UP_PENDING: Duration = Duration::from_millis(1500);
/// For someone who goes on speaking after finishing.
const CATCH_UP_MAX: Duration = Duration::from_secs(5);
/// Chrome is closed after this long without use, to give its memory back.
const IDLE_CLOSE: Duration = Duration::from_secs(if cfg!(target_os = "macos") {
    // While it runs, macOS may open links from other apps in it.
    60
} else {
    5 * 60
});

#[derive(Debug)]
pub enum Command {
    Start {
        session: u64,
        mode: Mode,
        /// Name of the microphone, or `None` for the Windows default.
        microphone: Option<String>,
    },
    Stop,
    Cancel,
    Quit,
}

type Report = Box<dyn Fn(u64, EngineEvent) + Send>;
type Find = Box<dyn Fn() -> Option<PathBuf> + Send>;

pub struct Engine {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// `report` is called on the engine thread.
    pub fn spawn(profile: PathBuf, report: impl Fn(u64, EngineEvent) + Send + 'static) -> Self {
        Self::start(Box::new(chrome::find), vec![], profile, Box::new(report))
    }

    /// For tests: uses the given Chrome, with additional arguments.
    pub fn spawn_with(
        exe: Option<PathBuf>,
        extra: Vec<String>,
        profile: PathBuf,
        report: impl Fn(u64, EngineEvent) + Send + 'static,
    ) -> Self {
        Self::start(
            Box::new(move || exe.clone()),
            extra,
            profile,
            Box::new(report),
        )
    }

    fn start(find: Find, extra: Vec<String>, profile: PathBuf, report: Report) -> Self {
        let (commands, rx) = channel();
        let thread = thread::spawn(move || {
            Worker {
                profile,
                rx,
                report,
                find,
                extra,
                session: 0,
                browser: None,
                quit: false,
            }
            .run()
        });
        Self {
            commands,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Closes Chrome and waits for the engine thread.
    pub fn quit(&mut self) {
        self.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Why a session ended without text.
enum End {
    Cancelled,
    Problem(Problem),
}

impl From<CdpError> for End {
    fn from(e: CdpError) -> Self {
        End::Problem(match e {
            CdpError::Closed => Problem::ChromeClosed,
            CdpError::Timeout | CdpError::Refused(_) => Problem::PageChanged,
        })
    }
}

struct Browser {
    client: Client,
    process: Box<dyn chrome::Process>,
    /// The page is freshly loaded for this mode and unused.
    clean: Option<Mode>,
}

struct Worker {
    profile: PathBuf,
    rx: Receiver<Command>,
    report: Report,
    /// Looked up every time, because Chrome may be installed in between.
    find: Find,
    extra: Vec<String>,
    session: u64,
    browser: Option<Browser>,
    quit: bool,
}

impl Worker {
    fn run(&mut self) {
        while !self.quit {
            let command = if self.browser.is_some() {
                self.rx.recv_timeout(IDLE_CLOSE)
            } else {
                self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match command {
                Ok(Command::Start {
                    session,
                    mode,
                    microphone,
                }) => {
                    self.session = session;
                    let end = self.session(mode, microphone.as_deref());
                    self.after_session(mode, end);
                }
                Ok(Command::Stop | Command::Cancel) => {}
                Err(RecvTimeoutError::Timeout) => self.close(),
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.close();
    }

    fn after_session(&mut self, mode: Mode, end: Result<(), End>) {
        let mut broken = false;
        if let Err(End::Problem(p)) = end {
            broken = matches!(p, Problem::ChromeClosed | Problem::ChromeFailed);
            self.emit(EngineEvent::Failed(p));
        }
        if broken {
            self.close();
        }
        if let Some(b) = &mut self.browser {
            // Leaving the page also releases the microphone. Loading a fresh
            // one now makes the next start quick.
            b.process.park();
            if b.navigate(mode).is_err() {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        if let Some(mut b) = self.browser.take() {
            let _ = b
                .client
                .call_in(None, "Browser.close", json!({}), Duration::from_secs(2));
            b.process.finish();
        }
    }

    fn emit(&self, event: EngineEvent) {
        (self.report)(self.session, event);
    }

    /// Waits one tick. Returns true when the user asked to stop.
    fn tick(&mut self) -> Result<bool, End> {
        match self.rx.recv_timeout(TICK) {
            Ok(Command::Stop) => Ok(true),
            Ok(Command::Cancel) => Err(End::Cancelled),
            Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => {
                self.quit = true;
                Err(End::Cancelled)
            }
            Ok(Command::Start { .. }) | Err(RecvTimeoutError::Timeout) => Ok(false),
        }
    }

    fn browser(&mut self) -> Result<&mut Browser, End> {
        self.browser
            .as_mut()
            .ok_or(End::Problem(Problem::ChromeClosed))
    }

    fn debug(&mut self) {
        use std::io::Write;
        if let Some(b) = &mut self.browser {
            let d = b.client.call(
                "Runtime.evaluate",
                json!({"expression":"JSON.stringify([window.__vtTries, window.__vtDebug])"}),
            );
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open("/tmp/vt-debug.txt")
            {
                let _ = writeln!(f, "vtdebug {d:?}");
            }
        }
    }

    fn session(&mut self, mode: Mode, microphone: Option<&str>) -> Result<(), End> {
        self.emit(EngineEvent::Starting);
        self.open(mode)?;
        let mut snap = self.wait_ready(mode)?;

        self.browser()?
            .client
            .eval(&page::prepare_script(microphone))?;
        // A real click at the button, exactly as a user would do it.
        self.browser()?.click(snap.x, snap.y)?;
        let deadline = Instant::now() + MIC_TIMEOUT;
        let mut again = Instant::now() + CLICK_AGAIN;
        while snap.mic != Mic::On {
            if snap.mic_error {
                thread::sleep(Duration::from_millis(500));
                self.debug();
                return Err(End::Problem(Problem::ChosenMicMissing));
            }
            // The button can be visible a little before the page reacts to it.
            if snap.mic == Mic::Off && Instant::now() > again {
                again = Instant::now() + CLICK_AGAIN;
                self.browser()?.click(snap.x, snap.y)?;
            }
            if Instant::now() > deadline {
                return Err(End::Problem(Problem::MicBlockedInChrome));
            }
            if self.tick()? {
                return Err(End::Cancelled);
            }
            snap = self.browser()?.snapshot(mode)?;
        }
        self.debug();
        self.emit(EngineEvent::Listening);

        let mut settler = Settler::new(mode.needs_translation(), Instant::now());
        let mut shown = (String::new(), String::new());
        while snap.mic == Mic::On && !self.tick()? {
            if snap.mic_error {
                return Err(End::Problem(Problem::ChosenMicMissing));
            }
            snap = self.observe(mode, &mut settler, &mut shown)?;
        }
        self.emit(EngineEvent::Translating);
        // Recognition runs a little behind the voice, so let it catch up
        // before the page is told to stop.
        let finished = Instant::now();
        while snap.mic == Mic::On && !caught_up(&settler, snap.pending, finished) {
            self.tick()?;
            snap = self.observe(mode, &mut settler, &mut shown)?;
        }
        if snap.mic == Mic::On {
            self.browser()?.click(snap.x, snap.y)?;
        }

        let stopped = Instant::now();
        loop {
            snap = self.observe(mode, &mut settler, &mut shown)?;
            let now = Instant::now();
            // Wait for the page to finish listening before trusting silence.
            let waited = now.duration_since(stopped);
            if snap.mic != Mic::On || waited > LATE_WORDS {
                if let Some(text) = settler.settled(now) {
                    self.emit(EngineEvent::Final {
                        source: settler.source().to_owned(),
                        text: text.to_owned(),
                    });
                    return Ok(());
                }
            }
            if settler.source().is_empty() && waited > LATE_WORDS {
                return Err(End::Problem(offline_or(&snap, Problem::NoSpeech)));
            }
            if waited > FINISH_TIMEOUT || (snap.failed && waited > LATE_WORDS) {
                let p = offline_or(&snap, Problem::TranslationTimeout);
                return Err(End::Problem(p));
            }
            self.tick()?;
        }
    }

    fn observe(
        &mut self,
        mode: Mode,
        settler: &mut Settler,
        shown: &mut (String, String),
    ) -> Result<Snapshot, End> {
        let snap = self.browser()?.snapshot(mode)?;
        settler.feed(
            &snap.source,
            &snap.translation,
            Page {
                busy: snap.busy,
                answered: snap.answered,
            },
            Instant::now(),
        );
        if (&snap.source, &snap.translation) != (&shown.0, &shown.1) {
            *shown = (snap.source.clone(), snap.translation.clone());
            self.emit(EngineEvent::Live {
                source: snap.source.clone(),
                translation: if mode.needs_translation() {
                    snap.translation.clone()
                } else {
                    String::new()
                },
            });
        }
        Ok(snap)
    }

    fn open(&mut self, mode: Mode) -> Result<(), End> {
        // Chrome may have been closed by the user since the last recording.
        if let Some(b) = &mut self.browser {
            if b.snapshot(mode).is_err() {
                self.close();
            }
        }
        if self.browser.is_none() {
            let exe = (self.find)().ok_or(End::Problem(Problem::ChromeMissing))?;
            let failed = |_| End::Problem(Problem::ChromeFailed);
            std::fs::create_dir_all(&self.profile).map_err(failed)?;
            let mut args = self.extra.clone();
            args.extend(chrome::arguments(&self.profile, "about:blank"));
            let launched = chrome::launch(&exe, &args).map_err(failed)?;
            let mut b = Browser {
                client: Client::new(launched.to_chrome, launched.from_chrome),
                process: launched.process,
                clean: None,
            };
            if b.attach().is_err() {
                b.process.finish();
                return Err(End::Problem(Problem::ChromeFailed));
            }
            b.process.park();
            self.browser = Some(b);
        }
        let b = self.browser()?;
        if b.clean != Some(mode) {
            b.navigate(mode)?;
        }
        b.clean = None;
        Ok(())
    }

    /// Waits until voice input can be used. Pages that ask the user something
    /// are shown and left alone until the user has dealt with them.
    fn wait_ready(&mut self, mode: Mode) -> Result<Snapshot, End> {
        let mut deadline = Instant::now() + LOAD_TIMEOUT;
        let mut asking = false;
        let mut retries = 2;
        loop {
            let snap = match self.browser()?.snapshot(mode) {
                Ok(s) => Some(s),
                // Scripts fail for a moment while a page is being replaced.
                Err(CdpError::Refused(_)) => None,
                Err(e) => return Err(e.into()),
            };
            match snap.as_ref().map(Snapshot::kind) {
                Some(Kind::Ready) => {
                    if asking {
                        self.browser()?.process.park();
                        self.emit(EngineEvent::Starting);
                    }
                    return Ok(snap.expect("just matched"));
                }
                Some(Kind::Offline) => {
                    // The first request after Chrome starts can fail for no
                    // lasting reason, so one bad load proves nothing.
                    if retries == 0 {
                        return Err(End::Problem(Problem::Offline));
                    }
                    retries -= 1;
                    for _ in 0..6 {
                        if self.tick()? {
                            return Err(End::Cancelled);
                        }
                    }
                    self.browser()?.navigate(mode)?;
                }
                Some(Kind::NeedsUser) => {
                    if !asking {
                        asking = true;
                        self.browser()?.process.reveal();
                        self.emit(EngineEvent::Attention);
                    }
                    deadline = Instant::now() + LOAD_TIMEOUT;
                }
                Some(Kind::Loading) | None => {
                    if Instant::now() > deadline {
                        let p = match &snap {
                            Some(s) => offline_or(s, Problem::PageChanged),
                            None => Problem::PageChanged,
                        };
                        return Err(End::Problem(p));
                    }
                }
            }
            if self.tick()? {
                return Err(End::Cancelled);
            }
        }
    }
}

/// Whether all that was said before `finished` has been recognised.
fn caught_up(settler: &Settler, pending: bool, finished: Instant) -> bool {
    let now = Instant::now();
    let waited = now.duration_since(finished);
    let quiet = settler.source_quiet(now);
    let enough = if pending {
        CAUGHT_UP_PENDING
    } else if settler.source().is_empty() {
        LATE_WORDS
    } else {
        CAUGHT_UP
    };
    // Words spoken just before finishing need a moment even after a pause.
    (quiet >= enough && waited >= CAUGHT_UP / 2) || waited >= CATCH_UP_MAX
}

fn offline_or(snap: &Snapshot, other: Problem) -> Problem {
    if snap.online {
        other
    } else {
        Problem::Offline
    }
}

impl Browser {
    fn attach(&mut self) -> Result<(), CdpError> {
        let c = &mut self.client;
        c.call_in(
            None,
            "Browser.getVersion",
            json!({}),
            Duration::from_secs(20),
        )?;
        // The microphone, for Google Translate, and nothing else.
        c.call_browser(
            "Browser.grantPermissions",
            json!({ "origin": page::ORIGIN, "permissions": ["audioCapture"] }),
        )?;
        if cfg!(target_os = "macos") {
            let window = json!({ "url": "about:blank", "newWindow": true, "background": true });
            c.call_browser("Target.createTarget", window)?;
        }
        for _ in 0..50 {
            let r = c.call_browser("Target.getTargets", json!({}))?;
            let target = r["targetInfos"]
                .as_array()
                .and_then(|t| t.iter().find(|t| t["type"] == "page"))
                .and_then(|t| t["targetId"].as_str());
            if let Some(id) = target {
                let r = c.call_browser(
                    "Target.attachToTarget",
                    json!({ "targetId": id, "flatten": true }),
                )?;
                c.session = r["sessionId"].as_str().map(str::to_owned);
                if cfg!(target_os = "macos") {
                    // A hidden page would neither draw nor listen.
                    let on = json!({ "enabled": true });
                    c.call("Emulation.setFocusEmulationEnabled", on)?;
                }
                return c.call("Page.enable", json!({})).map(|_| ());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err(CdpError::Timeout)
    }

    fn navigate(&mut self, mode: Mode) -> Result<(), CdpError> {
        self.clean = None;
        // A failed load shows up as Chrome's error page in the snapshot.
        match self
            .client
            .call("Page.navigate", json!({ "url": page::url(mode) }))
        {
            Ok(_) | Err(CdpError::Timeout) => {}
            Err(e) => return Err(e),
        }
        self.clean = Some(mode);
        Ok(())
    }

    fn snapshot(&mut self, mode: Mode) -> Result<Snapshot, CdpError> {
        let text = self.client.eval(&page::snapshot_script(mode))?;
        serde_json::from_str(&text).map_err(|e| CdpError::Refused(e.to_string()))
    }

    fn click(&mut self, x: f64, y: f64) -> Result<(), CdpError> {
        for kind in ["mousePressed", "mouseReleased"] {
            self.client.call(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 }),
            )?;
        }
        Ok(())
    }
}
