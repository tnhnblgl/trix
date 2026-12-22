//! The clip library as the window shows it: the sidecars on disk, sorted
//! newest first, cut into the rows the list draws.
//!
//! The real app gets these records from the daemon (`library.list` over the
//! control pipe); reading the sidecars directly keeps the spike free of a
//! running daemon while handing the window exactly the same data.
//!
//! Both spikes compile this one file, so they draw identical data. Each
//! names its toolkit's cheap-to-clone string as `crate::SharedString`.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::SharedString;
use serde::Deserialize;

/// One `<id>.json` sidecar, as `trix-core` writes it.
#[derive(Deserialize)]
struct Sidecar {
    id: String,
    title: String,
    created: String,
    duration_ms: u64,
    bytes: u64,
    width: u32,
    height: u32,
    fps: u32,
    encoder: String,
    favorite: bool,
}

/// A wall-clock moment as the recording machine saw it.
#[derive(Clone, Copy)]
pub struct Stamp {
    /// Seconds since 1970-01-01 00:00 *local* time.
    pub local: i64,
    /// The UTC offset the clip was recorded under, in seconds.
    pub offset: i64,
}

impl Stamp {
    /// Parses the RFC 3339 form the sidecars use: `2026-11-19T17:14:11+03:00`.
    fn parse(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        if b.len() < 19 {
            return None;
        }
        let num = |range: std::ops::Range<usize>| -> Option<i64> { text.get(range)?.parse().ok() };
        let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
        let offset = match b.get(19) {
            Some(b'+') | Some(b'-') => {
                let sign = if b[19] == b'-' { -1 } else { 1 };
                sign * (num(20..22)? * 3600 + num(23..25)? * 60)
            }
            _ => 0,
        };
        let local = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s;
        Some(Self { local, offset })
    }

    fn utc(self) -> i64 {
        self.local - self.offset
    }

    pub fn day(self) -> i64 {
        self.local.div_euclid(86_400)
    }

    /// `17:14`
    pub fn clock(self) -> String {
        let secs = self.local.rem_euclid(86_400);
        format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
    }
}

#[derive(Clone)]
pub struct Clip {
    pub title: SharedString,
    pub thumb: PathBuf,
    pub stamp: Stamp,
    pub duration_ms: u64,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: SharedString,
    pub favorite: bool,
}

/// What one line of the scrolling list is.
pub enum Row {
    /// The newest clip, large, with its actions.
    Hero,
    /// A day's heading. `first` carries the list controls.
    Day { label: SharedString, detail: SharedString, first: bool },
    /// Up to `columns` clips side by side, starting at `start`.
    Cards { start: usize, len: usize },
    /// Breathing room under the last row.
    End,
}

pub struct Library {
    /// Newest first.
    pub clips: Vec<Clip>,
    /// "Now" on the recording machine's clock, seconds since the local epoch.
    pub now: i64,
}

/// Where Trix keeps clips unless told otherwise. `TRIX_CLIPS` points the
/// spike somewhere else.
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TRIX_CLIPS") {
        return dir.into();
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join("Videos").join("Trix")
}

impl Library {
    pub fn load(dir: &Path) -> Self {
        let mut clips: Vec<Clip> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| read_clip(dir, &path))
            .collect();
        clips.sort_by_key(|clip| std::cmp::Reverse(clip.stamp.utc()));

        // The machine's own offset is the newest clip's: close enough for
        // "Today" and "2 min ago" without a time-zone database.
        let offset = clips.first().map_or(0, |clip| clip.stamp.offset);
        let utc_now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Self { clips, now: utc_now + offset }
    }

    /// The list's rows for a grid `columns` cards wide. The hero clip is not
    /// repeated in the grid below it.
    pub fn rows(&self, columns: usize) -> Vec<Row> {
        let mut rows = Vec::new();
        if self.clips.is_empty() {
            return rows;
        }
        rows.push(Row::Hero);
        let today = self.now.div_euclid(86_400);
        let mut start = 1;
        while start < self.clips.len() {
            let day = self.clips[start].stamp.day();
            let end = start + self.clips[start..].iter().take_while(|clip| clip.stamp.day() == day).count();
            let count = end - start;
            let bytes: u64 = self.clips[start..end].iter().map(|clip| clip.bytes).sum();
            rows.push(Row::Day {
                label: day_label(day, today).into(),
                detail: format!("{count} {} · {}", if count == 1 { "clip" } else { "clips" }, size(bytes)).into(),
                first: start == 1,
            });
            let mut at = start;
            while at < end {
                let len = (end - at).min(columns);
                rows.push(Row::Cards { start: at, len });
                at += len;
            }
            start = end;
        }
        rows.push(Row::End);
        rows
    }
}

fn read_clip(dir: &Path, path: &Path) -> Option<Clip> {
    let text = fs::read_to_string(path).ok()?;
    let meta: Sidecar = serde_json::from_str(&text).ok()?;
    Some(Clip {
        title: meta.title.into(),
        thumb: dir.join(format!("{}.jpg", meta.id)),
        stamp: Stamp::parse(&meta.created)?,
        duration_ms: meta.duration_ms,
        bytes: meta.bytes,
        width: meta.width,
        height: meta.height,
        fps: meta.fps,
        encoder: encoder_name(&meta.encoder).into(),
        favorite: meta.favorite,
    })
}

/// Days from 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_civil`]: (year, month, day).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// "Today", "Yesterday", "Thursday, 19 November", or with the year when it
/// is not this one.
fn day_label(day: i64, today: i64) -> String {
    match today - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let (y, m, d) = civil_from_days(day);
            let (this_year, _, _) = civil_from_days(today);
            let weekday = WEEKDAYS[(day + 4).rem_euclid(7) as usize];
            let month = MONTHS[(m - 1) as usize];
            if y == this_year { format!("{weekday}, {d} {month}") } else { format!("{weekday}, {d} {month} {y}") }
        }
    }
}

/// "2 min ago", "3 h ago", "Yesterday", "26 days ago", "19 November 2025".
pub fn ago(now: i64, then: Stamp) -> String {
    let secs = (now - then.local).max(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        _ => match now.div_euclid(86_400) - then.day() {
            1 => "yesterday".into(),
            days @ 2..60 => format!("{days} days ago"),
            _ => {
                let (y, m, d) = civil_from_days(then.day());
                format!("{d} {} {y}", MONTHS[(m - 1) as usize])
            }
        },
    }
}

/// `0:15`
pub fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Sizes the way the current app prints them: binary units, one decimal
/// below 100.
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 100.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

/// "NVIDIA H.264 Encoder MFT" → "NVIDIA H.264".
fn encoder_name(raw: &str) -> String {
    raw.replace("Encoder MFT", "").replace('®', "").replace("Video ", "").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for day in [-1000, 0, 1, 20_000, 20_776, 30_000] {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
        }
    }

    #[test]
    fn parses_sidecar_stamp() {
        let stamp = Stamp::parse("2026-11-19T17:14:11+03:00").unwrap();
        assert_eq!(stamp.clock(), "17:14");
        assert_eq!(stamp.offset, 3 * 3600);
        assert_eq!(civil_from_days(stamp.day()), (2026, 11, 19));
        // 19 November 2026 is a Thursday.
        assert_eq!(WEEKDAYS[(stamp.day() + 4).rem_euclid(7) as usize], "Thursday");
    }

    #[test]
    fn labels() {
        let today = days_from_civil(2026, 12, 15);
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(today - 1, today), "Yesterday");
        assert_eq!(day_label(days_from_civil(2026, 11, 19), today), "Thursday, 19 November");
        assert_eq!(duration(15_490), "0:15");
        assert_eq!(size(27_393_047), "26.1 MB");
        assert_eq!(encoder_name("NVIDIA H.264 Encoder MFT"), "NVIDIA H.264");
    }
}
