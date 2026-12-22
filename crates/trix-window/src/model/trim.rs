//! The part of a clip that is to be kept: from its In to its Out point.
//!
//! The recorder cuts without encoding anew, so a trim can only begin at a
//! keyframe. The In point is shown where the cut will really be, and not where
//! it was put.

use super::keys::OnHandle;

/// The recorder refuses anything shorter.
const SHORTEST: u64 = 200;

/// How far a step of the In point goes as long as no keyframe is known.
const WITHOUT_KEYFRAMES: u64 = 1000;

/// How close two ticks may stand, in pixels.
const APART: f32 = 5.0;

/// All times are milliseconds from the beginning of the clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trim {
    length: u64,
    from: u64,
    to: u64,
    /// In order. Empty until the recorder has answered, and also if it cannot
    /// tell.
    keyframes: Vec<u64>,
}

impl Trim {
    /// The whole clip. `None` if the library does not know how long it is: the
    /// recorder does not trim such a clip.
    pub fn new(length: u64) -> Option<Self> {
        (length > 0).then(|| Self { length, from: 0, to: length, keyframes: Vec::new() })
    }

    pub fn from(&self) -> u64 {
        self.from
    }

    pub fn to(&self) -> u64 {
        self.to
    }

    /// The In point may have been set before they were known. Then it goes where
    /// the cut will be.
    pub fn knows_keyframes(&self) -> bool {
        !self.keyframes.is_empty()
    }

    pub fn set_keyframes(&mut self, mut keyframes: Vec<u64>) {
        keyframes.retain(|at| *at <= self.length);
        keyframes.sort_unstable();
        self.keyframes = keyframes;
        self.set_from(self.from);
    }

    pub fn set_from(&mut self, at: u64) {
        let at = at.min(self.length);
        self.from = if self.keyframes.is_empty() {
            at
        } else {
            self.keyframes.iter().rev().find(|key| **key <= at).copied().unwrap_or(0)
        };
    }

    pub fn set_to(&mut self, at: u64) {
        self.to = at.min(self.length);
    }

    pub fn move_from(&mut self, how: OnHandle) {
        let from = self.from;
        let keyframes = &self.keyframes;
        self.set_from(match how {
            OnHandle::Start => 0,
            OnHandle::End => self.length,
            OnHandle::Back if keyframes.is_empty() => from.saturating_sub(WITHOUT_KEYFRAMES),
            OnHandle::Forth if keyframes.is_empty() => from + WITHOUT_KEYFRAMES,
            OnHandle::Back => keyframes.iter().rev().find(|key| **key < from).map_or(from, |k| *k),
            OnHandle::Forth => keyframes.iter().find(|key| **key > from).map_or(from, |k| *k),
        });
    }

    /// `far` is a second instead of a tenth of one.
    pub fn move_to(&mut self, how: OnHandle, far: bool) {
        let step = if far { 1000 } else { 100 };
        self.set_to(how.apply(self.to, step, self.length));
    }

    pub fn selected(&self) -> u64 {
        self.to.saturating_sub(self.from)
    }

    /// Why this cannot be exported. The points are never moved to make it fit:
    /// whoever set them meant them.
    pub fn wrong(&self) -> Option<&'static str> {
        if self.to <= self.from {
            Some("Set the out point after the in point.")
        } else if self.selected() < SHORTEST {
            Some("A trim has to be at least 200 ms long.")
        } else {
            None
        }
    }

    /// Where to draw the keyframes, in parts of the clip. `width` is what there
    /// is for them: of a long clip only as many are shown as can be told apart.
    pub fn ticks(&self, width: f32) -> Vec<f32> {
        let mut ticks: Vec<f32> = Vec::new();
        for key in &self.keyframes {
            let tick = part_of(*key, self.length);
            if ticks.last().is_none_or(|last| (tick - last) * width >= APART) {
                ticks.push(tick);
            }
        }
        ticks
    }
}

/// How far along a clip of this length a moment is, from 0 to 1.
pub fn part_of(at: u64, length: u64) -> f32 {
    if length == 0 { 0.0 } else { (at as f32 / length as f32).min(1.0) }
}

/// The moment at this part of the clip.
pub fn moment(part: f32, length: u64) -> u64 {
    (f64::from(part.clamp(0.0, 1.0)) * length as f64).round() as u64
}

/// "0:05.7". A tenth of a second is what someone looking for a moment needs.
pub fn clock(at: u64) -> String {
    let tenths = at / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trim(length: u64, keyframes: &[u64]) -> Trim {
        let mut trim = Trim::new(length).unwrap();
        trim.set_keyframes(keyframes.to_vec());
        trim
    }

    fn every_second(length: u64) -> Trim {
        trim(length, &(0..length).step_by(1000).collect::<Vec<_>>())
    }

    #[test]
    fn it_begins_with_the_whole_clip() {
        let trim = every_second(15_000);
        assert_eq!((trim.from(), trim.to(), trim.selected()), (0, 15_000, 15_000));
        assert_eq!(trim.wrong(), None);
        assert_eq!(Trim::new(0), None, "a clip whose length nobody knows");
    }

    #[test]
    fn the_in_point_goes_back_to_where_the_cut_will_be() {
        let mut trim = every_second(4000);
        for (put, there) in [(2500, 2000), (2000, 2000), (2999, 2000), (90_000, 3000), (0, 0)] {
            trim.set_from(put);
            assert_eq!(trim.from(), there, "{put}");
        }
        // The first picture of every clip is a keyframe, but who knows.
        let mut late = super::tests::trim(4000, &[1000, 2000]);
        late.set_from(500);
        assert_eq!(late.from(), 0);
    }

    #[test]
    fn without_keyframes_it_stays_where_it_was_put() {
        let mut trim = Trim::new(15_000).unwrap();
        trim.set_from(2500);
        assert_eq!(trim.from(), 2500);
        // And follows as soon as they are known.
        trim.set_keyframes(vec![0, 1000, 2000, 3000]);
        assert_eq!(trim.from(), 2000);
        assert_eq!(trim.to(), 15_000);
    }

    #[test]
    fn the_out_point_is_exact() {
        let mut trim = every_second(15_000);
        trim.set_to(7321);
        assert_eq!(trim.to(), 7321);
        trim.set_to(99_000);
        assert_eq!(trim.to(), 15_000);
    }

    #[test]
    fn the_in_point_steps_from_keyframe_to_keyframe() {
        let mut trim = every_second(4000);
        let mut step = |from: u64, how| {
            trim.set_from(from);
            trim.move_from(how);
            trim.from()
        };
        assert_eq!(step(2000, OnHandle::Forth), 3000);
        assert_eq!(step(2000, OnHandle::Back), 1000);
        assert_eq!(step(3000, OnHandle::Forth), 3000, "the last one");
        assert_eq!(step(0, OnHandle::Back), 0);
        assert_eq!(step(2000, OnHandle::Start), 0);
        assert_eq!(step(1000, OnHandle::End), 3000);
    }

    #[test]
    fn without_keyframes_it_steps_by_a_second() {
        let mut trim = Trim::new(15_000).unwrap();
        trim.set_from(4000);
        trim.move_from(OnHandle::Forth);
        assert_eq!(trim.from(), 5000);
        trim.set_from(300);
        trim.move_from(OnHandle::Back);
        assert_eq!(trim.from(), 0);
        trim.set_from(14_700);
        trim.move_from(OnHandle::Forth);
        assert_eq!(trim.from(), 15_000);
    }

    #[test]
    fn the_out_point_steps_by_a_tenth_or_a_second() {
        let mut trim = every_second(15_000);
        trim.move_to(OnHandle::Back, false);
        assert_eq!(trim.to(), 14_900);
        trim.move_to(OnHandle::Back, true);
        assert_eq!(trim.to(), 13_900);
        trim.move_to(OnHandle::Forth, true);
        trim.move_to(OnHandle::Forth, true);
        assert_eq!(trim.to(), 15_000);
        trim.move_to(OnHandle::Start, false);
        assert_eq!(trim.to(), 0);
        trim.move_to(OnHandle::Back, false);
        assert_eq!(trim.to(), 0);
        trim.move_to(OnHandle::End, false);
        assert_eq!(trim.to(), 15_000);
    }

    #[test]
    fn points_the_wrong_way_round_are_named_and_not_moved() {
        let mut trim = every_second(15_000);
        trim.set_from(8000);
        trim.set_to(3000);
        assert_eq!((trim.from(), trim.to(), trim.selected()), (8000, 3000, 0));
        assert_eq!(trim.wrong(), Some("Set the out point after the in point."));
        trim.set_to(8000);
        assert_eq!(trim.wrong(), Some("Set the out point after the in point."));
        trim.set_to(8199);
        assert_eq!(trim.wrong(), Some("A trim has to be at least 200 ms long."));
        trim.set_to(8200);
        assert_eq!(trim.wrong(), None);
    }

    #[test]
    fn ticks_can_be_told_apart() {
        let trim = every_second(10_000);
        assert_eq!(trim.ticks(700.0), [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9]);
        // An hour: a tick for each second would be a grey bar.
        let long = every_second(3_600_000).ticks(700.0);
        assert!((100..=140).contains(&long.len()), "{}", long.len());
        assert!(long.windows(2).all(|two| (two[1] - two[0]) * 700.0 >= APART));
        assert!(Trim::new(10_000).unwrap().ticks(700.0).is_empty());
    }

    #[test]
    fn places_and_moments_belong_together() {
        assert_eq!(moment(0.0, 15_000), 0);
        assert_eq!(moment(1.0, 15_000), 15_000);
        assert_eq!(moment(-0.5, 15_000), 0, "dragged past the beginning");
        assert_eq!(moment(2.0, 15_000), 15_000, "dragged past the end");
        assert_eq!(moment(1.0 / 3.0, 10_000), 3333);
        assert_eq!(moment(0.5, 0), 0);
        assert_eq!(part_of(500, 0), 0.0);
        assert_eq!(part_of(90_000, 60_000), 1.0);
        assert_eq!(part_of(15_000, 60_000), 0.25);
    }

    #[test]
    fn the_clock_shows_tenths() {
        assert_eq!(clock(0), "0:00.0");
        assert_eq!(clock(5700), "0:05.7");
        assert_eq!(clock(5799), "0:05.7");
        assert_eq!(clock(65_400), "1:05.4");
        assert_eq!(clock(3_725_000), "62:05.0");
    }
}
