//! The arithmetic of the controls on the Settings page.

use super::keys::OnSlider;
use super::settings::Range;

impl Range {
    pub fn clamp(self, value: u32) -> u32 {
        value.clamp(self.least, self.most)
    }

    /// One click up or down. Bitrates go by hundreds: one kbit/s more is a
    /// click that does nothing.
    fn step(self) -> u32 {
        if self.unit == "kbps" { 500 } else { 1 }
    }

    /// To the next full step, also from a number between two of them.
    pub fn more(self, value: u32) -> u32 {
        self.clamp((value / self.step()).saturating_add(1).saturating_mul(self.step()))
    }

    pub fn less(self, value: u32) -> u32 {
        self.clamp(value.saturating_sub(1) / self.step() * self.step())
    }

    /// What somebody typed, brought into range. `None` for what is no number:
    /// then it stays as it was. An empty box is no zero either.
    pub fn typed(self, text: &str) -> Option<u32> {
        let groups: Vec<&str> = text.trim().split(['.', ',', '\'', ' ', '\u{a0}']).collect();
        let digits =
            |group: &&str| !group.is_empty() && group.chars().all(|letter| letter.is_ascii_digit());
        // All of them are whole numbers. So whatever stands before three digits
        // parts the thousands, here as a point and there as a comma.
        let thousands = groups.len() > 1
            && groups.iter().all(digits)
            && groups[1..].iter().all(|group| group.len() == 3);
        let number: f64 = if thousands {
            groups.concat().parse().ok()?
        } else {
            text.trim().replace(',', ".").parse().ok()?
        };
        // `as` stops at the ends of what a u32 holds.
        number.is_finite().then(|| self.clamp(number.round() as u32))
    }

    /// Where on a slider a value is, from 0 to 1.
    pub fn part(self, value: u32) -> f32 {
        let length = self.most.saturating_sub(self.least).max(1);
        self.clamp(value).saturating_sub(self.least) as f32 / length as f32
    }

    /// The value at a place on a slider.
    pub fn at(self, part: f32) -> u32 {
        let length = self.most.saturating_sub(self.least) as f32;
        self.clamp(self.least + (part.clamp(0., 1.) * length).round() as u32)
    }
}

impl OnSlider {
    pub fn apply(self, value: u32, range: Range) -> u32 {
        range.clamp(match self {
            Self::Less => value.saturating_sub(1),
            Self::More => value.saturating_add(1),
            Self::MuchLess => value.saturating_sub(10),
            Self::MuchMore => value.saturating_add(10),
            Self::Least => range.least,
            Self::Most => range.most,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::settings::LEVEL;
    use super::*;

    const SECONDS: Range = Range { least: 1, most: 600, unit: "s" };
    const BITRATE: Range = Range { least: 1, most: 200_000, unit: "kbps" };

    #[test]
    fn a_click_is_one_step_and_the_ends_are_the_end() {
        assert_eq!((SECONDS.less(15), SECONDS.more(15)), (14, 16));
        assert_eq!((SECONDS.less(1), SECONDS.more(600)), (1, 600));
        assert_eq!((BITRATE.less(8000), BITRATE.more(8000)), (7500, 8500));
        assert_eq!((BITRATE.less(500), BITRATE.more(200_000)), (1, 200_000));
        assert_eq!(BITRATE.more(1), 500);
        let off = Range { least: 0, ..BITRATE };
        assert_eq!((off.less(500), off.less(0), off.more(0)), (0, 0, 500));
    }

    /// `config.toml` can hold any number, whatever the buttons would make.
    #[test]
    fn a_number_between_two_steps_goes_to_the_next_one() {
        assert_eq!((BITRATE.less(9123), BITRATE.more(9123)), (9000, 9500));
    }

    #[test]
    fn a_typed_number_is_brought_into_range() {
        assert_eq!(SECONDS.typed("55"), Some(55));
        assert_eq!(SECONDS.typed(" 55 "), Some(55));
        assert_eq!(SECONDS.typed("9000"), Some(600));
        assert_eq!(SECONDS.typed("-10"), Some(1));
        assert_eq!(SECONDS.typed("59.94"), Some(60));
        assert_eq!(SECONDS.typed("59,94"), Some(60));
        assert_eq!(SECONDS.typed("99999999999999999999"), Some(600));
    }

    /// Fourteen thousand as people here write it is not fourteen.
    #[test]
    fn thousands_may_be_parted() {
        for text in ["14000", "14.000", "14,000", "14 000", "14'000", "14\u{a0}000"] {
            assert_eq!(BITRATE.typed(text), Some(14_000), "{text}");
        }
        assert_eq!(BITRATE.typed("14.5"), Some(15));
    }

    #[test]
    fn what_is_no_number_changes_nothing() {
        for text in ["", "   ", "abc", "12x", ".", "inf", "NaN", "1.2.3"] {
            assert_eq!(SECONDS.typed(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_slider_has_a_place_for_every_value() {
        assert_eq!((LEVEL.part(0), LEVEL.part(100), LEVEL.part(200)), (0., 0.5, 1.));
        assert_eq!((LEVEL.at(0.), LEVEL.at(0.5), LEVEL.at(1.)), (0, 100, 200));
        assert_eq!((LEVEL.at(-0.4), LEVEL.at(1.8)), (0, 200));
        for value in 0..=200 {
            assert_eq!(LEVEL.at(LEVEL.part(value)), value);
        }
        let none = Range { least: 7, most: 7, unit: "" };
        assert_eq!((none.part(7), none.at(0.5)), (0., 7));
    }

    #[test]
    fn keys_move_a_slider_by_one_or_ten() {
        for (key, expected) in [
            (OnSlider::Less, 99),
            (OnSlider::More, 101),
            (OnSlider::MuchLess, 90),
            (OnSlider::MuchMore, 110),
            (OnSlider::Least, 0),
            (OnSlider::Most, 200),
        ] {
            assert_eq!(key.apply(100, LEVEL), expected, "{key:?}");
        }
        assert_eq!(OnSlider::MuchMore.apply(195, LEVEL), 200);
        assert_eq!(OnSlider::Less.apply(0, LEVEL), 0);
    }
}
