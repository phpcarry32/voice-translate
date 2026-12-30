#![cfg(windows)]
use voice_translate::win::glass;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Dxgi::*, Gdi::*},
        System::{Com::*, LibraryLoader::*, WinRT::Composition::*},
        UI::WindowsAndMessaging::*,
    },
    UI::{
        Color,
        Composition::{CompositionBrush, Compositor},
    },
};
use windows_numerics::*;
unsafe extern "system" fn wp(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}
#[repr(C)]
struct Accent(u32, u32, u32, u32);
#[repr(C)]
struct Data(u32, *mut Accent, usize);
fn accent(h: HWND, state: u32, color: u32) {
    unsafe {
        let f: unsafe extern "system" fn(HWND, *mut Data) -> BOOL = std::mem::transmute(
            GetProcAddress(
                GetModuleHandleW(w!("user32.dll")).unwrap(),
                s!("SetWindowCompositionAttribute"),
            )
            .unwrap(),
        );
        let mut a = Accent(state, 2, color, 0);
        println!("accent {state}: {:?}", f(h, &mut Data(19, &mut a, 16)));
    }
}
fn main() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _q = glass::dispatcher_queue()?;
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            let d = a.GetDesc1()?;
            println!(
                "adapter {} flags {}",
                String::from_utf16_lossy(&d.Description),
                d.Flags
            );
            i += 1;
        }
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wp),
            hInstance: inst,
            lpszClassName: w!("lab"),
            ..Default::default()
        });
        let c = Compositor::new()?;
        let mut keep: Vec<(HWND, IUnknown, IUnknown)> = vec![];
        for v in 0..8 {
            let h = CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | if v == 7 {
                        WINDOW_EX_STYLE(0)
                    } else {
                        WS_EX_NOREDIRECTIONBITMAP
                    },
                w!("lab"),
                w!(""),
                WS_POPUP,
                20 + 250 * (v % 4),
                60 + 330 * (v / 4),
                230,
                300,
                None,
                None,
                Some(inst),
                None,
            )?;
            let set = |a: DWMWINDOWATTRIBUTE, x: i32| {
                println!(
                    "{v} attr {} {:?}",
                    a.0,
                    DwmSetWindowAttribute(h, a, (&raw const x).cast(), 4).is_ok()
                )
            };
            let t = c
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(h, false)?;
            let root = c.CreateContainerVisual()?;
            t.SetRoot(&root)?;
            let mut back: Option<CompositionBrush> = None;
            match v {
                0 => {}
                1 => {
                    set(DWMWA_USE_HOSTBACKDROPBRUSH, 1);
                    back = Some(c.CreateHostBackdropBrush()?.cast()?);
                }
                2 => {
                    accent(h, 5, 0);
                    back = Some(c.CreateHostBackdropBrush()?.cast()?);
                }
                3 => back = Some(c.CreateHostBackdropBrush()?.cast()?),
                4 | 7 => {
                    set(DWMWA_SYSTEMBACKDROP_TYPE, 3);
                    let _ = DwmExtendFrameIntoClientArea(
                        h,
                        &windows::Win32::UI::Controls::MARGINS {
                            cxLeftWidth: -1,
                            cxRightWidth: -1,
                            cyTopHeight: -1,
                            cyBottomHeight: -1,
                        },
                    );
                }
                5 => accent(h, 3, 0),
                _ => accent(h, 4, 0x20FF_FFFF),
            }
            if let Some(b) = back {
                let s = c.CreateSpriteVisual()?;
                s.SetSize(Vector2::new(230., 300.))?;
                s.SetBrush(&b)?;
                root.Children()?.InsertAtBottom(&s)?;
            }
            let s = c.CreateSpriteVisual()?;
            s.SetSize(Vector2::new(230., 150.))?;
            s.SetBrush(&c.CreateColorBrushWithColor(Color {
                A: 120,
                R: 20,
                G: 40,
                B: 90,
            })?)?;
            root.Children()?.InsertAtTop(&s)?;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            keep.push((h, t.cast()?, root.cast()?));
        }
        SetTimer(None, 0, 4000, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER && m.hwnd.is_invalid() {
                break;
            }
            DispatchMessageW(&m);
        }
        let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command", "Add-Type -A System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('pictures/glasslab.png')"]).status();
        let _ = HDC::default();
        drop(keep);
        Ok(())
    }
}
