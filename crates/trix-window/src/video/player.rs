//! Media Foundation's Media Engine on a thread of its own.
//!
//! Starting it loads the driver of the graphics card, and stopping it waits for
//! everything it has begun. The window must not stand still for either.

#[cfg(test)]
mod tests;

use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::Pixels;
use windows::Win32::Foundation::{E_FAIL, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Multithread,
};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFDXGIDeviceManager, IMFMediaEngineClassFactory,
    IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl, MF_ACCESSMODE_READ,
    MF_FILEFLAGS_NONE, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
    MF_MEDIA_ENGINE_EVENT, MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY, MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA,
    MF_MEDIA_ENGINE_EVENT_SEEKED, MF_MEDIA_ENGINE_PLAYBACK_HWND, MF_MEDIA_ENGINE_SEEK_MODE_NORMAL,
    MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateFile, MFSTARTUP_FULL, MFShutdown, MFStartup, MFVideoNormalizedRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::core::{BSTR, Error, HRESULT, Interface, PCWSTR, Result, implement};

use super::surface::{Canvas, Place, Surface};
use super::{How, Said, Spot, Video, silent};

/// How often a page hears where the video is. A playhead that moves more often
/// looks no smoother.
const BEAT: Duration = Duration::from_millis(33);

/// How often the engine is started anew for one video.
const TRIES: u32 = 3;

/// How long it may take to look into a file. An engine that is waiting for a
/// sound device does not say so.
const PATIENCE: Duration = Duration::from_secs(5);

/// One video. Dropping it makes it disappear at once; the rest is cleared away
/// in the background.
pub struct Player {
    surface: Surface,
    tell: Sender<Order>,
}

enum Order {
    /// The window has this size now.
    Fill(u32, u32),
    Play,
    Pause,
    /// To this moment. The number is the page's.
    Seek(u64, u32),
    Volume(u8),
    Heard(Heard),
    Stop,
}

/// What an engine said, with two numbers that depend on it.
struct Heard {
    /// Which engine: one that is gone may still be speaking.
    engine: u32,
    event: u32,
    kind: usize,
    code: u32,
}

impl Player {
    /// On the thread `parent` belongs to.
    pub fn new(parent: HWND, file: &Path, how: How) -> Result<(Self, UnboundedReceiver<Said>)> {
        let surface = Surface::new(parent)?;
        let canvas = surface.canvas();
        let (tell, orders) = channel();
        let (say, said) = unbounded();
        let mut show = Show::new(file.to_path_buf(), how, canvas, say);
        let ears = tell.clone();
        let work = move || {
            if let Err(why) = show.play(&orders, &ears) {
                show.say(Said::Failed(why.to_string()));
            }
            canvas.leave();
        };
        if let Err(why) = std::thread::Builder::new().name("video".to_string()).spawn(work) {
            canvas.leave();
            return Err(Error::new(E_FAIL, why.to_string()));
        }
        Ok((Self { surface, tell }, said))
    }

    fn tell(&self, order: Order) {
        // Nobody listens any more if it could not be played.
        let _ = self.tell.send(order);
    }
}

impl Video for Player {
    fn place(&self, spot: Spot, scale: f32) {
        let pixels = |length: Pixels| (f32::from(length) * scale).round() as i32;
        let (left, top) = (pixels(spot.bounds.left()), pixels(spot.bounds.top()));
        let to = Place {
            left,
            top,
            width: pixels(spot.bounds.right()) - left,
            height: pixels(spot.bounds.bottom()) - top,
            radius: (spot.radius * scale).round() as i32,
            covered: (spot.covered * scale).round() as i32,
        };
        if self.surface.go(to) {
            let size = |length: i32| u32::try_from(length).unwrap_or_default();
            self.tell(Order::Fill(size(to.width), size(to.height)));
        }
    }

    fn show(&self) {
        self.surface.show();
    }

    fn play(&self) {
        self.tell(Order::Play);
    }

    fn pause(&self) {
        self.tell(Order::Pause);
    }

    fn seek(&self, to: u64, number: u32) {
        self.tell(Order::Seek(to, number));
    }

    fn volume(&self, level: u8) {
        self.tell(Order::Volume(level));
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.surface.hide();
        self.tell(Order::Stop);
    }
}

/// What the page wants, and how far that is done. Outlives the engine, which may
/// have to be started anew.
struct Show {
    file: PathBuf,
    how: How,
    canvas: Canvas,
    say: UnboundedSender<Said>,
    size: Option<(u32, u32)>,
    playing: bool,
    volume: u8,
    /// Where it was when it was looked at last.
    at: u64,
    /// The last seek that has not been begun yet.
    next: Option<(u64, u32)>,
    /// The one the engine is busy with.
    seeking: Option<(u64, u32)>,
    /// The number of the last one that is done.
    done: u32,
}

/// The engine gave up.
struct Broken {
    why: Error,
    /// It had shown something by then.
    shown: bool,
}

impl Show {
    fn new(file: PathBuf, how: How, canvas: Canvas, say: UnboundedSender<Said>) -> Self {
        let volume = match how {
            How::Preview => 0,
            How::Page { volume } => volume,
        };
        Self {
            file,
            how,
            canvas,
            say,
            size: None,
            playing: true,
            volume,
            at: 0,
            next: None,
            seeking: None,
            done: 0,
        }
    }

    fn say(&self, said: Said) {
        let _ = self.say.unbounded_send(said);
    }

    /// Plays until it is told to stop. Everything used for it is gone afterwards.
    fn play(&mut self, orders: &Receiver<Order>, ears: &Sender<Order>) -> Result<()> {
        let _com = Com::start()?;
        let _foundation = Foundation::start()?;
        let mut silent = self.how == How::Preview;
        let mut number = 0;
        loop {
            silent |= !can_be_heard();
            let engine = Engine::new(self.canvas, Ears { tell: ears.clone(), engine: number })?;
            engine.open(&self.file, silent, self.how == How::Preview)?;
            let Some(broken) = self.run(&engine, number, orders) else { return Ok(()) };
            number += 1;
            if number > TRIES || (silent && !broken.shown) {
                return Err(broken.why);
            }
            tracing::warn!(why = %broken.why, shown = broken.shown, "playing a clip again");
            // If nothing was ever seen, the sound device may be the reason. And what
            // worked before, a headset or a graphics driver, may have changed.
            silent |= !broken.shown;
            self.next = self.next.or(self.seeking.take()).or(Some((self.at, self.done)));
        }
    }

    /// Until the page or the engine has had enough. `None` if it was the page.
    fn run(&mut self, engine: &Engine, number: u32, orders: &Receiver<Order>) -> Option<Broken> {
        let (mut open, mut shown, mut seen) = (false, false, false);
        let mut look = Instant::now() + PATIENCE;
        engine.volume(self.volume);
        self.go_on(engine);
        loop {
            // Not while it is on its way: it would be seen where it does not stay.
            if shown && !seen && self.next.or(self.seeking).is_none() {
                seen = true;
                look = Instant::now();
                self.say(Said::Ready);
            }
            // Nobody asks where a preview is, and where one is that stands still is known.
            let watched = seen && self.playing && self.how != How::Preview;
            let order = if watched || !open {
                match orders.recv_timeout(look.saturating_duration_since(Instant::now())) {
                    Err(RecvTimeoutError::Timeout) if !open => {
                        let why = Error::new(E_FAIL, "nothing happened");
                        return Some(Broken { why, shown });
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        look = Instant::now() + BEAT;
                        self.look(engine);
                        continue;
                    }
                    order => order.ok(),
                }
            } else {
                orders.recv().ok()
            };
            match order {
                Some(Order::Fill(width, height)) => {
                    self.size = Some((width, height));
                    engine.fill(self.size);
                }
                Some(Order::Play) => {
                    self.playing = true;
                    self.go_on(engine);
                }
                Some(Order::Pause) => {
                    self.playing = false;
                    self.go_on(engine);
                }
                Some(Order::Seek(to, seek)) => {
                    self.next = Some((to, seek));
                    self.go_there(engine);
                }
                Some(Order::Volume(level)) => {
                    self.volume = level;
                    engine.volume(level);
                }
                Some(Order::Heard(heard)) if heard.engine == number => {
                    match MF_MEDIA_ENGINE_EVENT(heard.event as i32) {
                        // Its size is known. Later on this would hold up the first picture.
                        MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => {
                            open = true;
                            engine.fill(self.size);
                            let (length, size) = (engine.length(), engine.size());
                            self.say(Said::Opened { length, size: size.unwrap_or_default() });
                            self.go_there(engine);
                        }
                        MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY => shown = true,
                        MF_MEDIA_ENGINE_EVENT_SEEKED => {
                            if let Some((to, seek)) = self.seeking.take() {
                                (self.at, self.done) = (to, seek);
                                self.go_there(engine);
                                self.go_on(engine);
                            }
                        }
                        MF_MEDIA_ENGINE_EVENT_ENDED if self.next.or(self.seeking).is_none() => {
                            self.playing = false;
                            self.go_on(engine);
                            self.say(Said::Ended { seek: self.done });
                        }
                        MF_MEDIA_ENGINE_EVENT_ERROR => {
                            let code = HRESULT(heard.code as i32);
                            let why = format!("media error {}: {}", heard.kind, code.message());
                            return Some(Broken { why: Error::new(code, why), shown });
                        }
                        _ => {}
                    }
                }
                Some(Order::Heard(_)) => {}
                Some(Order::Stop) | None => return None,
            }
        }
    }

    /// Plays or pauses, as the page wants it.
    fn go_on(&self, engine: &Engine) {
        keep_awake(self.playing && self.how != How::Preview);
        // An engine that is at its end starts over if it is told to play, also if it is
        // just about to go somewhere else.
        if !self.playing {
            engine.pause();
        } else if self.seeking.is_none() {
            engine.play();
        }
    }

    /// Begins with the next seek, if the engine is ready for one. The ones that came
    /// meanwhile have made each other superfluous.
    fn go_there(&mut self, engine: &Engine) {
        if self.seeking.is_none()
            && engine.size().is_some()
            && let Some((to, seek)) = self.next.take()
        {
            if engine.seek(to) {
                self.seeking = Some((to, seek));
            } else {
                self.done = seek;
            }
        }
    }

    fn look(&mut self, engine: &Engine) {
        if self.next.or(self.seeking).is_none() {
            self.at = engine.at();
            self.say(Said::At { at: self.at, seek: self.done });
        }
    }
}

struct Engine {
    engine: IMFMediaEngineEx,
    /// The graphics card it decodes and draws on.
    _devices: IMFDXGIDeviceManager,
}

impl Engine {
    fn new(canvas: Canvas, ears: Ears) -> Result<Self> {
        let missing = || Error::from_hresult(E_FAIL);
        unsafe {
            let mut device = None;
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
            let device = device.ok_or_else(missing)?;
            // Media Foundation uses it from threads of its own.
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut devices) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut devices)?;
            let devices: IMFDXGIDeviceManager = devices.ok_or_else(missing)?;
            devices.ResetDevice(&device, token)?;

            let mut wishes = None;
            MFCreateAttributes(&mut wishes, 3)?;
            let wishes = wishes.ok_or_else(missing)?;
            let ears: IMFMediaEngineNotify = ears.into();
            wishes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &ears)?;
            wishes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &devices)?;
            wishes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, canvas.window().0 as u64)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = factory.CreateInstance(0, &wishes)?.cast()?;
            Ok(Self { engine, _devices: devices })
        }
    }

    fn open(&self, file: &Path, silent: bool, again_and_again: bool) -> Result<()> {
        unsafe {
            // Opened here and not by its name as a link, where "#" and "%" mean
            // something.
            let stream = if silent {
                silent::open(file)?
            } else {
                let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
                MFCreateFile(
                    MF_ACCESSMODE_READ,
                    MF_OPENMODE_FAIL_IF_NOT_EXIST,
                    MF_FILEFLAGS_NONE,
                    PCWSTR(name.as_ptr()),
                )?
            };
            self.engine.SetLoop(again_and_again)?;
            self.engine.SetSourceFromByteStream(&stream, &BSTR::from("clip.mp4"))
        }
    }

    // What fails here is said by the engine itself, as an error.

    fn play(&self) {
        let _ = unsafe { self.engine.Play() };
    }

    fn pause(&self) {
        let _ = unsafe { self.engine.Pause() };
    }

    fn volume(&self, level: u8) {
        let _ = unsafe { self.engine.SetVolume(f64::from(level.min(100)) / 100.0) };
    }

    /// Whether it has begun. It says when it is there.
    fn seek(&self, to: u64) -> bool {
        let to = to as f64 / 1000.0;
        unsafe { self.engine.SetCurrentTimeEx(to, MF_MEDIA_ENGINE_SEEK_MODE_NORMAL) }.is_ok()
    }

    fn at(&self) -> u64 {
        milliseconds(unsafe { self.engine.GetCurrentTime() })
    }

    /// 0 if the file does not know.
    fn length(&self) -> u64 {
        milliseconds(unsafe { self.engine.GetDuration() })
    }

    /// Of its pictures. `None` until the file has been read far enough.
    fn size(&self) -> Option<(u32, u32)> {
        let (mut wide, mut high) = (0, 0);
        let known = unsafe { self.engine.GetNativeVideoSize(Some(&mut wide), Some(&mut high)) };
        known.ok().map(|()| (wide, high))
    }

    /// Fills the window. A video of another shape loses its edges, as its
    /// thumbnail does.
    fn fill(&self, size: Option<(u32, u32)>) {
        let (Some((width, height)), Some(picture)) = (size, self.size()) else { return };
        let part = cut(picture, (width, height));
        let whole = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        let _ = unsafe { self.engine.UpdateVideoStream(Some(&part), Some(&whole), None) };
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = unsafe { self.engine.Shutdown() };
    }
}

/// A file that was never finished has no end, or none that is a number.
fn milliseconds(seconds: f64) -> u64 {
    if seconds.is_finite() { (seconds.max(0.0) * 1000.0).round() as u64 } else { 0 }
}

/// The middle part of a picture that has the shape of `area`.
fn cut(picture: (u32, u32), area: (u32, u32)) -> MFVideoNormalizedRect {
    let shape = |(width, height): (u32, u32)| width.max(1) as f32 / height.max(1) as f32;
    let part = shape(area) / shape(picture);
    let (across, down) = (part.min(1.0), (1.0 / part).min(1.0));
    MFVideoNormalizedRect {
        left: (1.0 - across) / 2.0,
        top: (1.0 - down) / 2.0,
        right: (1.0 + across) / 2.0,
        bottom: (1.0 + down) / 2.0,
    }
}

/// Whether there is a sound device. The engine waits for one if a clip has
/// sound, and nothing is seen of it until then.
fn can_be_heard() -> bool {
    let devices: Result<IMMDeviceEnumerator> =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) };
    devices
        .and_then(|devices| unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) })
        .is_ok()
}

/// Whether the display may go dark while nobody touches the computer. This is
/// about the thread that says so, and ends with it.
fn keep_awake(awake: bool) {
    let needed = if awake { ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { Default::default() };
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | needed) };
}

/// Passes on what the engine says. It speaks from threads of its own.
#[implement(IMFMediaEngineNotify)]
struct Ears {
    tell: Sender<Order>,
    engine: u32,
}

impl IMFMediaEngineNotify_Impl for Ears_Impl {
    fn EventNotify(&self, event: u32, kind: usize, code: u32) -> Result<()> {
        let heard = Heard { engine: self.engine, event, kind, code };
        let _ = self.tell.send(Order::Heard(heard));
        Ok(())
    }
}

struct Com;

impl Com {
    fn start() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().map(|()| Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Foundation;

impl Foundation {
    fn start() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map(|()| Self)
    }
}

impl Drop for Foundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}
