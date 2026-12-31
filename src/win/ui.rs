//! Draws the shared user interface with Direct2D.

use super::glass::Gpu;
use crate::{
    layout::Rect,
    state::Phase,
    ui::{Canvas, Color, Fit, Icon, Style, View, WHITE},
};
use std::{
    cell::RefCell,
    f32::consts::{PI, TAU},
};
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};
use windows_numerics::Vector2;

/// In the icon font of Windows 10 and 11.
fn glyph(icon: Icon) -> &'static str {
    match icon {
        Icon::Mic => "\u{E720}",
        Icon::Check => "\u{E73E}",
        Icon::Copy => "\u{E8C8}",
        Icon::Warning => "\u{E7BA}",
        Icon::Globe => "\u{E774}",
        Icon::Pin => "\u{E718}",
        Icon::Pinned => "\u{E840}",
        Icon::Settings => "\u{E713}",
        Icon::Compact => "\u{E73F}",
        Icon::Expand => "\u{E740}",
        Icon::Hide => "\u{E711}",
        Icon::Back => "\u{E72B}",
    }
}

pub fn draw(gpu: &Gpu, v: &View, w: f32, h: f32) -> Result<()> {
    let p = Painter::new(gpu)?;
    crate::ui::draw(&p, v, w, h);
    p.failed.into_inner().map_or(Ok(()), Err)
}

pub fn draw_icon(gpu: &Gpu, phase: Phase, size: f32) -> Result<()> {
    let p = Painter::new(gpu)?;
    crate::ui::draw_icon(&p, phase, size);
    p.failed.into_inner().map_or(Ok(()), Err)
}

struct Painter<'a> {
    gpu: &'a Gpu,
    brush: ID2D1SolidColorBrush,
    factory: ID2D1Factory,
    round: ID2D1StrokeStyle,
    failed: RefCell<Option<windows::core::Error>>,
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
                failed: RefCell::new(None),
            })
        }
    }

    fn paint(&self, c: Color, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color(c, a)) };
        &self.brush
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

    /// Keeps the first error, for the caller to rebuild a lost device.
    fn note(&self, r: Result<()>) {
        if let Err(e) = r {
            self.failed.borrow_mut().get_or_insert(e);
        }
    }
}

impl Canvas for Painter<'_> {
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

    fn vertical(&self, r: Rect, radius: f32, stops: &[(f32, Color, f32)]) {
        let draw = || -> Result<()> {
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
        };
        self.note(draw());
    }

    fn glow(&self, (cx, cy): (f32, f32), r: f32, c: Color, a: f32) {
        let draw = || -> Result<()> {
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
        };
        self.note(draw());
    }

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
        self.note(draw());
    }

    fn text(&self, s: &str, r: Rect, size: f32, style: Style, ink: (Color, f32)) {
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
        self.note(draw());
    }

    fn icon(&self, icon: Icon, center: (f32, f32), size: f32, c: Color, a: f32) {
        let r = Rect::new(center.0 - size, center.1 - size, size * 2.0, size * 2.0);
        // On Windows 10 and 11 alike.
        if let Ok(l) = self.layout(glyph(icon), r, w!("Segoe MDL2 Assets"), size, false, true) {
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
