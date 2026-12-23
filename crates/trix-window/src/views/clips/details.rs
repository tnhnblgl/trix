//! The panel beside the video: what is known about the clip, and what can be done
//! with it.

use gpui::{Context, FontWeight, IntoElement, Role, SharedString, div, prelude::*, px, relative};

use super::super::controls::{Button, leave_keyboard};
use super::super::gallery::with_one;
use super::super::icons;
use super::super::text_field::in_place;
use super::super::theme::*;
use super::Clips;
use super::card::big_title;
use crate::model::library::Clip;
use crate::model::sharing::What;
use crate::model::text;

pub(super) const WIDTH: f32 = 300.0;

/// Rings around what has the keyboard would be cut off without it.
const ROOM: f32 = 6.0;

impl Clips {
    pub(super) fn details(&self, clip: &Clip, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (now, hours) = (self.world.clock)();
        let id = SharedString::from(clip.meta.id.clone());
        let title = SharedString::from(clip.meta.title.clone());
        let when = format!("{} · {}", clip.made.day().heading(now.day()), clip.made.clock(hours));
        let when = div()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(FAINT)
            .child(when.to_uppercase());
        let name = match self.field_of(&id) {
            Some(field) => in_place(field),
            None => big_title(title.clone(), 3),
        };
        let name = div()
            .id("title")
            .debug_selector(|| "title".to_string())
            .role(Role::Heading)
            .aria_level(1)
            .aria_label(title)
            .flex()
            .font_family(display_font())
            .text_size(px(26.0))
            .line_height(relative(1.15))
            .font_weight(HEAVY)
            .child(name);

        let share = self.discord.read(cx).is_offered().then(|| {
            let share = Button::new("share", "Share").snug().named("Share on Discord");
            share.icon(icons::SEND).on_click(with_one(&id, cx, |clips, id, _, window, cx| {
                clips.share(id, window, cx);
            }))
        });
        // Only the star says it. A longer word would send the buttons behind it to other
        // places.
        let favourite = Button::new("favourite", "Favourite").snug().pressed(clip.meta.favorite);
        let favourite = if clip.meta.favorite {
            favourite.lit_icon(icons::STAR_FILLED, FAVOURITE)
        } else {
            favourite.icon(icons::STAR)
        };
        let favourite = favourite.on_click(with_one(&id, cx, |clips, id, _, window, cx| {
            let orders = clips.library.toggle_favourite(id);
            clips.after(orders, window, cx);
        }));
        let rename = Button::new("rename", "Rename").snug().icon(icons::PENCIL);
        let rename = rename.on_click(with_one(&id, cx, |clips, id, _, window, cx| {
            clips.begin_rename(id, window, cx);
        }));
        let show = Button::new("show", "Show in folder").snug().icon(icons::FOLDER);
        let show = show.on_click(with_one(&id, cx, |clips, id, _, window, cx| {
            clips.show_in_folder(id, window, cx);
        }));
        let delete = Button::new("delete", "Delete").snug().named("Delete clip");
        let delete = delete
            .icon(icons::TRASH)
            .danger()
            .on_click(cx.listener(|clips, _, window, cx| clips.ask_to_delete_this(window, cx)));
        // In the order of the menu. A question comes in their place, and so does a clip that
        // is on its way.
        let buttons = leave_keyboard(div(), &self.page_focus)
            .flex()
            .flex_wrap()
            .gap(px(S2))
            .children(share)
            .child(favourite)
            .child(rename)
            .child(show)
            .child(delete);
        let what_to_do = div().flex().flex_col().gap(px(S3));
        let what_to_do = match (&self.confirm, &self.asking, &self.card) {
            (Some(question), ..) => what_to_do.child(question.clone()),
            (None, Some(question), _) => what_to_do.child(question.clone()),
            (None, None, Some(card)) => {
                let done = matches!(card.what, What::Posted { .. });
                what_to_do.children(self.sharing(clip, cx)).children(done.then_some(buttons))
            }
            (None, None, None) => what_to_do.child(buttons),
        };

        // If the window is too low for all of it, this part scrolls, and what can be
        // done stays in sight.
        let about = div()
            .id("about")
            .flex_initial()
            .min_h_0()
            .mx(px(-ROOM))
            .px(px(ROOM))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S4))
                    .pb(px(ROOM))
                    .child(when)
                    .child(name)
                    .child(facts(clip)),
            );
        div()
            .id("details")
            .role(Role::Complementary)
            .aria_label("Clip details")
            .flex_none()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(S4 - ROOM))
            .child(about)
            .child(what_to_do.flex_none())
    }
}

/// What is known about it. The recorder does not know everything about a clip it
/// only found in the folder.
fn facts(clip: &Clip) -> impl IntoElement + use<> {
    let clip = &clip.meta;
    let sound = if clip.has_audio { "Included" } else { "None" };
    let facts = [
        ("Game", clip.game.clone()),
        ("Length", (clip.duration_ms > 0).then(|| text::duration(clip.duration_ms))),
        ("Video", text::video(clip)),
        ("Size", Some(text::size(clip.bytes))),
        ("Encoder", text::encoder(&clip.encoder)),
        ("Audio", Some(sound.to_string())),
    ];
    let rows = facts.into_iter().filter_map(|(name, fact)| {
        let fact = fact?;
        let row = div()
            .id(name)
            .role(Role::ListItem)
            .aria_label(format!("{name}: {fact}"))
            .flex()
            .child(div().flex_none().w(px(70.0)).text_color(FAINT).child(name))
            .child(div().flex_1().min_w_0().child(fact));
        Some(row)
    });
    let list = div().id("facts").role(Role::List).aria_label("About this clip");
    list.flex().flex_col().gap(px(7.0)).children(rows.collect::<Vec<_>>())
}
