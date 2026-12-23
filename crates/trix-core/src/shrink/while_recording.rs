//! What a recording loses while a clip is made smaller beside it, also when a
//! game takes all a graphics card has.
//!
//! Nothing of the screen is in it: the pictures and the game are made up. The
//! game and what makes the clip smaller are programs of their own, as they are
//! in real life. Both are this one, started for one of its tests.

use std::io::{BufRead as _, BufReader};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Query,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};
use windows::core::BOOL;

use super::{Clip, cards};
use crate::capture::lower_gpu_priority;
use crate::config::RateControl;
use crate::encode::convert::VideoConverter;
use crate::encode::h264::H264Encoder;
use crate::encode::mf::{RecorderSettings, create_device_manager, ensure_mf_started};

const SIZE: (u32, u32) = (1920, 1200);
const FPS: u32 = 60;

/// Another program, until this is dropped.
struct Beside {
    child: Child,
    /// Pictures it has made so far.
    made: Arc<AtomicU64>,
    file: PathBuf,
}

impl Beside {
    /// This program, for `test` on `card`. It is there once it is at work.
    fn start(test: &str, card: &str) -> Self {
        let name = format!("trix-while-recording-{}.mp4", std::process::id());
        let file = std::env::temp_dir().join(name);
        let behind = test == CLIP;
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([&format!("shrink::while_recording::{test}"), "--exact", "--ignored"])
            .arg("--nocapture")
            .env("TRIX_CARD", card)
            .env("TRIX_TO", &file)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(
                if behind { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }.0,
            )
            .spawn()
            .unwrap();
        let made = Arc::new(AtomicU64::new(0));
        let (out, count) = (child.stdout.take().unwrap(), Arc::clone(&made));
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let made = line.rsplit_once("made ").and_then(|(_, made)| made.parse().ok());
                count.store(made.unwrap_or(0), Ordering::Relaxed);
            }
        });
        let beside = Self { child, made, file };
        let began = Instant::now();
        while beside.made() == 0 {
            assert!(began.elapsed() < Duration::from_secs(20), "{test} does nothing on {card}");
            std::thread::sleep(Duration::from_millis(10));
        }
        beside
    }

    fn made(&self) -> u64 {
        self.made.load(Ordering::Relaxed)
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.file);
    }
}

const GAME: &str = "a_game";
const CLIP: &str = "a_clip_made_smaller_again_and_again";

/// The card with this in its name.
fn wanted_card() -> ID3D11Device {
    let wanted = std::env::var("TRIX_CARD").unwrap();
    cards().unwrap().find(|(card, _)| card.contains(&wanted)).unwrap().1
}

/// Tells the one who started this program how far it is.
struct Tell(Option<Instant>);

impl Tell {
    fn made(&mut self, pictures: u64) {
        if self.0.is_none_or(|last| last.elapsed() > Duration::from_millis(50)) {
            println!("made {pictures}");
            self.0 = Some(Instant::now());
        }
    }
}

#[test]
#[ignore = "runs until it is ended, for the last one in here"]
fn a_clip_made_smaller_again_and_again() {
    ensure_mf_started().unwrap();
    lower_gpu_priority();
    let device = wanted_card();
    let source = PathBuf::from(std::env::var_os("TRIX_TEST_CLIP").unwrap());
    let dest = PathBuf::from(std::env::var_os("TRIX_TO").unwrap());
    let clip = Clip::measure(&source).unwrap();
    let (mut tell, mut before) = (Tell(None), 0);
    loop {
        let mut report = |percent| tell.made(before + clip.pictures * u64::from(percent) / 100);
        clip.encode(&device, clip.picture, 6_000_000, &dest, &mut report).unwrap();
        before += clip.pictures;
    }
}

/// Copies large pictures for as long as it runs, about a hundred times a second
/// if nobody else wants the card. Two of its pictures always wait for it.
#[test]
#[ignore = "runs until it is ended, for the last one in here"]
fn a_game() {
    let device = wanted_card();
    let context = unsafe { device.GetImmediateContext() }.unwrap();
    let [from, to] = [0, 1].map(|_| picture(&device, (3840, 2160), None));
    let queries: [ID3D11Query; 2] = std::array::from_fn(|_| {
        let (desc, mut query) = (D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, None);
        unsafe { device.CreateQuery(&desc, Some(&mut query)) }.unwrap();
        query.unwrap()
    });
    let draw = |copies: u32, query: &ID3D11Query| unsafe {
        for _ in 0..copies {
            context.CopyResource(&to, &from);
        }
        context.End(query);
        context.Flush();
    };
    draw(20, &queries[0]);
    wait_for(&context, &queries[0]);
    let began = Instant::now();
    draw(200, &queries[0]);
    wait_for(&context, &queries[0]);
    let copies = (2.0 / began.elapsed().as_secs_f64()).ceil() as u32;

    draw(copies, &queries[1]);
    let (mut tell, mut made) = (Tell(None), 0);
    loop {
        for query in &queries {
            wait_for(&context, query);
            draw(copies, query);
            made += 1;
            tell.made(made);
        }
    }
}

fn wait_for(context: &ID3D11DeviceContext, query: &ID3D11Query) {
    let mut done = BOOL(0);
    while !done.as_bool() {
        let into = std::ptr::from_mut(&mut done).cast();
        unsafe { context.GetData(query, Some(into), size_of::<BOOL>() as u32, 0) }.unwrap();
        std::thread::yield_now();
    }
}

/// A picture as the screen gives them, with blocks of every colour if there is a
/// `seed`.
fn picture(device: &ID3D11Device, size: (u32, u32), seed: Option<u32>) -> ID3D11Texture2D {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let pixels: Vec<u32> = seed
        .iter()
        .flat_map(|seed| {
            (0..size.0 * size.1).map(move |n| {
                let block = (n % size.0 / 8) + (n / size.0 / 8) * 1009 + seed * 7919;
                block.wrapping_mul(0x9E37_79B9)
            })
        })
        .collect();
    let first = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: size.0 * 4,
        SysMemSlicePitch: 0,
    };
    let mut picture = None;
    let first = (!pixels.is_empty()).then_some(std::ptr::from_ref(&first));
    unsafe { device.CreateTexture2D(&desc, first, Some(&mut picture)) }.unwrap();
    picture.unwrap()
}

/// A recording of made-up pictures, taken as `ReplaySession::on_frame` does it.
struct Recording {
    pictures: Vec<ID3D11Texture2D>,
    converter: VideoConverter,
    encoder: H264Encoder,
    began: Instant,
    n: u32,
}

impl Recording {
    fn on(device: &ID3D11Device) -> Self {
        let (width, height) = SIZE;
        let settings = RecorderSettings {
            width,
            height,
            fps: FPS,
            bitrate_bps: 14_000_000,
            max_bitrate_bps: 21_000_000,
            rate_control: RateControl::PeakVbr,
            with_audio: false,
        };
        let manager = create_device_manager(device).unwrap();
        Self {
            pictures: (0..4).map(|seed| picture(device, SIZE, Some(seed))).collect(),
            converter: VideoConverter::new(device, width, height, FPS, 4).unwrap(),
            encoder: H264Encoder::new(device, &manager, &settings).unwrap(),
            began: Instant::now(),
            n: 0,
        }
    }

    /// Goes on for that long. How many pictures were lost, and how long the
    /// longest took.
    fn run(&mut self, lasts: Duration) -> (u32, Duration) {
        let (mut lost, mut longest) = (0, Duration::ZERO);
        let end = Instant::now() + lasts;
        while Instant::now() < end {
            let due = self.began + Duration::from_secs(u64::from(self.n)) / FPS;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let began = Instant::now();
            self.encoder.pump(&mut |_| ()).unwrap();
            let inside = self.encoder.frames_in - self.encoder.packets_out;
            let room = (inside as usize) < self.converter.pool_size() - 1;
            if self.encoder.ready_for_input() && room {
                let picture = &self.pictures[self.n as usize % self.pictures.len()];
                let lasts = 10_000_000 / i64::from(FPS);
                let nv12 = self.converter.convert(picture).unwrap();
                self.encoder.encode(nv12, i64::from(self.n) * lasts, lasts).unwrap();
            } else {
                lost += 1;
            }
            longest = longest.max(began.elapsed());
            self.n += 1;
        }
        (lost, longest)
    }
}

/// On every graphics card, with nothing beside it, with a clip that is made
/// smaller on each card, and all of that again with a game on the card of the
/// recording. `TRIX_SECONDS` each.
#[test]
#[ignore = "measures; set TRIX_TEST_CLIP"]
fn a_recording_beside_it_loses_nothing() {
    ensure_mf_started().unwrap();
    lower_gpu_priority();
    let seconds = std::env::var("TRIX_SECONDS").ok().and_then(|text| text.parse().ok());
    let watched = Duration::from_secs(seconds.unwrap_or(3));
    let cards: Vec<_> =
        cards().unwrap().filter(|(card, _)| !card.contains("Basic Render")).collect();
    let short = |card: &str| card.split(' ').next().unwrap().replace("(R)", "");
    let mut lost_without_a_game = 0;
    for (card, device) in &cards {
        for game in [false, true] {
            let game = game.then(|| Beside::start(GAME, card));
            for smaller_on in std::iter::once(None).chain(cards.iter().map(|(card, _)| Some(card)))
            {
                let clip = smaller_on.map(|card| Beside::start(CLIP, card));
                let mut recording = Recording::on(device);
                recording.run(Duration::from_secs(1));
                let made = |beside: &Option<Beside>| beside.as_ref().map_or(0, Beside::made);
                let before = (made(&game), made(&clip));
                let (lost, longest) = recording.run(watched);
                let a_second = |now: u64, before: u64| (now - before) / watched.as_secs();
                println!(
                    "recording on {:6} clip on {:6} lost {lost:3} of {}, longest {:5.1} ms, \
                     game {:4}/s, clip {:4}/s",
                    short(card),
                    smaller_on.map_or("-".to_string(), |card| short(card)),
                    watched.as_secs() * u64::from(FPS),
                    longest.as_secs_f64() * 1000.0,
                    a_second(made(&game), before.0),
                    a_second(made(&clip), before.1),
                );
                if game.is_none() {
                    lost_without_a_game += lost;
                }
            }
        }
    }
    assert_eq!(lost_without_a_game, 0);
}
