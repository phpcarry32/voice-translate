//! Renders every state of the widget off screen into PNG files.
//!
//! `cargo run --example shots -- <folder>`. A plain picture stands in for the
//! desktop.

use voice_translate::{
    layout::Hit,
    mode::Mode,
    settings::{
        DEFAULT_H, DEFAULT_W, MAX_H, MAX_W, MIN_H, MIN_W, PILL_H, PILL_W, SETTINGS_H, SETTINGS_W,
    },
    state::{Phase, Problem},
    ui::{Page, View},
    update::{Release, Status},
    version::Version,
};

type Shot = (View<'static>, f32, f32);

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or("shots".into()));
    std::fs::create_dir_all(&dir).expect("the folder can be written to");
    #[cfg(windows)]
    win::run(dir).expect("everything can be drawn");
    #[cfg(target_os = "macos")]
    mac::run(&dir);
}

const EN: &str = "good morning how are you today I would like to drink a cup of tea";
const BN: &str = "শুভ সকাল তুমি কেমন আছো আজ আমি এক কাপ চা খেতে চাই";

fn view(phase: Phase, t: f32) -> View<'static> {
    View {
        page: Page::Main,
        compact: false,
        phase,
        mode: Mode::EnBn,
        source: EN,
        output: match phase {
            Phase::Added | Phase::Held => BN,
            _ => "",
        },
        t,
        levels: &[],
        pinned: true,
        hover: None,
        pressed: false,
        reduced_motion: false,
        opacity: 1.0,
        notice: None,
        start_key: if cfg!(windows) {
            "Ctrl+Alt+Space"
        } else {
            "Ctrl+Shift+Space"
        },
        stop_key: "Space",
        capturing: None,
        microphone: if cfg!(windows) {
            "Windows default"
        } else {
            "Mac default"
        },
        space_after: true,
        autostart: false,
        auto_update: true,
        update: &Status::Idle,
        offer_update: false,
        recent: vec![],
    }
}

/// Pictures, each a name, a number of columns and what to draw.
pub fn sheets() -> Vec<(&'static str, usize, Vec<Shot>)> {
    let mut out = Vec::new();
    let levels: &[f32] = (0..32)
        .map(|i| (0.5 + 0.5 * (i as f32 * 1.3).sin()) * (0.4 + 0.6 * (i as f32 * 0.37).cos().abs()))
        .collect::<Vec<_>>()
        .leak();
    let panel = |v| (v, DEFAULT_W, DEFAULT_H);
    let listening = || View {
        levels,
        ..view(Phase::Listening, 7.3)
    };
    let available: &Status = Box::leak(Box::new(Status::Available(Release {
        version: Version::parse("0.2.0").expect("valid"),
        exe_url: String::new(),
        checksum_url: String::new(),
    })));

    out.push((
        "states",
        5,
        vec![
            panel(view(Phase::Ready, 0.0)),
            panel(view(Phase::Starting, 0.6)),
            panel(listening()),
            panel(view(Phase::Translating, 0.55)),
            panel(view(Phase::Added, 0.35)),
            panel(view(Phase::Held, 1.0)),
            panel(view(Phase::Attention, 1.0)),
            panel(view(Phase::Error(Problem::ChromeMissing), 1.0)),
            panel(View {
                hover: Some(Hit::Settings),
                ..view(Phase::Ready, 0.0)
            }),
        ],
    ));

    let settings = View {
        page: Page::Settings,
        hover: Some(Hit::Recent(0)),
        microphone: "Headset Microphone (USB Audio)",
        recent: vec![BN, EN, "how are you i would like a cup of tea"],
        update: available,
        ..view(Phase::Ready, 0.0)
    };
    let offer = View {
        update: available,
        offer_update: true,
        ..view(Phase::Ready, 0.0)
    };
    out.push((
        "sizes",
        2,
        vec![
            (listening(), MAX_W, MAX_H),
            (settings, SETTINGS_W, SETTINGS_H),
            (listening(), MIN_W, MIN_H),
            panel(offer),
        ],
    ));

    let pill = |v: View<'static>| (View { compact: true, ..v }, PILL_W, PILL_H);
    out.push((
        "compact",
        3,
        vec![
            pill(view(Phase::Ready, 0.0)),
            pill(view(Phase::Starting, 0.6)),
            (
                View {
                    compact: true,
                    source: "",
                    ..listening()
                },
                PILL_W,
                PILL_H,
            ),
            pill(view(Phase::Translating, 0.5)),
            pill(view(Phase::Added, 2.0)),
            pill(view(Phase::Error(Problem::Offline), 1.0)),
        ],
    ));
    out
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2_app_kit::{
        NSAffineTransformNSAppKitAdditions, NSBezierPath, NSColor, NSGraphicsContext,
    };
    use objc2_foundation::{NSAffineTransform, NSPoint, NSRect, NSSize};
    use voice_translate::mac::canvas;

    pub fn run(dir: &std::path::Path) {
        const GAP: f32 = 24.0;
        for (name, columns, views) in super::sheets() {
            let cw = views.iter().map(|v| v.1).fold(0.0, f32::max) + GAP;
            let ch = views.iter().map(|v| v.2).fold(0.0, f32::max) + GAP;
            let w = cw * columns as f32 + GAP;
            let h = ch * views.len().div_ceil(columns) as f32 + GAP;
            let png = canvas::png(w, h, 1.5, || {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.45, 0.62, 1.0).setFill();
                NSBezierPath::fillRect(NSRect::new(NSPoint::ZERO, NSSize::new(w.into(), h.into())));
                for (i, (v, vw, vh)) in views.iter().enumerate() {
                    let x = GAP + (i % columns) as f32 * cw;
                    let y = GAP + (i / columns) as f32 * ch;
                    NSGraphicsContext::saveGraphicsState_class();
                    let t = NSAffineTransform::transform();
                    t.translateXBy_yBy(x.into(), y.into());
                    t.concat();
                    canvas::draw(v, *vw, *vh);
                    NSGraphicsContext::restoreGraphicsState_class();
                }
            });
            std::fs::write(
                dir.join(format!("{name}.png")),
                png.expect("it can be drawn"),
            )
            .unwrap();
        }
    }
}

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};
    use voice_translate::win::{glass::Gpu, ui};
    use windows::{
        core::{Interface, Result, HSTRING},
        Win32::{
            Foundation::GENERIC_WRITE,
            Graphics::{
                Direct2D::{Common::*, *},
                Imaging::*,
            },
            System::Com::*,
        },
    };
    use windows_numerics::{Matrix3x2, Vector2};

    struct Sheet<'a> {
        gpu: &'a Gpu,
        dir: PathBuf,
    }

    impl Sheet<'_> {
        /// Draws views next to each other, each with its own size.
        fn save(&self, name: &str, columns: usize, views: &[super::Shot]) -> Result<()> {
            const GAP: f32 = 24.0;
            const SCALE: f32 = 1.5;
            let cw = views.iter().map(|v| v.1).fold(0.0, f32::max) + GAP;
            let ch = views.iter().map(|v| v.2).fold(0.0, f32::max) + GAP;
            let (w, h) = (
                cw * columns as f32 + GAP,
                ch * views.len().div_ceil(columns) as f32 + GAP,
            );
            let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
            let dc = &self.gpu.dc;
            let mut result: Result<()> = Ok(());
            let px = self.gpu.pixels(pw, ph, 96.0 * SCALE, || {
                result = (|| unsafe {
                    wallpaper(dc, w, h)?;
                    for (i, (v, vw, vh)) in views.iter().enumerate() {
                        let x = GAP + (i % columns) as f32 * cw;
                        let y = GAP + (i / columns) as f32 * ch;
                        dc.SetTransform(&Matrix3x2::translation(x, y));
                        ui::draw(self.gpu, v, *vw, *vh)?;
                    }
                    dc.SetTransform(&Matrix3x2::identity());
                    Ok(())
                })();
            })?;
            result?;
            png(&self.dir.join(format!("{name}.png")), pw, ph, &px)
        }
    }

    unsafe fn wallpaper(dc: &ID2D1DeviceContext, w: f32, h: f32) -> Result<()> {
        unsafe {
            let stop = |position, r, g, b| D2D1_GRADIENT_STOP {
                position,
                color: D2D1_COLOR_F { r, g, b, a: 1.0 },
            };
            let rt: ID2D1RenderTarget = dc.cast()?;
            let stops = rt.CreateGradientStopCollection(
                &[
                    stop(0.0, 0.20, 0.42, 0.62),
                    stop(0.5, 0.45, 0.38, 0.66),
                    stop(1.0, 0.86, 0.55, 0.50),
                ],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2::new(0.0, 0.0),
                    endPoint: Vector2::new(w, h),
                },
                None,
                &stops,
            )?;
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                &brush,
            );
        }
        Ok(())
    }

    fn png(path: &Path, w: u32, h: u32, px: &[u8]) -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_ALL)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
            let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.expect("set on success");
            frame.Initialize(None)?;
            frame.SetSize(w, h)?;
            let mut format = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut format)?;
            frame.WritePixels(h, w * 4, px)?;
            frame.Commit()?;
            enc.Commit()
        }
    }

    pub fn run(dir: PathBuf) -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let gpu = Gpu::new()?;
        let sheet = Sheet { gpu: &gpu, dir };
        for (name, columns, views) in super::sheets() {
            sheet.save(name, columns, &views)?;
        }
        Ok(())
    }
}
