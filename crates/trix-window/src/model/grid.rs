//! Where every clip stands on the Clips screen, and which one an arrow key
//! leads to.
//!
//! All heights are known before anything is drawn. So only the rows on the
//! screen have to be built, however many clips there are, and the scroll
//! position can be kept when the rows change.
//!
//! Lengths are logical pixels, measured from the top of the list. A *place* is
//! the number of a clip, counted from the newest.

use std::ops::Range;

use super::time::Day;

/// Above the first row and below the last one.
const PADDING: f32 = 28.;
const LATEST_LEAST: f32 = 226.;
/// Below the latest clip: space, and a line under it.
const LATEST_BELOW: f32 = 29.;

pub const DAY_ABOVE: f32 = 22.;
pub const DAY_LINE: f32 = 30.;
const DAY_BELOW: f32 = 14.;

const CARD_LEAST: f32 = 240.;
/// Between two columns, and between two rows.
const ACROSS: f32 = 18.;
const DOWN: f32 = 20.;
/// Title and time under the picture, with the space above them.
pub const CARD_TEXT: f32 = 46.;

pub const FOOTER_ABOVE: f32 = 24.;
const FOOTER_LINE: f32 = 18.;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    /// What the rows have from left to right.
    pub width: f32,
    /// Width of a picture to its height.
    pub ratio: f32,
    /// The newest clip has the large area on top.
    pub latest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Latest,
    /// The heading over the cards of a day.
    Day {
        day: Day,
        clips: usize,
        bytes: u64,
    },
    Cards,
    /// The last line.
    Footer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub what: What,
    pub top: f32,
    pub height: f32,
    /// The clips in it.
    pub places: Range<usize>,
}

impl Row {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    shape: Shape,
    columns: usize,
    rows: Vec<Row>,
    places: usize,
}

impl Grid {
    /// `clips` are the day and the size of each, in the order they are shown.
    pub fn new(shape: Shape, clips: impl IntoIterator<Item = (Day, u64)>) -> Self {
        let columns = ((shape.width + ACROSS) / (CARD_LEAST + ACROSS)).floor().max(1.) as usize;
        let mut grid = Self { shape, columns, rows: Vec::new(), places: 0 };
        let mut clips = clips.into_iter().peekable();
        if shape.latest && clips.next().is_some() {
            grid.add(What::Latest, grid.latest_picture().1.max(LATEST_LEAST) + LATEST_BELOW, 1);
        }
        while let Some((day, mut bytes)) = clips.next() {
            let mut count = 1;
            while let Some((_, more)) = clips.next_if(|(other, _)| *other == day) {
                bytes += more;
                count += 1;
            }
            let heading = What::Day { day, clips: count, bytes };
            grid.add(heading, DAY_ABOVE + DAY_LINE + DAY_BELOW, 0);
            let row = grid.card_picture().1 + CARD_TEXT;
            while count > columns {
                grid.add(What::Cards, row + DOWN, columns);
                count -= columns;
            }
            grid.add(What::Cards, row, count);
        }
        if grid.places > 0 {
            grid.add(What::Footer, FOOTER_ABOVE + FOOTER_LINE, 0);
        }
        grid
    }

    fn add(&mut self, what: What, height: f32, clips: usize) {
        // A heading brings its own space.
        let first = if matches!(what, What::Day { .. }) { PADDING - DAY_ABOVE } else { PADDING };
        let top = self.rows.last().map_or(first, Row::bottom);
        let places = self.places..self.places + clips;
        self.places = places.end;
        self.rows.push(Row { what, top, height, places });
    }

    /// Of everything, the space below the last row included.
    pub fn height(&self) -> f32 {
        self.rows.last().map_or(0., |row| row.bottom() + PADDING)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The rows that are at least partly between two heights.
    pub fn between(&self, top: f32, bottom: f32) -> &[Row] {
        let from = self.rows.partition_point(|row| row.bottom() <= top);
        let to = self.rows.partition_point(|row| row.top < bottom);
        self.rows.get(from..to).unwrap_or_default()
    }

    /// Width and height of the large picture.
    pub fn latest_picture(&self) -> (f32, f32) {
        let width = (self.shape.width * 0.412).clamp(300., 460.).min(self.shape.width).round();
        (width, (width / self.shape.ratio).round())
    }

    /// Width and height of the picture on a card. The card is as wide.
    pub fn card_picture(&self) -> (f32, f32) {
        let width = ((self.shape.width + ACROSS) / self.columns as f32 - ACROSS).floor().max(1.);
        (width, (width / self.shape.ratio).round())
    }

    /// Where a column begins.
    pub fn column(&self, column: usize) -> f32 {
        ((self.shape.width + ACROSS) * column as f32 / self.columns as f32).round()
    }

    /// The clip a key leads to from another one. `view` is how much of the list
    /// is on the screen.
    pub fn step(&self, place: usize, to: Move, view: f32) -> usize {
        let last = self.places.saturating_sub(1);
        let place = place.min(last);
        let Some(here) = self.row_of(place) else { return 0 };
        let above = || self.rows.iter().rev().filter(|row| row.places.end <= here.places.start);
        let below = || self.rows.iter().filter(|row| row.places.start >= here.places.end);
        let filled = |row: &&Row| !row.places.is_empty();
        let row = match to {
            Move::Left => return place.saturating_sub(1),
            Move::Right => return (place + 1).min(last),
            Move::First => return 0,
            Move::Last => return last,
            Move::Up => above().find(filled),
            Move::Down => below().find(filled),
            // As far as the screen shows, but at least one row.
            Move::PageUp => {
                let page = above().filter(filled).take_while(|row| row.top >= here.top - view);
                page.last().or_else(|| above().find(filled))
            }
            Move::PageDown => {
                let page = below().filter(filled).take_while(|row| row.top <= here.top + view);
                page.last().or_else(|| below().find(filled))
            }
        };
        let places = &row.unwrap_or(here).places;
        (places.start + place - here.places.start).min(places.end - 1)
    }

    fn row_of(&self, place: usize) -> Option<&Row> {
        self.rows.get(self.rows.partition_point(|row| row.places.end <= place))
    }

    /// Where to scroll to so that a clip is on the screen, from `scroll` and not
    /// farther than needed. `view` is how much of the list is seen there.
    pub fn reveal(&self, place: usize, scroll: f32, view: f32) -> f32 {
        let at = self.rows.partition_point(|row| row.places.end <= place);
        let Some(row) = self.rows.get(at) else { return scroll };
        let heading = at.checked_sub(1).and_then(|before| self.rows.get(before));
        let top = match heading.filter(|row| matches!(row.what, What::Day { .. })) {
            _ if row.places.start == 0 => 0.,
            Some(heading) => heading.top,
            None => row.top - DOWN,
        };
        let bottom =
            if row.places.end == self.places { self.height() } else { row.bottom() + DOWN };
        if top < scroll {
            top
        } else if bottom > scroll + view {
            // If both do not fit, what is above matters more.
            (bottom - view).min(top)
        } else {
            scroll
        }
    }

    /// What stands at the top of the screen: the first clip of its row, and how
    /// far the row is scrolled out.
    pub fn held(&self, scroll: f32) -> Option<(usize, f32)> {
        let rows = self.rows.iter().filter(|row| !row.places.is_empty());
        let row = rows.into_iter().find(|row| row.bottom() > scroll)?;
        Some((row.places.start, scroll - row.top))
    }

    /// Where to scroll to so that a clip stands where [`Grid::held`] said.
    pub fn hold(&self, place: usize, out: f32) -> Option<f32> {
        // Not farther out than its row is high, which may have changed.
        self.row_of(place).map(|row| (row.top + out.min(row.height - 1.)).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::super::time::Now;
    use super::*;

    const BYTES: u64 = 1000;

    fn day(number: i64) -> Day {
        Now { utc: number * 24 * 3600, offset: 0 }.day()
    }

    /// Clips of several days, newest day first, at today's window size.
    fn grid(latest: bool, width: f32, days: &[usize]) -> Grid {
        let clips = days
            .iter()
            .enumerate()
            .flat_map(|(at, clips)| std::iter::repeat_n((day(100 - at as i64), BYTES), *clips));
        Grid::new(Shape { width, ratio: 1.6, latest }, clips)
    }

    /// 1180 pixels of window, and four columns.
    const WIDE: f32 = 1116.;

    fn kinds(grid: &Grid) -> Vec<(String, Range<usize>)> {
        let name = |what| match what {
            What::Latest => "latest".to_string(),
            What::Day { clips, bytes, .. } => format!("day {clips} {bytes}"),
            What::Cards => "cards".to_string(),
            What::Footer => "footer".to_string(),
        };
        grid.rows().iter().map(|row| (name(row.what), row.places.clone())).collect()
    }

    #[test]
    fn the_latest_clip_the_days_and_their_cards_follow_each_other() {
        let expected = [
            ("latest", 0..1),
            ("day 6 6000", 1..1),
            ("cards", 1..5),
            ("cards", 5..7),
            ("day 4 4000", 7..7),
            ("cards", 7..11),
            ("footer", 11..11),
        ];
        let expected = expected.map(|(name, places)| (name.to_string(), places));
        assert_eq!(kinds(&grid(true, WIDE, &[7, 4])), expected);
    }

    #[test]
    fn without_the_large_area_every_clip_has_a_card() {
        let expected = [("day 2 2000", 0..0), ("cards", 0..2), ("footer", 2..2)];
        let expected = expected.map(|(name, places)| (name.to_string(), places));
        assert_eq!(kinds(&grid(false, WIDE, &[2])), expected);
        let one = [("latest", 0..1), ("footer", 1..1)];
        let one = one.map(|(name, places)| (name.to_string(), places));
        assert_eq!(kinds(&grid(true, WIDE, &[1])), one);
        let none = grid(true, WIDE, &[]);
        assert_eq!((none.rows().len(), none.height()), (0, 0.));
    }

    #[test]
    fn the_sizes_are_those_of_the_design() {
        let wide = grid(true, WIDE, &[9, 3]);
        assert_eq!(wide.latest_picture(), (460., 288.));
        assert_eq!(wide.card_picture(), (265., 166.));
        assert_eq!((0..4).map(|n| wide.column(n)).collect::<Vec<_>>(), [0., 284., 567., 851.]);
        let tops: Vec<f32> = wide.rows().iter().map(|row| row.top).collect();
        // Latest, heading, two rows with the space between them, heading, row.
        let first_day = 28. + 288. + 29.;
        let cards = first_day + 66.;
        let second_day = cards + 212. + 20. + 212.;
        let expected =
            [28., first_day, cards, cards + 232., second_day, second_day + 66., second_day + 278.];
        assert_eq!(tops, expected);
        assert_eq!(wide.height(), second_day + 278. + 42. + 28.);
        // The heading keeps its distance from the top when it comes first.
        let filtered = grid(false, WIDE, &[3]);
        assert_eq!(filtered.rows()[0].top + DAY_ABOVE, 28.);
    }

    #[test]
    fn cards_never_get_narrower_than_they_should() {
        for width in 200..3000 {
            let grid = grid(true, width as f32, &[30]);
            let (card, _) = grid.card_picture();
            let columns = grid.columns;
            assert!(card >= CARD_LEAST - 1. || columns == 1, "{width}: {columns} of {card}");
            let right = grid.column(columns - 1) + card;
            assert!((right - width as f32).abs() <= 1.5, "{width}: {right}");
            for column in 1..columns {
                let gap = grid.column(column) - grid.column(column - 1) - card;
                assert!((ACROSS - 1.0..=ACROSS + 1.5).contains(&gap), "{width}: {gap}");
            }
        }
    }

    #[test]
    fn only_the_rows_on_the_screen_are_given() {
        let grid = grid(true, WIDE, &[200, 200]);
        let all = grid.rows();
        assert_eq!(grid.between(0., grid.height()).len(), all.len());
        assert_eq!(grid.between(0., 28.).len(), 0);
        assert_eq!(grid.between(0., 28.1)[0].what, What::Latest);
        for scroll in (0..grid.height() as usize).step_by(37) {
            let (top, bottom) = (scroll as f32, scroll as f32 + 700.);
            let seen = grid.between(top, bottom);
            assert!(seen.len() <= 6, "{}", seen.len());
            let expected = all.iter().filter(|row| row.top < bottom && row.bottom() > top);
            assert!(expected.eq(seen), "{scroll}");
        }
        assert_eq!(grid.between(grid.height() + 5., grid.height() + 700.).len(), 0);
        assert_eq!(grid.between(700., 0.).len(), 0);
    }

    #[test]
    fn arrows_go_across_days() {
        // 0 | 1 2 3 4 | 5 6 | 7 8 9 10 | 11
        let grid = grid(true, WIDE, &[7, 5]);
        let step = |place, to| grid.step(place, to, 700.);
        assert_eq!(step(0, Move::Left), 0);
        assert_eq!(step(0, Move::Right), 1);
        assert_eq!(step(6, Move::Right), 7);
        assert_eq!(step(7, Move::Left), 6);
        assert_eq!(step(11, Move::Right), 11);
        assert_eq!(step(0, Move::Up), 0);
        assert_eq!(step(0, Move::Down), 1);
        assert_eq!(step(3, Move::Up), 0);
        assert_eq!(step(2, Move::Down), 6);
        assert_eq!(step(4, Move::Down), 6, "a shorter row gives its last card");
        assert_eq!(step(6, Move::Down), 8);
        assert_eq!(step(10, Move::Up), 6);
        assert_eq!(step(10, Move::Down), 11);
        assert_eq!(step(11, Move::Down), 11);
        assert_eq!(step(9, Move::First), 0);
        assert_eq!(step(0, Move::Last), 11);
        assert_eq!(step(99, Move::Left), 10, "a place that is gone");
        assert_eq!(super::tests::grid(true, WIDE, &[]).step(3, Move::Down, 700.), 0);
    }

    #[test]
    fn a_page_is_what_the_screen_shows() {
        // One column, rows of 742: less than one of them fits.
        let narrow = grid(false, 250., &[9]);
        assert_eq!(narrow.step(3, Move::PageDown, 100.), 4);
        assert_eq!(narrow.step(3, Move::PageUp, 100.), 2);
        // Rows of 232, three of them on the screen.
        let grid = grid(true, WIDE, &[81]);
        assert_eq!(grid.step(6, Move::PageDown, 700.), 18);
        assert_eq!(grid.step(18, Move::PageUp, 700.), 6);
        assert_eq!(grid.step(6, Move::PageUp, 700.), 0);
        assert_eq!(grid.step(78, Move::PageDown, 700.), 78);
        assert_eq!(grid.step(70, Move::PageDown, 700.), 78);
    }

    #[test]
    fn every_clip_can_be_reached_with_every_key() {
        let grid = grid(true, WIDE, &[7, 1, 5, 4, 12, 3]);
        for (to, back) in [
            (Move::Right, Move::Left),
            (Move::Down, Move::Up),
            (Move::PageDown, Move::PageUp),
            (Move::Last, Move::First),
        ] {
            for (to, end) in [(to, 31), (back, 0)] {
                let mut place = 31 - end;
                for _ in 0..32 {
                    let next = grid.step(place, to, 500.);
                    assert!((next >= place) == (end == 31) || next == place);
                    place = next;
                }
                let row = grid.row_of(place).unwrap();
                assert!(row.places.contains(&end), "{to:?} ends at {place}");
            }
        }
    }

    #[test]
    fn a_clip_is_scrolled_into_view_and_not_farther() {
        let grid = grid(true, WIDE, &[17, 17]);
        let view = 712.;
        for place in 0..34 {
            let row = grid.row_of(place).unwrap().clone();
            for scroll in [0., 300., 900., grid.height() - view] {
                let there = grid.reveal(place, scroll, view);
                assert!(there <= row.top && there + view >= row.bottom(), "{place} from {scroll}");
                assert!((0. ..=grid.height() - view).contains(&there), "{place}: {there}");
                assert_eq!(grid.reveal(place, there, view), there, "{place} from {scroll}");
                if scroll <= row.top - 66. && scroll + view >= row.bottom() + 72. {
                    assert_eq!(there, scroll, "{place} was on the screen");
                }
            }
        }
        assert_eq!(grid.reveal(0, 500., view), 0.);
        assert_eq!(grid.reveal(33, 0., view), grid.height() - view, "with the last line");
        // The first row of a day comes with its heading.
        let mut days = grid.rows().iter().filter(|row| matches!(row.what, What::Day { .. }));
        let heading = days.next_back().unwrap();
        assert_eq!(grid.reveal(17, grid.height(), view), heading.top);
        assert_eq!(grid.reveal(99, 12., view), 12.);
        // A view that is lower than a row shows its upper part.
        assert_eq!(grid.reveal(5, 0., 100.), grid.row_of(5).unwrap().top - DOWN);
    }

    #[test]
    fn the_place_is_kept_when_the_rows_change() {
        let before = grid(true, WIDE, &[41]);
        let scroll = before.rows()[4].top + 30.;
        let (place, out) = before.held(scroll).unwrap();
        assert_eq!((place, out), (9, 30.));
        // A clip has come in above.
        let after = grid(true, WIDE, &[42]);
        let there = after.hold(place + 1, out).unwrap();
        assert_eq!(after.row_of(10).unwrap().top + 30., there);
        // Fewer columns.
        let narrow = grid(true, 800., &[41]);
        let there = narrow.hold(place, out).unwrap();
        assert!(narrow.between(there, there + 1.)[0].places.contains(&place));
        // At the top it stays at the top.
        assert_eq!(after.hold(0, before.held(0.).unwrap().1), Some(0.));
        // A row that is not as high as the one before.
        let (place, out) = before.held(300.).unwrap();
        assert_eq!((place, out), (0, 272.));
        let filtered = grid(false, WIDE, &[41]);
        let row = filtered.row_of(0).unwrap();
        assert_eq!(filtered.hold(0, out), Some(row.bottom() - 1.));
        assert_eq!(before.held(before.height()), None);
        assert_eq!(before.hold(41, 0.), None);
    }
}
