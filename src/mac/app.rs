//! The window, the menu bar icon, and the wiring between the state machine and
//! everything else.

use super::{canvas, input, keys, mic, sys, updater};
use crate::{
    engine::{Command, Engine},
    hotkey::Hotkey,
    layout::{self, Action, Hit, Hits, Switch},
    mode::Mode,
    settings::{self, Area, Settings, MIN_OPACITY, PILL_H, PILL_W, SETTINGS_H, SETTINGS_W},
    state::{Effect, EngineEvent, Event, Machine, Phase, Problem},
    ui::{Page, View, LEVELS},
    update,
};
use dispatch2::DispatchQueue;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObjectProtocol, ProtocolObject},
    sel, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSNotification, NSObject, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString,
    NSTimer,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant},
};

const HOTKEY_TOGGLE: u32 = 1;
const HOTKEY_CANCEL: u32 = 2;
const HOTKEY_STOP: u32 = 3;

const NOTICE_TIME: Duration = Duration::from_millis(2200);
const ADDED_TIME: Duration = Duration::from_millis(2200);

const PRIVACY: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_";

enum Letter {
    Engine(u64, EngineEvent),
    Update {
        status: updater::Status,
        quiet: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// Mouse position inside the window.
    Move {
        dx: f64,
        dy: f64,
    },
    Resize {
        edge: (i32, i32),
        from: Area,
        mouse: (f64, f64),
    },
    Press(Hit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Menu {
    ShowHide,
    Listen,
    Mode(Mode),
    Microphone,
    OnTop,
    Compact,
    Autostart,
    Settings,
    Update,
    Quit,
}

const MENU: [Menu; 12] = [
    Menu::ShowHide,
    Menu::Listen,
    Menu::Mode(Mode::BnBn),
    Menu::Mode(Mode::EnBn),
    Menu::Mode(Mode::BnEn),
    Menu::Microphone,
    Menu::OnTop,
    Menu::Compact,
    Menu::Autostart,
    Menu::Settings,
    Menu::Update,
    Menu::Quit,
];

define_class!(
    /// Takes the keyboard only while a shortcut is being changed.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "VoiceTranslatePanel"]
    struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            with(|a| a.capturing.is_some()).unwrap_or(false)
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VoiceTranslateView"]
    struct Surface;

    impl Surface {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_keys(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            if with(|a| a.draw()).is_none() {
                // In the middle of something else; draw right after it.
                later(|| {
                    with(|a| a.redraw());
                });
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let p = self.at(e);
            with(|a| a.mouse_down(p));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let p = self.at(e);
            with(|a| a.mouse_move(p));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            let p = self.at(e);
            with(|a| a.mouse_move(p));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            let p = self.at(e);
            with(|a| a.mouse_up(p));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            NSCursor::arrowCursor().set();
            with(|a| {
                a.hover = None;
                a.refresh();
            });
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            with(|a| a.captured(e));
        }

        // Shortcuts with Cmd arrive here instead.
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            with(|a| a.capturing.is_some() && {
                a.captured(e);
                true
            })
            .unwrap_or(false)
        }
    }
);

impl Surface {
    fn at(&self, e: &NSEvent) -> (f32, f32) {
        let p = self.convertPoint_fromView(e.locationInWindow(), None);
        (p.x as f32, p.y as f32)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VoiceTranslateDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        // Opening the app again shows the widget.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _: &NSApplication, _: bool) -> bool {
            with(|a| a.set_visible(true));
            false
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn terminating(&self, _: &NSNotification) {
            let app = APP.with(|a| a.try_borrow_mut().ok()?.take());
            if let Some(mut app) = app {
                app.engine.quit();
            }
        }

        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screens_changed(&self, _: &NSNotification) {
            with(|a| a.keep_visible());
        }
    }

    impl Delegate {
        #[unsafe(method(frame:))]
        fn frame(&self, _: Option<&AnyObject>) {
            with(App::frame);
        }

        #[unsafe(method(hour:))]
        fn hour(&self, _: Option<&AnyObject>) {
            with(App::daily_check);
        }

        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, _: Option<&AnyObject>) {
            let menu = NSApplication::sharedApplication(self.mtm())
                .currentEvent()
                .is_some_and(|e| {
                    e.r#type() == NSEventType::RightMouseUp
                        || e.modifierFlags().contains(NSEventModifierFlags::Control)
                });
            if menu {
                show_menu(self);
            } else {
                with(|a| a.command(Menu::ShowHide));
            }
        }

        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &NSMenuItem) {
            CHOSEN.set(item.tag());
        }

        #[unsafe(method(windowDidResignKey:))]
        fn lost_keys(&self, _: &NSNotification) {
            later(|| {
                with(|a| a.stop_capture());
            });
        }
    }

    unsafe impl NSWindowDelegate for Delegate {}
);

struct App {
    mtm: MainThreadMarker,
    panel: Retained<Panel>,
    surface: Retained<Surface>,
    delegate: Retained<Delegate>,
    status: Retained<NSStatusItem>,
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
    timer: Option<(u32, Retained<NSTimer>)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Tag of the menu item that was clicked last.
    static CHOSEN: Cell<isize> = const { Cell::new(0) };
}

/// `None` when the app is busy with something that led here.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Runs on the main thread, after everything that happens now.
fn later(f: fn()) {
    DispatchQueue::main().exec_async(f);
}

fn read_mail() {
    if with(App::read_inbox).is_none() && APP.with(|a| a.try_borrow().is_err()) {
        later(read_mail);
    }
}

fn hotkey(id: u32) {
    with(|a| match id {
        HOTKEY_TOGGLE => a.toggle(),
        HOTKEY_STOP => a.dispatch(Event::Stop),
        _ => a.dispatch(Event::Cancel),
    });
}

pub struct Options {
    pub hidden: bool,
    pub updated: bool,
}

/// Runs the widget until the user quits. An error means it never started.
pub fn run(options: Options) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    // After an update the old version needs a moment to leave.
    let wait = Duration::from_secs(if options.updated { 15 } else { 0 });
    let Some(_lock) = sys::only_instance(wait) else {
        return Ok(());
    };
    let ns = NSApplication::sharedApplication(mtm);
    // No Dock icon and no menu bar of its own.
    ns.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    ns.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    let app = App::new(mtm, delegate);
    APP.with(|a| *a.borrow_mut() = Some(app));
    keys::listen(hotkey);
    with(|a| a.begin(!options.hidden));
    if options.updated {
        if let Some(app) = sys::bundle() {
            let _ = update::remove(&update::backup_path(&app));
        }
    }
    // Both questions come from macOS itself, one after the other.
    if options.updated {
        sys::forget("Microphone");
    }
    mic::ask(|| {
        later(|| {
            if !input::may_type(false) {
                sys::forget("Accessibility");
                input::may_type(true);
            }
        })
    });
    ns.run();
    Ok(())
}

/// Height of the main screen. macOS counts from its bottom left corner, the
/// widget from the top left.
fn main_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm)
        .firstObject()
        .map_or(0.0, |s| s.frame().size.height)
}

fn area(r: NSRect, height: f64) -> Area {
    Area {
        x: r.origin.x.round() as i32,
        y: (height - r.origin.y - r.size.height).round() as i32,
        w: r.size.width.round() as i32,
        h: r.size.height.round() as i32,
    }
}

fn work_areas(mtm: MainThreadMarker) -> Vec<Area> {
    let height = main_height(mtm);
    NSScreen::screens(mtm)
        .iter()
        .map(|s| area(s.visibleFrame(), height))
        .collect()
}

fn mouse(mtm: MainThreadMarker) -> (f64, f64) {
    let p = NSEvent::mouseLocation();
    (p.x, main_height(mtm) - p.y)
}

impl App {
    fn new(mtm: MainThreadMarker, delegate: Retained<Delegate>) -> Self {
        let settings = Settings::load(&sys::settings_path());
        let zero = NSRect::new(NSPoint::ZERO, NSSize::new(100.0, 100.0));
        // Clicks do not bring our app to the front.
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel: Retained<Panel> = unsafe {
            msg_send![
                Panel::alloc(mtm),
                initWithContentRect: zero,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        panel.setTitle(&NSString::from_str("Voice Translate"));
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setHidesOnDeactivate(false);
        panel.setAcceptsMouseMovedEvents(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        panel.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let surface: Retained<Surface> =
            unsafe { msg_send![Surface::alloc(mtm), initWithFrame: zero] };
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                <NSTrackingArea as objc2::AllocAnyThread>::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&surface),
                None,
            )
        };
        surface.addTrackingArea(&tracking);
        panel.setContentView(Some(&surface));
        panel.makeFirstResponder(Some(&surface));

        let status =
            NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(b) = status.button(mtm) {
            b.setImage(Some(&canvas::icon(Phase::Ready)));
            b.setToolTip(Some(&NSString::from_str("Voice Translate")));
            unsafe {
                b.setTarget(Some(&delegate));
                b.setAction(Some(sel!(statusClicked:)));
            }
            b.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }

        let (outbox, inbox) = channel();
        let post = outbox.clone();
        let engine = Engine::spawn(sys::chrome_profile(), move |session, event| {
            let _ = post.send(Letter::Engine(session, event));
            later(read_mail);
        });
        Self {
            mtm,
            panel,
            surface,
            delegate,
            status,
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
            later: false,
            drag: Drag::None,
            notice: None,
            update: updater::Status::Idle,
            checked: None,
            autostart: sys::autostart(),
            capturing: None,
            visible: false,
            timer: None,
        }
    }

    fn begin(&mut self, show: bool) {
        let (w, h) = self.logical();
        let (x, y) = self.settings.position.unwrap_or_else(|| {
            work_areas(self.mtm).first().map_or((100, 100), |a| {
                (a.x + a.w - w as i32 - 24, a.y + a.h - h as i32 - 24)
            })
        });
        self.place(x, y);
        self.keep_visible();
        self.apply_on_top();
        if !self.register_hotkey() {
            self.notify("The shortcut is used by another app");
        }
        self.every(3600.0, sel!(hour:));
        self.daily_check();
        self.set_visible(show);
    }

    fn every(&self, seconds: f64, action: objc2::runtime::Sel) -> Retained<NSTimer> {
        unsafe {
            let t = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                seconds,
                &self.delegate,
                action,
                None,
                true,
            );
            // Also while a menu is open.
            NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
            t
        }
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

    fn rect(&self) -> Area {
        area(self.panel.frame(), main_height(self.mtm))
    }

    /// Moves the top left corner and gives the window the wanted size.
    fn place(&self, x: i32, y: i32) {
        let (w, h) = self.logical();
        let (w, h) = (f64::from(w).round(), f64::from(h).round());
        let y = main_height(self.mtm) - f64::from(y) - h;
        let frame = NSRect::new(NSPoint::new(x.into(), y), NSSize::new(w, h));
        let resized = self.panel.frame().size != frame.size;
        self.panel.setFrame_display(frame, false);
        if resized {
            self.surface.setNeedsDisplay(true);
            // The shadow follows the drawn shape.
            later(|| {
                with(|a| a.panel.invalidateShadow());
            });
        }
    }

    fn keep_visible(&mut self) {
        let now = self.rect();
        // Every row of the settings must be reachable.
        let a = if self.page == Page::Settings {
            settings::move_on_screen(now, &work_areas(self.mtm))
        } else {
            settings::keep_on_screen(now, &work_areas(self.mtm))
        };
        if (a.x, a.y) != (now.x, now.y) {
            self.place(a.x, a.y);
        }
    }

    fn remember_place(&mut self) {
        let r = self.rect();
        self.settings.position = Some((r.x, r.y));
        self.save();
    }

    fn save(&self) {
        let _ = self.settings.save(&sys::settings_path());
    }

    // Showing

    fn set_visible(&mut self, on: bool) {
        self.visible = on;
        if on {
            self.keep_visible();
            self.redraw();
            self.panel.orderFrontRegardless();
        } else {
            self.stop_capture();
            self.panel.orderOut(None);
        }
        self.schedule();
    }

    fn apply_on_top(&self) {
        self.panel.setLevel(if self.settings.always_on_top {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        });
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
            pressed: matches!(self.drag, Drag::Press(_)),
            reduced_motion: sys::reduced_motion(),
            opacity: self.settings.opacity,
            notice: self.notice.as_ref().map(|n| n.0.as_str()),
            start_key: &self.settings.start_key,
            stop_key: &self.settings.stop_key,
            capturing: self.capturing,
            microphone: self
                .settings
                .microphone
                .as_ref()
                .map_or("Mac default", |m| &m.name),
            space_after: self.settings.space_after,
            autostart: self.autostart,
            auto_update: self.settings.check_updates,
            update: &self.update,
            offer_update: !self.later && matches!(self.update, updater::Status::Available(_)),
            recent: self.machine.history().collect(),
        }
    }

    fn redraw(&mut self) {
        self.surface.setNeedsDisplay(true);
    }

    fn draw(&self) {
        let (w, h) = self.logical();
        canvas::draw(&self.view(), w, h);
    }

    /// Draws again only while something moves; an idle widget costs nothing.
    fn schedule(&mut self) {
        let phase = self.machine.phase;
        let moving = matches!(
            phase,
            Phase::Starting | Phase::Listening | Phase::Translating
        ) || (phase == Phase::Added
            && self.since.elapsed() < Duration::from_millis(800));
        let waiting = self.notice.is_some() || phase == Phase::Added;
        let ms = if moving && self.visible {
            match (sys::reduced_motion(), phase) {
                (false, _) => 16,
                (true, Phase::Listening) => 100,
                (true, _) => 500,
            }
        } else if moving || waiting {
            250
        } else {
            0
        };
        if ms != self.timer.as_ref().map_or(0, |t| t.0) {
            if let Some((_, t)) = self.timer.take() {
                t.invalidate();
            }
            if ms > 0 {
                let t = self.every(f64::from(ms) / 1000.0, sel!(frame:));
                self.timer = Some((ms, t));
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
                    self.levels.truncate(LEVELS);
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
        self.refresh();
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
            self.meter = None;
            if phase == Phase::Listening {
                self.levels.clear();
                self.meter = mic::Meter::open(self.settings.microphone.as_ref());
            }
            self.watch_keys(phase);
            if let Some(b) = self.status.button(self.mtm) {
                b.setImage(Some(&canvas::icon(phase)));
            }
            if phase.is_active() && self.page != Page::Main {
                self.open(Page::Main);
            }
        }
        self.refresh();
    }

    fn perform(&mut self, effect: Effect) -> Option<Effect> {
        match effect {
            Effect::Start { session, mode } => {
                // Found out before the user speaks, not after.
                let typing = (!input::may_type(false)).then_some(Problem::TypingBlocked);
                if typing.is_some() {
                    input::may_type(true);
                }
                match typing.or_else(|| mic::check(self.settings.microphone.as_ref())) {
                    Some(p) => {
                        let failed = EngineEvent::Failed(p);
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
        self.stop_capture();
        self.dispatch(Event::Toggle(input::target()));
    }

    /// These keys belong to other apps, except while there is a recording to
    /// cancel or to finish.
    fn watch_keys(&self, phase: Phase) {
        let escape = Hotkey {
            vk: 0x1B,
            ..Hotkey::DEFAULT_STOP
        };
        keys::bind(HOTKEY_CANCEL, phase.is_active().then_some(escape));
        let stop = (phase == Phase::Listening && self.settings.stop_key != self.settings.start_key)
            .then(|| Hotkey::parse(&self.settings.stop_key))
            .flatten();
        keys::bind(HOTKEY_STOP, stop);
    }

    // Mouse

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

    fn edge_at(&self, x: f32, y: f32) -> (i32, i32) {
        if self.settings.compact || self.page == Page::Settings {
            return (0, 0);
        }
        let (w, h) = self.logical();
        layout::edge(x, y, w, h)
    }

    fn mouse_down(&mut self, (x, y): (f32, f32)) {
        let edge = self.edge_at(x, y);
        let r = self.rect();
        let m = mouse(self.mtm);
        self.drag = if edge != (0, 0) {
            Drag::Resize {
                edge,
                from: r,
                mouse: m,
            }
        } else if let Some(h) = layout::hit(&self.hits(), x, y) {
            Drag::Press(h)
        } else {
            Drag::Move {
                dx: m.0 - f64::from(r.x),
                dy: m.1 - f64::from(r.y),
            }
        };
        if self.drag == Drag::Press(Hit::Opacity) {
            self.slide(x);
        }
        self.refresh();
    }

    fn mouse_move(&mut self, (x, y): (f32, f32)) {
        let m = mouse(self.mtm);
        match self.drag {
            Drag::Move { dx, dy } => {
                self.home = None;
                self.place((m.0 - dx).round() as i32, (m.1 - dy).round() as i32);
            }
            Drag::Resize { edge, from, mouse } => self.resize(edge, from, mouse, m),
            Drag::Press(Hit::Opacity) => {
                self.slide(x);
                self.refresh();
            }
            Drag::Press(_) | Drag::None => {
                // Their replacements need macOS 15.
                #[allow(deprecated)]
                match self.edge_at(x, y) {
                    (0, 0) => NSCursor::arrowCursor(),
                    (0, _) => NSCursor::resizeUpDownCursor(),
                    _ => NSCursor::resizeLeftRightCursor(),
                }
                .set();
                let hover = layout::hit(&self.hits(), x, y);
                if hover != self.hover {
                    self.hover = hover;
                    self.refresh();
                }
            }
        }
    }

    fn resize(&mut self, edge: (i32, i32), from: Area, start: (f64, f64), now: (f64, f64)) {
        let w = f64::from(from.w) + f64::from(edge.0) * (now.0 - start.0);
        let h = f64::from(from.h) + f64::from(edge.1) * (now.1 - start.1);
        self.settings.size = settings::clamp_size(w.round() as f32, h.round() as f32);
        let (w, h) = self.settings.size;
        // The opposite edge stays where it is.
        let x = if edge.0 < 0 {
            from.x + from.w - w as i32
        } else {
            from.x
        };
        let y = if edge.1 < 0 {
            from.y + from.h - h as i32
        } else {
            from.y
        };
        self.place(x, y);
    }

    fn slide(&mut self, x: f32) {
        let track = self.hits().into_iter().find(|h| h.0 == Hit::Opacity);
        if let Some((_, r)) = track {
            let k = ((x - r.x - 8.0) / (r.w - 16.0)).clamp(0.0, 1.0);
            self.settings.opacity = MIN_OPACITY + k * (1.0 - MIN_OPACITY);
        }
    }

    fn mouse_up(&mut self, (x, y): (f32, f32)) {
        // A busy system leaves out the last steps of a movement.
        if matches!(self.drag, Drag::Move { .. } | Drag::Resize { .. }) {
            self.mouse_move((x, y));
        }
        let drag = std::mem::replace(&mut self.drag, Drag::None);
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
            self.stop_capture();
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
            Hit::Microphone => later(choose_microphone),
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
            Action::MicSettings => {
                let page = match self.machine.phase {
                    Phase::Error(Problem::TypingBlocked) => "Accessibility",
                    _ => "Microphone",
                };
                sys::open_url(&format!("{PRIVACY}{page}"));
            }
            Action::Update => self.update_clicked(),
            Action::Later => self.later = true,
        }
    }

    fn copy_output(&mut self) {
        let text = self.machine.output.clone();
        self.copy(&text);
    }

    fn copy(&mut self, text: &str) {
        let ok = input::copy(text);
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
            self.notify("macOS did not allow this change");
        }
    }

    fn flip_compact(&mut self) {
        let r = self.rect();
        self.settings.compact ^= true;
        self.page = Page::Main;
        self.home = None;
        self.hover = None;
        // Grow and shrink around the button that was pressed.
        self.place(r.x + r.w - self.logical().0 as i32, r.y);
        self.keep_visible();
        self.remember_place();
        self.refresh();
    }

    /// The settings need more room than the widget itself.
    fn open(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.stop_capture();
        self.page = page;
        self.hover = None;
        let r = self.rect();
        let (x, y) = if page == Page::Settings {
            self.home = Some((r.x, r.y));
            (r.x, r.y)
        } else {
            self.home.take().unwrap_or((r.x, r.y))
        };
        self.place(x, y);
        self.keep_visible();
        self.refresh();
    }

    // Shortcuts

    fn register_hotkey(&self) -> bool {
        keys::bind(HOTKEY_TOGGLE, Hotkey::parse(&self.settings.start_key))
    }

    /// The only moment the widget takes the keyboard: it has to see the keys.
    fn capture(&mut self, which: Hit) {
        if self.capturing == Some(which) {
            self.stop_capture();
            return;
        }
        self.capturing = Some(which);
        keys::bind(HOTKEY_TOGGLE, None);
        // `canBecomeKeyWindow` cannot look at the app while it is busy.
        later(|| {
            let panel = with(|a| a.capturing.is_some().then(|| a.panel.clone())).flatten();
            if let Some(p) = panel {
                p.makeKeyWindow();
            }
        });
        self.notify("Esc: keep the old one · Backspace: off");
    }

    /// Gives the keyboard back to the app the user is working in.
    fn stop_capture(&mut self) {
        if self.capturing.take().is_some() {
            self.register_hotkey();
            if self.panel.isKeyWindow() {
                self.panel.orderOut(None);
                if self.visible {
                    self.panel.orderFrontRegardless();
                }
            }
            self.refresh();
        }
    }

    fn captured(&mut self, e: &NSEvent) {
        let Some(which) = self.capturing else { return };
        let Some(vk) = keys::from_mac(e.keyCode()) else {
            return;
        };
        let m = e.modifierFlags();
        let key = Hotkey {
            ctrl: m.contains(NSEventModifierFlags::Control),
            alt: m.contains(NSEventModifierFlags::Option),
            shift: m.contains(NSEventModifierFlags::Shift),
            win: m.contains(NSEventModifierFlags::Command),
            vk,
        };
        let start = which == Hit::StartKey;
        let new = match vk {
            0x1B => return self.stop_capture(),
            // Backspace and Delete.
            0x08 | 0x2E => String::new(),
            _ if !key.is_known() => return,
            _ if start && !key.is_global() => {
                return self.notify("Add Ctrl, Option or Cmd, or use an F key");
            }
            _ => key.to_string(),
        };
        // The finish shortcut is only registered while recording, so try it.
        let id = if start { HOTKEY_TOGGLE } else { HOTKEY_STOP };
        let ok = keys::bind(id, Hotkey::parse(&new));
        keys::bind(HOTKEY_STOP, None);
        if ok {
            if start {
                self.settings.start_key = new;
            } else {
                self.settings.stop_key = new;
            }
            self.save();
        }
        self.stop_capture();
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
        std::thread::spawn(move || {
            let _ = post.send(Letter::Update { status: f(), quiet });
            later(read_mail);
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
            updater::Status::Restarting => later(quit),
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

    // Menu

    fn menu(&self) -> Retained<NSMenu> {
        let active = self.machine.phase.is_active();
        let update = match &self.update {
            updater::Status::Available(r) => format!("Update to {}", r.version),
            _ => "Check for updates".to_owned(),
        };
        let m = NSMenu::new(self.mtm);
        m.setAutoenablesItems(false);
        for (i, c) in MENU.into_iter().enumerate() {
            let (label, checked, enabled) = match c {
                Menu::ShowHide if self.visible => ("Hide widget", false, true),
                Menu::ShowHide => ("Show widget", false, true),
                Menu::Listen if active => ("Stop listening", false, true),
                Menu::Listen => ("Start listening", false, true),
                Menu::Mode(m) => (m.label(), m == self.machine.mode, !active),
                Menu::Microphone => ("Microphone…", false, !active),
                Menu::OnTop => ("Always on top", self.settings.always_on_top, true),
                Menu::Compact => ("Compact view", self.settings.compact, true),
                Menu::Autostart => ("Open at login", self.autostart, true),
                Menu::Settings => ("Settings", false, !active),
                Menu::Update => (update.as_str(), false, !active),
                Menu::Quit => ("Quit", false, true),
            };
            if matches!(
                c,
                Menu::Mode(Mode::BnBn) | Menu::Microphone | Menu::OnTop | Menu::Settings
            ) || c == Menu::Quit
            {
                m.addItem(&NSMenuItem::separatorItem(self.mtm));
            }
            self.add(&m, label, i as isize + 1, checked, enabled);
        }
        m
    }

    fn add(&self, m: &NSMenu, label: &str, tag: isize, checked: bool, enabled: bool) {
        unsafe {
            let item = m.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(label),
                Some(sel!(chosen:)),
                &NSString::new(),
            );
            item.setTarget(Some(&self.delegate));
            item.setTag(tag);
            item.setEnabled(enabled);
            item.setState(if checked {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
    }

    fn command(&mut self, c: Menu) {
        match c {
            Menu::ShowHide => self.set_visible(!self.visible),
            Menu::Listen if self.machine.phase == Phase::Translating => {
                self.dispatch(Event::Cancel);
            }
            Menu::Listen => self.toggle(),
            Menu::Mode(m) => self.dispatch(Event::SetMode(m)),
            Menu::Microphone => later(choose_microphone),
            Menu::OnTop => self.flip_on_top(),
            Menu::Compact => self.flip_compact(),
            Menu::Autostart => self.flip_autostart(),
            Menu::Settings | Menu::Update => {
                if self.settings.compact {
                    self.flip_compact();
                }
                self.open(Page::Settings);
                self.set_visible(true);
                if c == Menu::Update {
                    self.update_clicked();
                }
            }
            Menu::Quit => later(quit),
        }
        self.refresh();
    }
}

fn quit() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).terminate(None);
    }
}

/// Shows a menu and waits for the choice. The app must not be borrowed here,
/// because everything else goes on meanwhile.
fn pick(menu: &NSMenu, at: NSPoint, view: Option<&NSView>) -> Option<usize> {
    CHOSEN.set(0);
    menu.popUpMenuPositioningItem_atLocation_inView(None, at, view);
    usize::try_from(CHOSEN.get()).ok()?.checked_sub(1)
}

fn show_menu(d: &Delegate) {
    let Some((menu, button)) = with(|a| (a.menu(), a.status.button(d.mtm()))) else {
        return;
    };
    let at = NSPoint::new(
        0.0,
        button.as_ref().map_or(0.0, |b| b.frame().size.height + 4.0),
    );
    let view: Option<&NSView> = button.as_deref().map(|b| b.as_ref());
    if let Some(&c) = pick(&menu, at, view).and_then(|i| MENU.get(i)) {
        with(|a| a.command(c));
    }
}

fn choose_microphone() {
    let all = mic::list();
    let Some(menu) = with(|a| {
        let current = a.settings.microphone.as_ref().map(|m| m.id.as_str());
        let m = NSMenu::new(a.mtm);
        m.setAutoenablesItems(false);
        a.add(&m, "Mac default", 1, current.is_none(), true);
        for (i, d) in all.iter().enumerate() {
            a.add(&m, &d.name, i as isize + 2, current == Some(&d.id), true);
        }
        m
    }) else {
        return;
    };
    if let Some(i) = pick(&menu, NSEvent::mouseLocation(), None) {
        with(|a| {
            a.settings.microphone = i.checked_sub(1).and_then(|i| all.get(i)).cloned();
            a.save();
            a.notify("Microphone changed");
        });
    }
}
