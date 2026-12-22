//! The pictures of clips and screenshots: read and shrunk on other threads, a few
//! at a time and only for what is on the screen. The last ones that have left it
//! are kept.
//!
//! The recorder saves them 640 pixels wide. A card is less than half of that, so
//! keeping them as they are would take four times the memory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;
use image::imageops::FilterType;

/// More at a time would take the processor away from the game.
const AT_ONCE: usize = 4;

/// How many are kept of those that have scrolled away: about a screen full.
const SPARE: usize = 16;

/// Widths are rounded up to a multiple of this, so that dragging the edge of the
/// window does not read every picture again and again.
const STEP: u32 = 32;

/// How large a picture is drawn, in pixels of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    width: u32,
    height: u32,
}

impl Extent {
    /// `width` and `height` are logical pixels, `scale` is that of the screen.
    pub fn new((width, height): (f32, f32), scale: f32) -> Self {
        let wide = ((width * scale).ceil().max(1.0) as u32).next_multiple_of(STEP);
        Self { width: wide, height: (wide as f32 * height / width.max(1.0)).ceil() as u32 }
    }

    /// Pixels of the screen, and not one more.
    pub fn exactly((width, height): (u32, u32)) -> Self {
        Self { width, height }
    }
}

struct Picture {
    /// `None` if there is none, or none that can be read.
    image: Option<Arc<RenderImage>>,
    made_for: Extent,
    /// In which frame it was drawn last.
    drawn: u64,
}

#[derive(Default)]
pub struct Thumbs {
    pictures: HashMap<PathBuf, Picture>,
    /// What is missing, from top to bottom, and whether it can be seen already.
    wanted: Vec<(PathBuf, Extent, bool)>,
    loading: Vec<PathBuf>,
    frame: u64,
    /// Taken out, but still in the memory of the graphics card.
    old: Vec<Arc<RenderImage>>,
}

impl Thumbs {
    /// The screen is drawn anew. What it wanted before may have scrolled away.
    pub fn begin(&mut self) {
        self.frame += 1;
        self.wanted.clear();
    }

    /// The picture, if it is there. If not, or if it is too small, it is put on
    /// the list. `seen` is false for what is just beyond the edge of the screen.
    pub fn get(&mut self, path: PathBuf, size: Extent, seen: bool) -> Option<Arc<RenderImage>> {
        let there = self.pictures.get_mut(&path).map(|picture| {
            picture.drawn = self.frame;
            (picture.image.clone(), picture.made_for.width >= size.width)
        });
        match there {
            Some((image, true)) => image,
            other => {
                if !self.loading.contains(&path) {
                    self.wanted.push((path, size, seen));
                }
                other.and_then(|(image, _)| image)
            }
        }
    }

    /// What to read next. `None` if enough is being read, or nothing is missing.
    pub fn next(&mut self) -> Option<(PathBuf, Extent)> {
        if self.loading.len() >= AT_ONCE {
            return None;
        }
        let first = self.wanted.iter().position(|(.., seen)| *seen).unwrap_or(0);
        let (path, size, _) = (first < self.wanted.len()).then(|| self.wanted.remove(first))?;
        self.loading.push(path.clone());
        Some((path, size))
    }

    pub fn loaded(&mut self, path: PathBuf, size: Extent, image: Option<Arc<RenderImage>>) {
        self.loading.retain(|other| *other != path);
        let picture = Picture { image, made_for: size, drawn: self.frame };
        let before = self.pictures.insert(path, picture);
        self.old.extend(before.and_then(|picture| picture.image));
        let away = |picture: &&Picture| picture.drawn < self.frame;
        while self.pictures.values().filter(away).count() > SPARE {
            let oldest = self.pictures.iter().min_by_key(|(_, picture)| picture.drawn);
            let Some(path) = oldest.map(|(path, _)| path.clone()) else { break };
            let gone = self.pictures.remove(&path);
            self.old.extend(gone.and_then(|picture| picture.image));
        }
    }

    /// The screen is left. Only what was on it is kept, for whoever comes back.
    pub fn rest(&mut self) {
        let now = self.frame;
        let away = self.pictures.extract_if(|_, picture| picture.drawn < now);
        self.old.extend(away.filter_map(|(_, picture)| picture.image));
    }

    /// A picture that was missing may be there by now.
    pub fn try_again(&mut self) {
        self.pictures.retain(|_, picture| picture.image.is_some());
    }

    /// What the graphics card can forget.
    pub fn take_old(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.old)
    }
}

/// Reads a picture and shrinks it so that it just covers `size`. Not for the
/// thread that draws.
pub fn read(path: &Path, size: Extent) -> Option<Arc<RenderImage>> {
    let file = std::fs::read(path).ok()?;
    let picture = image::load_from_memory_with_format(&file, image::ImageFormat::Jpeg).ok()?;
    let mut picture = picture.into_rgba8();
    let (width, height) = picture.dimensions();
    let across = size.width as f32 / width as f32;
    let down = size.height as f32 / height as f32;
    let scale = across.max(down);
    if scale < 1.0 {
        let to = |length: u32| ((length as f32 * scale).round() as u32).max(1);
        picture = image::imageops::resize(&picture, to(width), to(height), FilterType::Triangle);
    }
    // gpui keeps blue first.
    for pixel in picture.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: (f32, f32) = (265.0, 166.0);

    fn path(number: usize) -> PathBuf {
        PathBuf::from(format!("{number}.jpg"))
    }

    fn picture() -> Option<Arc<RenderImage>> {
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))])))
    }

    #[test]
    fn a_little_wider_is_the_same_picture() {
        let size = Extent::new(CARD, 1.25);
        assert_eq!(size, Extent { width: 352, height: 221 });
        assert_eq!(size, Extent::new((270.0, 169.0), 1.25));
        assert!(Extent::new(CARD, 1.5).width > size.width);
    }

    #[test]
    fn four_are_read_at_a_time_from_top_to_bottom() {
        let (mut thumbs, size) = (Thumbs::default(), Extent::new(CARD, 1.0));
        thumbs.begin();
        for number in 0..10 {
            assert!(thumbs.get(path(number), size, true).is_none());
        }
        let first: Vec<_> = std::iter::from_fn(|| thumbs.next()).map(|(path, _)| path).collect();
        assert_eq!(first, (0..4).map(path).collect::<Vec<_>>());
        thumbs.loaded(path(0), size, picture());
        assert_eq!(thumbs.next(), Some((path(4), size)));
        assert_eq!(thumbs.next(), None);
        assert!(thumbs.get(path(0), size, true).is_some());
    }

    #[test]
    fn what_can_be_seen_comes_first() {
        let (mut thumbs, size) = (Thumbs::default(), Extent::new(CARD, 1.0));
        thumbs.begin();
        for (number, seen) in [(0, false), (1, true), (2, true), (3, false)] {
            thumbs.get(path(number), size, seen);
        }
        let order: Vec<_> = std::iter::from_fn(|| thumbs.next()).map(|(path, _)| path).collect();
        assert_eq!(order, [1, 2, 0, 3].map(path));
    }

    #[test]
    fn what_has_scrolled_away_is_not_read_any_more() {
        let (mut thumbs, size) = (Thumbs::default(), Extent::new(CARD, 1.0));
        thumbs.begin();
        (0..8).for_each(|number| drop(thumbs.get(path(number), size, true)));
        while thumbs.next().is_some() {}
        thumbs.begin();
        // Two of those being read are still there. They are not read twice.
        (2..20).for_each(|number| drop(thumbs.get(path(number), size, true)));
        (0..4).for_each(|number| thumbs.loaded(path(number), size, picture()));
        assert_eq!(thumbs.next(), Some((path(4), size)));
    }

    #[test]
    fn a_larger_one_replaces_a_smaller_one_once_it_is_there() {
        let (mut thumbs, size) = (Thumbs::default(), Extent::new(CARD, 1.0));
        let large = Extent::new((460.0, 288.0), 1.0);
        thumbs.begin();
        thumbs.loaded(path(1), size, picture());
        assert!(thumbs.get(path(1), large, true).is_some(), "the small one until then");
        assert_eq!(thumbs.next(), Some((path(1), large)));
        thumbs.loaded(path(1), large, picture());
        assert_eq!(thumbs.take_old().len(), 1);
        assert!(thumbs.get(path(1), size, true).is_some());
        assert_eq!(thumbs.next(), None, "the large one does for both");
    }

    /// Draws these clips and reads what is missing.
    fn draw(thumbs: &mut Thumbs, numbers: std::ops::Range<usize>) {
        thumbs.begin();
        let size = Extent::new(CARD, 1.0);
        numbers.for_each(|number| drop(thumbs.get(path(number), size, true)));
        while let Some((path, size)) = thumbs.next() {
            thumbs.loaded(path, size, picture());
        }
    }

    #[test]
    fn of_what_has_scrolled_away_the_last_is_kept() {
        let mut thumbs = Thumbs::default();
        (0..=SPARE).for_each(|number| draw(&mut thumbs, number..number + 1));
        assert!(thumbs.take_old().is_empty());
        // Back to the first one, and then on.
        draw(&mut thumbs, 0..1);
        draw(&mut thumbs, SPARE + 1..SPARE + 2);
        assert_eq!(thumbs.take_old().len(), 1);
        let mut there = |number| thumbs.get(path(number), Extent::new(CARD, 1.0), true).is_some();
        assert!(there(0) && !there(1) && there(2));
    }

    #[test]
    fn of_a_screen_that_is_left_only_what_was_on_it_is_kept() {
        let mut thumbs = Thumbs::default();
        draw(&mut thumbs, 0..3);
        draw(&mut thumbs, 3..5);
        thumbs.rest();
        assert_eq!(thumbs.take_old().len(), 3);
        let mut there = |number| thumbs.get(path(number), Extent::new(CARD, 1.0), true).is_some();
        assert!(there(3) && there(4) && !there(0));
    }

    /// A large screen shows many more clips than are kept otherwise. If one of them
    /// were let go, it would be read again at once, and then the next one, forever.
    #[test]
    fn nothing_on_the_screen_is_let_go() {
        let mut thumbs = Thumbs::default();
        draw(&mut thumbs, 0..10 * SPARE);
        draw(&mut thumbs, 0..10 * SPARE);
        assert!(thumbs.take_old().is_empty());
        assert_eq!(thumbs.pictures.len(), 10 * SPARE);
    }

    #[test]
    fn one_that_is_missing_is_not_looked_for_in_every_frame() {
        let (mut thumbs, size) = (Thumbs::default(), Extent::new(CARD, 1.0));
        thumbs.begin();
        thumbs.loaded(path(1), size, None);
        assert!(thumbs.get(path(1), size, true).is_none());
        assert_eq!(thumbs.next(), None);
        thumbs.try_again();
        assert!(thumbs.get(path(1), size, true).is_none());
        assert_eq!(thumbs.next(), Some((path(1), size)));
    }

    #[test]
    fn a_picture_is_shrunk_until_it_just_covers_the_card() {
        let folder = std::env::temp_dir().join(format!("trix-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.jpg");
        let size = Extent { width: 352, height: 221 };
        for (width, height, expected) in [
            (640, 400, (354, 221)),
            // Wider than the card: the height decides.
            (640, 268, (528, 221)),
            // Smaller than the card: left alone.
            (160, 100, (160, 100)),
        ] {
            image::RgbImage::from_pixel(width, height, image::Rgb([200, 100, 0]))
                .save(&file)
                .unwrap();
            let picture = read(&file, size).unwrap();
            let got = picture.size(0);
            assert_eq!((got.width.0, got.height.0), expected);
            let first = &picture.as_bytes(0).unwrap()[..4];
            assert!(first[0] < 10 && first[2] > 190 && first[3] == 255, "{first:?}");
        }
        std::fs::write(&file, b"not a picture").unwrap();
        assert!(read(&file, size).is_none());
        assert!(read(&folder.join("missing.jpg"), size).is_none());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
