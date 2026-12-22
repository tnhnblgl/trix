//! A long list of pictures by day: where everything is, how far it is scrolled,
//! and which of the pictures are in memory. The clips are shown in one, and so
//! are the screenshots.
//!
//! What a row looks like, and what is selected, is up to whoever shows it.

use std::path::Path;
use std::sync::Arc;

use gpui::{
    AccessibleAction, App, BoxShadow, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight,
    IntoElement, ObjectFit, Pixels, Point, RenderImage, Role, ScrollHandle, SharedString, Stateful,
    Window, div, img, point, prelude::*, px, relative,
};

use super::controls::Button;
use super::icons::{self, icon};
use super::in_sight::scrolls;
use super::menu::Menu;
use super::scrollbar::{Grip, scrollbar};
use super::theme::*;
use super::thumbs::{Extent, Thumbs};
use crate::model::grid::{DAY_LINE, Grid, Move, Row, Shape};
use crate::model::library::Library;
use crate::model::shots::Shots;
use crate::model::time::{Day, Hours, Now};

/// On both sides of the list.
pub const SIDE: f32 = 32.0;

/// Rows this far above and below the screen are drawn as well, so that their
/// pictures are there when they come into sight.
const BEYOND: f32 = 300.0;

/// One notch of the wheel scrolls three lines of this height.
const WHEEL_LINE: f32 = 34.0;

/// Of the sides of a picture. Anything wider is cut off.
const WIDEST: f32 = 16.0 / 9.0;

/// What all rows of one frame have in common.
#[derive(Clone, Copy)]
pub struct Frame {
    pub now: Now,
    pub hours: Hours,
    /// Pixels of the screen for each logical one.
    pub scale: f32,
}

/// What a gallery shows: things with an id and a day, the newest first.
pub trait Pictures {
    /// Grows whenever they may be others, or in other places.
    fn revision(&self) -> u64;
    fn count(&self) -> usize;
    fn place_of(&self, id: &str) -> Option<usize>;
    fn id_at(&self, place: usize) -> Option<&str>;
    /// When each was made, and how many bytes it has.
    fn days(&self) -> impl Iterator<Item = (Day, u64)>;
    /// Width and height of the newest.
    fn size(&self) -> Option<(u32, u32)>;
}

impl Pictures for Library {
    fn revision(&self) -> u64 {
        self.revision()
    }

    fn count(&self) -> usize {
        self.len()
    }

    fn place_of(&self, id: &str) -> Option<usize> {
        self.place_of(id)
    }

    fn id_at(&self, place: usize) -> Option<&str> {
        self.clip(place).map(|clip| clip.meta.id.as_str())
    }

    fn days(&self) -> impl Iterator<Item = (Day, u64)> {
        self.clips().map(|clip| (clip.made.day(), clip.meta.bytes))
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.clip(0).map(|clip| (clip.meta.width, clip.meta.height))
    }
}

impl Pictures for Shots {
    fn revision(&self) -> u64 {
        self.revision()
    }

    fn count(&self) -> usize {
        self.len()
    }

    fn place_of(&self, id: &str) -> Option<usize> {
        self.place_of(id)
    }

    fn id_at(&self, place: usize) -> Option<&str> {
        self.shot(place).map(|shot| shot.meta.id.as_str())
    }

    fn days(&self) -> impl Iterator<Item = (Day, u64)> {
        self.iter().map(|shot| (shot.made.day(), shot.meta.bytes))
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.shot(0).map(|shot| (shot.meta.width, shot.meta.height))
    }
}

/// How the rows were laid out, and how far they are scrolled. Whatever stands on
/// the screen stays where it is as long as this is the same.
#[derive(Clone, Copy)]
pub struct Stand {
    of: Option<(u64, Shape)>,
    scroll: f32,
}

impl Stand {
    pub fn is_still(&self, now: Stand) -> bool {
        self.of == now.of && (self.scroll - now.scroll).abs() <= 1.0
    }
}

pub struct Gallery {
    /// The whole list is one control. Which picture the keys are on is not its
    /// affair.
    pub focus: FocusHandle,
    pub thumbs: Thumbs,
    scroll: ScrollHandle,
    grip: Grip,
    grid: Grid,
    /// What the grid was made for.
    grid_of: Option<(u64, Shape)>,
    held: Option<Held>,
}

/// What stands at the top of the screen. It stays there when the rows change:
/// because the window gets wider, or because something arrives above it.
struct Held {
    id: String,
    place: usize,
    out: f32,
    /// The scroll position this is true for.
    scroll: f32,
}

impl Gallery {
    pub fn new(cx: &App) -> Self {
        let nowhere = Shape { width: 0.0, ratio: 1.0, latest: false };
        Self {
            focus: cx.focus_handle().tab_stop(true),
            thumbs: Thumbs::default(),
            scroll: ScrollHandle::new(),
            grip: Grip::default(),
            grid: Grid::new(nowhere, []),
            grid_of: None,
            held: None,
        }
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    pub fn stand(&self) -> Stand {
        Stand { of: self.grid_of, scroll: self.scrolled() }
    }

    pub fn scrolled(&self) -> f32 {
        f32::from(-self.scroll.offset().y)
    }

    fn scroll_to(&self, scroll: f32) {
        self.scroll.set_offset(point(px(0.0), px(-scroll)));
    }

    /// Back to the beginning, whatever stood at the top until now.
    pub fn rewind(&mut self) {
        self.scroll_to(0.0);
        self.held = None;
    }

    /// How much of the list can be seen, if so much of its lower end is covered.
    pub fn view(&self, covered: f32) -> f32 {
        f32::from(self.scroll.bounds().size.height) - covered
    }

    /// Brings the rows in line with the pictures and the width of the window.
    /// `latest`: the first one stands large above the others.
    pub fn lay_out(&mut self, pictures: &impl Pictures, latest: bool, window: &Window) {
        let ratio = match pictures.size() {
            Some((width, height)) if height > 0 => width as f32 / height as f32,
            _ => WIDEST,
        };
        let shape = Shape {
            width: f32::from(window.viewport_size().width) - 2.0 * SIDE,
            ratio: ratio.clamp(1.6, WIDEST),
            latest,
        };
        let now = Some((pictures.revision(), shape));
        if self.grid_of != now {
            self.grid = Grid::new(shape, pictures.days());
            self.grid_of = now;
            self.hold(pictures);
        }
        let scroll = self.scrolled();
        if self.held.as_ref().is_none_or(|held| (held.scroll - scroll).abs() > 1.0) {
            self.held = self.grid.held(scroll).and_then(|(place, out)| {
                let id = pictures.id_at(place)?.to_string();
                Some(Held { id, place, out, scroll })
            });
        }
    }

    /// Scrolls so that what stood at the top of the screen still does. At the very
    /// top, the top stays in sight instead.
    fn hold(&mut self, pictures: &impl Pictures) {
        if self.scrolled() <= 0.0 {
            self.held = None;
            return;
        }
        let Some(held) = &mut self.held else { return };
        let last = pictures.count().saturating_sub(1);
        held.place = pictures.place_of(&held.id).unwrap_or(held.place.min(last));
        if let Some(scroll) = self.grid.hold(held.place, held.out) {
            held.scroll = scroll;
            self.scroll.set_offset(point(px(0.0), px(-scroll)));
        }
    }

    /// Where a key leads to from here. The first arrow only shows where the keys
    /// are, as in Explorer: `marked` is whether one sees that already.
    pub fn step(&self, here: usize, to: Move, marked: bool, covered: f32) -> usize {
        let arrow = matches!(to, Move::Left | Move::Right | Move::Up | Move::Down);
        if arrow && !marked { here } else { self.grid.step(here, to, self.view(covered)) }
    }

    /// Scrolls until this one can be seen. The rows have to be laid out.
    pub fn reveal(&mut self, place: usize, covered: f32) {
        let view = self.view(covered);
        if view > 0.0 {
            self.scroll_to(self.grid.reveal(place, self.scrolled(), view));
        }
    }

    /// The screen is left: see [`Thumbs::rest`].
    pub fn rest(&mut self, window: &mut Window) {
        self.thumbs.rest();
        self.drop_old(window);
    }

    /// The graphics card has a copy of every picture, and forgets it here.
    pub fn drop_old(&mut self, window: &mut Window) {
        for picture in self.thumbs.take_old() {
            let _ = window.drop_image(picture);
        }
    }

    /// The rows to draw, and whether each can be seen or only soon will be. Their
    /// pictures have to be asked for after this, and before
    /// [`Gallery::read_pictures`].
    pub fn rows(&mut self, window: &Window) -> Vec<(Row, bool)> {
        // If the window has just become higher, the list will be scrolled back a
        // little once it is laid out. Those rows are needed, too.
        let high = f32::from(window.viewport_size().height);
        let top = self.scrolled().min(self.grid.height() - high).max(0.0);
        let bottom = self.scrolled() + high;
        self.thumbs.begin();
        let seen = |row: &Row| row.top < bottom && row.top + row.height > top;
        let rows = self.grid.between(top - BEYOND, bottom + BEYOND).iter();
        rows.map(|row| (row.clone(), seen(row))).collect()
    }

    /// The list and its scroll bar. `listen` adds what the list itself has to
    /// know, such as clicks beside everything.
    pub fn list<E: IntoElement>(
        &self,
        id: &'static str,
        label: &'static str,
        covered: f32,
        rows: Vec<(Row, Option<E>)>,
        listen: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> Div {
        let rows = rows.into_iter().map(|(row, what)| {
            let place = div().absolute().left(px(SIDE)).right(px(SIDE));
            place.top(px(row.top)).h(px(row.height)).children(what)
        });
        let content = div()
            .relative()
            .w_full()
            .h(px(self.grid.height() + covered))
            .line_height(relative(LINE_HEIGHT))
            .children(rows);
        let list = div()
            .id(id)
            .role(Role::ListBox)
            .aria_label(label)
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .line_height(px(WHEEL_LINE))
            // Otherwise a screen reader that presses the list would click whatever lies
            // in its middle.
            .on_a11y_action(AccessibleAction::Click, |_, _, _| ());
        let list = scrolls(id, &self.scroll, covered, listen(list).child(content));
        div().relative().flex_1().min_h_0().child(list).child(scrollbar(&self.scroll, &self.grip))
    }

    /// Reads the pictures that are missing, on other threads: `read` one, for the
    /// gallery `of` this view.
    pub fn read_pictures<V: 'static>(
        &mut self,
        of: fn(&mut V) -> &mut Gallery,
        read: fn(&Path, Extent) -> Option<Arc<RenderImage>>,
        cx: &mut Context<V>,
    ) {
        while let Some((path, size)) = self.thumbs.next() {
            let file = path.clone();
            let reading = cx.background_spawn(async move { read(&file, size) });
            cx.spawn(async move |view, cx| {
                let picture = reading.await;
                let _ = view.update(cx, |view, cx| {
                    of(view).thumbs.loaded(path, size, picture);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// The menu of one of them.
pub struct OpenMenu {
    pub menu: Entity<Menu>,
    pub id: SharedString,
    /// Where it was clicked. `None`: the menu hangs from its own button.
    pub at: Option<Point<Pixels>>,
}

/// What a click does with one of them, and with nothing around it. It remembers
/// which one and not its place: another one may stand there by the time of the
/// click.
pub fn with_one<V: 'static, F>(
    id: &SharedString,
    cx: &Context<V>,
    what: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<V, F>
where
    F: Fn(&mut V, &str, &ClickEvent, &mut Window, &mut Context<V>) + 'static,
{
    let (id, view) = (id.clone(), cx.weak_entity());
    move |event, window, cx| {
        cx.stop_propagation();
        let _ = view.update(cx, |view, cx| what(view, &id, event, window, cx));
    }
}

/// The line over the pictures of one day. There is room for buttons at its end.
pub fn heading(day: Day, count: String, frame: Frame) -> Div {
    let name = day.heading(frame.now.day());
    let title = div()
        .id(name.clone())
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(format!("{name}, {count}"))
        .text_size(px(17.0))
        .font_weight(HEAVY)
        .child(name);
    div()
        .h(px(DAY_LINE))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(title)
        .child(div().text_size(px(T_META)).text_color(FAINT).child(count))
        .child(div().flex_1())
}

/// The line over the list that says why some of it is missing.
pub fn trouble(text: String, retry: Button) -> Stateful<Div> {
    div()
        .id("trouble")
        .role(Role::Status)
        .aria_label(text.clone())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(S3))
        .px(px(SIDE))
        .py(px(S2))
        .border_b_1()
        .border_color(LINE)
        .child(icon(icons::ALERT, 16.0, WARNING))
        .child(div().flex_1().min_w_0().text_color(DIM).child(text))
        .child(retry)
}

/// In the place of the list while there is nothing in it.
pub fn empty() -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(S2))
        .p(px(S6))
        .text_color(DIM)
}

/// What is said there first.
pub fn headline(text: &'static str) -> Stateful<Div> {
    div()
        .id("headline")
        .debug_selector(|| "headline".to_string())
        .role(Role::Status)
        .aria_label(text)
        .font_family(display_font())
        .text_size(px(T_HEAD))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(TEXT)
        .child(text)
}

/// The same while the list is on its way.
pub fn loading(text: &'static str) -> Stateful<Div> {
    div().id("loading").role(Role::Status).aria_label(text).child(text)
}

/// A picture, or the place where it will be.
pub fn picture(image: Option<Arc<RenderImage>>, (width, height): (f32, f32), radius: f32) -> Div {
    // All of them have one shape, so a wider or higher one is cut off.
    let image =
        image.map(|image| img(image).size_full().object_fit(ObjectFit::Cover).rounded(px(radius)));
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .bg(SURFACE)
        .children(image)
}

/// Around the picture the keys are on, and around those that are ticked.
pub fn marks(selected: bool, ticked: bool) -> Vec<BoxShadow> {
    match (selected, ticked) {
        (true, _) => vec![ring(ACCENT.at(0x38), 5.0), ring(ACCENT, 2.0)],
        (false, true) => vec![ring(ACCENT, 2.0)],
        (false, false) => Vec::new(),
    }
}

/// Darkens a picture under the pointer, so that the buttons on it stand out. The
/// pointer has to be on the group `card`.
pub fn veil(card: SharedString) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(RADIUS_PICTURE))
        .border_1()
        .border_color(WHITE.at(0x33))
        .bg(BACKGROUND.at(0x47))
        .invisible()
        .group_hover(card, |style| style.visible())
}
