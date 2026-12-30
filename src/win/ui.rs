//! Draws the widget. Knows nothing about windows or Chrome: a [`View`] goes
//! in, pixels come out, so every state can also be rendered off screen.

use super::{glass::Gpu, updater};
use crate::{
    layout::{self, Action, Hit, Rect, Switch},
    mode::Mode,
    settings::MIN_OPACITY,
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

pub const RADIUS: f32 = 26.0;
pub const LEVELS: usize = 32;

type Color = [f32; 3];
const NAVY: Color = [0.027, 0.063, 0.141];
const MINT: Color = [0.361, 0.929, 0.780];
const RED: Color = [1.0, 0.302, 0.357];
const AMBER: Color = [1.0, 0.761, 0.349];
const SKY: Color = [0.431, 0.702, 1.0];
const WHITE: Color = [0.945, 0.969, 1.0];
const MUTED: Color = [0.659, 0.733, 0.839];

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
                if let (true, updater::Status::Available(r)) = (self.offer_update, self.update) {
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

    fn vertical(&self, r: Rect, radius: f32, stops: &[(f32, Color, f32)]) -> Result<()> {
        unsafe {
            let brush = self.gpu.dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2::new(r.x, r.y),
                    endPoint: Vector2::new(r.x, r.y + r.h),
                },
                None,
                &self.stops(stops)?,
            )?;
            let rr = D2D1_ROUNDED_RECT {
                rect: rectf(r),
                radiusX: radius,
                radiusY: radius,
            };
            self.gpu.dc.FillRoundedRectangle(&rr, &brush);
        }
        Ok(())
    }

    fn glow(&self, (cx, cy): (f32, f32), r: f32, c: Color, a: f32) -> Result<()> {
        unsafe {
            let stops = self.stops(&[(0.0, c, a), (0.45, c, a * 0.45), (1.0, c, 0.0)])?;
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
            self.gpu.dc.FillEllipse(&ellipse(cx, cy, r), &brush);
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
    let all = Rect::new(0.0, 0.0, w, h);
    let radius = if v.compact { h / 2.0 } else { RADIUS };
    p.fill(all, radius, NAVY, v.opacity);
    // Light falling on the glass from above.
    p.vertical(
        all,
        radius,
        &[(0.0, WHITE, 0.11), (0.35, WHITE, 0.025), (1.0, WHITE, 0.0)],
    )?;
    match (v.compact, v.page) {
        (true, _) => pill(&p, v),
        (false, Page::Main) => panel(&p, v, w, h),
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
        Phase::Listening => (RED, glyph::MIC),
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
        p.fill(r.inset(1.0), 9.0, WHITE, 0.12 * a);
    }
    let (c, alpha) = if on { (MINT, 1.0) } else { (MUTED, 0.9) };
    p.icon(g, r.center(), 13.5, c, alpha);
}

fn panel(p: &Painter, v: &View, w: f32, h: f32) -> Result<()> {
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
                icon_button(p, v, *hit, *r, glyph::SETTINGS, false);
                if matches!(v.update, updater::Status::Available(_)) {
                    p.circle((r.x + r.w - 8.0, r.y + 8.0), 3.5, MINT, 1.0);
                }
            }
            Hit::Pin => {
                let g = if v.pinned { glyph::PINNED } else { glyph::PIN };
                icon_button(p, v, *hit, *r, g, v.pinned);
            }
            Hit::Compact => icon_button(p, v, *hit, *r, glyph::COMPACT, false),
            Hit::Hide => icon_button(p, v, *hit, *r, glyph::HIDE, false),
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
    mic(p, v, l.mic)?;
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
    Ok(())
}

fn mic(p: &Painter, v: &View, r: Rect) -> Result<()> {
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
    p.glow(c, radius * 1.55, accent, glow)?;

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
        p.vertical(disc, d, &[(0.0, light, 1.0), (1.0, dark, 1.0)])?;
    } else {
        p.circle(c, d, mix(NAVY, accent, 0.20 + 0.08 * hovered), 0.95);
    }
    let g = match v.phase {
        Phase::Ready | Phase::Starting | Phase::Listening => glyph::MIC,
        Phase::Translating if v.mode.needs_translation() => glyph::GLOBE,
        Phase::Translating => glyph::MIC,
        Phase::Added => glyph::CHECK,
        Phase::Held => glyph::COPY,
        Phase::Attention => glyph::GLOBE,
        Phase::Error(Problem::Offline) => glyph::GLOBE,
        Phase::Error(_) => glyph::WARNING,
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
    Ok(())
}

/// Listening shows real levels, newest next to the microphone. Translating
/// shows dots that travel across. Everything else is a quiet dotted line.
fn wave(p: &Painter, v: &View, r: Rect, left: bool) {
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

fn pill(p: &Painter, v: &View) -> Result<()> {
    let l = layout::pill();
    mic(p, v, l.mic.inset(3.0))?;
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
    icon_button(p, v, hit, r, glyph::EXPAND, false);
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
