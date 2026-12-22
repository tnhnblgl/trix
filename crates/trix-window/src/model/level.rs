//! How loud the microphone is right now, and what to say about it.

use serde::Deserialize;

/// What the recorder hears at this moment.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Level {
    active: bool,
    /// Between 0 and 1. The recorder writes nothing for what is no number.
    peak: Option<f64>,
    /// What has been changed since the recording began, if it concerns the
    /// microphone.
    #[serde(default)]
    requires_rearm: Vec<String>,
}

/// What stands beside the level when it is asked for.
#[derive(Debug, Clone, Copy)]
pub struct Around<'a> {
    pub connected: bool,
    /// Whether anything is being recorded. Otherwise the microphone is closed.
    pub recording: bool,
    pub volume: u32,
    pub level: Option<&'a Level>,
    /// The recorder could not say.
    pub failed: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meter {
    /// How much of it is lit, from 0 to 1.
    pub part: f32,
    /// "-12 dB", or nothing while there is nothing to read.
    pub reading: String,
    pub too_loud: bool,
    pub says: &'static str,
}

/// The quietest the meter shows, in decibels below the loudest there is.
const DEPTH: f64 = 60.;

pub fn meter(around: Around) -> Meter {
    let idle = |says| Meter { says, ..Meter::default() };
    if !around.connected {
        return idle("The recorder isn't answering.");
    }
    if !around.recording {
        return idle("Trix isn't recording, so the microphone is closed.");
    }
    // The recording is about to start anew. Until then this is the level of the
    // microphone before.
    if around.level.is_some_and(|level| !level.requires_rearm.is_empty()) {
        return idle("Changing over…");
    }
    if around.volume == 0 {
        return idle("Microphone is off.");
    }
    if around.failed {
        return idle("Input level unavailable. Refresh to retry.");
    }
    let Some(level) = around.level else { return idle("Listening…") };
    if !level.active {
        return idle("Microphone unavailable. Check the device and Windows microphone access.");
    }
    let peak = level.peak.filter(|peak| peak.is_finite()).unwrap_or(0.).clamp(0., 1.);
    let decibels = 20. * peak.log10();
    let too_loud = peak >= 0.999;
    Meter {
        part: ((decibels + DEPTH) / DEPTH).clamp(0., 1.) as f32,
        reading: if peak > 0. { format!("{decibels:.0} dB") } else { "Silent".to_string() },
        too_loud,
        says: match peak {
            _ if too_loud => "Too loud. Turn it down.",
            peak if peak > 0.001 => "Input detected.",
            _ => "No signal. Try speaking.",
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn level(value: Value) -> Level {
        serde_json::from_value(value).unwrap()
    }

    fn at(peak: f64) -> Meter {
        let level = level(json!({ "active": true, "peak": peak, "requires_rearm": [] }));
        meter(live(Some(&level)))
    }

    fn live(level: Option<&Level>) -> Around<'_> {
        Around { connected: true, recording: true, volume: 100, level, failed: false }
    }

    #[test]
    fn half_as_loud_is_six_decibels_less() {
        let half = at(0.5);
        assert_eq!(half.reading, "-6 dB");
        assert!((half.part - 0.9).abs() < 0.001, "{}", half.part);
        assert_eq!((half.says, half.too_loud), ("Input detected.", false));
        assert_eq!(at(1.).reading, "0 dB");
        assert_eq!(at(0.0001).part, 0., "below the meter");
    }

    #[test]
    fn what_is_wrong_with_it_is_said() {
        let loud = at(1.);
        assert!(loud.too_loud && loud.says.contains("Too loud"));
        let silent = at(0.);
        assert_eq!((silent.part, silent.reading.as_str()), (0., "Silent"));
        assert!(silent.says.contains("No signal"));

        let gone = level(json!({ "active": false, "peak": 1.0 }));
        assert!(meter(live(Some(&gone))).says.contains("unavailable"));
        // What is no number is written as nothing.
        let strange = level(json!({ "active": true, "peak": null }));
        assert_eq!(meter(live(Some(&strange))).part, 0.);
    }

    /// A reading that belongs to nothing would be taken for the microphone's.
    #[test]
    fn nothing_moves_while_there_is_nothing_to_hear() {
        let loud = level(json!({ "active": true, "peak": 1.0 }));
        let other = level(json!({ "active": true, "peak": 1.0, "requires_rearm": ["mic_device"] }));
        let live = live(Some(&loud));
        for (around, says) in [
            (Around { connected: false, ..live }, "isn't answering"),
            (Around { recording: false, ..live }, "isn't recording"),
            (Around { level: Some(&other), volume: 0, ..live }, "Changing over"),
            (Around { volume: 0, ..live }, "off"),
            (Around { failed: true, ..live }, "Refresh"),
            (Around { level: None, ..live }, "Listening"),
        ] {
            let meter = meter(around);
            assert_eq!((meter.part, meter.reading.as_str()), (0., ""), "{says}");
            assert!(meter.says.contains(says), "{} is not {says}", meter.says);
        }
    }
}
