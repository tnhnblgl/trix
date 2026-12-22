//! Generates the two sounds Trix makes: when it saves a clip, and a screenshot.
//!
//! Run once; its output is committed. It exists so that the sounds in the repo have a
//! recipe: nobody has to wonder where a binary file came from or what licence it carries.
//!
//! Usage: cargo run -p trix-core --example make-sounds -- crates/trix-daemon/assets

use std::f64::consts::{PI, TAU};
use std::path::Path;

const RATE: u32 = 44_100;

/// E5 and B5, a fifth apart.
const LOW: f64 = 659.26;
const HIGH: f64 = 987.77;

/// What makes a tone sound like wood that is struck: how many times the pitch, how
/// strong, and how much of the time that the note itself lasts. A single sine would
/// sound like a test signal.
const WOOD: [(f64, f64, f64); 4] =
    [(1.0, 1.0, 1.0), (4.0, 0.22, 0.22), (9.2, 0.05, 0.08), (2.0, 0.06, 0.5)];

struct Note {
    pitch: f64,
    /// When it is struck, in seconds.
    at: f64,
    /// After so many seconds a third of it is left.
    lasts: f64,
    strength: f64,
}

/// 16-bit mono.
fn play(notes: &[Note], seconds: f64, loudness: f64) -> Vec<u8> {
    let rate = f64::from(RATE);
    let mut samples = vec![0.0; (seconds * rate) as usize];
    for note in notes {
        let struck = (note.at * rate) as usize;
        for (n, sample) in samples[struck..].iter_mut().enumerate() {
            let t = n as f64 / rate;
            // Loud from the first sample on would be heard as a click.
            let attack = 0.5 - 0.5 * (PI * (t / 0.002).min(1.0)).cos();
            let partials = WOOD.iter().map(|(times, strength, part)| {
                strength * (-t / (note.lasts * part)).exp() * (TAU * (note.pitch * times) * t).sin()
            });
            *sample += note.strength * attack * partials.sum::<f64>();
        }
    }
    // And so would an end that is cut off.
    let fade = (0.012 * rate) as usize;
    for (n, sample) in samples.iter_mut().rev().take(fade).enumerate() {
        *sample *= n as f64 / fade as f64;
    }
    let whole = samples.iter().map(|sample| (sample * loudness * f64::from(i16::MAX)).round());
    whole.flat_map(|sample| (sample as i16).to_le_bytes()).collect()
}

fn main() -> anyhow::Result<()> {
    let folder = std::env::args().nth(1);
    let folder = folder.ok_or_else(|| anyhow::anyhow!("usage: make-sounds <folder>"))?;

    let clip = [
        Note { pitch: LOW, at: 0.0, lasts: 0.085, strength: 0.8 },
        Note { pitch: HIGH, at: 0.095, lasts: 0.15, strength: 1.0 },
    ];
    // One note, and it is over sooner. Heard in a game, it must not be taken for a clip
    // that was saved.
    let shot = [Note { pitch: HIGH, at: 0.0, lasts: 0.055, strength: 1.0 }];

    // As loud as what they replace: -15.3 and -13.2 LUFS (ITU-R BS.1770) over the loudest
    // tenth of a second.
    let sounds = [
        ("clip.wav", play(&clip, 0.60, 0.316_786_232)),
        ("shot.wav", play(&shot, 0.24, 0.603_929_626)),
    ];
    for (name, pcm) in sounds {
        let file = Path::new(&folder).join(name);
        std::fs::write(&file, trix_core::sound::wav_from_pcm(&pcm, 1, RATE, 16))?;
        println!("wrote {} ({} bytes)", file.display(), 44 + pcm.len());
    }
    Ok(())
}
