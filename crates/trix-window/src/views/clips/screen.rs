//! The list with its rows, and what stands there when there is nothing to list.

use gpui::{AnyElement, Context, IntoElement, Render, Role, Window, div, prelude::*, px};

use super::super::controls::{Button, keycaps};
use super::super::gallery::{Frame, empty, heading, headline, loading, trouble};
use super::super::icons;
use super::super::menu::at_pointer;
use super::super::theme::*;
use super::super::thumbs;
use super::Clips;
use crate::model::grid::{DAY_ABOVE, FOOTER_ABOVE, Row, What};
use crate::model::library::Nothing;
use crate::model::text;

impl Render for Clips {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for picture in self.gallery.thumbs.take_old() {
            let _ = window.drop_image(picture);
        }
        let screen = div()
            .id("screen")
            .role(Role::TabPanel)
            .aria_label("Clips")
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col();
        if let Some(page) = self.page(cx) {
            return screen.child(page);
        }
        let list = if self.library.is_empty() {
            self.nothing(cx).into_any_element()
        } else {
            self.list(window, cx).into_any_element()
        };
        let menu = self.menu.as_ref().and_then(|open| Some(at_pointer(&open.menu, open.at?)));
        // That of a page that was left while the clip was being deleted has no place
        // here.
        let question = self.confirm.clone().filter(|confirm| !confirm.read(cx).is_in_panel());
        screen
            .children(self.trouble(cx))
            .child(list)
            .children(self.select_bar(cx))
            .children(menu)
            .children(question)
    }
}

impl Clips {
    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.lay_out(window);
        self.watch_preview();
        let (now, hours) = (self.world.clock)();
        let frame = Frame { now, hours, scale: window.scale_factor() };

        let rows = self.gallery.rows(window).into_iter();
        let rows = rows.map(|(row, seen)| {
            let what = self.row(&row, seen, frame, cx);
            (row, what)
        });
        let rows = rows.collect();
        self.gallery.read_pictures(|clips: &mut Self| &mut clips.gallery, thumbs::read, cx);
        self.gallery.list("clips", "Clips", self.covered(), rows, |list| {
            list.on_scroll(cx.listener(|clips, _, window, cx| clips.close_menu(window, cx)))
                .on_click(cx.listener(|clips, event, window, cx| {
                    clips.click_beside(event, window, cx);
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
            What::Latest => self.latest(seen, frame, cx),
            What::Day { day, clips, bytes } => {
                // The first heading carries the buttons for the whole list.
                let first = row.places.start == usize::from(!self.library.only_favourites());
                let count = format!("{} · {}", text::clips(clips), text::size(bytes));
                let line = heading(day, count, frame).when(first, |line| {
                    line.child(self.select_button(cx)).child(self.filter_button(cx))
                });
                Some(div().pt(px(DAY_ABOVE)).child(line).into_any_element())
            }
            What::Cards => {
                let size = self.gallery.grid().card_picture();
                let mut cards = Vec::new();
                for (column, place) in row.places.clone().enumerate() {
                    let left = self.gallery.grid().column(column);
                    let at = div().absolute().top_0().left(px(left)).w(px(size.0));
                    cards
                        .extend(self.card(place, size, seen, frame, cx).map(|card| at.child(card)));
                }
                Some(div().relative().size_full().children(cards).into_any_element())
            }
            What::Footer => {
                let line = div().text_size(px(T_META)).text_color(FAINT).text_center();
                let line = line.child(self.library.summary());
                Some(div().pt(px(FOOTER_ABOVE)).child(line).into_any_element())
            }
        }
    }

    fn select_button(&self, cx: &mut Context<Self>) -> Button {
        let on = self.library.is_selecting();
        let button = Button::new("select", "Select").icon(icons::SELECT);
        let button = button.quiet().small().pressed(on);
        if !self.library.can_tick() {
            return button;
        }
        button.on_click(cx.listener(|clips, _, window, cx| clips.toggle_select(window, cx)))
    }

    fn filter_button(&self, cx: &mut Context<Self>) -> Button {
        let on = self.library.only_favourites();
        let button = Button::new("favourites", "Favourites").quiet().small().pressed(on);
        let button = if on {
            button.lit_icon(icons::STAR_FILLED, FAVOURITE)
        } else {
            button.icon(icons::STAR)
        };
        button.on_click(cx.listener(|clips, _, window, cx| clips.toggle_filter(window, cx)))
    }

    /// The line over the list that says why clips are missing.
    fn trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = format!("Some clips could not be loaded. {}", self.library.error()?);
        let retry = Button::new("retry", "Retry").small();
        let retry = retry.on_click(cx.listener(|clips, _, window, cx| clips.retry(window, cx)));
        Some(trouble(text, retry))
    }

    /// Instead of the list, while it is empty.
    fn nothing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let middle = empty();
        match self.library.nothing(cx.background_executor().now()) {
            Nothing::Yet | Nothing::Failed => middle,
            Nothing::Loading => middle.child(loading("Loading clips…")),
            Nothing::NoClips => {
                let keys = self.library.hotkey().map(text::keys).filter(|keys| !keys.is_empty());
                let line = div().flex().flex_wrap().items_center().gap(px(6.0)).child("Press");
                let line = match keys {
                    Some(keys) => line.child(keycaps(keys)),
                    None => line.child("your clip hotkey"),
                };
                let line = line.child("while you play, and the clip will show up here.");
                middle.child(headline("No clips yet.")).child(line)
            }
            Nothing::NoFavourites => {
                let all = Button::new("all", "Show all clips");
                let all = all
                    .on_click(cx.listener(|clips, _, window, cx| clips.toggle_filter(window, cx)));
                middle
                    .child(headline("No favourites yet."))
                    .child("Right-click a clip and choose Favourite, and it will show up here.")
                    .child(div().pt(px(S3)).child(all))
            }
        }
    }
}
