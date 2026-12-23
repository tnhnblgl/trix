//! Makes a clip small enough for a place that takes only so much.
//!
//! The graphics card does the work: its decoder takes the pictures out, its
//! video processor scales them if they have to become smaller, and the encoder
//! the recorder uses makes a new video of them. The sound is copied as it is.
//!
//! Graphics drivers hang now and then, and nothing in here can end that. So this
//! belongs into a program somebody else can end.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use trix_proto::share::{Picture, smaller};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_GPU_PREFERENCE_MINIMUM_POWER, IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFSinkWriter,
    IMFSourceReader, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFCreateSourceReaderFromURL, MFMediaType_Video, MFSampleExtension_CleanPoint,
    MFVideoFormat_NV12,
};
use windows::core::{HSTRING, Interface};

use crate::config::RateControl;
use crate::encode::convert::VideoConverter;
use crate::encode::h264::{EncodedPacket, H264Encoder};
use crate::encode::mf::{RecorderSettings, create_device_manager};
use crate::export::{
    audio_stream, copy_stream, next_sample, open_compressed, open_sink, video_stream,
};

/// What became of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shrunk {
    pub bytes: u64,
    pub picture: Picture,
}

/// It cannot be made to fit and still be worth watching.
#[derive(Debug, thiserror::Error)]
#[error("the clip is too long for this limit")]
pub struct TooLong;

/// How often it is made again if it came out too large.
const TRIES: u32 = 3;

/// Writes `source` to `dest` again, with no more than `limit` bytes. `report`
/// hears how many percent are done.
pub fn shrink(
    source: &Path,
    dest: &Path,
    limit: u64,
    report: &mut dyn FnMut(u8),
) -> Result<Shrunk> {
    let clip = Clip::measure(source)?;
    let mut trouble = None;
    for (card, device) in cards()? {
        match shrink_on(&device, &clip, dest, limit, report) {
            Err(error) if !error.is::<TooLong>() => {
                tracing::warn!(card, error = %format!("{error:#}"), "this card cannot shrink it");
                trouble = Some(error);
            }
            done => return done,
        }
    }
    Err(trouble.unwrap_or_else(|| anyhow!("no graphics card to shrink a clip with")))
}

/// A device on each graphics card, the one that needs the least power first. A
/// game runs on the other one, and so does what records it. It takes two or
/// three times as long for that.
fn cards() -> Result<impl Iterator<Item = (String, ID3D11Device)>> {
    let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1() }.context("DXGI factory")?;
    let adapters = (0..).map_while(move |n| {
        unsafe {
            factory
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(n, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
        }
        .ok()
    });
    Ok(adapters.filter_map(|adapter| {
        let name = unsafe { adapter.GetDesc1() }.ok()?.Description;
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .ok()?;
        Some((String::from_utf16_lossy(&name[..end]), device?))
    }))
}

fn shrink_on(
    device: &ID3D11Device,
    clip: &Clip,
    dest: &Path,
    limit: u64,
    report: &mut dyn FnMut(u8),
) -> Result<Shrunk> {
    let plan = smaller(limit, clip.length_ms, clip.picture, clip.sound).ok_or(TooLong)?;
    let mut bits_per_second = plan.bits_per_second;
    for _ in 0..TRIES {
        clip.encode(device, plan.picture, bits_per_second, dest, report)?;
        let bytes = std::fs::metadata(dest).context("looking at the smaller clip")?.len();
        if bytes <= limit {
            return Ok(Shrunk { bytes, picture: plan.picture });
        }
        tracing::info!(bytes, limit, bits_per_second, "it came out too large");
        bits_per_second = with_less(bits_per_second, bytes, limit, clip.sound);
    }
    Err(TooLong.into())
}

/// As much less as it was too large, and a little to spare. The sound stays.
fn with_less(bits_per_second: u64, bytes: u64, limit: u64, sound: u64) -> u64 {
    let had = bytes.saturating_sub(sound).max(1);
    let may_have = (limit / 100 * 96).saturating_sub(sound);
    bits_per_second * may_have / had
}

/// A clip, and what has to be known of it.
struct Clip<'a> {
    file: &'a Path,
    picture: Picture,
    length_ms: u64,
    pictures: u64,
    /// In bytes.
    sound: u64,
}

impl<'a> Clip<'a> {
    fn measure(file: &'a Path) -> Result<Self> {
        let reader = open_compressed(file, true)?;
        let (size, rate) = unsafe {
            let of = reader
                .GetNativeMediaType(video_stream(), 0)
                .context("this clip has no video track")?;
            let size = of.GetUINT64(&MF_MT_FRAME_SIZE).context("the size of its picture")?;
            (size, of.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0))
        };
        let (frames, seconds) = (rate >> 32, rate & 0xffff_ffff);
        let fps = (frames + seconds / 2).checked_div(seconds).unwrap_or(60).clamp(1, 1000);

        let (mut pictures, mut end) = (0, 0);
        while let Some(sample) = next_sample(&reader, video_stream(), file, "video")? {
            pictures += 1;
            end = end.max(when(&sample).0 + when(&sample).1);
        }
        let mut sound = 0;
        if unsafe { reader.GetNativeMediaType(audio_stream(), 0) }.is_ok() {
            while let Some(sample) = next_sample(&reader, audio_stream(), file, "audio")? {
                sound += u64::from(unsafe { sample.GetTotalLength() }.unwrap_or(0));
            }
        }
        Ok(Self {
            file,
            picture: Picture {
                width: (size >> 32) as u32,
                height: (size & 0xffff_ffff) as u32,
                fps: fps as u32,
            },
            length_ms: (end.max(0) / 10_000) as u64,
            pictures,
            sound,
        })
    }

    /// One new video of it, in this size and with about that many bits.
    fn encode(
        &self,
        device: &ID3D11Device,
        picture: Picture,
        bits_per_second: u64,
        dest: &Path,
        report: &mut dyn FnMut(u8),
    ) -> Result<()> {
        let bits_per_second = u32::try_from(bits_per_second).unwrap_or(u32::MAX);
        let settings = RecorderSettings {
            width: picture.width,
            height: picture.height,
            fps: picture.fps,
            bitrate_bps: bits_per_second,
            max_bitrate_bps: bits_per_second.saturating_mul(PEAK_PERCENT) / 100,
            rate_control: RateControl::PeakVbr,
            with_audio: false,
        };
        let manager = create_device_manager(device)?;
        let reader = open_decoded(self.file, &manager)?;
        let from = (self.picture.width, self.picture.height);
        let to = (picture.width, picture.height);
        let mut converter = VideoConverter::rescaling(device, from, to, picture.fps, POOL)?;
        let keyframes = picture.fps * SECONDS_BETWEEN_KEYFRAMES;
        let mut encoder = H264Encoder::with_keyframes(device, &manager, &settings, keyframes)?;

        let mut out = Out::None;
        let mut packets = Vec::new();
        let mut said = None;
        while let Some(sample) = next_sample(&reader, video_stream(), self.file, "video")? {
            wait_for_room(&mut encoder, &mut packets)?;
            let (texture, slice) = picture_of(&sample)?;
            let (at, lasts) = when(&sample);
            encoder.encode(converter.convert_slice(&texture, slice)?, at, lasts)?;
            // It is one of a few the decoder has.
            drop((texture, sample));
            out.write(&encoder, &mut packets, self.file, dest)?;

            let percent = (encoder.frames_in * 100 / self.pictures.max(1)).min(100) as u8;
            if said.replace(percent) != Some(percent) {
                report(percent);
            }
        }
        if !encoder.finish(&mut |packet| packets.push(packet)) {
            bail!("the encoder kept {} pictures", encoder.frames_in - encoder.packets_out);
        }
        out.write(&encoder, &mut packets, self.file, dest)?;
        out.finish(self.file)
    }
}

/// The best scenes of a video get this much of its average.
const PEAK_PERCENT: u32 = 150;

/// The encoder has to start afresh at each, which takes bits from the pictures
/// between them. A player can only jump to one. Not every encoder listens.
const SECONDS_BETWEEN_KEYFRAMES: u32 = 4;

/// Pictures that are on their way through the encoder.
const POOL: usize = 8;

/// How long a card may take for one picture. Longer than this it has stopped.
const LONGEST_PICTURE: Duration = Duration::from_secs(10);

fn wait_for_room(encoder: &mut H264Encoder, packets: &mut Vec<EncodedPacket>) -> Result<()> {
    let began = Instant::now();
    loop {
        encoder.pump(&mut |packet| packets.push(packet))?;
        let inside = encoder.frames_in.saturating_sub(encoder.packets_out);
        if encoder.ready_for_input() && (inside as usize) < POOL - 1 {
            return Ok(());
        }
        if began.elapsed() > LONGEST_PICTURE {
            bail!("the encoder does not take pictures any more");
        }
        std::thread::sleep(Duration::from_micros(300));
    }
}

/// Opens `source` so that its pictures come out as textures of `manager`'s card.
fn open_decoded(source: &Path, manager: &IMFDXGIDeviceManager) -> Result<IMFSourceReader> {
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.context("no attributes")?;
        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)?;
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(source), Some(&attrs))
            .with_context(|| format!("Windows could not open {}", source.display()))?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(video_stream(), true).context("selecting the video stream")?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader
            .SetCurrentMediaType(video_stream(), None, &wanted)
            .context("no decoder for this clip")?;
        Ok(reader)
    }
}

/// Where the picture of a decoded sample is.
fn picture_of(sample: &IMFSample) -> Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let buffer: IMFDXGIBuffer = sample
            .GetBufferByIndex(0)?
            .cast()
            .context("the graphics card does not decode this clip")?;
        let mut texture = std::ptr::null_mut();
        buffer.GetResource(&ID3D11Texture2D::IID, &mut texture).context("the picture")?;
        Ok((ID3D11Texture2D::from_raw(texture), buffer.GetSubresourceIndex()?))
    }
}

/// From when, and how long, in 100 ns.
fn when(sample: &IMFSample) -> (i64, i64) {
    unsafe { (sample.GetSampleTime().unwrap_or(0), sample.GetSampleDuration().unwrap_or(0)) }
}

/// The new file. It can only be begun with the first packet, which has what a
/// player has to know about all others.
enum Out {
    None,
    Open { writer: IMFSinkWriter, video: u32, sound: Option<(IMFSourceReader, u32)> },
}

impl Out {
    fn write(
        &mut self,
        encoder: &H264Encoder,
        packets: &mut Vec<EncodedPacket>,
        source: &Path,
        dest: &Path,
    ) -> Result<()> {
        for packet in packets.drain(..) {
            if matches!(self, Self::None) {
                *self = Self::open(&encoder.mux_input_type(Some(&packet.data))?, source, dest)?;
            }
            let Self::Open { writer, video, .. } = self else { continue };
            unsafe {
                writer.WriteSample(*video, &sample_of(&packet)?).context("writing the video")?;
            }
        }
        Ok(())
    }

    fn open(video_type: &IMFMediaType, source: &Path, dest: &Path) -> Result<Self> {
        let reader = open_sound(source)?;
        let sound_type = unsafe { reader.GetNativeMediaType(audio_stream(), 0) }.ok();
        let (writer, video, sound) = open_sink(dest, video_type, sound_type.as_ref())?;
        Ok(Self::Open { writer, video, sound: sound.map(|stream| (reader, stream)) })
    }

    fn finish(self, source: &Path) -> Result<()> {
        let Self::Open { writer, sound, .. } = self else { bail!("this clip has no pictures") };
        if let Some((reader, stream)) = sound {
            let (from, to) = (0, i64::MAX);
            copy_stream(&reader, &writer, audio_stream(), stream, from, to, source, "audio")?;
        }
        unsafe { writer.Finalize().context("ending the smaller clip") }
    }
}

/// Opens `source` for the sound in it, if there is any. Were the video selected
/// too, Windows would keep all of it in memory until somebody reads it.
fn open_sound(source: &Path) -> Result<IMFSourceReader> {
    let reader = open_compressed(source, true)?;
    unsafe { reader.SetStreamSelection(video_stream(), false) }.context("leaving the video out")?;
    Ok(reader)
}

fn sample_of(packet: &EncodedPacket) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(packet.data.len() as u32)?;
        let mut into = std::ptr::null_mut();
        buffer.Lock(&mut into, None, None)?;
        std::ptr::copy_nonoverlapping(packet.data.as_ptr(), into, packet.data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(packet.data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(packet.pts_100ns)?;
        sample.SetSampleDuration(packet.duration_100ns)?;
        if packet.keyframe {
            sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
        }
        Ok(sample)
    }
}

#[cfg(test)]
mod while_recording;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_STAGING, ID3D11DeviceContext,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};

    use super::*;

    #[test]
    fn the_next_one_has_as_much_less_as_the_last_was_too_large() {
        // 1100 of 1000, 100 of them sound: 1000 for the picture, where 860 may be.
        assert_eq!(with_less(5_000_000, 1100, 1000, 100), 4_300_000);
        // Without a picture there is nothing to divide by.
        assert_eq!(with_less(5_000_000, 100, 1000, 100), 5_000_000 * 860);
    }

    fn test_clip() -> PathBuf {
        PathBuf::from(std::env::var_os("TRIX_TEST_CLIP").expect("set TRIX_TEST_CLIP"))
    }

    fn setting(name: &str, usual: u64) -> u64 {
        std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(usual)
    }

    /// A place for a file, which goes with it.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let clip = test_clip();
            let clip = clip.file_stem().unwrap().to_string_lossy().into_owned();
            let name = format!("trix-shrink-{name}-{clip}-{}.mp4", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// The graphics cards with `TRIX_CARD` in their name, or all if not set.
    fn wanted_cards() -> impl Iterator<Item = (String, ID3D11Device)> {
        let wanted = std::env::var("TRIX_CARD").unwrap_or_default();
        cards().unwrap().filter(move |(card, _)| card.contains(&wanted))
    }

    /// Everything design §11 wants of a clip that was made smaller, on every
    /// graphics card of this computer, `TRIX_TIMES` times (once if not set).
    #[test]
    #[ignore = "needs a real clip; set TRIX_TEST_CLIP"]
    fn a_real_clip_comes_out_whole_and_small_enough() {
        crate::encode::mf::ensure_mf_started().unwrap();
        let source = test_clip();
        let limit = setting("TRIX_LIMIT_MIB", 20) * 1024 * 1024;
        let clip = Clip::measure(&source).unwrap();
        println!("{:?}, {} ms, {} pictures", clip.picture, clip.length_ms, clip.pictures);
        let mut cards_that_did = 0;
        for (card, device) in wanted_cards() {
            let dest = Place::new("whole");
            let mut longest = Duration::ZERO;
            for _ in 0..setting("TRIX_TIMES", 1) {
                let (began, mut heard) = (Instant::now(), Vec::new());
                let done =
                    shrink_on(&device, &clip, &dest.0, limit, &mut |percent| heard.push(percent));
                let done = match done {
                    Ok(done) => done,
                    // The one that draws in software, for computers without a card.
                    Err(error) if error.is::<crate::blocked::Blocked>() => {
                        println!("{card}: {error:#}");
                        break;
                    }
                    Err(error) => panic!("{card}: {error:#}"),
                };
                let took = began.elapsed();
                let of_limit = done.bytes as f64 / limit as f64 * 100.0;
                if longest.is_zero() {
                    println!("{card}: {:?}, {of_limit:.1} % of it, {took:.2?}", done.picture);
                }
                longest = longest.max(took);
                assert!(done.bytes <= limit);
                assert_eq!(heard.last(), Some(&100));

                let made = Clip::measure(&dest.0).unwrap();
                assert_eq!(made.picture, done.picture);
                assert_eq!(made.pictures, clip.pictures);
                assert_eq!(made.sound, clip.sound);
                assert!(made.length_ms.abs_diff(clip.length_ms) <= 1);
            }
            if !longest.is_zero() {
                println!("{card}: the longest took {longest:.2?}");
                cards_that_did += 1;
            }
        }
        assert!(cards_that_did > 0, "this test needs a hardware encoder");
    }

    /// The brightness of one picture, line after line.
    struct Bright {
        reader: IMFSourceReader,
        converter: VideoConverter,
        readable: ID3D11Texture2D,
        context: ID3D11DeviceContext,
        size: (u32, u32),
        file: PathBuf,
    }

    impl Bright {
        /// Of the pictures of `file`, all of them `size` large, the way a player
        /// shows a small video on the whole screen.
        fn of(file: &Path, device: &ID3D11Device, size: (u32, u32)) -> Result<Self> {
            let own = Clip::measure(file)?.picture;
            let manager = create_device_manager(device)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut readable = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut readable)) }?;
            Ok(Self {
                reader: open_decoded(file, &manager)?,
                converter: VideoConverter::rescaling(
                    device,
                    (own.width, own.height),
                    size,
                    own.fps,
                    2,
                )?,
                readable: readable.context("no texture")?,
                context: unsafe { device.GetImmediateContext() }?,
                size,
                file: file.to_path_buf(),
            })
        }

        /// The next picture, after leaving out `skip`.
        fn next(&mut self, skip: u32) -> Result<Option<Vec<u8>>> {
            for _ in 0..skip {
                if next_sample(&self.reader, video_stream(), &self.file, "video")?.is_none() {
                    return Ok(None);
                }
            }
            let Some(sample) = next_sample(&self.reader, video_stream(), &self.file, "video")?
            else {
                return Ok(None);
            };
            let (texture, slice) = picture_of(&sample)?;
            let picture = self.converter.convert_slice(&texture, slice)?;
            let (width, height) = (self.size.0 as usize, self.size.1 as usize);
            let mut bright = Vec::with_capacity(width * height);
            unsafe {
                self.context.CopyResource(&self.readable, picture);
                let mut at = D3D11_MAPPED_SUBRESOURCE::default();
                self.context.Map(&self.readable, 0, D3D11_MAP_READ, 0, Some(&mut at))?;
                for line in 0..height {
                    let from = at.pData.cast::<u8>().add(line * at.RowPitch as usize);
                    bright.extend_from_slice(std::slice::from_raw_parts(from, width));
                }
                self.context.Unmap(&self.readable, 0);
            }
            Ok(Some(bright))
        }
    }

    /// How alike two pictures are: the noise in dB, and SSIM over blocks of 8,
    /// which is closer to what an eye sees. 1 is the same picture.
    fn alike(one: &[u8], other: &[u8], width: usize) -> (f64, f64) {
        let apart: u64 = one.iter().zip(other).map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2)).sum();
        let noise = 10.0 * (255.0f64.powi(2) * one.len() as f64 / (apart.max(1) as f64)).log10();
        let (mut sum, mut blocks) = (0.0, 0.0);
        for top in (0..one.len() / width - 7).step_by(8) {
            for left in (0..width - 7).step_by(8) {
                let (mut a, mut b, mut aa, mut bb, mut ab) = (0u32, 0u32, 0u32, 0u32, 0u32);
                for line in top..top + 8 {
                    let from = line * width + left;
                    for (x, y) in one[from..from + 8].iter().zip(&other[from..from + 8]) {
                        let (x, y) = (u32::from(*x), u32::from(*y));
                        (a, b, aa, bb, ab) = (a + x, b + y, aa + x * x, bb + y * y, ab + x * y);
                    }
                }
                let [a, b, aa, bb, ab] = [a, b, aa, bb, ab].map(|sum| f64::from(sum) / 64.0);
                let (va, vb, vab) = (aa - a * a, bb - b * b, ab - a * b);
                let (c1, c2) = (6.5025, 58.5225);
                sum +=
                    (2.0 * a * b + c1) * (2.0 * vab + c2) / ((a * a + b * b + c1) * (va + vb + c2));
                blocks += 1.0;
            }
        }
        (noise, sum / blocks)
    }

    /// How much a clip loses at `TRIX_MBIT` in `TRIX_LINES` lines each, shown as
    /// large as it was. It is where the numbers in `trix_proto::share::smaller`
    /// come from. Build it optimised, or it takes minutes.
    #[test]
    #[ignore = "measures; set TRIX_TEST_CLIP"]
    fn how_much_is_lost() {
        crate::encode::mf::ensure_mf_started().unwrap();
        let source = test_clip();
        let clip = Clip::measure(&source).unwrap();
        let list = |name: &str| -> Vec<f64> {
            let text = std::env::var(name).unwrap_or_default();
            text.split(' ').filter_map(|part| part.parse().ok()).collect()
        };
        let size = (clip.picture.width, clip.picture.height);
        for (card, device) in wanted_cards().filter(|(card, _)| !card.contains("Basic Render")) {
            for lines in list("TRIX_LINES") {
                for mbit in list("TRIX_MBIT") {
                    let lines = lines as u32;
                    let picture = Picture {
                        width: ((size.0 * lines + size.1 / 2) / size.1) & !1,
                        height: lines,
                        ..clip.picture
                    };
                    let dest = Place::new("lost");
                    let began = Instant::now();
                    let bits = (mbit * 1e6) as u64;
                    clip.encode(&device, picture, bits, &dest.0, &mut |_| ()).unwrap();
                    let took = began.elapsed();
                    let bytes = std::fs::metadata(&dest.0).unwrap().len() - clip.sound;
                    let real = bytes as f64 * 8.0 / clip.length_ms as f64 / 1000.0;

                    let mut before = Bright::of(&source, &device, size).unwrap();
                    let mut after = Bright::of(&dest.0, &device, size).unwrap();
                    let (mut noise, mut same, mut worst, mut n) = (0.0, 0.0, 1.0f64, 0.0);
                    let skip = setting("TRIX_SKIP", 19) as u32;
                    while let (Some(one), Some(other)) =
                        (before.next(skip).unwrap(), after.next(skip).unwrap())
                    {
                        let (db, ssim) = alike(&one, &other, size.0 as usize);
                        (noise, same, worst, n) =
                            (noise + db, same + ssim, worst.min(ssim), n + 1.0);
                    }
                    println!(
                        "{} {lines} lines, {mbit:.1} asked, {real:.2} Mbit/s ({:+.1} %): \
                         {:.2} dB, {:.4}, worst {worst:.4}, {} keyframes, {took:.1?}",
                        card.split(' ').next().unwrap(),
                        (real / mbit - 1.0) * 100.0,
                        noise / n,
                        same / n,
                        crate::export::keyframes(&dest.0).unwrap().len(),
                    );
                }
            }
        }
    }
}
