//! Dates and times the way a person says them.
//!
//! The recorder notes when a clip was made by the clocks of the place it was
//! made at. That is the time shown, wherever the window runs later.

use std::time::Duration;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const WEEKDAYS: [&str; 7] =
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Right now, and how far the clocks here are ahead of UTC. Both in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// Since the beginning of 1970.
    pub utc: i64,
    pub offset: i64,
}

impl Now {
    pub fn day(self) -> Day {
        Day((self.utc + self.offset).div_euclid(DAY))
    }
}

/// How people here read a clock. Windows' region settings know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hours {
    Twelve,
    TwentyFour,
}

/// A day of the calendar, counted from the beginning of 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(i64);

impl Day {
    /// `None` if there is no such day. The arithmetic is Howard Hinnant's
    /// `days_from_civil`: years begin in March, so the leap day comes last.
    fn of(year: i64, month: i64, day: i64) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let shifted = if month <= 2 { year - 1 } else { year };
        let (era, of_era) = (shifted.div_euclid(400), shifted.rem_euclid(400));
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year;
        let found = Self(days - 719_468);
        (found.date() == (year, month, day)).then_some(found)
    }

    /// Year, month and day.
    fn date(self) -> (i64, i64, i64) {
        let days = self.0 + 719_468;
        let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        (year + era * 400 + i64::from(month <= 2), month, day)
    }

    /// What stands over the clips of this day.
    pub fn heading(self, today: Self) -> String {
        match today.0 - self.0 {
            0 => "Today".to_string(),
            1 => "Yesterday".to_string(),
            _ if self.date().0 == today.date().0 => {
                let weekday = (self.0 + 3).rem_euclid(7) as usize;
                format!("{}, {}", WEEKDAYS[weekday], self.name(today))
            }
            _ => self.name(today),
        }
    }

    /// "19 November", with the year if it is not this one.
    fn name(self, today: Self) -> String {
        let (year, month, day) = self.date();
        let month = MONTHS[(month - 1).rem_euclid(12) as usize];
        if year == today.date().0 {
            format!("{day} {month}")
        } else {
            format!("{day} {month} {year}")
        }
    }
}

/// When a clip was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Made {
    /// By the clocks there, in seconds since the beginning of 1970.
    local: i64,
    /// How far those were ahead of UTC. Nobody knows for a clip the recorder
    /// found in the folder, because only its name says when it was made.
    offset: Option<i64>,
}

impl Made {
    /// `created` is what the recorder wrote, `2026-07-26T14:30:12+03:00`. The
    /// clip's id, `20260726_143012`, says the same, for when that is unreadable.
    pub fn new(created: &str, id: &str) -> Self {
        Self::written(created)
            .or_else(|| Self::named(id))
            .unwrap_or(Self { local: 0, offset: None })
    }

    /// What the recorder wrote, if that is a moment.
    pub fn written(text: &str) -> Option<Self> {
        let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
        if separators.iter().any(|(at, what)| text.as_bytes().get(*at) != Some(what)) {
            return None;
        }
        let local = moment(text, [(0, 4), (5, 2), (8, 2), (11, 2), (14, 2), (17, 2)])?;
        let rest = text.get(19..)?;
        let rest = match rest.strip_prefix('.') {
            Some(fraction) => fraction.trim_start_matches(|digit: char| digit.is_ascii_digit()),
            None => rest,
        };
        Some(Self { local, offset: offset(rest) })
    }

    fn named(id: &str) -> Option<Self> {
        let local = moment(id, [(0, 4), (4, 2), (6, 2), (9, 2), (11, 2), (13, 2)])?;
        Some(Self { local, offset: None })
    }

    pub fn day(self) -> Day {
        Day(self.local.div_euclid(DAY))
    }

    /// "13:48" or "1:48 PM".
    pub fn clock(self, hours: Hours) -> String {
        let of_day = self.local.rem_euclid(DAY);
        let (hour, minute) = (of_day / HOUR, of_day % HOUR / MINUTE);
        match hours {
            Hours::TwentyFour => format!("{hour:02}:{minute:02}"),
            Hours::Twelve => {
                let half = if hour < 12 { "AM" } else { "PM" };
                format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
            }
        }
    }

    /// "today, 13:48", for the middle of a sentence.
    pub fn in_words(self, today: Day, hours: Hours) -> String {
        let day = self.day().heading(today);
        let day = if matches!(today.0 - self.day().0, 0 | 1) { day.to_lowercase() } else { day };
        format!("{day}, {}", self.clock(hours))
    }

    /// "today at 13:48" or "on Monday, 14 December at 13:48", for the end of a sentence. It
    /// may be still to come.
    pub fn at(self, today: Day, hours: Hours) -> String {
        let day = match self.day().0 - today.0 {
            -1 => "yesterday".to_string(),
            0 => "today".to_string(),
            1 => "tomorrow".to_string(),
            _ => format!("on {}", self.day().heading(today)),
        };
        format!("{day} at {}", self.clock(hours))
    }

    /// How long ago, for the latest clip: the older, the rougher.
    pub fn ago(self, now: Now) -> String {
        let age = self.age(now);
        match now.day().0 - self.day().0 {
            _ if age < MINUTE => "just now".to_string(),
            _ if age < HOUR => format!("{} min ago", age / MINUTE),
            days if counts_hours(age, days) => format!("{} h ago", age / HOUR),
            1 => "yesterday".to_string(),
            _ => self.day().name(now.day()),
        }
    }

    fn age(self, now: Now) -> i64 {
        now.utc - (self.local - self.offset.unwrap_or(now.offset))
    }
}

/// Last evening is "3 h ago" just after midnight, not "yesterday".
fn counts_hours(age: i64, days: i64) -> bool {
    days <= 0 || age < 12 * HOUR
}

/// How long until [`Made::ago`] or a [`Day::heading`] says something else.
pub fn next_change(latest: Option<Made>, now: Now) -> Duration {
    let midnight = DAY - (now.utc + now.offset).rem_euclid(DAY);
    let label = latest.and_then(|made| {
        let age = made.age(now);
        if age < HOUR {
            Some(MINUTE - age.rem_euclid(MINUTE))
        } else if counts_hours(age, now.day().0 - made.day().0) {
            Some(HOUR - age % HOUR)
        } else {
            None
        }
    });
    let seconds = label.map_or(midnight, |label| label.min(midnight));
    Duration::from_secs(seconds.max(1).unsigned_abs())
}

/// Reads year, month, day, hour, minute and second, each from a place with a
/// length, and answers in seconds since the beginning of 1970.
fn moment(text: &str, places: [(usize, usize); 6]) -> Option<i64> {
    let mut parts = [0; 6];
    for (part, (at, length)) in parts.iter_mut().zip(places) {
        *part = number(text.get(at..at + length)?)?;
    }
    let [year, month, day, hour, minute, second] = parts;
    // A leap second is the last one of its minute, for what is shown here.
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let Day(days) = Day::of(year, month, day)?;
    Some(days * DAY + hour * HOUR + minute * MINUTE + second.min(59))
}

/// `Z` or `+03:00`. Anything else says nothing.
fn offset(text: &str) -> Option<i64> {
    if text.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match text.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let hours = number(text.get(1..3)?)?;
    let minutes = number(text.get(4..6)?)?;
    (text.len() == 6).then_some(sign * (hours * HOUR + minutes * MINUTE))
}

fn number(digits: &str) -> Option<i64> {
    digits.bytes().all(|digit| digit.is_ascii_digit()).then(|| digits.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURKEY: i64 = 3 * HOUR;

    /// What the clocks in Turkey show.
    fn now(text: &str) -> Now {
        let made = Made::written(text).unwrap();
        Now { utc: made.local - TURKEY, offset: TURKEY }
    }

    fn made(text: &str) -> Made {
        Made::written(text).unwrap()
    }

    #[test]
    fn days_are_counted_as_the_calendar_does() {
        assert_eq!(Day::of(1970, 1, 1), Some(Day(0)));
        assert_eq!(Day::of(2000, 3, 1), Some(Day(11_017)));
        assert_eq!(Day::of(2026, 12, 20), Some(Day(20_807)));
        for (year, month, day) in [(2024, 2, 29), (2000, 2, 29), (1969, 12, 31), (2026, 8, 31)] {
            assert_eq!(Day::of(year, month, day).unwrap().date(), (year, month, day));
        }
        for (year, month, day) in
            [(2026, 2, 29), (1900, 2, 29), (2026, 4, 31), (2026, 13, 1), (2026, 0, 1), (2026, 1, 0)]
        {
            assert_eq!(Day::of(year, month, day), None, "{year}-{month}-{day}");
        }
    }

    #[test]
    fn a_heading_names_the_day() {
        let today = now("2026-12-20T15:00:00").day();
        let heading = |text| made(text).day().heading(today);
        assert_eq!(heading("2026-12-20T00:00:01+03:00"), "Today");
        assert_eq!(heading("2026-12-19T23:59:59+03:00"), "Yesterday");
        assert_eq!(heading("2026-12-18T12:00:00+03:00"), "Friday, 18 December");
        assert_eq!(heading("2026-11-19T12:00:00+03:00"), "Thursday, 19 November");
        assert_eq!(heading("2026-01-01T12:00:00+03:00"), "Thursday, 1 January");
        assert_eq!(heading("2025-12-31T12:00:00+03:00"), "31 December 2025");
        // A clock that was set wrong.
        assert_eq!(heading("2026-12-21T12:00:00+03:00"), "Monday, 21 December");
    }

    #[test]
    fn a_day_fits_into_a_sentence() {
        let today = now("2026-12-20T13:52:00+03:00").day();
        let words = |text| made(text).in_words(today, Hours::TwentyFour);
        assert_eq!(words("2026-12-20T13:48:00+03:00"), "today, 13:48");
        assert_eq!(words("2026-12-19T21:33:00+03:00"), "yesterday, 21:33");
        assert_eq!(words("2026-12-18T12:00:00+03:00"), "Friday, 18 December, 12:00");
        // The clocks were set back.
        assert_eq!(words("2026-12-21T12:00:00+03:00"), "Monday, 21 December, 12:00");
    }

    #[test]
    fn a_clip_keeps_the_time_of_the_place_it_was_made_at() {
        let there = made("2026-12-19T23:30:00-05:00");
        assert_eq!(there.clock(Hours::TwentyFour), "23:30");
        assert_eq!(there.day().heading(now("2026-12-20T08:00:00").day()), "Yesterday");
        // And still counts right: 23:30 there was 07:30 here.
        assert_eq!(there.ago(now("2026-12-20T08:00:00")), "30 min ago");
    }

    #[test]
    fn a_clock_follows_the_region() {
        let clock = |text, hours| made(text).clock(hours);
        assert_eq!(clock("2026-12-20T13:48:59+03:00", Hours::TwentyFour), "13:48");
        assert_eq!(clock("2026-12-20T09:05:00+03:00", Hours::TwentyFour), "09:05");
        assert_eq!(clock("2026-12-20T13:48:59+03:00", Hours::Twelve), "1:48 PM");
        assert_eq!(clock("2026-12-20T00:05:00+03:00", Hours::Twelve), "12:05 AM");
        assert_eq!(clock("2026-12-20T12:05:00+03:00", Hours::Twelve), "12:05 PM");
        assert_eq!(clock("2026-12-20T11:59:00+03:00", Hours::Twelve), "11:59 AM");
    }

    #[test]
    fn the_latest_clip_says_how_old_it_is() {
        let clip = made("2026-12-19T22:00:00+03:00");
        let ago = |text| clip.ago(now(text));
        assert_eq!(ago("2026-12-19T22:00:00"), "just now");
        assert_eq!(ago("2026-12-19T22:00:59"), "just now");
        assert_eq!(ago("2026-12-19T22:01:00"), "1 min ago");
        assert_eq!(ago("2026-12-19T22:59:59"), "59 min ago");
        assert_eq!(ago("2026-12-19T23:00:00"), "1 h ago");
        assert_eq!(ago("2026-12-20T01:00:00"), "3 h ago");
        assert_eq!(ago("2026-12-20T09:59:59"), "11 h ago");
        assert_eq!(ago("2026-12-20T10:00:00"), "yesterday");
        assert_eq!(ago("2026-12-20T23:59:59"), "yesterday");
        assert_eq!(ago("2026-12-21T00:00:00"), "19 December");
        assert_eq!(ago("2027-01-01T00:00:00"), "19 December 2026");
        // The clock was set back since.
        assert_eq!(ago("2026-12-19T21:00:00"), "just now");
        // The whole day counts in hours.
        let early = made("2026-12-19T00:10:00+03:00");
        assert_eq!(early.ago(now("2026-12-19T23:50:00")), "23 h ago");
    }

    #[test]
    fn a_clip_that_is_known_by_its_name_only_is_taken_to_be_from_here() {
        let clip = Made::new("", "20261219_220000_2");
        assert_eq!(clip.ago(now("2026-12-19T22:05:00")), "5 min ago");
        assert_eq!(clip, Made::new("2026-12-19T22:00:00", "whatever"));
        assert_eq!(clip, Made::new("yesterday, after dinner", "20261219_220000"));
        // Nothing to go by. It has to stand somewhere.
        assert_eq!(Made::new("", "99999999_999999"), Made { local: 0, offset: None });
    }

    #[test]
    fn times_are_read_in_every_spelling_the_standard_allows() {
        let same = made("2026-07-26T14:30:12+03:00");
        assert_eq!(made("2026-07-26T14:30:12.123456+03:00"), same);
        assert_eq!(made("2026-07-26T14:30:12Z").offset, Some(0));
        assert_eq!(made("2026-07-26T14:30:12-09:30").offset, Some(-(9 * HOUR + 30 * MINUTE)));
        assert_eq!(made("2026-07-26T14:30:12").offset, None);
        assert_eq!(made("2026-07-26T14:30:12 local").offset, None);
        assert_eq!(made("2016-12-31T23:59:60Z").clock(Hours::TwentyFour), "23:59");
        for broken in [
            "",
            "2026-07-26",
            "2026-07-26 14:30:12",
            "2026-02-30T14:30:12",
            "2026-07-26T24:00:00",
            "2026-07-26T14:60:00",
            "+026-07-26T14:30:12",
            "2026-07-26T14:30:1ü",
        ] {
            assert_eq!(Made::written(broken), None, "{broken}");
        }
    }

    #[test]
    fn the_next_look_comes_when_the_words_change() {
        let clip = made("2026-12-19T22:00:00+03:00");
        let next = |text| next_change(Some(clip), now(text)).as_secs();
        assert_eq!(next("2026-12-19T22:00:00"), 60);
        assert_eq!(next("2026-12-19T22:00:50"), 10);
        assert_eq!(next("2026-12-19T22:10:15"), 45);
        assert_eq!(next("2026-12-19T23:10:00"), 50 * 60);
        // Midnight changes the headings, whatever the clip says.
        assert_eq!(next("2026-12-19T23:59:30"), 30);
        assert_eq!(next("2026-12-20T12:00:00"), 12 * 3600);
        assert_eq!(next_change(None, now("2026-12-20T23:00:00")).as_secs(), 3600);
        // Never at once, or the window would never rest.
        assert_eq!(next("2026-12-19T20:00:00"), 60);
    }

    /// Goes through two days second by second: between two looks nothing may
    /// change.
    #[test]
    fn no_change_is_missed() {
        let clip = made("2026-12-19T22:00:07+03:00");
        let start = now("2026-12-19T22:00:00");
        let words = |at: Now| (clip.ago(at), clip.day().heading(at.day()));
        let mut at = start;
        while at.utc < start.utc + 2 * DAY {
            let next = next_change(Some(clip), at).as_secs() as i64;
            let last = Now { utc: at.utc + next - 1, ..at };
            assert_eq!(words(at), words(last), "{at:?} + {next}");
            at.utc += next;
        }
    }
}
