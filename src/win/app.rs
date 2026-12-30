//! The window, and the wiring between the state machine and everything else.

use super::{
    glass::{self, Glass},
    input, mic, sys, tray,
    tray::{MenuState, Tray},
    ui::{self, Page, View},
    updater,
};
use crate::{
    engine::{Command, Engine},
    hotkey::Hotkey,
    layout::{self, Action, Hit, Hits, Switch},
    settings::{self, Area, Settings, MIN_OPACITY, PILL_H, PILL_W, SETTINGS_H, SETTINGS_W},
    state::{Effect, Event, Machine, Phase},
    update,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant},
};
use windows::{
    core::{w, Result, BOOL, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
            Threading::{CreateMutexW, WaitForSingleObject},
        },
        UI::{
            HiDpi::{
                GetDpiForWindow, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

pub const CLASS: PCWSTR = w!("VoiceTranslateWidget");

const WM_TRAY: u32 = WM_APP + 1;
const WM_INBOX: u32 = WM_APP + 2;
const WM_RESCALE: u32 = WM_APP + 3;
/// Sent by a second instance.
pub const WM_SHOW_PANEL: u32 = WM_APP + 4;
const WM_MICROPHONES: u32 = WM_APP + 5;

const TIMER_FRAME: usize = 1;
const TIMER_HOUR: usize = 2;
const HOTKEY_TOGGLE: i32 = 1;
const HOTKEY_CANCEL: i32 = 2;
const HOTKEY_STOP: i32 = 3;

const NOTICE_TIME: Duration = Duration::from_millis(2200);
const ADDED_TIME: Duration = Duration::from_millis(2200);

enum Letter {
    Engine(u64, crate::state::EngineEvent),
    Update {
        status: updater::Status,
        quiet: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// Cursor position inside the window, as a part of its size.
    Move {
        fx: f32,
        fy: f32,
    },
    Resize {
        edge: (i32, i32),
        from: RECT,
        cursor: POINT,
    },
    Press(Hit),
}

struct App {
    hwnd: HWND,
    glass: Glass,
    tray: Tray,
    dpi: f32,
    settings: Settings,
    machine: Machine,
    engine: Engine,
    inbox: Receiver<Letter>,
    outbox: Sender<Letter>,
    meter: Option<mic::Meter>,
    levels: VecDeque<f32>,
    level_at: Instant,
    since: Instant,
    page: Page,
    /// Where to return to when the settings close.
    home: Option<(i32, i32)>,
    hover: Option<Hit>,
    inside: bool,
    /// The offered update was put off until the next start.
    later: bool,
    drag: Drag,
    notice: Option<(String, Instant)>,
    update: updater::Status,
    checked: Option<Instant>,
    autostart: bool,
    /// The shortcut that is being changed.
    capturing: Option<Hit>,
    visible: bool,
    reduced: bool,
    transparent: bool,
    frame_ms: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

pub struct Options {
    pub hidden: bool,
    pub updated: bool,
}

/// Runs the widget until the user quits. An error means it never started.
pub fn run(options: Options) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex = CreateMutexW(None, true, w!("Local\\VoiceTranslate.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // After an update the old version needs a moment to leave.
            let wait = if options.updated { 15_000 } else { 0 };
            let r = WaitForSingleObject(mutex, wait);
            if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
                if let Ok(other) = FindWindowW(CLASS, None) {
                    let _ = PostMessageW(Some(other), WM_SHOW_PANEL, WPARAM(0), LPARAM(0));
                }
                return Ok(());
            }
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _queue = glass::dispatcher_queue()?;
        let hwnd = create_window()?;
        let app = App::new(hwnd)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        with(|a| a.begin(!options.hidden));
        input::watch_foreground();
        if options.updated {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::fs::remove_file(update::backup_path(&exe));
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        let app = APP.with(|a| a.borrow_mut().take());
        if let Some(mut app) = app {
            app.engine.quit();
        }
        Ok(())
    }
}

fn create_window() -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        CreateWindowExW(
            // Never takes the focus, no task bar button, drawn by the
            // compositor alone.
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("Voice Translate"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

fn work_areas() -> Vec<Area> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
        let mut i = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetMonitorInfoW(m, &mut i).as_bool() {
                let r = i.rcWork;
                (*(p.0 as *mut Vec<Area>)).push(Area {
                    x: r.left,
                    y: r.top,
                    w: r.right - r.left,
                    h: r.bottom - r.top,
                });
            }
        }
        true.into()
    }
    let mut v: Vec<Area> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut v as isize));
    }
    v
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

impl App {
    fn new(hwnd: HWND) -> Result<Self> {
        let settings = Settings::load(&sys::settings_path());
        let glass = Glass::new(hwnd)?;
        let tray = Tray::new(hwnd, &glass.gpu, WM_TRAY)?;
        let (outbox, inbox) = channel();
        let post = outbox.clone();
        let h = hwnd.0 as isize;
        let engine = Engine::spawn(sys::chrome_profile(), move |session, event| {
            let _ = post.send(Letter::Engine(session, event));
            wake(h);
        });
        Ok(Self {
            hwnd,
            glass,
            tray,
            dpi: 96.0,
            machine: Machine::new(settings.mode),
            settings,
            engine,
            inbox,
            outbox,
            meter: None,
            levels: VecDeque::new(),
            level_at: Instant::now(),
            since: Instant::now(),
            page: Page::Main,
            home: None,
            hover: None,
            inside: false,
            later: false,
            drag: Drag::None,
            notice: None,
            update: updater::Status::Idle,
            checked: None,
            autostart: sys::autostart(),
            capturing: None,
            visible: false,
            reduced: sys::reduced_motion(),
            transparent: sys::transparency_on(),
            frame_ms: 0,
        })
    }

    fn begin(&mut self, show: bool) {
        // Moving first makes Windows report the scale of the right monitor.
        let areas = work_areas();
        let first = areas.first().copied();
        let (x, y) = self.settings.position.unwrap_or_else(|| {
            first.map_or((100, 100), |a| {
                let (w, h) = self.pixels_at(self.dpi_near(a));
                (a.x + a.w - w - 24, a.y + a.h - h - 24)
            })
        });
        self.place(x, y, None);
        self.dpi = unsafe { GetDpiForWindow(self.hwnd) } as f32;
        self.fit();
        self.keep_visible();
        self.apply_on_top();
        if !self.register_hotkey() {
            self.notify("The hotkey is used by another app");
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_HOUR, 3_600_000, None) };
        self.daily_check();
        self.set_visible(show);
    }

    fn dpi_near(&self, a: Area) -> f32 {
        self.place(a.x + 10, a.y + 10, None);
        unsafe { GetDpiForWindow(self.hwnd) as f32 }
    }

    // Geometry

    fn logical(&self) -> (f32, f32) {
        if self.settings.compact {
            (PILL_W, PILL_H)
        } else if self.page == Page::Settings {
            (SETTINGS_W, SETTINGS_H)
        } else {
            self.settings.size
        }
    }

    fn pixels_at(&self, dpi: f32) -> (i32, i32) {
        let (w, h) = self.logical();
        let s = dpi / 96.0;
        ((w * s).round() as i32, (h * s).round() as i32)
    }

    fn rect(&self) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
        }
        r
    }

    fn place(&self, x: i32, y: i32, size: Option<(i32, i32)>) {
        let (w, h) = size.unwrap_or_default();
        let mut f = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
        if size.is_none() {
            f |= SWP_NOSIZE;
        }
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, f);
        }
    }

    /// Makes window and surface match the wanted size.
    fn fit(&mut self) {
        let r = self.rect();
        let (w, h) = self.pixels_at(self.dpi);
        self.place(r.left, r.top, Some((w, h)));
        let radius = if self.settings.compact {
            h as f32 / 2.0
        } else {
            ui::RADIUS * self.dpi / 96.0
        };
        if self.glass.resize(w as u32, h as u32, radius).is_err() {
            self.rebuild_glass();
        }
    }

    fn keep_visible(&mut self) {
        let r = self.rect();
        let now = Area {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        };
        // Every row of the settings must be reachable.
        let a = if self.page == Page::Settings {
            settings::move_on_screen(now, &work_areas())
        } else {
            settings::keep_on_screen(now, &work_areas())
        };
        if (a.x, a.y) != (r.left, r.top) {
            self.place(a.x, a.y, None);
        }
    }

    fn remember_place(&mut self) {
        let r = self.rect();
        self.settings.position = Some((r.left, r.top));
        self.save();
    }

    fn save(&self) {
        let _ = self.settings.save(&sys::settings_path());
    }

    // Showing

    fn set_visible(&mut self, on: bool) {
        self.visible = on;
        unsafe {
            if on {
                self.keep_visible();
                self.redraw();
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.raise();
            } else {
                self.end_capture();
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.schedule();
    }

    fn apply_on_top(&self) {
        let z = if self.settings.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        self.z(z);
    }

    /// Windows does not let a background app come forward directly, but a
    /// short stay among the topmost windows has the same effect.
    fn raise(&self) {
        self.z(HWND_TOPMOST);
        self.apply_on_top();
    }

    fn z(&self, z: HWND) {
        unsafe {
            let f = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ = SetWindowPos(self.hwnd, Some(z), 0, 0, 0, 0, f);
        }
    }

    fn view(&self) -> View<'_> {
        View {
            page: self.page,
            compact: self.settings.compact,
            phase: self.machine.phase,
            mode: self.machine.mode,
            source: &self.machine.source,
            output: &self.machine.output,
            t: self.since.elapsed().as_secs_f32(),
            levels: if self.meter.is_some() {
                self.levels.as_slices().0
            } else {
                &[]
            },
            pinned: self.settings.always_on_top,
            hover: self.hover,
            inside: self.inside,
            pressed: matches!(self.drag, Drag::Press(_)),
            reduced_motion: self.reduced,
            // The user asked Windows for less transparency.
            opacity: if self.transparent {
                self.settings.opacity
            } else {
                self.settings.opacity.max(0.94)
            },
            notice: self.notice.as_ref().map(|n| n.0.as_str()),
            start_key: &self.settings.start_key,
            stop_key: &self.settings.stop_key,
            capturing: self.capturing,
            microphone: self
                .settings
                .microphone
                .as_ref()
                .map_or("Windows default", |m| &m.name),
            space_after: self.settings.space_after,
            autostart: self.autostart,
            auto_update: self.settings.check_updates,
            update: &self.update,
            offer_update: !self.later && matches!(self.update, updater::Status::Available(_)),
            recent: self.machine.history().collect(),
        }
    }

    fn redraw(&mut self) {
        if self.draw().is_err() {
            // The graphics device is gone, for example after a driver update.
            self.rebuild_glass();
            let _ = self.draw();
        }
    }

    fn draw(&self) -> Result<()> {
        let (w, h) = self.logical();
        let v = self.view();
        let mut inner = Ok(());
        self.glass.draw(self.dpi, || {
            inner = ui::draw(&self.glass.gpu, &v, w, h);
        })?;
        inner
    }

    fn rebuild_glass(&mut self) {
        if let Ok(g) = Glass::new(self.hwnd) {
            self.glass = g;
            let (w, h) = self.pixels_at(self.dpi);
            let radius = if self.settings.compact {
                h as f32 / 2.0
            } else {
                ui::RADIUS * self.dpi / 96.0
            };
            let _ = self.glass.resize(w as u32, h as u32, radius);
        }
    }

    /// Draws again only while something moves; an idle widget costs nothing.
    fn schedule(&mut self) {
        let moving = matches!(
            self.machine.phase,
            Phase::Starting | Phase::Listening | Phase::Translating
        ) || (self.machine.phase == Phase::Added
            && self.since.elapsed() < Duration::from_millis(800));
        let waiting = self.notice.is_some() || self.machine.phase == Phase::Added;
        let ms = if moving && self.visible {
            match (self.reduced, self.machine.phase) {
                (false, _) => 16,
                (true, Phase::Listening) => 100,
                (true, _) => 500,
            }
        } else if moving || waiting {
            250
        } else {
            0
        };
        if ms != self.frame_ms {
            self.frame_ms = ms;
            unsafe {
                if ms == 0 {
                    let _ = KillTimer(Some(self.hwnd), TIMER_FRAME);
                } else {
                    SetTimer(Some(self.hwnd), TIMER_FRAME, ms, None);
                }
            }
        }
    }

    fn frame(&mut self) {
        if self.machine.phase == Phase::Listening {
            if let Some(m) = &self.meter {
                // A fixed pace keeps the wave's speed equal on all screens.
                if self.level_at.elapsed() >= Duration::from_millis(45) {
                    self.level_at = Instant::now();
                    self.levels.push_front(m.level());
                    self.levels.truncate(ui::LEVELS);
                    self.levels.make_contiguous();
                }
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.1.elapsed() > NOTICE_TIME)
        {
            self.notice = None;
        }
        if self.machine.phase == Phase::Added && self.since.elapsed() > ADDED_TIME {
            self.dispatch(Event::Dismiss);
        }
        if self.visible {
            self.redraw();
        }
        self.schedule();
    }

    fn refresh(&mut self) {
        if self.visible {
            self.redraw();
        }
        self.schedule();
    }

    fn notify(&mut self, s: &str) {
        self.notice = Some((s.to_owned(), Instant::now()));
        self.refresh();
    }

    // State machine

    fn dispatch(&mut self, event: Event) {
        let before = self.machine.phase;
        let mut next = self.machine.handle(event);
        while let Some(effect) = next.take() {
            next = self.perform(effect);
        }
        let phase = self.machine.phase;
        if phase != before {
            self.since = Instant::now();
            self.notice = None;
            if phase == Phase::Listening {
                self.levels.clear();
                self.meter = mic::Meter::open(self.settings.microphone.as_ref());
            } else {
                self.meter = None;
            }
            self.watch_keys(phase);
            let status = match phase {
                Phase::Listening => "Listening".to_owned(),
                _ => self.view().status(),
            };
            self.tray.show(&self.glass.gpu, phase, &status);
            if phase.is_active() && self.page != Page::Main {
                self.open(Page::Main);
            }
        }
        self.refresh();
    }

    fn perform(&mut self, effect: Effect) -> Option<Effect> {
        match effect {
            Effect::Start { session, mode } => {
                match mic::check(self.settings.microphone.as_ref()) {
                    Some(p) => {
                        let failed = crate::state::EngineEvent::Failed(p);
                        return self.machine.handle(Event::Engine(session, failed));
                    }
                    None => self.engine.send(Command::Start {
                        session,
                        mode,
                        microphone: self.settings.microphone.as_ref().map(|m| m.name.clone()),
                    }),
                }
            }
            Effect::Stop => self.engine.send(Command::Stop),
            Effect::Cancel => self.engine.send(Command::Cancel),
            Effect::Insert { text, target } => {
                let ok = input::insert(&text, self.settings.space_after, target);
                return self.machine.handle(Event::Inserted(ok));
            }
            Effect::SaveMode(m) => {
                self.settings.mode = m;
                self.save();
            }
        }
        None
    }

    fn toggle(&mut self) {
        self.dispatch(Event::Toggle(input::target_or_return()));
    }

    /// These keys belong to other apps, except while there is a recording to
    /// cancel or to finish.
    fn watch_keys(&self, phase: Phase) {
        let escape = Hotkey {
            vk: VK_ESCAPE.0,
            ..Hotkey::DEFAULT_STOP
        };
        self.bind(HOTKEY_CANCEL, phase.is_active().then_some(escape));
        let stop = (phase == Phase::Listening && self.settings.stop_key != self.settings.start_key)
            .then(|| Hotkey::parse(&self.settings.stop_key))
            .flatten();
        self.bind(HOTKEY_STOP, stop);
    }

    /// Registers a shortcut with Windows, or only removes the old one.
    fn bind(&self, id: i32, key: Option<Hotkey>) -> bool {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), id);
        }
        let Some(k) = key else { return true };
        let mut m = MOD_NOREPEAT;
        for (on, flag) in [
            (k.ctrl, MOD_CONTROL),
            (k.alt, MOD_ALT),
            (k.shift, MOD_SHIFT),
            (k.win, MOD_WIN),
        ] {
            if on {
                m |= flag;
            }
        }
        unsafe { RegisterHotKey(Some(self.hwnd), id, m, k.vk.into()).is_ok() }
    }

    fn ask_microphone(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_MICROPHONES, WPARAM(0), LPARAM(0));
        }
    }

    // Input

    fn hits(&self) -> Hits {
        let (w, h) = self.logical();
        match (self.settings.compact, self.page) {
            (true, _) => layout::pill().hits,
            (false, Page::Main) => layout::panel(w, h, &self.view().actions()).hits,
            (false, Page::Settings) => {
                layout::settings_page(w, h, self.machine.history().len()).hits
            }
        }
    }

    /// Client coordinates in device independent pixels.
    fn point(&self, l: LPARAM) -> (f32, f32) {
        let s = 96.0 / self.dpi;
        let x = f32::from(l.0 as i16);
        let y = f32::from((l.0 >> 16) as i16);
        (x * s, y * s)
    }

    fn edge_at(&self, x: f32, y: f32) -> (i32, i32) {
        if self.settings.compact || self.page == Page::Settings {
            return (0, 0);
        }
        let (w, h) = self.logical();
        layout::edge(x, y, w, h)
    }

    fn mouse_down(&mut self, l: LPARAM) {
        let (x, y) = self.point(l);
        let edge = self.edge_at(x, y);
        let r = self.rect();
        let c = cursor();
        self.drag = if edge != (0, 0) {
            Drag::Resize {
                edge,
                from: r,
                cursor: c,
            }
        } else if let Some(h) = layout::hit(&self.hits(), x, y) {
            Drag::Press(h)
        } else {
            Drag::Move {
                fx: (c.x - r.left) as f32 / (r.right - r.left).max(1) as f32,
                fy: (c.y - r.top) as f32 / (r.bottom - r.top).max(1) as f32,
            }
        };
        unsafe { SetCapture(self.hwnd) };
        if self.drag == Drag::Press(Hit::Opacity) {
            self.slide(x);
        }
        self.refresh();
    }

    fn mouse_move(&mut self, l: LPARAM) {
        let (x, y) = self.point(l);
        let c = cursor();
        match self.drag {
            Drag::Move { fx, fy } => {
                self.home = None;
                let (w, h) = self.pixels_at(self.dpi);
                self.place(
                    c.x - (fx * w as f32) as i32,
                    c.y - (fy * h as f32) as i32,
                    None,
                );
            }
            Drag::Resize { edge, from, cursor } => self.resize(edge, from, cursor, c),
            Drag::Press(Hit::Opacity) => {
                self.slide(x);
                self.refresh();
            }
            Drag::Press(_) | Drag::None => {
                let hover = layout::hit(&self.hits(), x, y);
                if hover != self.hover || !self.inside {
                    self.inside = true;
                    self.hover = hover;
                    self.refresh();
                }
                unsafe {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    });
                }
            }
        }
    }

    fn resize(&mut self, edge: (i32, i32), from: RECT, start: POINT, now: POINT) {
        let s = self.dpi / 96.0;
        let w0 = from.right - from.left;
        let h0 = from.bottom - from.top;
        let w = (w0 + edge.0 * (now.x - start.x)) as f32 / s;
        let h = (h0 + edge.1 * (now.y - start.y)) as f32 / s;
        self.settings.size = settings::clamp_size(w, h);
        let (w, h) = self.pixels_at(self.dpi);
        // The opposite edge stays where it is.
        let x = if edge.0 < 0 {
            from.right - w
        } else {
            from.left
        };
        let y = if edge.1 < 0 {
            from.bottom - h
        } else {
            from.top
        };
        self.place(x, y, Some((w, h)));
        self.fit();
        self.redraw();
    }

    fn slide(&mut self, x: f32) {
        let track = self.hits().into_iter().find(|h| h.0 == Hit::Opacity);
        if let Some((_, r)) = track {
            let k = ((x - r.x - 8.0) / (r.w - 16.0)).clamp(0.0, 1.0);
            self.settings.opacity = MIN_OPACITY + k * (1.0 - MIN_OPACITY);
        }
    }

    fn mouse_up(&mut self, l: LPARAM) {
        let (x, y) = self.point(l);
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        unsafe {
            let _ = ReleaseCapture();
        }
        match drag {
            Drag::Move { .. } | Drag::Resize { .. } => self.remember_place(),
            Drag::Press(Hit::Opacity) => self.save(),
            Drag::Press(h) if layout::hit(&self.hits(), x, y) == Some(h) => self.click(h),
            _ => {}
        }
        self.refresh();
    }

    fn click(&mut self, h: Hit) {
        if !matches!(h, Hit::StartKey | Hit::StopKey) {
            self.end_capture();
        }
        match h {
            // With text waiting, the button does what its icon shows.
            Hit::Mic if self.machine.phase == Phase::Held => self.copy_output(),
            Hit::Mic => self.toggle(),
            Hit::Mode(m) => self.dispatch(Event::SetMode(m)),
            Hit::Pin | Hit::Switch(Switch::OnTop) => self.flip_on_top(),
            Hit::Compact | Hit::Expand => self.flip_compact(),
            Hit::Settings => self.open(Page::Settings),
            Hit::Back => self.open(Page::Main),
            Hit::Hide => self.set_visible(false),
            Hit::Action(a) => self.act(a),
            Hit::StartKey | Hit::StopKey => self.capture(h),
            Hit::Microphone => self.ask_microphone(),
            Hit::Switch(Switch::SpaceAfter) => {
                self.settings.space_after ^= true;
                self.save();
            }
            Hit::Switch(Switch::Autostart) => self.flip_autostart(),
            Hit::Switch(Switch::AutoUpdate) => {
                self.settings.check_updates ^= true;
                self.save();
            }
            Hit::Update => self.update_clicked(),
            Hit::Recent(i) => {
                let text = self.machine.history().nth(i).map(str::to_owned);
                if let Some(t) = text {
                    self.copy(&t);
                }
            }
            Hit::Opacity => {}
        }
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Finish => self.dispatch(Event::Stop),
            Action::Cancel => self.dispatch(Event::Cancel),
            Action::Copy => self.copy_output(),
            Action::Retry => self.toggle(),
            Action::GetChrome => sys::open_url("https://www.google.com/chrome/"),
            Action::MicSettings => sys::open_url("ms-settings:privacy-microphone"),
            Action::Update => self.update_clicked(),
            Action::Later => self.later = true,
        }
    }

    fn copy_output(&mut self) {
        let text = self.machine.output.clone();
        self.copy(&text);
    }

    fn copy(&mut self, text: &str) {
        let ok = input::copy(self.hwnd, text);
        if ok {
            self.dispatch(Event::Copied);
        }
        self.notify(if ok { "Copied" } else { "Could not copy" });
    }

    fn flip_on_top(&mut self) {
        self.settings.always_on_top ^= true;
        self.apply_on_top();
        self.save();
    }

    fn flip_autostart(&mut self) {
        if sys::set_autostart(!self.autostart) {
            self.autostart ^= true;
        } else {
            self.notify("Windows did not allow this change");
        }
    }

    fn flip_compact(&mut self) {
        let r = self.rect();
        self.settings.compact ^= true;
        self.page = Page::Main;
        self.home = None;
        self.hover = None;
        // Grow and shrink around the button that was pressed.
        let (w, h) = self.pixels_at(self.dpi);
        self.place(r.right - w, r.top, Some((w, h)));
        self.fit();
        self.keep_visible();
        self.remember_place();
        self.refresh();
    }

    /// The settings need more room than the widget itself.
    fn open(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.page = page;
        self.hover = None;
        self.capturing = None;
        let r = self.rect();
        if page == Page::Settings {
            self.home = Some((r.left, r.top));
        } else if let Some((x, y)) = self.home.take() {
            self.place(x, y, None);
        }
        self.fit();
        self.keep_visible();
        self.refresh();
    }

    // Hotkey

    fn register_hotkey(&self) -> bool {
        self.bind(HOTKEY_TOGGLE, Hotkey::parse(&self.settings.start_key))
    }

    /// The only moment the widget takes the focus: it has to see the keys.
    fn capture(&mut self, which: Hit) {
        if self.capturing == Some(which) {
            self.end_capture();
            return;
        }
        self.capturing = Some(which);
        self.bind(HOTKEY_TOGGLE, None);
        input::set_foreground(self.hwnd);
        self.notify("Esc: keep the old one · Backspace: off");
    }

    fn end_capture(&mut self) {
        if self.capturing.take().is_some() {
            self.register_hotkey();
            input::return_to_last();
        }
    }

    fn captured(&mut self, vk: u16) {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0.into()) } < 0;
        let key = Hotkey {
            ctrl: down(VK_CONTROL),
            alt: down(VK_MENU),
            shift: down(VK_SHIFT),
            win: down(VK_LWIN) || down(VK_RWIN),
            vk,
        };
        let start = self.capturing == Some(Hit::StartKey);
        let new = match VIRTUAL_KEY(vk) {
            VK_ESCAPE => return self.end_capture(),
            VK_BACK | VK_DELETE => String::new(),
            _ if !key.is_known() => return,
            _ if start && !key.is_global() => {
                return self.notify("Add Ctrl, Alt or Win, or use an F key");
            }
            _ => key.to_string(),
        };
        let slot = if start {
            &mut self.settings.start_key
        } else {
            &mut self.settings.stop_key
        };
        let old = std::mem::replace(slot, new);
        // The finish shortcut is only registered while recording, so try it.
        let id = if start { HOTKEY_TOGGLE } else { HOTKEY_STOP };
        let wanted = Hotkey::parse(if start {
            &self.settings.start_key
        } else {
            &self.settings.stop_key
        });
        let ok = self.bind(id, wanted);
        self.bind(HOTKEY_STOP, None);
        if ok {
            self.save();
        } else if start {
            self.settings.start_key = old;
        } else {
            self.settings.stop_key = old;
        }
        self.end_capture();
        self.notify(if ok {
            "Shortcut changed"
        } else {
            "Another app uses that shortcut"
        });
    }

    // Updates

    fn daily_check(&mut self) {
        let due = self
            .checked
            .is_none_or(|t| t.elapsed() > Duration::from_secs(24 * 3600));
        let free = matches!(
            self.update,
            updater::Status::Idle | updater::Status::UpToDate | updater::Status::Failed(_)
        );
        if self.settings.check_updates && due && free {
            self.start_update(true, updater::check);
        }
    }

    fn start_update(&mut self, quiet: bool, f: impl FnOnce() -> updater::Status + Send + 'static) {
        self.checked = Some(Instant::now());
        let post = self.outbox.clone();
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let _ = post.send(Letter::Update { status: f(), quiet });
            wake(h);
        });
    }

    fn update_clicked(&mut self) {
        match self.update.clone() {
            updater::Status::Checking
            | updater::Status::Installing
            | updater::Status::Restarting => {}
            updater::Status::Available(r) => {
                self.update = updater::Status::Installing;
                self.notify("Downloading the update…");
                self.start_update(false, move || updater::install(&r));
            }
            _ => {
                self.update = updater::Status::Checking;
                self.start_update(false, updater::check);
            }
        }
        self.refresh();
    }

    fn update_news(&mut self, status: updater::Status, quiet: bool) {
        match &status {
            // A failed automatic check is not worth the user's attention.
            updater::Status::Failed(_) if quiet => return,
            updater::Status::Failed(e) => {
                let e = e.clone();
                self.notify(&e);
            }
            updater::Status::UpToDate if !quiet => self.notify("You have the latest version"),
            updater::Status::Available(r) if quiet => self.tray.notify(
                "Update available",
                &format!(
                    "Voice Translate {} is ready. Open the widget to update.",
                    r.version
                ),
            ),
            updater::Status::Restarting => unsafe { PostQuitMessage(0) },
            _ => {}
        }
        self.update = status;
        self.refresh();
    }

    fn read_inbox(&mut self) {
        while let Ok(letter) = self.inbox.try_recv() {
            match letter {
                Letter::Engine(session, event) => self.dispatch(Event::Engine(session, event)),
                Letter::Update { status, quiet } => self.update_news(status, quiet),
            }
        }
    }

    // Tray

    fn menu_state(&self) -> MenuState {
        MenuState {
            visible: self.visible,
            active: self.machine.phase.is_active(),
            mode: self.machine.mode,
            on_top: self.settings.always_on_top,
            compact: self.settings.compact,
            autostart: self.autostart,
            update: match &self.update {
                updater::Status::Available(r) => Some(r.version.to_string()),
                _ => None,
            },
        }
    }

    fn tray_command(&mut self, c: tray::Command) {
        use tray::Command as C;
        match c {
            C::ShowHide => self.set_visible(!self.visible),
            C::Listen if self.machine.phase == Phase::Translating => {
                self.dispatch(Event::Cancel);
            }
            C::Listen => self.toggle(),
            C::Mode(m) => self.dispatch(Event::SetMode(m)),
            C::Microphone => self.ask_microphone(),
            C::OnTop => self.flip_on_top(),
            C::Compact => self.flip_compact(),
            C::Autostart => self.flip_autostart(),
            C::Settings | C::Update => {
                if self.settings.compact {
                    self.flip_compact();
                }
                self.open(Page::Settings);
                self.set_visible(true);
                if c == C::Update {
                    self.update_clicked();
                }
            }
            C::Quit => unsafe { PostQuitMessage(0) },
        }
        self.refresh();
    }
}

fn wake(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_INBOX, WPARAM(0), LPARAM(0));
    }
}

fn tray_event(hwnd: HWND, w: WPARAM, l: LPARAM) {
    match (l.0 & 0xFFFF) as u32 {
        WM_CONTEXTMENU => {
            let at = POINT {
                x: i32::from(w.0 as i16),
                y: i32::from((w.0 >> 16) as i16),
            };
            let Some(state) = with(|a| a.menu_state()) else {
                return;
            };
            // The menu pumps messages, so the app must not be borrowed here.
            let command = tray::menu(hwnd, at, &state);
            input::return_to_last();
            if let Some(c) = command {
                with(|a| a.tray_command(c));
            }
        }
        windows::Win32::UI::Shell::NIN_SELECT => {
            with(|a| a.tray_command(tray::Command::ShowHide));
        }
        _ => {}
    }
}

fn choose_microphone(hwnd: HWND) {
    let Some(current) = with(|a| a.settings.microphone.clone()) else {
        return;
    };
    // The menu pumps messages, so the app must not be borrowed here.
    let choice = tray::microphones(hwnd, cursor(), &mic::list(), current.as_ref());
    input::return_to_last();
    if let Some(m) = choice {
        with(|a| {
            a.settings.microphone = m;
            a.save();
            a.notify("Microphone changed");
        });
    }
}

fn explorer_restarted() -> u32 {
    use std::sync::OnceLock;
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TRAY => {
            tray_event(hwnd, w, l);
            Some(())
        }
        WM_INBOX => with(App::read_inbox),
        WM_MICROPHONES => {
            choose_microphone(hwnd);
            Some(())
        }
        WM_SHOW_PANEL => with(|a| a.set_visible(true)),
        WM_LBUTTONDOWN => with(|a| a.mouse_down(l)),
        WM_MOUSEMOVE => with(|a| a.mouse_move(l)),
        WM_LBUTTONUP => with(|a| a.mouse_up(l)),
        WM_CAPTURECHANGED => with(|a| a.drag = Drag::None),
        // This constant lives in the common controls bindings.
        0x02A3 => with(|a| {
            a.hover = None;
            a.inside = false;
            a.refresh();
        }),
        WM_SETCURSOR => {
            let shape = with(|a| {
                let mut p = cursor();
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut p);
                }
                let s = 96.0 / a.dpi;
                match a.edge_at(p.x as f32 * s, p.y as f32 * s) {
                    (0, 0) => IDC_ARROW,
                    (_, 0) => IDC_SIZEWE,
                    (0, _) => IDC_SIZENS,
                    (x, y) if x == y => IDC_SIZENWSE,
                    _ => IDC_SIZENESW,
                }
            });
            if let Ok(c) = unsafe { LoadCursorW(None, shape.unwrap_or(IDC_ARROW)) } {
                unsafe { SetCursor(Some(c)) };
            }
            return LRESULT(1);
        }
        WM_TIMER if w.0 == TIMER_FRAME => with(App::frame),
        WM_TIMER if w.0 == TIMER_HOUR => with(App::daily_check),
        WM_HOTKEY => with(|a| match w.0 as i32 {
            HOTKEY_TOGGLE => a.toggle(),
            HOTKEY_STOP => a.dispatch(Event::Stop),
            _ => a.dispatch(Event::Cancel),
        }),
        WM_KEYDOWN | WM_SYSKEYDOWN => with(|a| {
            if a.capturing.is_some() {
                a.captured(w.0 as u16);
            }
        }),
        WM_KILLFOCUS => with(|a| {
            if a.capturing.is_some() {
                a.capturing = None;
                a.register_hotkey();
                a.refresh();
            }
        }),
        // Arrives in the middle of our own SetWindowPos, so do it afterwards.
        WM_DPICHANGED => {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_RESCALE, WPARAM(0), LPARAM(0));
            }
            Some(())
        }
        WM_RESCALE => with(|a| {
            let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            if dpi != a.dpi {
                a.dpi = dpi;
                a.fit();
                a.refresh();
            }
        }),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => with(|a| {
            a.reduced = sys::reduced_motion();
            a.transparent = sys::transparency_on();
            a.keep_visible();
            a.refresh();
        }),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            Some(())
        }
        m if m == explorer_restarted() => with(|a| a.tray.add(WM_TRAY)),
        _ => None,
    };
    match handled {
        Some(()) => LRESULT(0),
        None => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
