//! Draws the widget. Knows nothing about windows or Chrome: a [`View`] goes
//! in, shapes on a [`Canvas`] come out, so Windows and Mac look the same and
//! every state can also be rendered off screen.

use crate::{
    layout::{self, Action, Hit, Rect, Switch},
    mode::Mode,
    settings::MIN_OPACITY,
    state::{Phase, Problem},
    update::Status,
};

pub const RADIUS: f32 = 26.0;
pub const LEVELS: usize = 32;

pub type Color = [f32; 3];
const NAVY: Color = [0.027, 0.063, 0.141];
const MINT: Color = [0.361, 0.929, 0.780];
const RED: Color = [1.0, 0.302, 0.357];
const AMBER: Color = [1.0, 0.761, 0.349];
const SKY: Color = [0.431, 0.702, 1.0];
pub const WHITE: Color = [0.945, 0.969, 1.0];
const MUTED: Color = [0.659, 0.733, 0.839];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Mic,
    Check,
    Copy,
    Warning,
    Globe,
    Pin,
    Pinned,
    Settings,
    Compact,
    Expand,
    Hide,
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Settings,
}

pub struct View<'a> {
    pub page: Page,
    pub compact: bool,
    pub phase: Phase,
    pub mode: Mode,
    pub source: &'a str,
    pub output: &'a str,
    /// Seconds since the phase began.
    pub t: f32,
    /// Newest first, real microphone levels. Empty when they are not known.
    pub levels: &'a [f32],
    pub pinned: bool,
    pub hover: Option<Hit>,
    pub pressed: bool,
    pub reduced_motion: bool,
    pub opacity: f32,
    /// A short confirmation that replaces the status line.
    pub notice: Option<&'a str>,
    pub start_key: &'a str,
    pub stop_key: &'a str,
    /// The shortcut that is being changed.
    pub capturing: Option<Hit>,
    pub microphone: &'a str,
    pub space_after: bool,
    pub autostart: bool,
    pub auto_update: bool,
    pub update: &'a Status,
    /// Offer the update in the widget itself.
    pub offer_update: bool,
    pub recent: Vec<&'a str>,
}

impl View<'_> {
    pub fn actions(&self) -> Vec<Action> {
        layout::actions(self.phase, !self.output.is_empty(), self.offer_update)
    }

    pub fn accent(&self) -> Color {
        match self.phase {
            Phase::Ready | Phase::Starting | Phase::Added => MINT,
            Phase::Listening | Phase::Error(_) => RED,
            Phase::Translating => SKY,
            Phase::Held | Phase::Attention => AMBER,
        }
    }

    pub fn status(&self) -> String {
        if let Some(n) = self.notice {
            return n.to_owned();
        }
        match self.phase {
            Phase::Ready => "Ready".into(),
            Phase::Starting => "Opening Google Translate…".into(),
            Phase::Listening => {
                let s = self.t as u32;
                format!("Listening  {}:{:02}", s / 60, s % 60)
            }
            Phase::Translating if self.mode.needs_translation() => "Translating…".into(),
            Phase::Translating => "Finishing…".into(),
            Phase::Added => "Text added".into(),
            Phase::Held => "Not typed – copy it instead".into(),
            Phase::Attention => "Google needs your answer".into(),
            Phase::Error(p) => p.title().into(),
        }
    }

    fn body(&self) -> (String, bool) {
        let muted = |s: String| (s, true);
        match self.phase {
            Phase::Ready => {
                if let (true, Status::Available(r)) = (self.offer_update, self.update) {
                    return muted(format!("Version {} is available.", r.version));
                }
                let press = match self.start_key {
                    "" => "the microphone".to_owned(),
                    // Keeps the shortcut on one line.
                    k => k.replace('+', "\u{2060}+\u{2060}"),
                };
                muted(format!(
                    "Click a text field, press {press} and speak {}.",
                    self.mode.spoken()
                ))
            }
            Phase::Starting => muted("Speak when the microphone turns red.".into()),
            Phase::Listening if self.source.is_empty() => {
                muted(format!("Speak {} now…", self.mode.spoken()))
            }
            Phase::Listening | Phase::Translating => (self.source.into(), false),
            Phase::Added | Phase::Held => (self.output.into(), false),
            Phase::Attention => {
                muted("Answer it in the Chrome window. This continues by itself.".into())
            }
            Phase::Error(p) => muted(p.hint().into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// One line, shortened with dots.
    Line,
    /// Several lines; the end stays visible.
    Tail,
}

/// Bold, centred, and how the text fits.
pub type Style = (bool, bool, Fit);

/// What the platform has to be able to draw. Sizes are device independent.
pub trait Canvas {
    fn fill(&self, r: Rect, radius: f32, c: Color, a: f32);
    fn circle(&self, center: (f32, f32), r: f32, c: Color, a: f32);
    /// A rounded shape with a gradient from top to bottom.
    fn vertical(&self, r: Rect, radius: f32, stops: &[(f32, Color, f32)]);
    /// Soft light around a point.
    fn glow(&self, center: (f32, f32), r: f32, c: Color, a: f32);
    /// Angles are in turns, clockwise from the top.
    fn arc(&self, c: (f32, f32), r: f32, from: f32, len: f32, width: f32, ink: (Color, f32));
    fn text(&self, s: &str, r: Rect, size: f32, style: Style, ink: (Color, f32));
    fn icon(&self, icon: Icon, center: (f32, f32), size: f32, c: Color, a: f32);
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Quick start, soft end.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

const LINE: (bool, bool, Fit) = (false, false, Fit::Line);
const LINE_CENTER: (bool, bool, Fit) = (false, true, Fit::Line);
const BOLD: (bool, bool, Fit) = (true, false, Fit::Line);
const BOLD_CENTER: (bool, bool, Fit) = (true, true, Fit::Line);

pub fn draw(p: &impl Canvas, v: &View, w: f32, h: f32) {
    let all = Rect::new(0.0, 0.0, w, h);
    let radius = if v.compact { h / 2.0 } else { RADIUS };
    p.fill(all, radius, NAVY, v.opacity);
    // Light falling on the glass from above.
    p.vertical(
        all,
        radius,
        &[(0.0, WHITE, 0.11), (0.35, WHITE, 0.025), (1.0, WHITE, 0.0)],
    );
    match (v.compact, v.page) {
        (true, _) => pill(p, v),
        (false, Page::Main) => panel(p, v, w, h),
        (false, Page::Settings) => settings(p, v, w, h),
    }
}

/// Tray icon: a filled disc in the colour of the state.
pub fn draw_icon(p: &impl Canvas, phase: Phase, size: f32) {
    let (c, g) = match phase {
        Phase::Ready => (MINT, Icon::Mic),
        Phase::Starting => (MUTED, Icon::Mic),
        Phase::Listening => (RED, Icon::Mic),
        Phase::Translating => (SKY, Icon::Globe),
        Phase::Added => (MINT, Icon::Check),
        Phase::Held => (AMBER, Icon::Copy),
        Phase::Attention | Phase::Error(_) => (AMBER, Icon::Warning),
    };
    let m = size / 2.0;
    p.circle((m, m), m, c, 1.0);
    p.icon(g, (m, m), size * 0.62, NAVY, 1.0);
}

fn hover(v: &View, h: Hit) -> f32 {
    match (v.hover == Some(h), v.pressed) {
        (true, true) => 0.7,
        (true, false) => 1.0,
        _ => 0.0,
    }
}

fn icon_button(p: &impl Canvas, v: &View, h: Hit, r: Rect, g: Icon, on: bool) {
    let a = hover(v, h);
    if a > 0.0 {
        p.fill(r.inset(1.0), 9.0, WHITE, 0.12 * a);
    }
    let (c, alpha) = if on { (MINT, 1.0) } else { (MUTED, 0.9) };
    p.icon(g, r.center(), 13.5, c, alpha);
}

fn panel(p: &impl Canvas, v: &View, w: f32, h: f32) {
    let l = layout::panel(w, h, &v.actions());
    let accent = v.accent();
    p.text("Voice Translate", l.title, 14.5, BOLD, (WHITE, 0.95));

    p.fill(l.modes, l.modes.h / 2.0, WHITE, 0.07);
    let locked = v.phase.is_active();
    let long = l.modes.w / 3.0 > 124.0;
    for (hit, r) in &l.hits {
        match *hit {
            Hit::Mode(m) => {
                let on = m == v.mode;
                if on {
                    p.fill(r.inset(3.0), r.h / 2.0 - 3.0, MINT, 0.92);
                } else if !locked {
                    p.fill(r.inset(3.0), r.h / 2.0 - 3.0, WHITE, 0.10 * hover(v, *hit));
                }
                let label = if long { m.label() } else { m.short() };
                let ink = match (on, locked) {
                    (true, _) => (NAVY, 1.0),
                    (false, true) => (MUTED, 0.45),
                    (false, false) => (WHITE, 0.85),
                };
                p.text(label, r.inset(4.0), 12.5, BOLD_CENTER, ink);
            }
            Hit::Settings => {
                icon_button(p, v, *hit, *r, Icon::Settings, false);
                if matches!(v.update, Status::Available(_)) {
                    p.circle((r.x + r.w - 8.0, r.y + 8.0), 3.5, MINT, 1.0);
                }
            }
            Hit::Pin => {
                let g = if v.pinned { Icon::Pinned } else { Icon::Pin };
                icon_button(p, v, *hit, *r, g, v.pinned);
            }
            Hit::Compact => icon_button(p, v, *hit, *r, Icon::Compact, false),
            Hit::Hide => icon_button(p, v, *hit, *r, Icon::Hide, false),
            Hit::Action(a) => {
                let primary = !matches!(a, Action::Cancel | Action::Later);
                let (c, alpha) = if primary {
                    (accent, 0.20)
                } else {
                    (WHITE, 0.10)
                };
                p.fill(*r, r.h / 2.0, c, alpha + 0.12 * hover(v, *hit));
                let label = match (a, v.stop_key) {
                    (Action::Finish, k) if !k.is_empty() => format!("Finish  ·  {k}"),
                    (Action::Cancel, _) => "Cancel  ·  Esc".to_owned(),
                    _ => a.label().to_owned(),
                };
                p.text(&label, r.inset(4.0), 13.0, BOLD_CENTER, (WHITE, 0.95));
            }
            _ => {}
        }
    }

    for (i, r) in l.waves.iter().enumerate() {
        wave(p, v, *r, i == 0);
    }
    mic(p, v, l.mic);
    let status_color = match v.phase {
        _ if v.notice.is_some() => MINT,
        Phase::Ready => WHITE,
        _ => mix(accent, WHITE, 0.25),
    };
    p.text(
        &v.status(),
        l.status,
        15.0,
        BOLD_CENTER,
        (status_color, 1.0),
    );
    let (body, muted) = v.body();
    let size = if muted {
        13.0
    } else {
        (h / 30.0).clamp(14.0, 20.0)
    };
    let ink = if muted { (MUTED, 0.95) } else { (WHITE, 0.95) };
    p.text(&body, l.text, size, (false, true, Fit::Tail), ink);
}

fn mic(p: &impl Canvas, v: &View, r: Rect) {
    let c = r.center();
    let accent = v.accent();
    let t = if v.reduced_motion { 0.0 } else { v.t };
    let hovered = hover(v, Hit::Mic);
    let radius = r.w / 2.0;
    let level = v.levels.first().copied().unwrap_or(0.0);

    let glow = match v.phase {
        Phase::Listening => 0.42 + 0.3 * level,
        Phase::Ready => 0.26 + 0.12 * hovered,
        _ => 0.32,
    };
    p.glow(c, radius * 1.55, accent, glow);

    // Each state has its own shape of movement, not only its own colour.
    match v.phase {
        Phase::Listening => {
            let ring = radius * (1.06 + 0.22 * level);
            p.circle(c, ring, RED, 0.22);
            if !v.reduced_motion {
                let k = (t / 1.8).fract();
                p.circle(c, radius * (1.0 + 0.34 * k), RED, 0.16 * (1.0 - k));
            }
        }
        Phase::Starting => {
            p.arc(c, radius * 1.12, 0.0, 0.999, 3.0, (MINT, 0.15));
            p.arc(c, radius * 1.12, t * 0.9, 0.25, 3.0, (MINT, 1.0));
        }
        Phase::Translating => {
            p.arc(c, radius * 1.12, 0.0, 0.999, 3.0, (SKY, 0.15));
            p.arc(c, radius * 1.12, t * 0.7, 0.30, 3.0, (SKY, 1.0));
            p.arc(c, radius * 1.12, t * 0.7 + 0.5, 0.30, 3.0, (MINT, 1.0));
        }
        Phase::Added if !v.reduced_motion => {
            let k = ease(t / 0.7);
            p.circle(c, radius * (1.0 + 0.45 * k), MINT, 0.35 * (1.0 - k));
        }
        _ => {}
    }

    let solid = matches!(
        v.phase,
        Phase::Ready | Phase::Listening | Phase::Added | Phase::Held
    );
    let scale = if v.pressed && hovered > 0.0 {
        0.96
    } else {
        1.0
    };
    let d = radius * scale;
    let disc = Rect::new(c.0 - d, c.1 - d, d * 2.0, d * 2.0);
    if solid {
        let light = mix(accent, WHITE, 0.28 + 0.12 * hovered);
        let dark = mix(accent, NAVY, 0.16);
        p.vertical(disc, d, &[(0.0, light, 1.0), (1.0, dark, 1.0)]);
    } else {
        p.circle(c, d, mix(NAVY, accent, 0.20 + 0.08 * hovered), 0.95);
    }
    let g = match v.phase {
        Phase::Ready | Phase::Starting | Phase::Listening => Icon::Mic,
        Phase::Translating if v.mode.needs_translation() => Icon::Globe,
        Phase::Translating => Icon::Mic,
        Phase::Added => Icon::Check,
        Phase::Held => Icon::Copy,
        Phase::Attention => Icon::Globe,
        Phase::Error(Problem::Offline) => Icon::Globe,
        Phase::Error(_) => Icon::Warning,
    };
    let pop = if v.phase == Phase::Added && !v.reduced_motion {
        0.6 + 0.4 * ease(t / 0.3)
    } else {
        1.0
    };
    let ink = match v.phase {
        Phase::Listening => WHITE,
        _ if solid => NAVY,
        _ => mix(accent, WHITE, 0.2),
    };
    let alpha = if v.phase == Phase::Starting { 0.6 } else { 1.0 };
    p.icon(g, c, radius * 0.78 * scale * pop, ink, alpha);
}

/// Listening shows real levels, newest next to the microphone. Translating
/// shows dots that travel across. Everything else is a quiet dotted line.
fn wave(p: &impl Canvas, v: &View, r: Rect, left: bool) {
    const STEP: f32 = 7.0;
    const BAR: f32 = 3.5;
    let n = ((r.w / STEP) as usize).max(1);
    let cy = r.y + r.h / 2.0;
    for i in 0..n {
        // i counts away from the microphone.
        let fade = 1.0 - 0.75 * i as f32 / n as f32;
        let x = if left {
            r.x + r.w - BAR - i as f32 * STEP
        } else {
            r.x + i as f32 * STEP
        };
        let (height, c, a) = match v.phase {
            Phase::Listening if !v.levels.is_empty() => {
                let level = v.levels.get(i * LEVELS / n.max(12)).copied().unwrap_or(0.0);
                let height = BAR + level * (r.h - BAR);
                (height, mix(RED, WHITE, 0.25), 0.35 + 0.65 * fade)
            }
            Phase::Translating => {
                let pos = if left { n - 1 - i } else { n + 2 + i } as f32;
                let span = 2.0 * n as f32 + 2.0;
                let head = if v.reduced_motion {
                    span / 2.0
                } else {
                    (v.t * 0.8).fract() * (span + 8.0) - 4.0
                };
                let near = (1.0 - (pos - head).abs() / 4.0).max(0.0);
                (BAR + 3.0 * near, mix(SKY, MINT, near), 0.22 + 0.78 * near)
            }
            _ => (BAR, MUTED, 0.30 * fade),
        };
        let bar = Rect::new(x, cy - height / 2.0, BAR, height);
        p.fill(bar, BAR / 2.0, c, a);
    }
}

fn pill(p: &impl Canvas, v: &View) {
    let l = layout::pill();
    mic(p, v, l.mic.inset(3.0));
    let r = l.status;
    let color = if v.phase == Phase::Ready {
        WHITE
    } else {
        mix(v.accent(), WHITE, 0.25)
    };
    let top = Rect::new(r.x, 12.0, r.w, 20.0);
    let below = Rect::new(r.x, 32.0, r.w, 18.0);
    p.text(&v.status(), top, 13.5, BOLD, (color, 1.0));
    let second = match v.phase {
        Phase::Ready => v.mode.label(),
        Phase::Listening | Phase::Translating => v.source,
        Phase::Added | Phase::Held => v.output,
        Phase::Starting => "Wait for the red microphone",
        Phase::Attention => "See the Chrome window",
        Phase::Error(p) => p.hint(),
    };
    if v.phase == Phase::Listening && second.is_empty() {
        wave(p, v, Rect::new(r.x, 34.0, r.w, 16.0), false);
    } else {
        p.text(second, below, 12.0, LINE, (MUTED, 0.95));
    }
    let (hit, r) = l.hits[1];
    icon_button(p, v, hit, r, Icon::Expand, false);
}

fn settings(p: &impl Canvas, v: &View, w: f32, h: f32) {
    let l = layout::settings_page(w, h, v.recent.len());
    p.text("Settings", l.title, 14.5, BOLD, (WHITE, 0.95));
    let button = |hit: Hit, r: Rect, label: &str, on: bool| {
        let (c, a) = if on { (MINT, 0.25) } else { (WHITE, 0.10) };
        p.fill(r, r.h / 2.0, c, a + 0.10 * hover(v, hit));
        p.text(label, r.inset(5.0), 12.5, BOLD_CENTER, (WHITE, 0.95));
    };
    for (hit, r) in &l.rows {
        let label = match hit {
            Hit::StartKey => "Start shortcut",
            Hit::StopKey => "Finish shortcut",
            Hit::Microphone => "Microphone",
            Hit::Switch(Switch::SpaceAfter) => "Space after text",
            Hit::Opacity => "Opacity",
            Hit::Switch(Switch::OnTop) => "Always on top",
            Hit::Switch(Switch::Autostart) => {
                if cfg!(windows) {
                    "Start with Windows"
                } else {
                    "Open at login"
                }
            }
            Hit::Switch(Switch::AutoUpdate) => "Look for updates daily",
            _ => concat!("Version ", env!("CARGO_PKG_VERSION")),
        };
        p.text(label, *r, 13.0, LINE, (WHITE, 0.9));
    }
    for (hit, r) in &l.hits {
        match *hit {
            Hit::Back => icon_button(p, v, *hit, *r, Icon::Back, false),
            Hit::StartKey | Hit::StopKey => {
                let capturing = v.capturing == Some(*hit);
                let key = if *hit == Hit::StartKey {
                    v.start_key
                } else {
                    v.stop_key
                };
                let label = match (capturing, key) {
                    (true, _) => "Press keys…",
                    (false, "") => "Off",
                    (false, k) => k,
                };
                button(*hit, *r, label, capturing);
            }
            Hit::Microphone => button(*hit, *r, v.microphone, false),
            Hit::Opacity => {
                let k = (v.opacity - MIN_OPACITY) / (1.0 - MIN_OPACITY);
                let y = r.y + r.h / 2.0;
                let track = Rect::new(r.x + 8.0, y - 2.0, r.w - 16.0, 4.0);
                p.fill(track, 2.0, WHITE, 0.18);
                p.fill(
                    Rect::new(track.x, track.y, track.w * k, 4.0),
                    2.0,
                    MINT,
                    1.0,
                );
                p.circle((track.x + track.w * k, y), 8.0, WHITE, 1.0);
            }
            Hit::Switch(s) => {
                let on = match s {
                    Switch::OnTop => v.pinned,
                    Switch::SpaceAfter => v.space_after,
                    Switch::Autostart => v.autostart,
                    Switch::AutoUpdate => v.auto_update,
                };
                let (c, a) = if on { (MINT, 0.95) } else { (WHITE, 0.18) };
                p.fill(*r, r.h / 2.0, c, a);
                let x = if on {
                    r.x + r.w - r.h / 2.0
                } else {
                    r.x + r.h / 2.0
                };
                let knob = if on { NAVY } else { WHITE };
                p.circle((x, r.y + r.h / 2.0), r.h / 2.0 - 3.5, knob, 1.0);
            }
            Hit::Update => {
                let label = match v.update {
                    Status::Idle => "Check now".to_owned(),
                    Status::Checking => "Checking…".into(),
                    Status::UpToDate => "Up to date".into(),
                    Status::Available(r) => format!("Update to {}", r.version),
                    Status::Installing => "Installing…".into(),
                    Status::Restarting => "Restarting…".into(),
                    Status::Failed(_) => "Try again".into(),
                };
                let on = matches!(v.update, Status::Available(_));
                button(*hit, *r, &label, on);
            }
            Hit::Recent(i) => {
                p.fill(*r, 8.0, WHITE, 0.05 + 0.08 * hover(v, *hit));
                let text = Rect::new(r.x + 8.0, r.y, r.w - 32.0, r.h);
                p.text(v.recent[i], text, 12.5, LINE, (WHITE, 0.9));
                let at = (r.x + r.w - 14.0, r.y + r.h / 2.0);
                p.icon(Icon::Copy, at, 11.0, MUTED, 0.9);
            }
            _ => {}
        }
    }
    let title = match (v.notice, v.update) {
        (Some(n), _) => n,
        (None, Status::Failed(e)) => e,
        _ if v.recent.is_empty() => "Recent texts appear here until you quit",
        _ => "Recent texts – click to copy",
    };
    let style = if v.recent.is_empty() {
        LINE_CENTER
    } else {
        LINE
    };
    p.text(title, l.recent_title, 12.0, style, (MUTED, 0.95));
}
