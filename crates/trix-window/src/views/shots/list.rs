//! The list with its cards, and what stands there when there is nothing to list.

use std::path::Path;
use std::sync::Arc;

use gpui::{
    AccessibleAction, AnyElement, App, Context, FontWeight, IntoElement, Render, RenderImage, Role,
    SharedString, Window, div, prelude::*, px,
};

use super::super::controls::{Button, icon_button, keycaps};
use super::super::gallery::{
    Frame, empty, heading, headline, loading, marks, picture, trouble, veil, with_one,
};
use super::super::icons;
use super::super::in_sight::showable;
use super::super::menu::{at_pointer, under_button};
use super::super::theme::*;
use super::super::thumbs::{self, Extent};
use super::Screenshots;
use crate::model::grid::{DAY_ABOVE, FOOTER_ABOVE, Row, What};
use crate::model::settings::words;
use crate::model::shots::Nothing;
use crate::model::text;

/// Between the edge of the picture and what lies on it.
const INSET: f32 = 8.0;

/// The small picture, or the large one if there is no small one.
pub(super) fn read(thumbnail: &Path, size: Extent) -> Option<Arc<RenderImage>> {
    thumbs::read(thumbnail, size).or_else(|| {
        // The small one is called `….thumb.jpg`.
        let large = thumbnail.with_extension("").with_extension("jpg");
        thumbs::read(&large, size)
    })
}

impl Render for Screenshots {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for picture in self.gallery.thumbs.take_old() {
            let _ = window.drop_image(picture);
        }
        let screen = div()
            .id("screen")
            .role(Role::TabPanel)
            .aria_label("Shots")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col();
        if let Some(page) = self.page(cx) {
            return screen.child(page).children(self.confirm.clone());
        }
        let list = if self.shots.is_empty() {
            self.nothing(cx).into_any_element()
        } else {
            self.list(window, cx).into_any_element()
        };
        let menu = self.menu.as_ref().and_then(|open| Some(at_pointer(&open.menu, open.at?)));
        screen.children(self.trouble(cx)).child(list).children(menu).children(self.confirm.clone())
    }
}

impl Screenshots {
    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.lay_out(window);
        let (now, hours) = (self.world.clock)();
        let frame = Frame { now, hours, scale: window.scale_factor() };
        let rows = self.gallery.rows(window).into_iter();
        let rows = rows.map(|(row, seen)| {
            let what = self.row(&row, seen, frame, cx);
            (row, what)
        });
        let rows = rows.collect();
        self.gallery.read_pictures(|screen: &mut Self| &mut screen.gallery, read, cx);
        self.gallery.list("shots", "Screenshots", 0.0, rows, |list| {
            list.on_scroll(cx.listener(|screen, _, window, cx| screen.close_menu(window, cx)))
                .on_click(cx.listener(|screen, event, window, cx| {
                    screen.click_beside(event, window, cx);
                }))
        })
    }

    fn row(
        &mut self,
        row: &Row,
        seen: bool,
        frame: Frame,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match row.what {
            // Only among the clips.
            What::Latest => None,
            What::Day { day, clips, bytes } => {
                let count = format!("{} · {}", text::shots(clips), text::size(bytes));
                let line = heading(day, count, frame);
                Some(div().pt(px(DAY_ABOVE)).child(line).into_any_element())
            }
            What::Cards => {
                let size = self.gallery.grid().card_picture();
                let mut cards = Vec::new();
                for (column, place) in row.places.clone().enumerate() {
                    let left = self.gallery.grid().column(column);
                    let at = div().absolute().top_0().left(px(left)).w(px(size.0));
                    let card = self.card(place, size, seen, frame, cx);
                    cards.extend(card.map(|card| at.child(card)));
                }
                Some(div().relative().size_full().children(cards).into_any_element())
            }
            What::Footer => {
                let line = div().text_size(px(T_META)).text_color(FAINT).text_center();
                let line = line.child(self.shots.summary());
                Some(div().pt(px(FOOTER_ABOVE)).child(line).into_any_element())
            }
        }
    }

    fn card(
        &mut self,
        place: usize,
        size: (f32, f32),
        seen: bool,
        frame: Frame,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let shot = self.shots.shot(place)?;
        let id = SharedString::from(shot.meta.id.clone());
        let (time, facts) = (shot.made.clock(frame.hours), text::shot(&shot.meta));
        let day = shot.made.day().heading(frame.now.day());
        let spoken = format!("{day} {time}, {}", facts.replace(" · ", ", "));
        let selected = self.shots.is_selected(place);
        let file = self.shots.thumbnail(&id);
        let image = self.gallery.thumbs.get(file, Extent::new(size, frame.scale), seen);

        let open = self.menu.as_ref().filter(|open| open.id == id && open.at.is_none());
        let menu = open.map(|open| under_button(&open.menu));
        let hover = SharedString::from(format!("card {id}"));
        let there = selected || menu.is_some();
        let on_picture = |button: gpui::Stateful<gpui::Div>| {
            button
                // Only the selected card's are stops for Tab, or Tab would never
                // get past the list.
                .tab_stop(selected)
                .rounded(px(RADIUS_CONTROL))
                .bg(BACKGROUND.at(0xA8))
                .hover(|style| style.bg(BACKGROUND.at(0xE0)))
        };
        let copy = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.copy(id, window, cx);
        });
        let copy = on_picture(icon_button("copy", "Copy", icons::COPY, 28.0, copy))
            .aria_label(format!("Copy the screenshot, {day} {time}"))
            .debug_selector(|| format!("copy {id}"));
        let more = with_one(&id, cx, |screen: &mut Self, id, event, window, cx| {
            let by_key = !matches!(event, gpui::ClickEvent::Mouse(_));
            screen.open_menu(id, None, by_key, window, cx);
        });
        let more = on_picture(icon_button("more", "More actions", icons::MORE, 28.0, more))
            .aria_label(format!("More actions, {day} {time}"))
            .relative()
            .debug_selector(|| format!("more {id}"))
            .children(menu);
        let buttons = div()
            .absolute()
            .top(px(INSET))
            .right(px(INSET))
            .flex()
            .gap(px(S1))
            .when(!there, |buttons| {
                buttons.invisible().group_hover(hover.clone(), |style| style.visible())
            })
            .child(copy)
            .child(more);
        let picture = picture(image, size, RADIUS_PICTURE)
            .shadow(marks(selected, false))
            .child(veil(hover.clone()))
            .child(buttons);
        let time = div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(time);
        let facts = div().truncate().text_size(px(T_META)).text_color(FAINT).child(facts);
        let words = div().pt(px(9.0)).flex().flex_col().gap(px(1.0)).child(time).child(facts);

        let right_click = with_one(&id, cx, |screen: &mut Self, id, event, window, cx| {
            if event.is_right_click() {
                screen.open_menu(id, Some(event.position()), false, window, cx);
            }
        });
        let open = with_one(&id, cx, |screen: &mut Self, id, _, window, cx| {
            screen.open(id, window, cx);
        });
        // One of its buttons may lie in the middle of what can be seen.
        let (pressed, screen) = (id.clone(), cx.weak_entity());
        let press = move |_: Option<&_>, window: &mut Window, cx: &mut App| {
            let _ = screen.update(cx, |screen, cx| screen.open(&pressed, window, cx));
        };
        let card = div()
            .id(id.clone())
            .debug_selector(|| id.to_string())
            .group(hover)
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_selected(selected)
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.shots.len())
            .when(selected, |card| card.aria_active_descendant())
            .cursor_pointer()
            .on_click(open)
            .on_aux_click(right_click)
            .on_a11y_action(AccessibleAction::Click, press)
            .child(picture)
            .child(words);
        Some(showable(card))
    }

    /// The line over the list that says why some are missing.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = format!("Some screenshots could not be loaded. {}", self.shots.error()?);
        let retry = Button::new("retry", "Retry").small();
        let retry = retry.on_click(cx.listener(|screen, _, window, cx| screen.retry(window, cx)));
        Some(trouble(text, retry))
    }

    /// Instead of the list, while it is empty.
    fn nothing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let middle = empty();
        match self.shots.nothing(cx.background_executor().now()) {
            Nothing::Yet | Nothing::Failed => middle,
            Nothing::Loading => middle.child(loading("Loading screenshots…")),
            Nothing::NoShots => {
                let keys = text::keys(words(&self.prefs.read(cx).shown(), "screenshot_hotkey"));
                let line = div().flex().flex_wrap().items_center().gap(px(6.0)).child("Press");
                let line = if keys.is_empty() {
                    line.child("your screenshot hotkey")
                } else {
                    line.child(keycaps(keys))
                };
                let line = line.child("while you play, and the picture will show up here.");
                middle.child(headline("No screenshots yet.")).child(line)
            }
        }
    }
}
