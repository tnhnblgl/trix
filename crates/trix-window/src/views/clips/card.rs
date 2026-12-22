//! One clip in the grid, and what it has in common with the large one above.

use gpui::{
    AccessibleAction, AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, Role,
    SharedString, Stateful, Window, div, prelude::*, px,
};

use super::super::controls::{icon_button, tick_box};
use super::super::gallery::{Frame, marks, picture, veil, with_one};
use super::super::icons::{self, icon};
use super::super::in_sight::{pressable, showable};
use super::super::menu::{Menu, under_button};
use super::super::text_field::TextField;
use super::super::theme::*;
use super::super::thumbs::Extent;
use super::Clips;
use crate::model::text;

/// Between the edge of the picture and what lies on it.
const INSET: f32 = 8.0;

/// For the clip's own button.
pub(super) fn open_menu(
    clips: &mut Clips,
    id: &str,
    event: &ClickEvent,
    window: &mut Window,
    cx: &mut Context<Clips>,
) {
    let by_key = !matches!(event, ClickEvent::Mouse(_));
    clips.open_menu(id, None, by_key, window, cx);
}

impl Clips {
    pub(super) fn card(
        &mut self,
        place: usize,
        size: (f32, f32),
        seen: bool,
        frame: Frame,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let clip = self.library.clip(place)?;
        let id = SharedString::from(clip.meta.id.clone());
        let title = SharedString::from(clip.meta.title.clone());
        let length = (clip.meta.duration_ms > 0).then(|| text::duration(clip.meta.duration_ms));
        let time = clip.made.clock(frame.hours);
        let line = format!("{time} · {}", text::size(clip.meta.bytes));
        let favourite = clip.meta.favorite;
        let file = self.library.file(&id, "jpg");
        let image = self.gallery.thumbs.get(file, Extent::new(size, frame.scale), seen);

        let selecting = self.library.is_selecting();
        let selected = self.library.is_selected(place);
        let ticked = self.library.is_ticked(place);
        // Nothing can be drawn over a video, and what is not seen is not clicked.
        let video = self.video_of(&id, RADIUS_PICTURE);
        let bare = video.is_some();
        let hover = SharedString::from(format!("card {id}"));

        let play = (!selecting && !bare).then(|| {
            play_circle(44.0, 18.0, BACKGROUND.at(0xA8), WHITE, size)
                .aria_label(format!("Play {title}"))
                .invisible()
                .group_hover(hover.clone(), |style| style.visible())
                .on_click(with_one(&id, cx, |clips, id, _, window, cx| clips.open(id, window, cx)))
        });
        let tick = selecting.then(|| tick_box(ticked).absolute().top(px(INSET)).left(px(INSET)));
        let menu = self.menu_of(&id);
        let open_menu = with_one(&id, cx, open_menu);
        let more = icon_button("more", "More actions", icons::MORE, 28.0, open_menu)
            .aria_label(format!("More actions for {title}"))
            // Only the selected card's is a stop for Tab, or Tab would never get
            // past the list.
            .tab_stop(selected)
            .absolute()
            .top(px(INSET))
            .right(px(INSET))
            .rounded(px(RADIUS_CONTROL))
            .bg(BACKGROUND.at(0xA8))
            .hover(|style| style.bg(BACKGROUND.at(0xE0)))
            .map(|button| match (bare, selected || menu.is_some()) {
                (true, _) => button.invisible(),
                (false, true) => button,
                (false, false) => {
                    button.invisible().group_hover(hover.clone(), |style| style.visible())
                }
            })
            .debug_selector(|| format!("more {id}"))
            .children(menu.map(under_button));
        let picture = picture(image, size, RADIUS_PICTURE)
            .shadow(marks(selected, ticked))
            .child(veil(hover.clone()))
            .children(play)
            .children(length.map(|length| badge(length, INSET)))
            .children(tick)
            .child(more)
            .children(video);

        let name = match self.field_of(&id) {
            Some(field) => rename_box(field),
            None => div().flex_1().min_w_0().truncate().child(title),
        };
        let name = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .children(favourite.then(|| star(13.0)))
            .child(name);
        let line = div().truncate().text_size(px(T_META)).text_color(FAINT).child(line);
        let words = div().pt(px(9.0)).flex().flex_col().gap(px(1.0)).child(name).child(line);

        let card = self.option(place, id, frame, cx)?;
        Some(card.group(hover).child(picture).child(words).into_any_element())
    }

    /// The outermost part of a clip, of the large one as well: what a screen
    /// reader says about it, and what clicks on it do.
    pub(super) fn option(
        &self,
        place: usize,
        id: SharedString,
        frame: Frame,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let clip = self.library.clip(place)?;
        let day = clip.made.day().heading(frame.now.day());
        let selected = self.library.is_selected(place);
        let chosen =
            if self.library.is_selecting() { self.library.is_ticked(place) } else { selected };
        let right_click = with_one(&id, cx, |clips, id, event, window, cx| {
            if event.is_right_click() {
                clips.open_menu(id, Some(event.position()), false, window, cx);
            }
        });
        // Without this a screen reader would press whatever lies in the middle,
        // and that is the play button.
        let (pressed, clips) = (id.clone(), cx.weak_entity());
        let press = move |_: Option<&_>, window: &mut Window, cx: &mut App| {
            let _ = clips.update(cx, |clips, cx| clips.press(&pressed, window, cx));
        };
        let option = div()
            .id(id.clone())
            .debug_selector(|| id.to_string())
            .role(Role::ListBoxOption)
            .aria_label(text::spoken(&clip.meta, clip.made, &day, frame.hours))
            .aria_selected(chosen)
            .aria_position_in_set(place + 1)
            .aria_size_of_set(self.library.len())
            .when(selected, |option| option.aria_active_descendant())
            .on_click(with_one(&id, cx, Self::click))
            .on_aux_click(right_click)
            .on_a11y_action(AccessibleAction::Click, press);
        Some(showable(option))
    }

    /// The menu that hangs from this clip's own button.
    pub(super) fn menu_of(&self, id: &str) -> Option<&Entity<Menu>> {
        let open = self.menu.as_ref().filter(|open| open.id == id && open.at.is_none());
        open.map(|open| &open.menu)
    }

    /// The field in which this clip's title is being changed.
    pub(super) fn field_of(&self, id: &str) -> Option<&Entity<TextField>> {
        self.renaming.as_ref().filter(|it| it.id == id).map(|it| &it.field)
    }
}

/// How long the clip is.
pub(super) fn badge(length: String, inset: f32) -> Div {
    div()
        .absolute()
        .right(px(inset))
        .bottom(px(inset))
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .bg(ON_PICTURE)
        .text_color(WHITE)
        .text_size(px(11.5))
        .child(length)
}

/// In the middle of the picture. One click on it opens the clip.
pub(super) fn play_circle(
    size: f32,
    sign: f32,
    fill: Color,
    color: Color,
    (width, height): (f32, f32),
) -> Stateful<Div> {
    let circle = div()
        .id("play")
        .role(Role::Button)
        .absolute()
        .left(px((width - size) / 2.0))
        .top(px((height - size) / 2.0))
        .size(px(size))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon(icons::PLAY_ROUND, sign, color));
    pressable(circle)
}

pub(super) fn star(size: f32) -> Stateful<Div> {
    div().id("star").role(Role::Image).aria_label("Favourite").flex_none().child(icon(
        icons::STAR_FILLED,
        size,
        FAVOURITE,
    ))
}

/// A title in large letters, on no more lines than this. They reach a little below
/// their line, and the last one would be cut off there.
pub(super) fn big_title(title: SharedString, lines: usize) -> Div {
    div().flex_1().min_w_0().line_clamp(lines).pb(px(S1)).mb(px(-S1)).child(title)
}

/// The title while it is being changed. Its letters stay where they were.
pub(super) fn rename_box(field: &Entity<TextField>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .mx(px(-6.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .bg(BACKGROUND)
        .shadow(vec![ring(ACCENT, 1.0)])
        .child(field.clone())
}
