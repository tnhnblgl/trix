//! One screenshot, as large as there is room for.
//!
//! It is read on another thread, and shrunk to exactly the pixels it covers. So it
//! is as sharp as it can be, and takes no more memory than it needs.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent, ObjectFit,
    RenderImage, Role, SharedString, Task, Window, div, img, prelude::*, px,
};

use super::super::controls::{Button, key_of, leave_keyboard};
use super::super::fitted::{self, fitted};
use super::super::gallery::{SIDE, with_one};
use super::super::icons;
use super::super::pager::{self, Names};
use super::super::theme::*;
use super::super::thumbs::{self, Extent};
use super::Screenshots;
use crate::model::keys::OnViewer;
use crate::model::shots::Shot;
use crate::model::text;

const NAMES: Names = Names {
    list: "Shots",
    back: "Back to the screenshots",
    one: "Screenshot",
    previous: "Previous screenshot",
    next: "Next screenshot",
};

/// How long the window has to keep its size before the picture is read again for
/// it. Until then it is stretched.
pub(super) const REST: Duration = Duration::from_millis(150);

/// Pixels of the screen, across and down.
type Room = (u32, u32);

pub(super) struct Viewer {
    /// Has the keyboard while no button does.
    pub focus: FocusHandle,
    /// The file that is to be seen. `None` while the list is.
    pub wanted: Option<PathBuf>,
    /// How much room there is for it. `None` until it has been drawn once.
    room: Option<Room>,
    pub picture: Option<Arc<RenderImage>>,
    /// What that was read from and made for. Also if it could not be read.
    pub made_of: Option<(PathBuf, Room)>,
    /// One at a time: whoever holds an arrow key passes many of them.
    reading: Option<Task<()>>,
    later: Option<Task<()>>,
}

impl Viewer {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            wanted: None,
            room: None,
            picture: None,
            made_of: None,
            reading: None,
            later: None,
        }
    }

    /// Whether the picture is that of the file that is to be seen, for whatever
    /// room.
    pub fn is_there(&self) -> bool {
        self.wanted.is_some() && self.wanted.as_ref() == self.made_of.as_ref().map(|(of, _)| of)
    }

    fn cannot_be_shown(&self) -> bool {
        self.is_there() && self.picture.is_none()
    }

    /// What has to be read.
    fn missing(&self) -> Option<(PathBuf, Room)> {
        let missing = (self.wanted.clone()?, self.room?);
        (self.made_of.as_ref() != Some(&missing)).then_some(missing)
    }

    fn put_up(&mut self, picture: Option<Arc<RenderImage>>, window: &mut Window) {
        if let Some(old) = std::mem::replace(&mut self.picture, picture) {
            let _ = window.drop_image(old);
        }
    }
}

impl Screenshots {
    pub(super) fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.shots.place_of(id) {
            self.shots.view(place);
            window.focus(&self.viewer.focus, cx);
            self.after(Vec::new(), window, cx);
        }
    }

    /// Back to the list, where it was left.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shots.viewed().is_some() {
            self.shots.close();
            self.after(Vec::new(), window, cx);
            self.reveal(window);
            window.focus(&self.gallery.focus, cx);
        }
    }

    /// Brings the viewer in line with the model.
    pub(super) fn follow_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.shots.viewed().map(|shot| self.shots.picture(&shot.meta.id));
        let viewer = &mut self.viewer;
        if viewer.wanted == wanted {
            return;
        }
        viewer.later = None;
        // Another one may have another shape, so how much room there is is not
        // known before it has been drawn.
        viewer.room = None;
        viewer.wanted = wanted;
        if viewer.wanted.is_none() {
            viewer.reading = None;
            viewer.made_of = None;
            viewer.put_up(None, window);
        }
        cx.notify();
    }

    /// The window has been drawn, and this is how much room there was.
    fn make_room(&mut self, room: Room, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.room == Some(room) || self.viewer.wanted.is_none() {
            return;
        }
        self.viewer.room = Some(room);
        if !self.viewer.is_there() {
            return self.read_next(window, cx);
        }
        // Somebody is dragging the edge of the window. It will have many sizes.
        let rest = cx.background_executor().timer(REST);
        self.viewer.later = Some(cx.spawn_in(window, async move |this, cx| {
            rest.await;
            let _ = this.update_in(cx, |screen, window, cx| screen.read_next(window, cx));
        }));
    }

    fn read_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.reading.is_some() {
            return;
        }
        let Some((file, room)) = self.viewer.missing() else { return };
        let from = file.clone();
        let reading =
            cx.background_spawn(async move { thumbs::read(&from, Extent::exactly(room)) });
        self.viewer.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let picture = reading.await;
            let _ = this.update_in(cx, |screen, window, cx| {
                let viewer = &mut screen.viewer;
                viewer.reading = None;
                // Also if another one is wanted by now: whoever holds an arrow key
                // wants to see where that leads.
                if picture.is_some() || viewer.wanted.as_ref() == Some(&file) {
                    viewer.put_up(picture, window);
                    viewer.made_of = Some((file, room));
                    cx.notify();
                }
                screen.read_next(window, cx);
            });
        }));
    }

    /// A key no button of the viewer wanted.
    pub(super) fn viewer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(what) = OnViewer::of(key_of(event)) else { return };
        cx.stop_propagation();
        match what {
            OnViewer::Previous => self.step(false, window, cx),
            OnViewer::Next => self.step(true, window, cx),
            OnViewer::Escape => self.back(window, cx),
            OnViewer::Delete => {
                if let Some(id) = self.shots.viewed().map(|shot| shot.meta.id.clone()) {
                    self.ask_to_delete(&id, window, cx);
                }
            }
        }
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shots.step(forward);
        self.after(Vec::new(), window, cx);
    }

    pub(super) fn page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shot = self.shots.viewed()?;
        let (now, hours) = (self.world.clock)();
        let when = format!("{} · {}", shot.made.day().heading(now.day()), shot.made.clock(hours));
        let facts = text::shot(&shot.meta);
        let page = div()
            .id("viewer")
            .role(Role::Group)
            .aria_label(format!("{when} · {facts}").replace(" · ", ", "))
            .track_focus(&self.viewer.focus)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .px(px(SIDE))
            .pt(px(S4))
            .pb(px(S6));
        let picture = div().flex_1().min_h_0().child(self.large(shot, cx));
        let page = page.child(self.head(shot, when, facts, cx)).child(picture);
        Some(page.into_any_element())
    }

    /// The way back, what is known about it, and what can be done with it.
    fn head(&self, shot: &Shot, when: String, facts: String, cx: &mut Context<Self>) -> Div {
        let id = SharedString::from(shot.meta.id.clone());
        let at @ (place, count) = (self.shots.selected(), self.shots.len());
        let copy = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.copy(id, window, cx);
        });
        let show = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.show_in_folder(id, window, cx);
        });
        let delete = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.ask_to_delete(id, window, cx);
        });
        let back = cx.listener(|screen, _, window, cx| screen.back(window, cx));
        let step = |forward| {
            pager::step(
                &NAMES,
                forward,
                at,
                cx.listener(move |screen, _, window, cx| screen.step(forward, window, cx)),
            )
        };
        let (previous, next) = (step(false), step(true));
        let about = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(S2))
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(when))
            .child(div().min_w_0().truncate().text_size(px(T_META)).text_color(FAINT).child(facts));
        let line = div().flex_none().mx(px(S1)).w(px(1.0)).h(px(18.0)).bg(EDGE);
        leave_keyboard(pager::head(), &self.viewer.focus)
            .child(pager::back(NAMES.list, NAMES.back, back))
            .child(about)
            .child(pager::position(&NAMES, place, count))
            .child(previous)
            .child(next)
            .child(line)
            .child(Button::new("copy", "Copy").icon(icons::COPY).small().on_click(copy))
            .child(Button::new("show", "Show in folder").icon(icons::FOLDER).small().on_click(show))
            .child(
                Button::new("delete", "Delete")
                    .named("Delete screenshot")
                    .icon(icons::TRASH)
                    .small()
                    .danger()
                    .on_click(delete),
            )
    }

    fn large(&self, shot: &Shot, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let meta = &shot.meta;
        let ratio = match (meta.width, meta.height) {
            (0, _) | (_, 0) => 16.0 / 9.0,
            (width, height) => width as f32 / height as f32,
        };
        let (image, known) = (self.viewer.picture.clone(), self.viewer.room);
        let failed = self.viewer.cannot_be_shown();
        let id = SharedString::from(meta.id.clone());
        let show = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.show_in_folder(id, window, cx);
        });
        let screen = cx.weak_entity();
        let large = fitted(ratio, move |place, window, cx| {
            let room = fitted::in_pixels(place.size, window.scale_factor());
            if known != Some(room) {
                // Not now: the window is being drawn.
                window.defer(cx, move |window, cx| {
                    let _ = screen.update(cx, |screen, cx| screen.make_room(room, window, cx));
                });
            }
            // The one before stays until this one is there, or the page would
            // flicker. It may have another shape.
            let image = image.map(|image| {
                let image = img(image).size_full().object_fit(ObjectFit::Contain);
                image.rounded(px(RADIUS_PICTURE))
            });
            let trouble = failed.then(|| {
                let why = "This screenshot can't be shown. The file may be missing or damaged.";
                fitted::trouble(why, RADIUS_PICTURE).child(
                    Button::new("show-file", "Show in folder").icon(icons::FOLDER).on_click(show),
                )
            });
            div()
                .id("picture")
                .debug_selector(|| "picture".to_string())
                .role(Role::Image)
                .aria_label("Screenshot")
                .relative()
                .size_full()
                .rounded(px(RADIUS_PICTURE))
                .bg(SURFACE)
                .children(image)
                .children(trouble)
                .into_any_element()
        });
        large.size_full()
    }
}
