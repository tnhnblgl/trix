//! How loud clips are played.
//!
//! A level goes from 0 to 100 and not beyond: what Settings sets between 0 and
//! 200 is something else, and is in the file already.

use super::keys::OnSlider;

/// What one press of a key or one notch of the wheel does.
pub const STEP: u8 = 5;

const FULL: u8 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    level: u8,
    /// The last level that could be heard.
    audible: u8,
    muted: bool,
}

/// Which speaker to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loudness {
    Silent,
    Low,
    Full,
}

impl Volume {
    /// `kept` is the level of last time. Being muted is never kept: a clip that
    /// opens silent because of last week would look broken.
    pub fn new(kept: Option<u8>) -> Self {
        let level = kept.unwrap_or(FULL).min(FULL);
        Self { level, audible: if level > 0 { level } else { FULL }, muted: false }
    }

    /// What can be heard, and what the slider shows.
    pub fn heard(&self) -> u8 {
        if self.muted { 0 } else { self.level }
    }

    /// What to remember for next time.
    pub fn level(&self) -> u8 {
        self.level
    }

    pub fn loudness(&self) -> Loudness {
        match self.heard() {
            0 => Loudness::Silent,
            1..50 => Loudness::Low,
            _ => Loudness::Full,
        }
    }

    pub fn set(&mut self, level: u8) {
        self.level = level.min(FULL);
        self.muted = false;
        if self.level > 0 {
            self.audible = self.level;
        }
    }

    /// Muted at 0 already, it goes back to what could be heard last: otherwise
    /// the button would do nothing.
    pub fn toggle_mute(&mut self) {
        if self.heard() == 0 {
            self.set(if self.level > 0 { self.level } else { self.audible });
        } else {
            self.muted = true;
        }
    }

    pub fn louder(&mut self) {
        // From what a drag left between two steps to the next of them.
        self.set((self.level / STEP + 1) * STEP);
    }

    pub fn quieter(&mut self) {
        // It cannot get quieter than that, and must not become loud by it.
        if !self.muted {
            self.set(self.level.div_ceil(STEP).saturating_sub(1) * STEP);
        }
    }

    /// A key on the slider.
    pub fn by_key(&mut self, key: OnSlider) {
        let level = self.heard();
        match key {
            OnSlider::More => self.louder(),
            OnSlider::Less => self.quieter(),
            OnSlider::MuchMore => self.set(level.saturating_add(10 * STEP)),
            OnSlider::MuchLess => self.set(level.saturating_sub(10 * STEP)),
            OnSlider::Least => self.set(0),
            OnSlider::Most => self.set(FULL),
        }
    }
}

/// The wheel over the speaker. A notch of a mouse is one step, however many lines
/// Windows scrolls for it. A touchpad says the same in many small pieces.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wheel {
    lines: f32,
}

impl Wheel {
    /// `lines` upwards. Says whether that makes it louder or quieter, if it is
    /// enough for either.
    pub fn turn(&mut self, lines: f32) -> Option<bool> {
        if self.lines * lines < 0.0 {
            self.lines = 0.0;
        }
        self.lines += lines;
        if self.lines.abs() < 1.0 {
            return None;
        }
        Some(std::mem::take(&mut self.lines) > 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(level: u8) -> Volume {
        Volume::new(Some(level))
    }

    #[test]
    fn it_is_loud_until_someone_says_otherwise() {
        assert_eq!(Volume::new(None).heard(), 100);
        assert_eq!(at(35).heard(), 35);
        assert_eq!(at(250).heard(), 100);
    }

    #[test]
    fn the_speaker_shows_how_loud_it_is() {
        for (level, loudness) in [
            (0, Loudness::Silent),
            (1, Loudness::Low),
            (49, Loudness::Low),
            (50, Loudness::Full),
            (100, Loudness::Full),
        ] {
            assert_eq!(at(level).loudness(), loudness, "{level}");
        }
        let mut muted = at(80);
        muted.toggle_mute();
        assert_eq!(muted.loudness(), Loudness::Silent);
    }

    #[test]
    fn steps_lie_on_a_grid_and_end_at_both_ends() {
        let louder = |level| {
            let mut volume = at(level);
            volume.louder();
            volume.heard()
        };
        let quieter = |level| {
            let mut volume = at(level);
            volume.quieter();
            volume.heard()
        };
        assert_eq!((louder(50), quieter(50)), (55, 45));
        // A drag may have left it between two steps.
        assert_eq!((louder(37), quieter(37)), (40, 35));
        assert_eq!((louder(98), quieter(3)), (100, 0));
        assert_eq!((louder(100), quieter(0)), (100, 0));
    }

    #[test]
    fn muting_keeps_the_level() {
        let mut volume = at(60);
        volume.toggle_mute();
        assert_eq!((volume.heard(), volume.level()), (0, 60));
        volume.toggle_mute();
        assert_eq!(volume.heard(), 60);
    }

    #[test]
    fn unmuting_can_always_be_heard() {
        let mut volume = at(40);
        volume.set(0);
        assert_eq!(volume.heard(), 0);
        volume.toggle_mute();
        assert_eq!(volume.heard(), 40);
        // Nothing was ever audible.
        let mut volume = at(0);
        volume.toggle_mute();
        assert_eq!(volume.heard(), 100);
    }

    #[test]
    fn a_step_up_unmutes_and_a_step_down_does_not() {
        let mut volume = at(60);
        volume.toggle_mute();
        volume.quieter();
        assert_eq!((volume.heard(), volume.level()), (0, 60));
        volume.louder();
        assert_eq!(volume.heard(), 65);
    }

    #[test]
    fn the_keys_of_the_slider() {
        let by = |level, key| {
            let mut volume = at(level);
            volume.by_key(key);
            volume.heard()
        };
        assert_eq!(by(50, OnSlider::More), 55);
        assert_eq!(by(50, OnSlider::Less), 45);
        assert_eq!(by(30, OnSlider::MuchMore), 80);
        assert_eq!(by(80, OnSlider::MuchMore), 100);
        assert_eq!(by(30, OnSlider::MuchLess), 0);
        assert_eq!(by(30, OnSlider::Least), 0);
        assert_eq!(by(30, OnSlider::Most), 100);
    }

    #[test]
    fn a_notch_of_the_wheel_is_one_step() {
        let mut wheel = Wheel::default();
        for lines in [1.0, 3.0, 40.0] {
            assert_eq!(wheel.turn(lines), Some(true));
            assert_eq!(wheel.turn(-lines), Some(false));
        }
        assert_eq!(wheel.turn(0.0), None);
    }

    #[test]
    fn a_touchpad_has_to_go_a_little_further() {
        let mut wheel = Wheel::default();
        let turned: Vec<_> = [0.4, 0.4, 0.4, 0.4].map(|lines| wheel.turn(lines)).to_vec();
        assert_eq!(turned, [None, None, Some(true), None]);
        // Back again: what was left does not count against it.
        let turned: Vec<_> = [-0.6, -0.6].map(|lines| wheel.turn(lines)).to_vec();
        assert_eq!(turned, [None, Some(false)]);
    }
}
