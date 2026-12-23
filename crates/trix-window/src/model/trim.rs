//! The part of a clip that is to be kept: from its In to its Out point.
//!
//! The recorder cuts without encoding anew, so a trim can only begin at a
//! keyframe. The In point is shown where the cut will really be, and not where
//! it was put.

use trix_proto::share::part_fits;

use super::keys::OnHandle;

/// The recorder refuses anything shorter.
const SHORTEST: u64 = 200;

/// Nobody wants to show less of a clip to others.
const SHOWN: u64 = 1000;

/// How far a step of the In point goes as long as no keyframe is known.
const WITHOUT_KEYFRAMES: u64 = 1000;

/// How close two ticks may stand, in pixels.
const APART: f32 = 5.0;

/// A keyframe: a place where a clip can be cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    pub at: u64,
    /// How much of the clip's file comes before it.
    pub before: u64,
}

/// All times are milliseconds from the beginning of the clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trim {
    length: u64,
    /// How large the clip is.
    bytes: u64,
    from: u64,
    to: u64,
    /// In order. Empty until the recorder has answered, and also if it cannot
    /// tell.
    cuts: Vec<Cut>,
}

impl Trim {
    /// The whole clip. `None` if the library does not know how long it is: the
    /// recorder does not trim such a clip.
    pub fn new(length: u64, bytes: u64) -> Option<Self> {
        (length > 0).then(|| Self { length, bytes, from: 0, to: length, cuts: Vec::new() })
    }

    /// The last part of a clip that is no larger than `limit`: whoever saves a clip does
    /// so after the moment it is about. `None` if not even a second of it is.
    pub fn last(length: u64, bytes: u64, cuts: &[Cut], limit: u64) -> Option<Self> {
        let mut trim = Self::new(length, bytes)?;
        trim.set_cuts(cuts.to_vec());
        trim.last_part(limit)
    }

    /// The same of a clip that somebody has begun to trim already.
    pub fn last_part(&self, limit: u64) -> Option<Self> {
        let from = if self.cuts.is_empty() {
            // The recorder will begin at the keyframe before this, wherever that is.
            let fits = (0..=self.length).step_by(100).find(|at| self.fits_from(*at, limit))?;
            if fits == 0 { 0 } else { fits + WITHOUT_KEYFRAMES }
        } else {
            let mut places = self.cuts.iter().map(|cut| cut.at);
            places.find(|at| self.fits_from(*at, limit))?
        };
        let mut part = Self { to: self.length, ..self.clone() };
        part.set_from(from);
        (part.selected() >= SHOWN).then_some(part)
    }

    fn fits_from(&self, at: u64, limit: u64) -> bool {
        part_fits(self.bytes.saturating_sub(self.bytes_before(at)), limit)
    }

    pub fn from(&self) -> u64 {
        self.from
    }

    pub fn to(&self) -> u64 {
        self.to
    }

    /// The In point may have been set before they were known. Then it goes where
    /// the cut will be.
    pub fn knows_cuts(&self) -> bool {
        !self.cuts.is_empty()
    }

    pub fn set_cuts(&mut self, mut cuts: Vec<Cut>) {
        cuts.retain(|cut| cut.at <= self.length);
        cuts.sort_unstable_by_key(|cut| cut.at);
        self.cuts = cuts;
        self.set_from(self.from);
    }

    pub fn set_from(&mut self, at: u64) {
        let at = at.min(self.length);
        self.from = if self.cuts.is_empty() {
            at
        } else {
            self.cuts.iter().rev().find(|cut| cut.at <= at).map_or(0, |cut| cut.at)
        };
    }

    pub fn set_to(&mut self, at: u64) {
        self.to = at.min(self.length);
    }

    pub fn move_from(&mut self, how: OnHandle) {
        let from = self.from;
        let mut cuts = self.cuts.iter().map(|cut| cut.at);
        self.set_from(match how {
            OnHandle::Start => 0,
            OnHandle::End => self.length,
            OnHandle::Back if self.cuts.is_empty() => from.saturating_sub(WITHOUT_KEYFRAMES),
            OnHandle::Forth if self.cuts.is_empty() => from + WITHOUT_KEYFRAMES,
            OnHandle::Back => cuts.rfind(|at| *at < from).unwrap_or(from),
            OnHandle::Forth => cuts.find(|at| *at > from).unwrap_or(from),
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

    /// How large the file with this part will be.
    pub fn size(&self) -> u64 {
        self.bytes_before(self.to).saturating_sub(self.bytes_before(self.from))
    }

    /// How much of the file comes before a moment. Known where a keyframe is. Between two
    /// of them it grows evenly, more or less.
    fn bytes_before(&self, at: u64) -> u64 {
        let next = self.cuts.partition_point(|cut| cut.at <= at);
        let start = next.checked_sub(1).and_then(|last| self.cuts.get(last)).copied();
        let start = start.unwrap_or(Cut { at: 0, before: 0 });
        let end = Cut { at: self.length, before: self.bytes };
        let end = self.cuts.get(next).copied().unwrap_or(end);
        let part = part_of(at.saturating_sub(start.at), end.at.saturating_sub(start.at));
        start.before + (end.before.saturating_sub(start.before) as f64 * f64::from(part)) as u64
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
        for cut in &self.cuts {
            let tick = part_of(cut.at, self.length);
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

    const MB: u64 = 1024 * 1024;

    /// A second of each clip here has a megabyte.
    fn cuts(places: &[u64]) -> Vec<Cut> {
        places.iter().map(|at| Cut { at: *at, before: at * MB / 1000 }).collect()
    }

    fn trim(length: u64, places: &[u64]) -> Trim {
        let mut trim = Trim::new(length, length * MB / 1000).unwrap();
        trim.set_cuts(cuts(places));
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
        assert_eq!(Trim::new(0, 5), None, "a clip whose length nobody knows");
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
        let mut trim = Trim::new(15_000, 1).unwrap();
        trim.set_from(2500);
        assert_eq!(trim.from(), 2500);
        // And follows as soon as they are known.
        trim.set_cuts(cuts(&[0, 1000, 2000, 3000]));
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
        let mut trim = Trim::new(15_000, 1).unwrap();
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
        assert!(Trim::new(10_000, 1).unwrap().ticks(700.0).is_empty());
    }

    #[test]
    fn a_part_is_as_large_as_what_lies_between_its_ends() {
        // A calm second, a wild one, and one that is half as long.
        let places = [(0, 1000), (1000, 2 * MB), (2000, 7 * MB)];
        let mut trim = Trim::new(2500, 8 * MB).unwrap();
        trim.set_cuts(places.map(|(at, before)| Cut { at, before }).to_vec());
        assert_eq!(trim.size(), 8 * MB - 1000);
        trim.set_from(1000);
        assert_eq!(trim.size(), 6 * MB);
        // The Out point may stand anywhere.
        trim.set_to(1500);
        assert_eq!(trim.size(), 5 * MB / 2);
        trim.set_to(2250);
        assert_eq!(trim.size(), 11 * MB / 2);
        trim.set_to(500);
        assert_eq!(trim.size(), 0, "the wrong way round");

        // As long as nobody knows more, each second counts the same.
        let mut even = Trim::new(10_000, 10 * MB).unwrap();
        even.set_from(7500);
        assert_eq!(even.size(), 5 * MB / 2);
    }

    #[test]
    fn the_last_part_that_fits_is_found() {
        let all: Vec<u64> = (0..30_000).step_by(1000).collect();
        let last = |limit| Trim::last(30_000, 30 * MB, &cuts(&all), limit);
        let ends = |limit| last(limit).map(|trim| (trim.from(), trim.to()));
        // One second is a megabyte, and twenty would be a little too much.
        assert_eq!(ends(20 * MB), Some((11_000, 30_000)));
        assert_eq!(ends(100 * MB), Some((0, 30_000)));
        assert!(part_fits(last(20 * MB).unwrap().size(), 20 * MB));
        assert_eq!(ends(MB), None, "not even the last second");
        assert_eq!(Trim::last(0, 30 * MB, &[], 20 * MB), None);
    }

    /// Where the cut will be is not known yet. It may be a second earlier.
    #[test]
    fn without_keyframes_the_last_part_is_a_little_shorter() {
        let last = Trim::last(30_000, 30 * MB, &[], 20 * MB).unwrap();
        assert_eq!((last.from(), last.to()), (11_100, 30_000));
        let all = Trim::last(10_000, 10 * MB, &[], 20 * MB).unwrap();
        assert_eq!(all.from(), 0);
        assert_eq!(Trim::last(30_000, 30 * MB, &[], MB), None);
    }

    /// What lies after its last keyframe can be too short to be worth it.
    #[test]
    fn less_than_a_second_is_no_part() {
        let two = [Cut { at: 0, before: 0 }, Cut { at: 1900, before: 25 * MB }];
        assert_eq!(Trim::last(2899, 26 * MB, &two, 20 * MB), None);
        assert!(Trim::last(2900, 26 * MB, &two, 20 * MB).is_some());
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
