//! The latest clip, large: most often it is the one Trix was opened for.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, SharedString, div, point, prelude::*, px, relative,
};

use super::super::controls::{Button, icon_button, tick_box};
use super::super::gallery::{Frame, marks, picture, with_one};
use super::super::icons::{self, icon};
use super::super::menu::under_button;
use super::super::text_field::in_place;
use super::super::theme::*;
use super::super::thumbs::Extent;
use super::Clips;
use super::card::{badge, big_title, open_menu, play_circle, star};
use crate::model::text;

impl Clips {
    pub(super) fn latest(
        &mut self,
        seen: bool,
        frame: Frame,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let clip = self.library.clip(0)?;
        let id = SharedString::from(clip.meta.id.clone());
        let title = SharedString::from(clip.meta.title.clone());
        let length = (clip.meta.duration_ms > 0).then(|| text::duration(clip.meta.duration_ms));
        let when = format!("Latest clip · {}", clip.made.ago(frame.now)).to_uppercase();
        let details = text::details(&clip.meta);
        let encoder = text::encoder(&clip.meta.encoder);
        let encoder = encoder.map(|name| format!("Encoded on your GPU · {name}"));
        let favourite = clip.meta.favorite;
        let size = self.gallery.grid().latest_picture();
        let file = self.library.file(&id, "jpg");
        let image = self.gallery.thumbs.get(file, Extent::new(size, frame.scale), seen);

        let selecting = self.library.is_selecting();
        let ticked = self.library.is_ticked(0);
        let open = |cx: &Context<Self>| with_one(&id, cx, Self::click_to_open);
        let shadow = BoxShadow {
            color: BLACK.at(0x59).into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(0.0),
            inset: false,
        };
        let circle = play_circle(64.0, 24.0, WHITE.at(0xF0), BACKGROUND, size)
            .aria_label(format!("Play {title}"))
            .shadow(vec![shadow])
            .on_click(open(cx));
        let video = self.video_of(&id, RADIUS_LARGE);
        // Nothing can be drawn over a video, and what is not seen is not clicked.
        let circle = (!selecting && video.is_none()).then_some(circle);
        let picture = picture(image, size, RADIUS_LARGE)
            .id("picture")
            .cursor_pointer()
            .shadow(marks(self.library.is_selected(0), ticked))
            .on_click(open(cx))
            .children(circle)
            .children(length.map(|length| badge(length, S3)))
            .children(selecting.then(|| tick_box(ticked).absolute().top(px(S3)).left(px(S3))))
            .children(video);

        let name = match self.field_of(&id) {
            Some(field) => in_place(field),
            None => big_title(title, 2),
        };
        let name = div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .font_family(display_font())
            .text_size(px(30.0))
            .line_height(relative(1.15))
            .font_weight(HEAVY)
            .children(favourite.then(|| div().pt(px(7.0)).child(star(20.0))))
            .child(name);

        let play = Button::new("play-latest", "Play").icon(icons::PLAY).primary().large();
        let folder = Button::new("show-latest", "Show in folder").icon(icons::FOLDER).large();
        let folder = folder.on_click(with_one(&id, cx, |clips, id, _, window, cx| {
            clips.show_in_folder(id, window, cx);
        }));
        let open_menu = with_one(&id, cx, open_menu);
        let more = icon_button("more", "More actions", icons::MORE, 38.0, open_menu)
            .aria_label(format!("More actions for {}", clip.meta.title))
            .rounded(px(RADIUS_PICTURE))
            .bg(RAISED)
            .border_1()
            .border_color(EDGE)
            .hover(|style| style.bg(RAISED_HOVER))
            .debug_selector(|| format!("more {id}"))
            .children(self.menu_of(&id).map(under_button));
        let buttons = div().pt(px(S2)).flex().flex_wrap().gap(px(10.0));
        // In Select mode no clip is opened by accident.
        let play = if selecting { play } else { play.on_click(open(cx)) };
        let buttons = buttons.child(play).child(folder).child(more);

        let when = div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).child(when);
        let encoder = encoder.map(|encoder| {
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.5))
                .text_color(FAINT)
                .child(icon(icons::CHIP, 15.0, FAINT))
                .child(div().min_w_0().truncate().child(encoder))
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(when.text_color(FAINT))
            .child(name)
            .child(div().text_size(px(14.0)).text_color(DIM).child(details))
            .children(encoder)
            .child(buttons);

        let latest = self.option(0, id.clone(), frame, cx)?;
        let latest = latest.size_full().flex().items_center().gap(px(28.0));
        let latest = latest.pb(px(28.0)).border_b_1().border_color(LINE);
        Some(latest.child(picture).child(words).into_any_element())
    }
}
