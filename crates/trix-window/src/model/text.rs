//! Lengths, sizes and names as they are written on the screen.

use std::ops::Range;

use trix_proto::{ClipMeta, ShotMeta};

use super::time::{Hours, Made};

/// Words of which some matter more than the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marked {
    pub text: String,
    /// Which ones.
    pub strong: Vec<Range<usize>>,
}

impl Marked {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), strong: Vec::new() }
    }

    pub fn and(mut self, text: &str) -> Self {
        self.text.push_str(text);
        self
    }

    pub fn strong(mut self, text: &str) -> Self {
        let start = self.text.len();
        self.text.push_str(text);
        self.strong.push(start..self.text.len());
        self
    }
}

/// "0:15", as a player shows it.
pub fn duration(ms: u64) -> String {
    let seconds = ms.saturating_add(500) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// "18.4 MB", in the unit a person would use. Here and elsewhere no line ends between a
/// number and its unit.
pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes}\u{a0}B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut units = ["KB", "MB", "GB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    for larger in units {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = larger;
    }
    format!("{value:.1}\u{a0}{unit}")
}

/// "1 clip", "5 clips".
pub fn clips(count: usize) -> String {
    format!("{count} {}", if count == 1 { "clip" } else { "clips" })
}

/// "1 screenshot", "5 screenshots".
pub fn shots(count: usize) -> String {
    format!("{count} {}", if count == 1 { "screenshot" } else { "screenshots" })
}

/// "0:15 · 1920×1200 · 60 fps · 18.4 MB", without what the recorder does not
/// know about a clip it only found in the folder.
pub fn details(clip: &ClipMeta) -> String {
    let length = (clip.duration_ms > 0).then(|| duration(clip.duration_ms));
    let parts = [length, video(clip), Some(size(clip.bytes))];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "1920×1200 · 60 fps", as far as it is known.
pub fn video(clip: &ClipMeta) -> Option<String> {
    let rate = (clip.fps > 0).then(|| format!("{}\u{a0}fps", clip.fps));
    let parts = dimensions(clip.width, clip.height).into_iter().chain(rate);
    let parts: Vec<String> = parts.collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// "1920×1200 · 1.2 MB", as far as it is known.
pub fn shot(shot: &ShotMeta) -> String {
    let parts = dimensions(shot.width, shot.height).into_iter().chain([size(shot.bytes)]);
    parts.collect::<Vec<_>>().join(" · ")
}

fn dimensions(width: u32, height: u32) -> Option<String> {
    (width > 0 && height > 0).then(|| format!("{width}×{height}"))
}

/// "Intel Quick Sync H.264" out of the name a driver gives its encoder, if it
/// is known.
pub fn encoder(name: &str) -> Option<String> {
    // 1.x wrote Intel's name down the way its driver misspells it.
    let name = name.replace("Â®", " ").replace('®', " ");
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|word| !matches!(*word, "Encoder" | "MFT" | "Video"))
        .collect();
    match words[..] {
        [] => None,
        ["AMDh264Encoder"] => Some("AMD H.264".to_string()),
        ["H264"] => Some("H.264".to_string()),
        _ => Some(words.join(" ")),
    }
}

/// What a screen reader says for a clip.
pub fn spoken(clip: &ClipMeta, made: Made, day: &str, hours: Hours) -> String {
    let length = (clip.duration_ms > 0).then(|| format!(", {}", duration(clip.duration_ms)));
    let favourite = if clip.favorite { ", favourite" } else { "" };
    format!(
        "{}{}, {day} {}, {}{favourite}",
        clip.title,
        length.unwrap_or_default(),
        made.clock(hours),
        size(clip.bytes)
    )
}

/// `alt+f10` as the keys to press: `Alt`, `F10`.
pub fn keys(hotkey: &str) -> Vec<String> {
    let capital = |key: &str| {
        let mut letters = key.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect())
    };
    hotkey.split('+').filter_map(|key| capital(key.trim())).collect()
}

/// Where a clip was posted at 13:40 on the day the tests take place.
#[cfg(test)]
pub(crate) fn shared() -> trix_proto::Shared {
    trix_proto::Shared {
        webhook_id: "1".to_string(),
        guild_id: "2".to_string(),
        channel_id: "3".to_string(),
        message_id: "4".to_string(),
        in_thread: false,
        sent: "2026-12-20T13:40:00+03:00".to_string(),
        bytes: 20_237_517,
    }
}

#[cfg(test)]
pub(crate) fn sample(id: &str) -> ClipMeta {
    ClipMeta {
        id: id.to_string(),
        title: format!("clip_{id}"),
        created: "2026-07-26T14:30:12+03:00".to_string(),
        duration_ms: 20_016,
        bytes: 19_812_352,
        width: 1920,
        height: 1200,
        fps: 60,
        encoder: "NVIDIA H.264 Encoder MFT".to_string(),
        has_audio: true,
        favorite: false,
        game: None,
        shared: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_reads_as_one() {
        assert_eq!(duration(20_016), "0:20");
        assert_eq!(duration(65_000), "1:05");
        assert_eq!(duration(0), "0:00");
        assert_eq!(duration(59_600), "1:00");
        assert_eq!(duration(u64::MAX), "307445734561825:51");
    }

    #[test]
    fn a_size_uses_the_unit_a_person_would() {
        assert_eq!(size(19_812_352), "18.9\u{a0}MB");
        assert_eq!(size(1024), "1.0\u{a0}KB");
        assert_eq!(size(0), "0\u{a0}B");
        assert_eq!(size(1023), "1023\u{a0}B");
        assert_eq!(size(4_617_089_843), "4.3\u{a0}GB");
        assert_eq!(size(5 * 1024 * 1024 * 1024 * 1024), "5120.0\u{a0}GB");
    }

    #[test]
    fn details_leave_out_what_nobody_knows() {
        let mut clip = sample("20260726_143012");
        assert_eq!(details(&clip), "0:20 · 1920×1200 · 60\u{a0}fps · 18.9\u{a0}MB");
        clip.fps = 0;
        assert_eq!(details(&clip), "0:20 · 1920×1200 · 18.9\u{a0}MB");
        clip.width = 0;
        clip.duration_ms = 0;
        assert_eq!(details(&clip), "18.9\u{a0}MB");
        assert_eq!(video(&clip), None);
        assert_eq!(video(&sample("a")).as_deref(), Some("1920×1200 · 60\u{a0}fps"));
    }

    #[test]
    fn a_screenshot_is_as_large_as_it_is() {
        let mut one = crate::model::shots::sample("20261221_120000");
        assert_eq!(shot(&one), "1920×1200 · 1.0\u{a0}MB");
        one.width = 0;
        assert_eq!(shot(&one), "1.0\u{a0}MB");
    }

    #[test]
    fn encoders_go_by_their_short_names() {
        let short = |name| encoder(name).unwrap_or_default();
        assert_eq!(short("NVIDIA H.264 Encoder MFT"), "NVIDIA H.264");
        assert_eq!(short("Intel® Quick Sync Video H.264 Encoder MFT"), "Intel Quick Sync H.264");
        assert_eq!(short("IntelÂ® Quick Sync Video H.264 Encoder MFT"), "Intel Quick Sync H.264");
        assert_eq!(short("AMDh264Encoder"), "AMD H.264");
        assert_eq!(short("H264 Encoder MFT"), "H.264");
        assert_eq!(short("NVENC H.264"), "NVENC H.264");
        assert_eq!(encoder(""), None);
        assert_eq!(encoder("  "), None);
    }

    #[test]
    fn a_screen_reader_hears_the_whole_card() {
        let mut clip = sample("20260726_143012");
        clip.title = "Ace on Ascent".to_string();
        let made = Made::new(&clip.created, &clip.id);
        assert_eq!(
            spoken(&clip, made, "Today", Hours::TwentyFour),
            "Ace on Ascent, 0:20, Today 14:30, 18.9\u{a0}MB"
        );
        clip.favorite = true;
        clip.duration_ms = 0;
        assert_eq!(
            spoken(&clip, made, "Today", Hours::Twelve),
            "Ace on Ascent, Today 2:30 PM, 18.9\u{a0}MB, favourite"
        );
    }

    #[test]
    fn a_hotkey_is_shown_as_keys() {
        assert_eq!(keys("alt+f10"), ["Alt", "F10"]);
        assert_eq!(keys("ctrl+shift+e"), ["Ctrl", "Shift", "E"]);
        assert_eq!(keys("+f9+"), ["F9"]);
        assert_eq!(keys(""), Vec::<String>::new());
    }
}
