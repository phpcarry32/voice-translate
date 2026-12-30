//! The window surface. Direct2D draws into a swap chain, and the Windows
//! compositor puts it over a blurred, round-cornered view of what is behind.

use windows::{
    core::{w, Interface, Result, BOOL, PCSTR},
    Graphics::SizeInt32,
    System::DispatcherQueueController,
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED},
            Dwm::*,
            Dxgi::{Common::*, *},
        },
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            WinRT::{
                Composition::{ICompositorDesktopInterop, ICompositorInterop},
                CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA,
                DQTYPE_THREAD_CURRENT,
            },
        },
    },
    UI::Composition::{CompositionStretch, Compositor, Desktop::DesktopWindowTarget, SpriteVisual},
};
use windows_numerics::Vector2;

/// The compositor needs a dispatcher queue on its thread.
pub fn dispatcher_queue() -> Result<DispatcherQueueController> {
    unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
    }
}

pub struct Gpu {
    d3d: ID3D11Device,
    pub dc: ID2D1DeviceContext,
    pub text: IDWriteFactory,
    /// Drawn by the processor, as on many virtual machines.
    pub software: bool,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        Self::with(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Self::with(D3D_DRIVER_TYPE_WARP))
    }

    fn with(kind: D3D_DRIVER_TYPE) -> Result<Self> {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let d3d: ID3D11Device = d3d.expect("set on success");
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2d = D2D1CreateDevice(&dxgi, None)?;
            let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // ClearType needs an opaque background.
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let adapter = dxgi.GetAdapter()?.GetDesc()?;
            Ok(Self {
                // Microsoft Basic Render Driver.
                software: (adapter.VendorId, adapter.DeviceId) == (0x1414, 0x8C),
                d3d,
                dc,
                text: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            })
        }
    }

    fn frame(&self, dpi: f32, target: &ID2D1Bitmap1, draw: impl FnOnce()) -> Result<()> {
        unsafe {
            self.dc.SetTarget(target);
            self.dc.SetDpi(dpi, dpi);
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F::default()));
            draw();
            let r = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            r
        }
    }

    /// Draws off screen and returns premultiplied BGRA pixels.
    pub fn pixels(&self, w: u32, h: u32, dpi: f32, draw: impl FnOnce()) -> Result<Vec<u8>> {
        unsafe {
            let size = D2D_SIZE_U {
                width: w,
                height: h,
            };
            let props = |options| D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: FORMAT,
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: options,
                ..Default::default()
            };
            let target = self
                .dc
                .CreateBitmap(size, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET))?;
            self.frame(dpi, &target, draw)?;
            let read = self.dc.CreateBitmap(
                size,
                None,
                0,
                &props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            read.CopyFromBitmap(None, &target, None)?;
            let map = read.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = w as usize * 4;
            let mut out = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                let line = map.bits.add(y * map.pitch as usize);
                out.extend_from_slice(std::slice::from_raw_parts(line, row));
            }
            read.Unmap()?;
            Ok(out)
        }
    }
}

const FORMAT: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT {
    format: DXGI_FORMAT_B8G8R8A8_UNORM,
    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
};

pub struct Glass {
    pub gpu: Gpu,
    chain: IDXGISwapChain1,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    backdrop: SpriteVisual,
    content: SpriteVisual,
    size: (u32, u32),
}

impl Glass {
    pub fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let gpu = Gpu::new()?;
            let dxgi: IDXGIDevice = gpu.d3d.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let chain = factory.CreateSwapChainForComposition(
                &gpu.d3d,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: 1,
                    Height: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;

            allow_backdrop(hwnd);
            let compositor = Compositor::new()?;
            let target = compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, false)?;
            let root = compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let backdrop = compositor.CreateSpriteVisual()?;
            // Without a graphics card Windows paints the blur black. Plain
            // transparency still works there.
            if !gpu.software {
                backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
            }
            let surface = compositor
                .cast::<ICompositorInterop>()?
                .CreateCompositionSurfaceForSwapChain(&chain)?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::Fill)?;
            let content = compositor.CreateSpriteVisual()?;
            content.SetBrush(&brush)?;
            root.Children()?.InsertAtBottom(&backdrop)?;
            root.Children()?.InsertAtTop(&content)?;
            Ok(Self {
                gpu,
                chain,
                compositor,
                _target: target,
                backdrop,
                content,
                size: (1, 1),
            })
        }
    }

    /// Sizes are physical pixels.
    pub fn resize(&mut self, w: u32, h: u32, radius: f32) -> Result<()> {
        let size = Vector2::new(w as f32, h as f32);
        if self.size != (w, h) {
            unsafe {
                self.chain
                    .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
            self.size = (w, h);
            self.backdrop.SetSize(size)?;
            self.content.SetSize(size)?;
        }
        // Half a pixel in, so the drawn edge always covers the blur's edge.
        let r = Vector2::new(radius, radius);
        let clip = self.compositor.CreateRectangleClipWithSidesAndRadius(
            0.5,
            0.5,
            size.X - 0.5,
            size.Y - 0.5,
            r,
            r,
            r,
            r,
        );
        match clip {
            Ok(c) => self.backdrop.SetClip(&c),
            // Windows 10 before the rounded rectangle clip existed.
            Err(_) => {
                let g = self.compositor.CreateRoundedRectangleGeometry()?;
                g.SetSize(size)?;
                g.SetCornerRadius(r)?;
                let clip = self.compositor.CreateGeometricClipWithGeometry(&g)?;
                self.backdrop.SetClip(&clip)
            }
        }
    }

    pub fn draw(&self, dpi: f32, draw: impl FnOnce()) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.chain.GetBuffer(0)?;
            let target = self.gpu.dc.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: FORMAT,
                    dpiX: dpi,
                    dpiY: dpi,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                }),
            )?;
            self.gpu.frame(dpi, &target, draw)?;
            self.chain.Present(1, DXGI_PRESENT(0)).ok()
        }
    }

    pub fn size(&self) -> SizeInt32 {
        SizeInt32 {
            Width: self.size.0 as i32,
            Height: self.size.1 as i32,
        }
    }
}

/// Lets the compositor show what is behind this window.
fn allow_backdrop(hwnd: HWND) {
    unsafe {
        let attr = |a: DWMWINDOWATTRIBUTE, v: i32| {
            DwmSetWindowAttribute(hwnd, a, (&raw const v).cast(), 4).is_ok()
        };
        // The panel rounds its own corners and has no border.
        attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0);
        attr(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE as i32);
        if attr(DWMWA_USE_HOSTBACKDROPBRUSH, 1) {
            return;
        }
        // Windows 10 has the same switch only behind this older function.
        #[repr(C)]
        struct Accent {
            state: u32,
            flags: u32,
            color: u32,
            animation: u32,
        }
        #[repr(C)]
        struct Data {
            attribute: u32,
            data: *mut Accent,
            size: usize,
        }
        type Set = unsafe extern "system" fn(HWND, *mut Data) -> BOOL;
        const ACCENT_POLICY: u32 = 19;
        const HOST_BACKDROP: u32 = 5;
        let set = GetModuleHandleW(w!("user32.dll")).ok().and_then(|m| {
            GetProcAddress(m, PCSTR(c"SetWindowCompositionAttribute".as_ptr().cast()))
        });
        if let Some(set) = set {
            let set: Set = std::mem::transmute(set);
            let mut accent = Accent {
                state: HOST_BACKDROP,
                flags: 0,
                color: 0,
                animation: 0,
            };
            let _ = set(
                hwnd,
                &mut Data {
                    attribute: ACCENT_POLICY,
                    data: &mut accent,
                    size: size_of::<Accent>(),
                },
            );
        }
    }
}
