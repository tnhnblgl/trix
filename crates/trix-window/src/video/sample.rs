//! Clips nobody has recorded, for the tests and for the gates in `scripts`:
//! sunsets, each in colours of its own, with a sun that moves.

use std::path::Path;

use image::RgbImage;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, IMFSample, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_VERSION,
    MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Audio, MFMediaType_Video, MFSTARTUP_FULL, MFShutdown,
    MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
};
use windows::core::{Error, GUID, HSTRING, Result};

/// H.264 in an MP4, like the recorder's own.
#[derive(Debug, Clone, Copy)]
pub struct Film {
    pub size: (u32, u32),
    pub rate: u32,
    pub seconds: u32,
    /// In a second.
    pub bits: u32,
    /// With an audio track. There is nothing to hear on it: tests are quiet.
    pub sound: bool,
}

/// Writes a video of sunset `number`.
pub fn film(file: &Path, film: Film, number: usize) -> Result<()> {
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let written = encode(file, film, number);
        MFShutdown()?;
        written
    }
}

/// Writes its first picture, as large as the recorder's own.
pub fn thumbnail(file: &Path, number: usize) {
    picture(file, (640, 400), number);
}

pub fn picture(file: &Path, (width, height): (u32, u32), number: usize) {
    let sunset = Sunset::new((width, height), number);
    let picture = RgbImage::from_fn(width, height, |x, y| {
        let [blue, green, red, _] = sunset.colour(x, y, 0.0);
        image::Rgb([red, green, blue])
    });
    picture.save(file).unwrap();
}

struct Sunset {
    size: (u32, u32),
    turn: f32,
    sky: [f32; 3],
}

impl Sunset {
    fn new(size: (u32, u32), number: usize) -> Self {
        let turn = number as f32 * 2.4;
        let wave = |shift: f32| 0.5 + 0.5 * (turn + shift).sin();
        Self { size, turn, sky: [wave(4.2), wave(2.1), wave(0.0)] }
    }

    /// Where the sun is, in heights of the picture. `time` runs from 0 to 1.
    fn sun(&self, time: f32) -> (f32, f32) {
        let shape = self.size.0 as f32 / self.size.1 as f32;
        ((0.7 - 0.4 * time) * shape, 0.35 - 0.1 * (time * std::f32::consts::PI).sin())
    }

    /// One pixel, blue first.
    fn colour(&self, x: u32, y: u32, time: f32) -> [u8; 4] {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let (sun, down) = (self.sun(time), y as f32 / height);
        let hills = 0.62 + 0.06 * (x as f32 / width * 9.0 + self.turn).sin();
        let away = (x as f32 / height - sun.0).hypot(down - sun.1);
        let light = match (down > hills, away < SUN) {
            (true, _) => 0.12,
            (_, true) => 1.6,
            _ => 1.0 - 0.55 * down,
        };
        let part = |sky: f32| ((0.25 + 0.7 * sky) * light * 255.0).min(255.0) as u8;
        [part(self.sky[0]), part(self.sky[1]), part(self.sky[2]), 255]
    }

    /// Paints what is different from the picture before: the sun and what it
    /// has left behind.
    fn go_on(&self, picture: &mut [[u8; 4]], time: f32) {
        let (width, height) = self.size;
        let sun = self.sun(time);
        let near = |middle: f32, end: u32| {
            let pixel = |place: f32| (place * height as f32).max(0.0) as u32;
            pixel(middle - 2.0 * SUN).min(end)..pixel(middle + 2.0 * SUN).min(end)
        };
        for y in near(sun.1, height) {
            for x in near(sun.0, width) {
                picture[(y * width + x) as usize] = self.colour(x, y, time);
            }
        }
    }
}

/// How far the sun reaches, in heights of the picture.
const SUN: f32 = 0.12;

unsafe fn encode(file: &Path, film: Film, number: usize) -> Result<()> {
    let (width, height) = film.size;
    let sunset = Sunset::new(film.size, number);
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let mut picture: Vec<[u8; 4]> = pixels.map(|(x, y)| sunset.colour(x, y, 0.0)).collect();
    unsafe {
        let name = HSTRING::from(file.as_os_str());
        let writer = MFCreateSinkWriterFromURL(&name, None, None)?;
        let coded = kind(&MFVideoFormat_H264, film)?;
        coded.SetUINT32(&MF_MT_AVG_BITRATE, film.bits)?;
        let stream = writer.AddStream(&coded)?;
        let plain = kind(&MFVideoFormat_RGB32, film)?;
        // From the top down.
        plain.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
        writer.SetInputMediaType(stream, &plain, None)?;
        let mut sound = None;
        if film.sound {
            let stream = writer.AddStream(&noise(&MFAudioFormat_AAC, 24_000)?)?;
            let plain = noise(&MFAudioFormat_PCM, SECOND_OF_SOUND)?;
            plain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            writer.SetInputMediaType(stream, &plain, None)?;
            sound = Some(stream);
        }
        writer.BeginWriting()?;

        let frames = film.seconds * film.rate;
        let length = SECOND / i64::from(film.rate);
        for frame in 0..frames {
            if let Some(stream) = sound
                && frame % film.rate == 0
            {
                let silence = [0; SECOND_OF_SOUND as usize];
                let second = i64::from(frame / film.rate);
                writer.WriteSample(stream, &sample(&silence, second * SECOND, SECOND)?)?;
            }
            sunset.go_on(&mut picture, frame as f32 / frames as f32);
            let start = i64::from(frame) * length;
            writer.WriteSample(stream, &sample(picture.as_flattened(), start, length)?)?;
        }
        writer.Finalize()
    }
}

/// As Media Foundation counts.
const SECOND: i64 = 10_000_000;
/// In bytes: 48 000 times two channels of 16 bits.
const SECOND_OF_SOUND: u32 = 48_000 * 4;

unsafe fn sample(content: &[u8], start: i64, length: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(content.len() as u32)?;
        let mut bytes = std::ptr::null_mut();
        buffer.Lock(&mut bytes, None, None)?;
        std::slice::from_raw_parts_mut(bytes, content.len()).copy_from_slice(content);
        buffer.Unlock()?;
        buffer.SetCurrentLength(content.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(start)?;
        sample.SetSampleDuration(length)?;
        Ok(sample)
    }
}

unsafe fn noise(format: &GUID, bytes_a_second: u32) -> Result<IMFMediaType> {
    unsafe {
        let audio = MFCreateMediaType()?;
        audio.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        audio.SetGUID(&MF_MT_SUBTYPE, format)?;
        audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        audio.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
        audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        audio.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_a_second)?;
        Ok(audio)
    }
}

unsafe fn kind(format: &GUID, film: Film) -> Result<IMFMediaType> {
    let pair = |one: u32, two: u32| u64::from(one) << 32 | u64::from(two);
    unsafe {
        let video = MFCreateMediaType().map_err(|_| Error::from_hresult(E_FAIL))?;
        video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        video.SetGUID(&MF_MT_SUBTYPE, format)?;
        video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        video.SetUINT64(&MF_MT_FRAME_SIZE, pair(film.size.0, film.size.1))?;
        video.SetUINT64(&MF_MT_FRAME_RATE, pair(film.rate, 1))?;
        video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        Ok(video)
    }
}

/// `scripts/sample-library.ps1` makes clips and screenshots of them.
#[test]
#[ignore = "writes files for the scripts"]
fn samples() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/samples");
    std::fs::create_dir_all(&folder).unwrap();
    let size = (1920, 1200);
    let like_a_game = Film { size, rate: 60, seconds: 4, bits: 20_000_000, sound: true };
    let write = |name: &str, what: Film, number: usize| {
        film(&folder.join(format!("{name}.mp4")), what, number).unwrap();
        thumbnail(&folder.join(format!("{name}.jpg")), number);
    };
    for number in 0..6 {
        write(&number.to_string(), like_a_game, number);
        picture(&folder.join(format!("shot-{number}.jpg")), size, number);
    }
    // For who has to look at one for longer.
    write("long", Film { seconds: 30, ..like_a_game }, 0);
}
