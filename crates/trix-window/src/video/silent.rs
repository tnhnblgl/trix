//! A clip without its sound.
//!
//! The Media Engine opens the sound device even if it is told to be mute, and
//! where there is none it waits for one and shows nothing. So it must not find
//! a sound track: each one is passed off as a box that is free to use, which is
//! what an MP4 calls a part nobody has to read.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::windows::fs::FileExt as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{E_NOTIMPL, S_FALSE, S_OK, STG_E_ACCESSDENIED};
use windows::Win32::Media::MediaFoundation::{IMFByteStream, MFCreateMFByteStreamOnStream};
use windows::Win32::System::Com::{
    ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM,
    STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_SET,
};
use windows::core::{Error, HRESULT, Ref, Result, implement};

const FREE: [u8; 4] = *b"free";

/// The file stays open for as long as this is in use. It can be deleted
/// meanwhile.
pub fn open(file: &Path) -> Result<IMFByteStream> {
    let file = File::open(file)?;
    let length = file.metadata()?.len();
    let hidden = sound_tracks(&file, length)?;
    let stream: IStream = Silent { file, length, hidden, at: Mutex::new(0) }.into();
    unsafe { MFCreateMFByteStreamOnStream(&stream) }
}

/// A part of an MP4 file.
struct Part {
    /// Where its name is written.
    named: u64,
    inside: Range<u64>,
}

/// Where the names of its sound tracks are written. What cannot be read here is
/// left to Media Foundation, which has to explain it.
fn sound_tracks(file: &File, length: u64) -> io::Result<Vec<u64>> {
    let mut tracks = Vec::new();
    for movie in parts(file, &(0..length), b"moov")? {
        for track in parts(file, &movie.inside, b"trak")? {
            for media in parts(file, &track.inside, b"mdia")? {
                for handler in parts(file, &media.inside, b"hdlr")? {
                    let mut kind = [0; 4];
                    read(file, &mut kind, handler.inside.start + 8)?;
                    if kind == *b"soun" {
                        tracks.push(track.named);
                    }
                }
            }
        }
    }
    Ok(tracks)
}

fn parts(file: &File, within: &Range<u64>, name: &[u8; 4]) -> io::Result<Vec<Part>> {
    let (mut found, mut at) = (Vec::new(), within.start);
    while at + 8 <= within.end {
        let mut head = [0; 16];
        read(file, &mut head, at)?;
        let [a, b, c, d, e, f, g, h, ref large @ ..] = head;
        let (head, length) = match u32::from_be_bytes([a, b, c, d]) {
            0 => (8, within.end - at),
            1 => (16, u64::from_be_bytes(*large)),
            length => (8, u64::from(length)),
        };
        let Some(end) = at.checked_add(length).filter(|end| length >= head && *end <= within.end)
        else {
            break;
        };
        if [e, f, g, h] == *name {
            found.push(Part { named: at + 4, inside: at + head..end });
        }
        at = end;
    }
    Ok(found)
}

/// How much was there. The rest of `to` stays as it is.
fn read(file: &File, to: &mut [u8], at: u64) -> io::Result<usize> {
    let mut done = 0;
    while let Some(rest) = to.get_mut(done..)
        && !rest.is_empty()
    {
        match file.seek_read(rest, at + done as u64)? {
            0 => break,
            more => done += more,
        }
    }
    Ok(done)
}

#[implement(IStream)]
struct Silent {
    file: File,
    length: u64,
    hidden: Vec<u64>,
    at: Mutex<u64>,
}

impl Silent {
    fn read(&self, to: &mut [u8], at: u64) -> io::Result<usize> {
        let done = read(&self.file, to, at)?;
        for (number, byte) in to.iter_mut().take(done).enumerate() {
            let here = at + number as u64;
            let name = self.hidden.iter().find(|named| (**named..**named + 4).contains(&here));
            if let Some(named) = name {
                *byte = FREE[(here - named) as usize];
            }
        }
        Ok(done)
    }
}

impl ISequentialStream_Impl for Silent_Impl {
    fn Read(&self, to: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
        // Safety: as much as whoever is reading has made room for.
        let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), count as usize) };
        let done = match self.this.read(to, *at) {
            Ok(done) => done,
            Err(why) => return Error::from(why).code(),
        };
        *at += done as u64;
        if !read.is_null() {
            unsafe { *read = done as u32 };
        }
        if done == to.len() { S_OK } else { S_FALSE }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for Silent_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> Result<()> {
        let mut at = self.at.lock().unwrap_or_else(PoisonError::into_inner);
        *at = match from {
            // This one is not a distance and may be larger.
            STREAM_SEEK_SET => by as u64,
            STREAM_SEEK_CUR => at.saturating_add_signed(by),
            _ => self.length.saturating_add_signed(by),
        };
        if !now.is_null() {
            unsafe { *now = *at };
        }
        Ok(())
    }

    fn Stat(&self, about: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        let kind = STGTY_STREAM.0 as u32;
        let facts = STATSTG { r#type: kind, cbSize: self.length, ..Default::default() };
        unsafe { about.write(facts) };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }

    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &[u8; 4], inside: &[&[u8]]) -> Vec<u8> {
        let inside = inside.concat();
        let length = (inside.len() as u32 + 8).to_be_bytes();
        [&length, &name[..], &inside].concat()
    }

    fn track(kind: &[u8; 4]) -> Vec<u8> {
        let handler = part(b"hdlr", &[&[0; 8], kind, &[0; 12]]);
        part(b"trak", &[&part(b"tkhd", &[&[7; 84]]), &part(b"mdia", &[&handler])])
    }

    /// Reads a file made of these bytes, in pieces of this size.
    fn read_through(content: &[u8], piece: usize) -> Vec<u8> {
        let name = format!("trix-silent-{}-{piece}-{}", std::process::id(), content.len());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, content).unwrap();
        let file = File::open(&path).unwrap();
        let length = content.len() as u64;
        let hidden = sound_tracks(&file, length).unwrap();
        let silent = Silent { file, length, hidden, at: Mutex::new(0) };
        let mut all = Vec::new();
        let mut room = vec![0; piece];
        loop {
            match silent.read(&mut room, all.len() as u64).unwrap() {
                0 => break,
                done => all.extend_from_slice(&room[..done]),
            }
        }
        std::fs::remove_file(&path).unwrap();
        all
    }

    #[test]
    fn a_sound_track_is_passed_off_as_free_space() {
        let (head, data) = (part(b"ftyp", &[b"mp42"]), part(b"mdat", &[b"trak soun moov"]));
        let (picture, sound) = (track(b"vide"), track(b"soun"));
        let mut free = sound.clone();
        free[4..8].copy_from_slice(b"free");
        let movie =
            |second: &[u8]| part(b"moov", &[&part(b"mvhd", &[&[1; 100]]), &picture, second]);
        for (file, wanted) in [
            // As Media Foundation writes it, and the other way round.
            (
                [&head[..], &data, &movie(&sound)].concat(),
                [&head[..], &data, &movie(&free)].concat(),
            ),
            (
                [&head[..], &movie(&sound), &data].concat(),
                [&head[..], &movie(&free), &data].concat(),
            ),
            // Without one nothing is changed.
            ([&head[..], &movie(&picture)].concat(), [&head[..], &movie(&picture)].concat()),
        ] {
            for piece in [1, 3, 7, 4096] {
                assert_eq!(read_through(&file, piece), wanted, "in pieces of {piece}");
            }
        }
    }

    #[test]
    fn a_long_video_has_its_length_written_elsewhere() {
        let data = [&1u32.to_be_bytes()[..], b"mdat", &20u64.to_be_bytes(), b"long"].concat();
        let file = [&data[..], &part(b"moov", &[&track(b"soun")])].concat();
        let read = read_through(&file, 64);
        assert_eq!(&read[..20], &data[..]);
        assert_eq!(&read[32..36], b"free");
    }

    #[test]
    fn a_damaged_file_stays_as_it_is() {
        let good = part(b"moov", &[&track(b"soun")]);
        for file in [
            Vec::new(),
            b"not a video".to_vec(),
            good[..good.len() - 1].to_vec(),
            // A part that is shorter than its own head would never end.
            [&0u32.to_be_bytes()[..], b"free", &4u32.to_be_bytes(), b"moov", &[0; 40]].concat(),
            [&3u32.to_be_bytes()[..], b"moov", &[0; 40]].concat(),
            [&1u32.to_be_bytes()[..], b"moov", &u64::MAX.to_be_bytes(), &[0; 40]].concat(),
        ] {
            assert_eq!(read_through(&file, 16), file);
        }
    }
}
