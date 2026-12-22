use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, PoisonError};

use futures::channel::mpsc::TryRecvError;
use gpui::{Bounds, point, px, size};
use windows::Win32::Foundation::{ERROR_NOT_FOUND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE, EDataFlow, ERole, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator_Impl,
    IMMNotificationClient, ISimpleAudioVolume,
};
use windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_ERR_DECODE;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::{
    CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl,
    REGCLS_MULTIPLEUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, EnumChildWindows, HTTRANSPARENT, IsWindow,
    MSG, PM_REMOVE, PW_RENDERFULLCONTENT, PeekMessageW, SW_SHOWNOACTIVATE, SendMessageW,
    ShowWindow, WINDOW_STYLE, WM_NCHITTEST, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{BOOL, GUID, IUnknown, Ref, w};

use super::super::sample::{Film, film};
use super::*;

#[test]
fn a_video_of_another_shape_loses_its_edges() {
    let near = |part: MFVideoNormalizedRect, [left, top, right, bottom]: [f32; 4]| {
        let close = |a: f32, b: f32| (a - b).abs() < 0.001;
        assert!(
            close(part.left, left)
                && close(part.top, top)
                && close(part.right, right)
                && close(part.bottom, bottom),
            "{part:?}"
        );
    };
    near(cut((1920, 1200), (320, 200)), [0.0, 0.0, 1.0, 1.0]);
    // Twice as wide as the area: a quarter goes on each side.
    near(cut((3200, 1000), (320, 200)), [0.25, 0.0, 0.75, 1.0]);
    near(cut((1000, 1000), (200, 100)), [0.0, 0.25, 1.0, 0.75]);
    near(cut((0, 0), (0, 0)), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn a_length_nobody_knows_is_none() {
    assert_eq!(milliseconds(15.0005), 15_001);
    assert_eq!(milliseconds(f64::NAN), 0);
    assert_eq!(milliseconds(f64::INFINITY), 0);
    assert_eq!(milliseconds(-1.0), 0);
}

/// One at a time: they look at what the whole program does.
static ALONE: Mutex<()> = Mutex::new(());

/// A white window far off the screen, as a place for videos, and a folder for
/// their files.
struct Parent {
    window: HWND,
    folder: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

const WIDTH: i32 = 900;
const HEIGHT: i32 = 600;
const WHITE: u32 = 0x00FF_FFFF;
/// Of the films, and of the place they are shown at.
const PICTURE: (i32, i32) = (640, 400);
/// From left to right and from top to bottom.
const ALL: (i32, i32, i32, i32) = (0, 0, WIDTH, HEIGHT);
/// In the middle of a film.
const MIDDLE: (i32, i32) = (370, 240);

impl Parent {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        // The second part would mean something else in a link.
        let folder = std::env::temp_dir()
            .join(format!("trix-video-{}", std::process::id()))
            .join("100% #1 klip ışığı");
        std::fs::create_dir_all(&folder).unwrap();
        let window = unsafe {
            let (no_focus, style) =
                (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP | WS_CLIPCHILDREN);
            // SS_WHITERECT: a white area, drawn by Windows.
            let style = style | WINDOW_STYLE(6);
            let window = CreateWindowExW(
                no_focus,
                w!("STATIC"),
                None,
                style,
                -9000,
                100,
                WIDTH,
                HEIGHT,
                None,
                None,
                None,
                None,
            );
            let window = window.unwrap();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            window
        };
        Self { window, folder, _alone: alone }
    }

    /// Four seconds of a sunset.
    fn film(&self, sound: bool) -> PathBuf {
        let file = self.folder.join("clip.mp4");
        let short = Film { size: (640, 400), rate: 30, seconds: 4, bits: 1_500_000, sound };
        film(&file, short, 0).unwrap();
        file
    }

    fn play(&self, file: &Path, how: How) -> Showing<'_> {
        let (player, said) = Player::new(self.window, file, how).unwrap();
        let showing = Showing { parent: self, player, said };
        showing.go((50, 40), PICTURE, 0.0);
        showing
    }

    /// Does what Windows asks of its windows until `done`.
    fn wait(&self, mut done: impl FnMut() -> bool) -> Duration {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "nothing happens");
            let mut message = MSG::default();
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        began.elapsed()
    }

    fn pause(&self, length: Duration) {
        let began = Instant::now();
        self.wait(|| began.elapsed() >= length);
    }

    /// What there is to see, the videos included.
    fn look(&self) -> Picture {
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = WIDTH;
            info.bmiHeader.biHeight = -HEIGHT;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let bitmap: HGDIOBJ = bitmap.unwrap().into();
            let before = SelectObject(memory, bitmap);
            let how = PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT);
            assert!(PrintWindow(self.window, memory, how).as_bool());
            let count = (WIDTH * HEIGHT) as usize;
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), count).to_vec();
            SelectObject(memory, before);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            Picture(pixels)
        }
    }

    /// Looks until it sees what it waits for.
    fn until(&self, wanted: impl Fn(&Picture) -> bool) -> Picture {
        let mut last = None;
        self.wait(|| {
            let now = self.look();
            let done = wanted(&now);
            last = Some(now);
            done
        });
        last.unwrap()
    }

    /// Nothing moves any more, and this is what it looks like.
    fn still(&self) -> Picture {
        let mut last = self.look();
        loop {
            self.pause(Duration::from_millis(120));
            let now = self.look();
            if now.different(&last, ALL) == 0 {
                return now;
            }
            last = now;
        }
    }
}

impl Drop for Parent {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
        let _ = std::fs::remove_dir_all(self.folder.parent().unwrap());
    }
}

struct Picture(Vec<u32>);

impl Picture {
    fn at(&self, (x, y): (i32, i32)) -> u32 {
        self.0[(y * WIDTH + x) as usize] & WHITE
    }

    /// The sky, and not the window under it.
    fn is_film(&self, at: (i32, i32)) -> bool {
        let colour = self.at(at);
        colour != WHITE && colour.to_le_bytes().into_iter().any(|part| part > 40)
    }

    /// How many pixels between left, top, right and bottom are another colour.
    fn different(&self, other: &Self, (left, top, right, bottom): (i32, i32, i32, i32)) -> usize {
        let near = |one: u32, two: u32| {
            let (one, two) = (one.to_le_bytes(), two.to_le_bytes());
            one.iter().zip(two).all(|(one, two)| one.abs_diff(two) <= 2)
        };
        (top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .filter(|at| !near(self.at(*at), other.at(*at)))
            .count()
    }
}

/// A video with somebody who listens.
struct Showing<'a> {
    parent: &'a Parent,
    player: Player,
    said: UnboundedReceiver<Said>,
}

impl Showing<'_> {
    fn go(&self, (left, top): (i32, i32), (width, height): (i32, i32), covered: f32) {
        let pixels = |length: i32| px(length as f32);
        let bounds =
            Bounds::new(point(pixels(left), pixels(top)), size(pixels(width), pixels(height)));
        self.player.place(Spot { bounds, radius: 0.0, covered }, 1.0);
    }

    /// The next thing it says. `None` once it is done.
    fn next(&mut self) -> Option<Said> {
        let mut next = None;
        self.parent.wait(|| match self.said.try_recv() {
            Err(TryRecvError::Empty) => false,
            said => {
                next = said.ok();
                true
            }
        });
        next
    }

    /// Where it is, once it has carried out seek `number`.
    fn at(&mut self, number: u32) -> u64 {
        loop {
            match self.next() {
                Some(Said::At { at, seek }) if seek == number => return at,
                Some(Said::At { .. }) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    /// What it says from now on, without waiting for anything.
    fn says_nothing_for(&mut self, length: Duration) {
        // What it said before the last order reached it.
        self.parent.pause(Duration::from_millis(100));
        while self.said.try_recv().is_ok() {}
        self.parent.pause(length);
        assert_eq!(self.said.try_recv(), Err(TryRecvError::Empty));
    }

    fn opens(&mut self) {
        // An audio track ends a little later.
        match self.next() {
            Some(Said::Opened { length: 4000..4050, size: (640, 400) }) => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(self.next(), Some(Said::Ready));
        self.player.show();
        self.parent.until(|picture| picture.is_film(MIDDLE));
    }

    fn breaks(&self, engine: u32) {
        let heard = Heard {
            engine,
            event: MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32,
            kind: MF_MEDIA_ENGINE_ERR_DECODE.0 as usize,
            code: E_FAIL.0 as u32,
        };
        self.player.tell(Order::Heard(heard));
    }

    /// Once its file is free.
    fn ends(mut self) {
        drop(self.player);
        self.parent.wait(|| {
            loop {
                match self.said.try_recv() {
                    Err(TryRecvError::Closed) => break true,
                    Err(TryRecvError::Empty) => break false,
                    Ok(_) => {}
                }
            }
        });
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn a_clip_plays_and_leaves_nothing_behind() {
    let parent = Parent::new();
    let file = parent.film(false);
    for round in 0..3 {
        let began = Instant::now();
        let mut showing = parent.play(&file, How::Preview);
        let opened = began.elapsed();
        let window = showing.player.surface.canvas().window();
        showing.opens();
        let ready = began.elapsed();
        // The mouse goes through it, and there is nothing in it that could catch it.
        unsafe {
            unsafe extern "system" fn found(_: HWND, _: LPARAM) -> BOOL {
                panic!("a window inside the window of the video");
            }
            let _ = EnumChildWindows(Some(window), Some(found), LPARAM(0));
            let what = SendMessageW(window, WM_NCHITTEST, None::<WPARAM>, None::<LPARAM>);
            assert_eq!(what.0, HTTRANSPARENT as isize);
        }
        let began = Instant::now();
        showing.ends();
        // Nobody holds the file any more.
        let other = parent.folder.join("other.mp4");
        std::fs::rename(&file, &other).unwrap();
        std::fs::rename(&other, &file).unwrap();
        println!("{round}: opened {opened:?}, ready {ready:?}, gone {:?}", began.elapsed());
        parent.wait(|| !unsafe { IsWindow(Some(window)) }.as_bool());
        assert!(opened < Duration::from_millis(50), "the window stood still for {opened:?}");
    }

    let missing = parent.play(&parent.folder.join("missing.mp4"), How::Preview).next();
    assert!(matches!(missing, Some(Said::Failed(_))), "{missing:?}");
    std::fs::write(&file, b"not a video").unwrap();
    for how in [How::Preview, How::Page { volume: 50 }] {
        let mut showing = parent.play(&file, how);
        let broken = showing.next();
        assert!(matches!(broken, Some(Said::Failed(_))), "{broken:?}");
        assert_eq!(showing.next(), None);
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn a_page_knows_where_its_video_is() {
    let parent = Parent::new();
    let mut showing = parent.play(&parent.film(false), How::Page { volume: 0 });
    showing.opens();
    let first = showing.at(0);
    let times: Vec<u64> = (0..10).map(|_| showing.at(0)).collect();
    println!("{first} {times:?}");
    assert!(times.is_sorted() && times[9] > first + 200 && times[9] < first + 600);

    // While it stands still it has nothing to say.
    showing.player.pause();
    showing.says_nothing_for(Duration::from_millis(200));
    showing.player.seek(1000, 1);
    showing.says_nothing_for(Duration::from_millis(200));
    // To where it is already.
    showing.player.seek(1000, 2);
    showing.player.play();
    let at = showing.at(2);
    assert!((1000..1200).contains(&at), "{at}");

    // Of many in a row only the last one counts.
    for number in 3..40 {
        showing.player.seek(u64::from(number) * 80, number);
    }
    let at = showing.at(39);
    assert!((3120..3400).contains(&at), "{at}");

    // To the end, and over again.
    while let Some(said) = showing.next() {
        if said == (Said::Ended { seek: 39 }) {
            break;
        }
        assert!(matches!(said, Said::At { seek: 39, .. }), "{said:?}");
    }
    showing.says_nothing_for(Duration::from_millis(200));
    showing.player.play();
    let at = showing.at(39);
    assert!(at < 500, "{at}");

    // Back from the end it stands still, as it did there.
    showing.player.seek(3900, 40);
    while showing.next() != Some(Said::Ended { seek: 40 }) {}
    showing.player.seek(2000, 41);
    showing.says_nothing_for(Duration::from_millis(300));
    showing.player.play();
    let at = showing.at(41);
    assert!((2000..2200).contains(&at), "{at}");

    // To the very end while it stands still.
    showing.player.pause();
    showing.player.seek(4000, 42);
    parent.pause(Duration::from_millis(200));
    while let Ok(said) = showing.said.try_recv() {
        assert!(!matches!(said, Said::Failed(_)), "{said:?}");
    }
    showing.player.seek(1500, 43);
    showing.player.play();
    let at = showing.at(43);
    assert!((1500..1700).contains(&at), "{at}");
    showing.ends();
}

#[test]
#[ignore = "needs a graphics card"]
fn a_video_can_begin_anywhere_and_stand_still() {
    let parent = Parent::new();
    let mut showing = parent.play(&parent.film(false), How::Page { volume: 0 });
    showing.player.pause();
    showing.player.seek(2500, 7);
    showing.opens();
    let there = parent.look();
    showing.says_nothing_for(Duration::from_millis(300));
    assert_eq!(parent.look().different(&there, ALL), 0, "it did not stand still");
    showing.player.seek(0, 8);
    parent.until(|picture| picture.different(&there, ALL) > 1000);
    showing.player.seek(2500, 9);
    parent.until(|picture| picture.different(&there, ALL) == 0);
    showing.player.play();
    let at = showing.at(9);
    assert!((2500..2700).contains(&at), "{at}");
    showing.ends();

    // One that was at its end when the window was minimised is to be seen there again.
    let mut showing = parent.play(&parent.film(false), How::Page { volume: 0 });
    showing.player.seek(4000, 1);
    showing.player.pause();
    showing.opens();
    showing.ends();
}

#[test]
#[ignore = "needs a graphics card"]
fn a_page_shows_through_the_lower_end_of_a_video() {
    let parent = Parent::new();
    let mut showing = parent.play(&parent.film(false), How::Page { volume: 0 });
    showing.opens();
    showing.at(0);
    showing.player.pause();
    showing.says_nothing_for(Duration::from_millis(50));
    let (whole, low) = (parent.still(), (370, 420));
    assert!(whole.at(low) != WHITE && whole.at((20, 20)) == WHITE);

    showing.go((50, 40), PICTURE, 60.0);
    let covered = parent.until(|picture| picture.at(low) == WHITE);
    assert_eq!(covered.different(&whole, (50, 40, 690, 380)), 0, "the rest is not the same");
    showing.go((50, 40), PICTURE, 0.0);
    parent.until(|picture| picture.different(&whole, ALL) == 0);

    // Larger, while it stands still: it has to be drawn once more, up to its edges.
    showing.go((20, 10), (800, 500), 0.0);
    let edges = [(22, 12), (815, 12), (22, 260), (815, 260)];
    parent.until(|picture| edges.into_iter().all(|at| picture.is_film(at)));
    showing.ends();
}

#[test]
#[ignore = "needs a graphics card"]
fn a_video_goes_on_after_a_breakdown() {
    let parent = Parent::new();
    let mut showing = parent.play(&parent.film(false), How::Page { volume: 0 });
    showing.opens();
    showing.player.seek(1500, 1);
    for engine in 0..TRIES {
        let before = showing.at(1);
        showing.breaks(engine);
        // One that is gone already has nothing to say.
        showing.breaks(engine);
        while !matches!(showing.next(), Some(Said::Opened { .. })) {}
        assert_eq!(showing.next(), Some(Said::Ready));
        let after = showing.at(1);
        println!("engine {engine}: at {before}, then at {after}");
        assert!((before..before + 400).contains(&after), "{before}, {after}");
    }
    showing.breaks(TRIES);
    let mut last = None;
    while let Some(said) = showing.next() {
        last = Some(said);
    }
    assert!(matches!(last, Some(Said::Failed(_))), "{last:?}");
}

/// The sounds this program has open right now, and how loud Windows plays each.
fn heard_by_windows() -> Vec<f32> {
    let _com = Com::start().unwrap();
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).unwrap();
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_INPROC_SERVER, None).unwrap();
        let list = manager.GetSessionEnumerator().unwrap();
        let mut heard = Vec::new();
        for number in 0..list.GetCount().unwrap() {
            let session: IAudioSessionControl2 = list.GetSession(number).unwrap().cast().unwrap();
            if session.GetProcessId() == Ok(std::process::id())
                && session.GetState() == Ok(AudioSessionStateActive)
            {
                let volume: ISimpleAudioVolume = session.cast().unwrap();
                heard.push(volume.GetMasterVolume().unwrap());
            }
        }
        heard
    }
}

/// The films are silent, so nothing is heard of this.
#[test]
#[ignore = "needs a graphics card and a sound device"]
fn only_a_page_can_be_heard() {
    let parent = Parent::new();
    let file = parent.film(true);
    let mut preview = parent.play(&file, How::Preview);
    preview.opens();
    parent.pause(Duration::from_millis(300));
    assert!(heard_by_windows().is_empty(), "a preview uses the sound device");
    preview.ends();

    let mut page = parent.play(&file, How::Page { volume: 20 });
    page.opens();
    page.at(0);
    parent.wait(|| !heard_by_windows().is_empty());
    page.player.volume(5);
    parent.pause(Duration::from_millis(200));
    // The slider of the page is not the one in Windows' mixer. That one is also for
    // the sounds the recorder makes, and Windows remembers it.
    assert_eq!(heard_by_windows(), [1.0]);
    page.ends();
}

/// What a program is told that asks for the sound devices of a computer without
/// any.
#[implement(IMMDeviceEnumerator)]
struct NoDevices;

const NOT_FOUND: HRESULT = HRESULT::from_win32(ERROR_NOT_FOUND.0);

impl IMMDeviceEnumerator_Impl for NoDevices_Impl {
    fn EnumAudioEndpoints(&self, _: EDataFlow, _: DEVICE_STATE) -> Result<IMMDeviceCollection> {
        Err(NOT_FOUND.into())
    }

    fn GetDefaultAudioEndpoint(&self, _: EDataFlow, _: ERole) -> Result<IMMDevice> {
        Err(NOT_FOUND.into())
    }

    fn GetDevice(&self, _: &PCWSTR) -> Result<IMMDevice> {
        Err(NOT_FOUND.into())
    }

    fn RegisterEndpointNotificationCallback(&self, _: Ref<IMMNotificationClient>) -> Result<()> {
        Ok(())
    }

    fn UnregisterEndpointNotificationCallback(&self, _: Ref<IMMNotificationClient>) -> Result<()> {
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        _: Ref<IUnknown>,
        kind: *const GUID,
        to: *mut *mut c_void,
    ) -> Result<()> {
        let devices: IMMDeviceEnumerator = NoDevices.into();
        unsafe { devices.query(kind, to) }.ok()
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// For as long as this is there, this program is told that there is no sound
/// device. The computer keeps the ones it has.
struct NoSound(u32);

impl NoSound {
    fn new() -> Self {
        let factory: IClassFactory = Factory.into();
        let (here, always) = (CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE);
        let token = unsafe { CoRegisterClassObject(&MMDeviceEnumerator, &factory, here, always) };
        Self(token.unwrap())
    }
}

impl Drop for NoSound {
    fn drop(&mut self) {
        let _ = unsafe { CoRevokeClassObject(self.0) };
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn a_clip_plays_on_a_computer_without_a_sound_device() {
    let parent = Parent::new();
    let file = parent.film(true);
    let _com = Com::start().unwrap();
    assert!(can_be_heard());
    let none = NoSound::new();
    assert!(!can_be_heard());
    for how in [How::Preview, How::Page { volume: 50 }] {
        let mut showing = parent.play(&file, how);
        showing.opens();
        if how != How::Preview {
            showing.player.seek(2000, 1);
            let at = showing.at(1);
            assert!((2000..2200).contains(&at), "{at}");
        }
        showing.ends();
    }
    drop(none);
    assert!(can_be_heard());
}
