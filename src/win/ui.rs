//! Draws the widget. Knows nothing about windows or Chrome: a [`View`] goes
//! in, pixels come out, so every state can also be rendered off screen.

use super::{glass::Gpu, updater};
use crate::{
    layout::{self, Action, Hit, Rect, Switch},
    mode::Mode,
    settings::{MIN_OPACITY, PILL_H, PILL_W},
    state::{Phase, Problem},
};
use std::f32::consts::{PI, TAU};
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};
use windows_numerics::Vector2;

pub const RADIUS: f32 = 22.0;
pub const LEVELS: usize = 32;

type Color = [f32; 3];
const NAVY: Color = [0.035, 0.055, 0.125];
const INDIGO: Color = [0.082, 0.106, 0.231];
const MINT: Color = [0.361, 0.929, 0.780];
const TEAL: Color = [0.118, 0.682, 0.769];
const CORAL: Color = [1.0, 0.420, 0.420];
const ROSE: Color = [0.937, 0.165, 0.376];
const AMBER: Color = [1.0, 0.784, 0.380];
const ORANGE: Color = [0.976, 0.573, 0.235];
const SKY: Color = [0.384, 0.714, 1.0];
const VIOLET: Color = [0.482, 0.380, 1.0];
const SLATE: Color = [0.310, 0.345, 0.490];
const WHITE: Color = [0.957, 0.973, 1.0];
const MUTED: Color = [0.647, 0.698, 0.812];

mod glyph {
    pub const MIC: &str = "\u{E720}";
    pub const CHECK: &str = "\u{E73E}";
    pub const COPY: &str = "\u{E8C8}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const GLOBE: &str = "\u{E774}";
    pub const PIN: &str = "\u{E718}";
    pub const PINNED: &str = "\u{E840}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const COMPACT: &str = "\u{E73F}";
    pub const EXPAND: &str = "\u{E740}";
    pub const HIDE: &str = "\u{E711}";
    pub const BACK: &str = "\u{E72B}";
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
    /// The mouse is over the widget, so its buttons are shown.
    pub inside: bool,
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
    pub update: &'a updater::Status,
    /// Offer the update in the widget itself.
    pub offer_update: bool,
    pub recent: Vec<&'a str>,
}

impl View<'_> {
    pub fn actions(&self) -> Vec<Action> {
        layout::actions(self.phase, !self.output.is_empty(), self.offer_update)
    }

    /// Light and deep end of the colour of the state.
    fn colors(&self) -> (Color, Color) {
        match self.phase {
            Phase::Ready | Phase::Starting | Phase::Added => (MINT, TEAL),
            Phase::Listening | Phase::Error(_) => (CORAL, ROSE),
            Phase::Translating => (SKY, VIOLET),
            Phase::Held | Phase::Attention => (AMBER, ORANGE),
        }
    }

    fn time(&self) -> String {
        let s = self.t as u32;
        format!("{}:{:02}", s / 60, s % 60)
    }

    pub fn status(&self) -> String {
        if let Some(n) = self.notice {
            return n.to_owned();
        }
        match self.phase {
            Phase::Ready if self.offer_update => "Update available".into(),
            Phase::Ready => "Ready".into(),
            Phase::Starting => "Connecting…".into(),
            Phase::Listening => format!("Listening  {}", self.time()),
            Phase::Translating if self.mode.needs_translation() => "Translating…".into(),
            Phase::Translating => "Finishing…".into(),
            Phase::Added => "Text added".into(),
            Phase::Held => "Not typed".into(),
            Phase::Attention => "Google needs your answer".into(),
            Phase::Error(p) => p.title().into(),
        }
    }

    /// The text below the status, and whether it is only a hint.
    fn body(&self) -> (String, bool) {
        let hint = |s: String| (s, true);
        match self.phase {
            Phase::Ready => match (self.offer_update, self.update, self.start_key) {
                (true, updater::Status::Available(r), _) => {
                    hint(format!("Version {} can be installed.", r.version))
                }
                (_, _, "") => hint("Click a text field, then the microphone.".into()),
                (_, _, k) => {
                    // Keeps the shortcut on one line.
                    let k = k.replace('+', "\u{2060}+\u{2060}");
                    hint(format!("Click a text field and press {k}"))
                }
            },
            Phase::Starting => hint("Speak when this turns red.".into()),
            Phase::Listening if self.source.is_empty() => {
                hint(format!("Speak {} now…", self.mode.spoken()))
            }
            Phase::Listening | Phase::Translating => (self.source.into(), false),
            Phase::Added | Phase::Held => (self.output.into(), false),
            Phase::Attention => hint("Answer it in the Chrome window to continue.".into()),
            Phase::Error(p) => hint(p.hint().into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Fit {
    /// One line, shortened with dots.
    Line,
    /// Several lines; the end stays visible.
    Tail,
}

struct Painter<'a> {
    gpu: &'a Gpu,
    brush: ID2D1SolidColorBrush,
    factory: ID2D1Factory,
    round: ID2D1StrokeStyle,
}

fn color(c: Color, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a,
    }
}

fn rectf(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rectf(r),
        radiusX: radius,
        radiusY: radius,
    }
}

fn ellipse(cx: f32, cy: f32, r: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: r,
        radiusY: r,
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Quick start, soft end.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl<'a> Painter<'a> {
    fn new(gpu: &'a Gpu) -> Result<Self> {
        unsafe {
            let factory = gpu.dc.GetFactory()?;
            Ok(Self {
                brush: gpu.dc.CreateSolidColorBrush(&color(WHITE, 1.0), None)?,
                round: factory.CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        ..Default::default()
                    },
                    None,
                )?,
                factory,
                gpu,
            })
        }
    }

    fn paint(&self, c: Color, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c, a)) };
        &self.brush
    }

    fn fill(&self, r: Rect, radius: f32, c: Color, a: f32) {
        let brush = self.paint(c, a);
        unsafe {
            self.gpu.dc.FillRoundedRectangle(&rounded(r, radius), brush);
        }
    }

    fn circle(&self, (cx, cy): (f32, f32), r: f32, c: Color, a: f32) {
        unsafe {
            self.gpu
                .dc
                .FillEllipse(&ellipse(cx, cy, r), self.paint(c, a));
        }
    }

    fn stops(&self, stops: &[(f32, Color, f32)]) -> Result<ID2D1GradientStopCollection> {
        let stops: Vec<_> = stops
            .iter()
            .map(|&(position, c, a)| D2D1_GRADIENT_STOP {
                position,
                color: color(c, a),
            })
            .collect();
        unsafe {
            // The render target version of this method.
            let rt: ID2D1RenderTarget = windows::core::Interface::cast(&self.gpu.dc)?;
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        }
    }

    /// Fills a rounded shape with a gradient from its top left.
    fn gradient(&self, r: Rect, radius: f32, stops: &[(f32, Color, f32)]) -> Result<()> {
        unsafe {
            let brush = self.gpu.dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2::new(r.x, r.y),
                    endPoint: Vector2::new(r.x + r.h * 0.45, r.y + r.h),
                },
                None,
                &self.stops(stops)?,
            )?;
            self.gpu
                .dc
                .FillRoundedRectangle(&rounded(r, radius), &brush);
        }
        Ok(())
    }

    /// Soft light around a point, cut off by the rounded shape.
    fn glow(
        &self,
        shape: (Rect, f32),
        (cx, cy): (f32, f32),
        r: f32,
        (c, a): (Color, f32),
    ) -> Result<()> {
        unsafe {
            let stops = self.stops(&[(0.0, c, a), (0.5, c, a * 0.35), (1.0, c, 0.0)])?;
            let brush = self.gpu.dc.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: Vector2::new(cx, cy),
                    gradientOriginOffset: Vector2::new(0.0, 0.0),
                    radiusX: r,
                    radiusY: r,
                },
                None,
                &stops,
            )?;
            self.gpu
                .dc
                .FillRoundedRectangle(&rounded(shape.0, shape.1), &brush);
        }
        Ok(())
    }

    /// Angles are in turns, clockwise from the top.
    fn arc(&self, c: (f32, f32), r: f32, from: f32, len: f32, width: f32, ink: (Color, f32)) {
        let at = |turn: f32| {
            let a = turn * TAU - PI / 2.0;
            Vector2::new(c.0 + r * a.cos(), c.1 + r * a.sin())
        };
        let draw = || -> Result<()> {
            unsafe {
                let path = self.factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(from + len),
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if len > 0.5 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                self.gpu
                    .dc
                    .DrawGeometry(&path, self.paint(ink.0, ink.1), width, &self.round);
            }
            Ok(())
        };
        let _ = draw();
    }

    fn layout(
        &self,
        s: &str,
        r: Rect,
        font: PCWSTR,
        size: f32,
        bold: bool,
        centered: bool,
    ) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let f = self.gpu.text.CreateTextFormat(
                font,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            if centered {
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            let s = HSTRING::from(s);
            self.gpu.text.CreateTextLayout(&s, &f, r.w, r.h)
        }
    }

    fn text(&self, s: &str, r: Rect, size: f32, style: (bool, bool, Fit), ink: (Color, f32)) {
        let (bold, centered, fit) = style;
        let draw = || -> Result<()> {
            unsafe {
                let l = self.layout(s, r, w!("Segoe UI"), size, bold, centered)?;
                let mut y = r.y;
                let mut clip = r;
                if fit == Fit::Line {
                    l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                    l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    let sign = self.gpu.text.CreateEllipsisTrimmingSign(&l)?;
                    let trim = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    };
                    l.SetTrimming(&trim, &sign)?;
                } else {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    l.GetMetrics(&mut m)?;
                    // Only whole lines: the newest ones when there are many.
                    let line = m.height / m.lineCount.max(1) as f32;
                    let room = ((r.h + 1.0) / line).floor().max(1.0);
                    y -= (m.lineCount as f32 - room).max(0.0) * line;
                    clip.h = room * line;
                }
                self.gpu
                    .dc
                    .PushAxisAlignedClip(&rectf(clip), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                self.gpu.dc.DrawTextLayout(
                    Vector2::new(r.x, y),
                    &l,
                    self.paint(ink.0, ink.1),
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                self.gpu.dc.PopAxisAlignedClip();
            }
            Ok(())
        };
        let _ = draw();
    }

    fn icon(&self, g: &str, center: (f32, f32), size: f32, c: Color, a: f32) {
        let r = Rect::new(center.0 - size, center.1 - size, size * 2.0, size * 2.0);
        // On Windows 10 and 11 alike.
        if let Ok(l) = self.layout(g, r, w!("Segoe MDL2 Assets"), size, false, true) {
            unsafe {
                let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                self.gpu.dc.DrawTextLayout(
                    Vector2::new(r.x, r.y),
                    &l,
                    self.paint(c, a),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    }
}

const LINE: (bool, bool, Fit) = (false, false, Fit::Line);
const LINE_CENTER: (bool, bool, Fit) = (false, true, Fit::Line);
const BOLD: (bool, bool, Fit) = (true, false, Fit::Line);
const BOLD_CENTER: (bool, bool, Fit) = (true, true, Fit::Line);

pub fn draw(gpu: &Gpu, v: &View, w: f32, h: f32) -> Result<()> {
    let p = Painter::new(gpu)?;
    let shape = (
        Rect::new(0.0, 0.0, w, h),
        if v.compact { h / 2.0 } else { RADIUS },
    );
    p.gradient(
        shape.0,
        shape.1,
        &[(0.0, INDIGO, v.opacity), (1.0, NAVY, v.opacity)],
    )?;
    match (v.compact, v.page) {
        (true, _) => pill(&p, v, shape),
        (false, Page::Main) => panel(&p, v, shape),
        (false, Page::Settings) => {
            settings(&p, v, w, h);
            Ok(())
        }
    }
}

/// Tray icon: a filled disc in the colour of the state.
pub fn draw_icon(gpu: &Gpu, phase: Phase, size: f32) -> Result<()> {
    let p = Painter::new(gpu)?;
    let (c, g) = match phase {
        Phase::Ready => (MINT, glyph::MIC),
        Phase::Starting => (MUTED, glyph::MIC),
        Phase::Listening => (CORAL, glyph::MIC),
        Phase::Translating => (SKY, glyph::GLOBE),
        Phase::Added => (MINT, glyph::CHECK),
        Phase::Held => (AMBER, glyph::COPY),
        Phase::Attention | Phase::Error(_) => (AMBER, glyph::WARNING),
    };
    let m = size / 2.0;
    p.circle((m, m), m, c, 1.0);
    p.icon(g, (m, m), size * 0.62, NAVY, 1.0);
    Ok(())
}

fn hover(v: &View, h: Hit) -> f32 {
    match (v.hover == Some(h), v.pressed) {
        (true, true) => 0.7,
        (true, false) => 1.0,
        _ => 0.0,
    }
}

fn icon_button(p: &Painter, v: &View, h: Hit, r: Rect, g: &str, on: bool) {
    let a = hover(v, h);
    if a > 0.0 {
        p.fill(r.inset(1.0), 7.0, WHITE, 0.12 * a);
    }
    let (c, alpha) = if on { (MINT, 1.0) } else { (MUTED, 0.9) };
    p.icon(g, r.center(), 12.0, c, alpha);
}

fn panel(p: &Painter, v: &View, shape: (Rect, f32)) -> Result<()> {
    let (w, h) = (shape.0.w, shape.0.h);
    let l = layout::panel(w, h, &v.actions());
    let (light, _) = v.colors();
    // The colour of the state shines from the button into the panel.
    p.glow(shape, l.mic.center(), w * 0.62, (light, 0.20))?;
    mic(p, v, l.mic)?;

    let metered = matches!(v.phase, Phase::Listening | Phase::Translating);
    let mut status = l.status;
    if metered && !v.inside {
        // The time stays readable in a narrow widget.
        let more = (112.0 - status.w).clamp(0.0, l.wave.w / 2.0);
        status.w += more;
        let r = l.wave;
        wave(p, v, Rect::new(r.x + more, r.y, r.w - more, r.h));
    }
    if !metered && !v.inside {
        status.w = w - 14.0 - status.x;
    }
    let ink = match v.phase {
        Phase::Ready if v.notice.is_none() => WHITE,
        _ => mix(light, WHITE, 0.35),
    };
    p.text(&v.status(), status, 15.0, BOLD, (ink, 1.0));

    let (body, hint) = v.body();
    let (size, ink) = if hint {
        (12.5, (MUTED, 1.0))
    } else {
        ((h / 9.0).clamp(13.5, 19.0), (WHITE, 0.96))
    };
    p.text(&body, l.text, size, (false, false, Fit::Tail), ink);

    if let Some(r) = l.modes {
        p.fill(r, r.h / 2.0, WHITE, 0.06);
    }
    for (hit, r) in &l.hits {
        match *hit {
            Hit::Mode(m) => {
                let on = m == v.mode;
                let a = if on { 0.15 } else { 0.07 * hover(v, *hit) };
                p.fill(r.inset(2.0), r.h / 2.0 - 2.0, WHITE, a);
                let label = if r.w > 118.0 { m.label() } else { m.short() };
                let ink = if on { (MINT, 1.0) } else { (MUTED, 1.0) };
                p.text(label, r.inset(3.0), 12.0, BOLD_CENTER, ink);
            }
            Hit::Action(a) => {
                let main = !matches!(a, Action::Cancel | Action::Later);
                let (c, alpha) = if main { (light, 0.24) } else { (WHITE, 0.09) };
                p.fill(*r, r.h / 2.0, c, alpha + 0.10 * hover(v, *hit));
                let label = match (a, v.stop_key) {
                    (Action::Finish, "") => "Finish".to_owned(),
                    (Action::Finish, k) => format!("Finish  ·  {k}"),
                    (Action::Cancel, _) => "Cancel  ·  Esc".to_owned(),
                    _ => a.label().to_owned(),
                };
                p.text(&label, r.inset(4.0), 12.5, BOLD_CENTER, (WHITE, 0.96));
            }
            _ if !v.inside => {}
            Hit::Settings => icon_button(p, v, *hit, *r, glyph::SETTINGS, false),
            Hit::Pin => {
                let g = if v.pinned { glyph::PINNED } else { glyph::PIN };
                icon_button(p, v, *hit, *r, g, v.pinned);
            }
            Hit::Compact => icon_button(p, v, *hit, *r, glyph::COMPACT, false),
            Hit::Hide => icon_button(p, v, *hit, *r, glyph::HIDE, false),
            _ => {}
        }
    }
    Ok(())
}

fn mic(p: &Painter, v: &View, area: Rect) -> Result<()> {
    let c = area.center();
    let (light, deep) = v.colors();
    let t = if v.reduced_motion { 0.0 } else { v.t };
    let hovered = hover(v, Hit::Mic);
    let level = v.levels.first().copied().unwrap_or(0.0);
    // Rings and light need the rest of the area.
    let full = area.w / 2.0;
    let radius = full * 0.80;

    // Each state has its own movement, not only its own colour.
    match v.phase {
        Phase::Listening => {
            p.circle(c, radius + (full - radius) * level, light, 0.28);
            if !v.reduced_motion {
                let k = (t / 1.6).fract();
                p.circle(c, radius + (full - radius) * k, light, 0.22 * (1.0 - k));
            }
        }
        Phase::Starting => p.arc(c, full - 2.0, t * 0.9, 0.28, 3.0, (light, 1.0)),
        Phase::Translating => {
            p.arc(c, full - 2.0, t * 0.8, 0.30, 3.0, (SKY, 1.0));
            p.arc(c, full - 2.0, t * 0.8 + 0.5, 0.30, 3.0, (VIOLET, 1.0));
        }
        Phase::Added if !v.reduced_motion => {
            let k = ease(t / 0.7);
            p.circle(c, radius + (full - radius) * k, light, 0.5 * (1.0 - k));
        }
        _ => {}
    }

    let held_down = v.pressed && hovered > 0.0;
    let d = radius * if held_down { 0.95 } else { 1.0 };
    let disc = Rect::new(c.0 - d, c.1 - d, d * 2.0, d * 2.0);
    // An error must not look like a recording.
    let failed = matches!(v.phase, Phase::Error(_));
    let (top, deep) = if failed {
        (SLATE, INDIGO)
    } else {
        (light, deep)
    };
    let top = mix(top, WHITE, 0.14 * hovered);
    p.gradient(disc, d, &[(0.0, top, 1.0), (1.0, deep, 1.0)])?;
    // A soft highlight makes the disc look like a glass bead.
    let shine = (c.0 - d * 0.30, c.1 - d * 0.45);
    p.glow((disc, d), shine, d * 0.95, (WHITE, 0.42))?;

    let g = match v.phase {
        Phase::Ready | Phase::Starting | Phase::Listening => glyph::MIC,
        Phase::Translating if v.mode.needs_translation() => glyph::GLOBE,
        Phase::Translating => glyph::MIC,
        Phase::Added => glyph::CHECK,
        Phase::Held => glyph::COPY,
        Phase::Attention | Phase::Error(Problem::Offline) => glyph::GLOBE,
        Phase::Error(_) => glyph::WARNING,
    };
    let pop = if v.phase == Phase::Added {
        0.6 + 0.4 * ease(v.t / 0.3)
    } else {
        1.0
    };
    let dark = matches!(v.phase, Phase::Held | Phase::Attention);
    let ink = match (dark, failed) {
        (true, _) => NAVY,
        (_, true) => light,
        _ => WHITE,
    };
    p.icon(g, (c.0, c.1 + 0.5), d * 0.86 * pop, ink, 1.0);
    Ok(())
}

/// Listening shows real levels, the newest on the left. Translating shows a
/// light that runs along a dotted line instead.
fn wave(p: &Painter, v: &View, r: Rect) {
    const STEP: f32 = 5.0;
    const BAR: f32 = 3.0;
    let n = ((r.w / STEP) as usize).max(1);
    let cy = r.y + r.h / 2.0;
    let (light, deep) = v.colors();
    for i in 0..n {
        let part = i as f32 / n as f32;
        let (height, c, a) = match v.phase {
            Phase::Listening if !v.levels.is_empty() => {
                let level = v.levels.get(i).copied().unwrap_or(0.0);
                let height = BAR + level * (r.h * 0.9 - BAR);
                (height, mix(light, WHITE, 0.2), 1.0 - 0.7 * part)
            }
            Phase::Translating => {
                let head = if v.reduced_motion {
                    0.5
                } else {
                    (v.t * 0.9).fract() * 1.4 - 0.2
                };
                let near = (1.0 - (part - head).abs() * 5.0).max(0.0);
                (BAR + 3.0 * near, mix(deep, light, near), 0.35 + 0.65 * near)
            }
            _ => (BAR, MUTED, 0.35),
        };
        let bar = Rect::new(r.x + i as f32 * STEP, cy - height / 2.0, BAR, height);
        p.fill(bar, BAR / 2.0, c, a);
    }
}

fn pill(p: &Painter, v: &View, shape: (Rect, f32)) -> Result<()> {
    let l = layout::pill();
    let (light, _) = v.colors();
    p.glow(shape, l.mic.center(), 90.0, (light, 0.20))?;
    mic(p, v, l.mic)?;
    let mut r = l.status;
    if !v.inside {
        r.w = PILL_W - 16.0 - r.x;
    }
    let short = match v.phase {
        Phase::Listening => {
            let time = Rect { w: 34.0, ..r };
            p.text(&v.time(), time, 13.0, BOLD, (WHITE, 1.0));
            let x = r.x + 38.0;
            wave(p, v, Rect::new(x, 14.0, r.x + r.w - x, PILL_H - 28.0));
            ""
        }
        Phase::Translating => {
            wave(p, v, Rect::new(r.x, 14.0, r.w, PILL_H - 28.0));
            ""
        }
        Phase::Ready => v.mode.short(),
        Phase::Starting => "Connecting…",
        Phase::Added => "Added",
        Phase::Held => "Copy text",
        Phase::Attention => "See Chrome",
        Phase::Error(e) => e.title(),
    };
    p.text(v.notice.unwrap_or(short), r, 13.0, BOLD, (WHITE, 0.96));
    if v.inside {
        let (hit, r) = l.hits[1];
        icon_button(p, v, hit, r, glyph::EXPAND, false);
    }
    Ok(())
}

fn settings(p: &Painter, v: &View, w: f32, h: f32) {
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
            Hit::Switch(Switch::Autostart) => "Start with Windows",
            Hit::Switch(Switch::AutoUpdate) => "Look for updates daily",
            _ => concat!("Version ", env!("CARGO_PKG_VERSION")),
        };
        p.text(label, *r, 13.0, LINE, (WHITE, 0.9));
    }
    for (hit, r) in &l.hits {
        match *hit {
            Hit::Back => icon_button(p, v, *hit, *r, glyph::BACK, false),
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
                    updater::Status::Idle => "Check now".to_owned(),
                    updater::Status::Checking => "Checking…".into(),
                    updater::Status::UpToDate => "Up to date".into(),
                    updater::Status::Available(r) => format!("Update to {}", r.version),
                    updater::Status::Installing => "Installing…".into(),
                    updater::Status::Restarting => "Restarting…".into(),
                    updater::Status::Failed(_) => "Try again".into(),
                };
                let on = matches!(v.update, updater::Status::Available(_));
                button(*hit, *r, &label, on);
            }
            Hit::Recent(i) => {
                p.fill(*r, 8.0, WHITE, 0.05 + 0.08 * hover(v, *hit));
                let text = Rect::new(r.x + 8.0, r.y, r.w - 32.0, r.h);
                p.text(v.recent[i], text, 12.5, LINE, (WHITE, 0.9));
                let at = (r.x + r.w - 14.0, r.y + r.h / 2.0);
                p.icon(glyph::COPY, at, 11.0, MUTED, 0.9);
            }
            _ => {}
        }
    }
    let title = match (v.notice, v.update) {
        (Some(n), _) => n,
        (None, updater::Status::Failed(e)) => e,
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
