//! Phase 0 spike, video: a real Trix clip playing on a gpui clip page.
//!
//! Media Foundation's Media Engine decodes on the GPU and presents into a
//! child window laid over the video area, so frames never pass through the
//! CPU or through gpui (whose zero-copy `surface()` is macOS-only). What the
//! route costs: gpui cannot draw over the video, so the controls sit under
//! it, where the Studio clip page already puts them.
//!
//! `clip.exe [path.mp4]`; without a path it plays the newest clip.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The library screen's data layer; this page uses only the clip details.
#[path = "../library.rs"]
#[allow(dead_code)]
mod library;

use gpui::{
    App, Bounds, Context, FontWeight, Pixels, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, canvas, div, prelude::*, px, relative, rgb, rgba, size,
};
use gpui_platform::application;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
                D3D11CreateDevice, ID3D11Device, ID3D11Multithread,
            },
            Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH},
        },
        Media::MediaFoundation::{
            CLSID_MFMediaEngineClassFactory, IMFDXGIDeviceManager, IMFMediaEngine, IMFMediaEngineClassFactory,
            IMFMediaEngineNotify, IMFMediaEngineNotify_Impl, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
            MF_MEDIA_ENGINE_PLAYBACK_HWND, MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager, MFSTARTUP_FULL,
            MFStartup,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, RegisterClassW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
            WINDOW_EX_STYLE, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
    core::{BSTR, Interface, implement, w},
};

const BG: u32 = 0x0D0E11;
const SURFACE: u32 = 0x14161A;
const TEXT: u32 = 0xF2F4F7;
const DIM: u32 = 0xA0A7B4;
const FAINT: u32 = 0x8A93A3;
const ACCENT: u32 = 0x3D8BFF;
const LINE: u32 = 0xFFFFFF0F;

/// The engine wants someone to tell about state changes; the spike needs
/// none of them.
#[implement(IMFMediaEngineNotify)]
struct Quiet;

impl IMFMediaEngineNotify_Impl for Quiet_Impl {
    fn EventNotify(&self, _event: u32, _param1: usize, _param2: u32) -> windows::core::Result<()> {
        Ok(())
    }
}

/// A child window the Media Engine draws into, and the engine itself.
struct Video {
    surface: HWND,
    toplevel: bool,
    _engine: IMFMediaEngine,
    _devices: IMFDXGIDeviceManager,
}

/// A D3D11 device the Media Engine may decode and process video on, as Media
/// Foundation's documentation asks for hardware acceleration. Measured on a
/// 1920×1200 60 fps clip: the GPU decodes with or without it, and playback
/// costs ~320–336 M CPU cycles/s either way, in a child window or a window
/// of its own; Edge spends ~350–480 M on the same clip.
unsafe fn video_device() -> windows::core::Result<(IMFDXGIDeviceManager, u32)> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.expect("D3D11CreateDevice returned a device");
        // Media Foundation uses the device from its own threads.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.expect("MFCreateDXGIDeviceManager returned a manager");
        manager.ResetDevice(&device, token)?;
        Ok((manager, token))
    }
}

unsafe extern "system" fn surface_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Video {
    fn start(parent: HWND, path: &str) -> windows::core::Result<Self> {
        let toplevel = std::env::var_os("TRIX_VIDEO_TOPLEVEL").is_some();
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("TrixVideoSurface");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(surface_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            });
            let surface = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!("Trix video experiment"),
                // Experiment: TRIX_VIDEO_TOPLEVEL plays into an ordinary
                // window of its own instead of a child of gpui's window, to
                // tell the cost of the video pipeline from the cost of
                // presenting into a DirectComposition window.
                if toplevel { WS_OVERLAPPEDWINDOW | WS_VISIBLE } else { WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS },
                if toplevel { 60 } else { 0 },
                if toplevel { 60 } else { 0 },
                if toplevel { 1006 } else { 16 },
                if toplevel { 658 } else { 16 },
                if toplevel { None } else { Some(parent) },
                None,
                Some(instance.into()),
                None,
            )?;

            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let (devices, _token) = video_device()?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes = attributes.expect("MFCreateAttributes returned attributes");
            let notify: IMFMediaEngineNotify = Quiet.into();
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &devices)?;
            attributes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, surface.0 as u64)?;
            let engine = factory.CreateInstance(0, &attributes)?;
            engine.SetLoop(true)?;
            engine.SetMuted(true)?;
            engine.SetSource(&BSTR::from(path))?;
            engine.Play()?;
            Ok(Self { surface, toplevel, _engine: engine, _devices: devices })
        }
    }

    /// Keeps the child window over the video area, in device pixels.
    fn place(&self, bounds: Bounds<Pixels>, scale: f32) {
        if self.toplevel {
            return;
        }
        let px = |v: Pixels| (v.as_f32() * scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(
                self.surface,
                None,
                px(bounds.origin.x),
                px(bounds.origin.y),
                px(bounds.size.width),
                px(bounds.size.height),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

struct ClipPage {
    video: Option<std::rc::Rc<Video>>,
    error: Option<SharedString>,
    title: SharedString,
    details: Vec<(&'static str, SharedString)>,
}

impl ClipPage {
    fn new(window: &mut Window, path: String, clip: Option<&library::Clip>) -> Self {
        let parent = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        };
        let (video, error) = match parent.map(|parent| Video::start(parent, &path)) {
            Some(Ok(video)) => (Some(std::rc::Rc::new(video)), None),
            Some(Err(e)) => (None, Some(format!("Media Engine: {e}").into())),
            None => (None, Some("no window handle".into())),
        };
        let (title, details) = match clip {
            Some(clip) => (
                clip.title.clone(),
                vec![
                    ("Length", library::duration(clip.duration_ms).into()),
                    ("Video", format!("{}×{} · {} fps", clip.width, clip.height, clip.fps).into()),
                    ("Size", library::size(clip.bytes).into()),
                    ("Encoder", clip.encoder.clone()),
                ],
            ),
            None => (path.clone().into(), Vec::new()),
        };
        Self { video, error, title, details }
    }
}

impl Render for ClipPage {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let video = self.video.clone();
        let stage = div()
            .relative()
            .w_full()
            .aspect_ratio(1.6)
            .rounded(px(12.0))
            .bg(rgb(0x000000))
            .child(
                canvas(|bounds, _, _| bounds, move |bounds, _, window, _| {
                    if let Some(video) = &video {
                        video.place(bounds, window.scale_factor());
                    }
                })
                .size_full(),
            )
            .children(self.error.clone().map(|e| div().absolute().inset_0().p(px(16.0)).text_color(rgb(0xFF6B6B)).child(e)));

        let transport = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(div().size(px(36.0)).rounded(px(8.0)).bg(rgb(ACCENT)))
            .child(
                div()
                    .flex_1()
                    .h(px(46.0))
                    .rounded(px(8.0))
                    .bg(rgb(SURFACE))
                    .child(div().h_full().w(relative(0.475)).border_r_2().border_color(rgb(0xFFFFFF))),
            )
            .child(div().text_color(rgb(DIM)).child("Looping · muted"));

        let aside = div()
            .w(px(300.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().text_size(px(12.0)).text_color(rgb(FAINT)).child("CLIP"))
            .child(div().text_size(px(22.0)).font_weight(FontWeight::SEMIBOLD).child(self.title.clone()))
            .children(self.details.iter().map(|(k, v)| {
                div()
                    .flex()
                    .justify_between()
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(rgba(LINE))
                    .child(div().text_color(rgb(FAINT)).child(*k))
                    .child(v.clone())
            }));

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Segoe UI Variable Text")
            .text_size(px(13.0))
            .child(
                div()
                    .h(px(48.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(rgba(LINE))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .pl(px(16.0))
                            .flex()
                            .items_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .window_control_area(WindowControlArea::Drag)
                            .child("← Clips"),
                    )
                    .child(div().id("min").w(px(46.0)).h_full().window_control_area(WindowControlArea::Min))
                    .child(div().id("max").w(px(46.0)).h_full().window_control_area(WindowControlArea::Max))
                    .child(div().id("close").w(px(46.0)).h_full().window_control_area(WindowControlArea::Close)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(24.0))
                    .p(px(32.0))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(16.0)).child(stage).child(transport))
                    .child(aside),
            )
    }
}

fn main() {
    let lib = library::Library::load(&library::default_dir());
    let arg = std::env::args().nth(1);
    let newest = lib.clips.first();
    let path = arg.unwrap_or_else(|| {
        newest.map(|clip| clip.thumb.with_extension("mp4").display().to_string()).unwrap_or_default()
    });
    let clip = lib.clips.iter().find(|clip| clip.thumb.with_extension("mp4").display().to_string() == path).cloned();

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Trix".into()), appears_transparent: true, ..Default::default() }),
                window_min_size: Some(size(px(880.0), px(560.0))),
                ..Default::default()
            },
            move |window, cx| cx.new(|_| ClipPage::new(window, path, clip.as_ref())),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
