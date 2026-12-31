//! Draws the shared user interface with AppKit, into the current graphics
//! context. The context has to be flipped: y grows downwards.

use crate::{
    layout::Rect,
    state::Phase,
    ui::{self, Canvas, Color, Fit, Icon, Style, View},
};
use objc2::{rc::Retained, runtime::AnyObject, AllocAnyThread};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

pub struct AppKit;

pub fn draw(v: &View, w: f32, h: f32) {
    ui::draw(&AppKit, v, w, h);
}

/// The menu bar icon, in the colour of the state.
pub fn icon(phase: Phase) -> Retained<NSImage> {
    const SIZE: f64 = 18.0;
    let draw = block2::RcBlock::new(move |_: NSRect| {
        ui::draw_icon(&AppKit, phase, SIZE as f32);
        objc2::runtime::Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(SIZE, SIZE), true, &draw)
}

/// Draws into a PNG file instead of the screen.
pub fn png(w: f32, h: f32, scale: f32, paint: impl FnOnce()) -> Option<Vec<u8>> {
    let px = |v: f32| (v * scale).round() as isize;
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px(w),
            px(h),
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    let base = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(&base.CGContext(), true);
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let t = objc2_foundation::NSAffineTransform::transform();
    t.translateXBy_yBy(0.0, f64::from(h * scale));
    t.scaleXBy_yBy(f64::from(scale), f64::from(-scale));
    t.concat();
    paint();
    context.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(data.to_vec())
}

fn color(c: Color, a: f32) -> Retained<NSColor> {
    let [r, g, b] = c.map(f64::from);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a.into())
}

fn point(x: f32, y: f32) -> NSPoint {
    NSPoint::new(x.into(), y.into())
}

fn rect(r: Rect) -> NSRect {
    NSRect::new(point(r.x, r.y), NSSize::new(r.w.into(), r.h.into()))
}

fn rounded(r: Rect, radius: f32) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(r), radius.into(), radius.into())
}

fn oval((x, y): (f32, f32), r: f32) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithOvalInRect(rect(Rect::new(x - r, y - r, r * 2.0, r * 2.0)))
}

fn gradient(stops: &[(f32, Color, f32)]) -> Option<Retained<NSGradient>> {
    let colors: Vec<_> = stops.iter().map(|s| color(s.1, s.2)).collect();
    let at: Vec<f64> = stops.iter().map(|s| s.0.into()).collect();
    unsafe {
        NSGradient::initWithColors_atLocations_colorSpace(
            NSGradient::alloc(),
            &NSArray::from_retained_slice(&colors),
            at.as_ptr(),
            &NSColorSpace::sRGBColorSpace(),
        )
    }
}

fn symbol(icon: Icon) -> &'static str {
    match icon {
        Icon::Mic => "mic",
        Icon::Check => "checkmark",
        Icon::Copy => "doc.on.doc",
        Icon::Warning => "exclamationmark.triangle",
        Icon::Globe => "globe",
        Icon::Pin => "pin",
        Icon::Pinned => "pin.fill",
        Icon::Settings => "gearshape",
        Icon::Compact => "arrow.down.right.and.arrow.up.left",
        Icon::Expand => "arrow.up.left.and.arrow.down.right",
        Icon::Hide => "xmark",
        Icon::Back => "arrow.left",
    }
}

/// Runs `f` with drawing limited to a shape.
fn clipped(shape: &NSBezierPath, f: impl FnOnce()) {
    NSGraphicsContext::saveGraphicsState_class();
    shape.addClip();
    f();
    NSGraphicsContext::restoreGraphicsState_class();
}

impl Canvas for AppKit {
    fn fill(&self, r: Rect, radius: f32, c: Color, a: f32) {
        color(c, a).setFill();
        // Larger corners than half the height would bulge.
        rounded(r, radius.min(r.h / 2.0).min(r.w / 2.0)).fill();
    }

    fn circle(&self, center: (f32, f32), r: f32, c: Color, a: f32) {
        color(c, a).setFill();
        oval(center, r).fill();
    }

    fn vertical(&self, r: Rect, radius: f32, stops: &[(f32, Color, f32)]) {
        let Some(g) = gradient(stops) else { return };
        clipped(&rounded(r, radius), || {
            g.drawFromPoint_toPoint_options(
                point(r.x, r.y),
                point(r.x, r.y + r.h),
                NSGradientDrawingOptions::empty(),
            );
        });
    }

    fn glow(&self, center: (f32, f32), r: f32, c: Color, a: f32) {
        let stops = [(0.0, c, a), (0.45, c, a * 0.45), (1.0, c, 0.0)];
        let Some(g) = gradient(&stops) else { return };
        let at = point(center.0, center.1);
        g.drawFromCenter_radius_toCenter_radius_options(
            at,
            0.0,
            at,
            r.into(),
            NSGradientDrawingOptions::empty(),
        );
    }

    fn arc(&self, c: (f32, f32), r: f32, from: f32, len: f32, width: f32, ink: (Color, f32)) {
        let degrees = |turn: f32| f64::from(turn) * 360.0 - 90.0;
        let p = NSBezierPath::bezierPath();
        // Growing angles run clockwise in a flipped context.
        p.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle(
            point(c.0, c.1),
            r.into(),
            degrees(from),
            degrees(from + len),
        );
        p.setLineWidth(width.into());
        p.setLineCapStyle(NSLineCapStyle::Round);
        color(ink.0, ink.1).setStroke();
        p.stroke();
    }

    fn text(&self, s: &str, r: Rect, size: f32, style: Style, ink: (Color, f32)) {
        let (bold, centered, fit) = style;
        // Bangla letters need more room than Latin ones; a fixed height keeps
        // all lines equal.
        let line = (size * 1.38).round();
        let p = NSMutableParagraphStyle::new();
        p.setMinimumLineHeight(line.into());
        p.setMaximumLineHeight(line.into());
        if centered {
            p.setAlignment(NSTextAlignment::Center);
        }
        if fit == Fit::Line {
            p.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        let weight = unsafe {
            if bold {
                NSFontWeightSemibold
            } else {
                NSFontWeightRegular
            }
        };
        let font = NSFont::systemFontOfSize_weight(size.into(), weight);
        let ink = color(ink.0, ink.1);
        let attributes = unsafe {
            NSDictionary::<NSString, AnyObject>::from_slices(
                &[
                    NSFontAttributeName,
                    NSForegroundColorAttributeName,
                    NSParagraphStyleAttributeName,
                ],
                &[font.as_ref(), ink.as_ref(), p.as_ref()],
            )
        };
        let text = unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(s),
                Some(&attributes),
            )
        };
        let options = NSStringDrawingOptions::UsesLineFragmentOrigin;
        let (area, clip) = if fit == Fit::Line {
            let y = r.y + (r.h - line) / 2.0;
            (Rect::new(r.x, y, r.w, line), r)
        } else {
            let all = text.boundingRectWithSize_options_context(
                NSSize::new(r.w.into(), 1e5),
                options,
                None,
            );
            let height = (all.size.height as f32).max(line);
            // Only whole lines: the newest ones when there are many.
            let room = ((r.h + 1.0) / line).floor().max(1.0) * line;
            let y = r.y - (height - room).max(0.0);
            (
                Rect::new(r.x, y, r.w, height + 1.0),
                Rect::new(r.x, r.y, r.w, room),
            )
        };
        clipped(&NSBezierPath::bezierPathWithRect(rect(clip)), || {
            text.drawWithRect_options_context(rect(area), options, None);
        });
    }

    fn icon(&self, icon: Icon, center: (f32, f32), size: f32, c: Color, a: f32) {
        let name = NSString::from_str(symbol(icon));
        let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)
        else {
            return;
        };
        // Letters of a font are smaller than its size, symbols are not.
        let shape = NSImageSymbolConfiguration::configurationWithPointSize_weight(
            f64::from(size) * 0.88,
            unsafe { NSFontWeightRegular },
        );
        let tint = NSImageSymbolConfiguration::configurationWithPaletteColors(
            &NSArray::from_retained_slice(&[color(c, 1.0)]),
        );
        let both = shape.configurationByApplyingConfiguration(&tint);
        let Some(image) = image.imageWithSymbolConfiguration(&both) else {
            return;
        };
        let s = image.size();
        let (w, h) = (s.width as f32, s.height as f32);
        let r = Rect::new(center.0 - w / 2.0, center.1 - h / 2.0, w, h);
        unsafe {
            image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                rect(r),
                NSRect::ZERO,
                NSCompositingOperation::SourceOver,
                a.into(),
                true,
                None,
            );
        }
    }
}
