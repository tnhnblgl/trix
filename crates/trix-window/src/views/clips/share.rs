//! The card about Discord in the panel of a clip: what is asked before it is sent, how
//! far it is, and what became of it. What stands on it is up to `model::sharing`.
//!
//! As long as it asks something, keys are only for it, and whoever presses the mouse
//! elsewhere has thought better of it. The question before a clip is deleted, which has
//! the same place, does that as well: see `confirm`.

#[cfg(test)]
mod tests;

use gpui::{
    App, ClickEvent, Context, Div, EventEmitter, FocusHandle, FontWeight, HighlightStyle,
    IntoElement, KeyDownEvent, Render, Role, SharedString, Stateful, StyledText, Window, div,
    prelude::*, px, relative,
};
use trix_proto::share::Part;

use super::super::controls::{Button, control, leave_keyboard, read_out};
use super::super::gallery::with_one;
use super::super::icons::{self, icon};
use super::super::shell::{NextControl, PreviousControl};
use super::super::theme::*;
use super::Clips;
use crate::model::library::Clip;
use crate::model::sharing::{Card, Order, Sharing, What};
use crate::model::text::Marked;
use crate::model::trim::Trim;

/// Somebody wants to say where their clips go, which is done in the settings.
pub struct SetUpSharing;

impl EventEmitter<SetUpSharing> for Clips {}

/// The card as long as it asks something.
pub(super) struct Asking {
    card: Card,
    /// Of its buttons, "Cancel" first.
    buttons: [FocusHandle; 3],
    back: Option<FocusHandle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Cancel,
    SetUp,
    Send,
    Shrink,
    Trim,
}

impl EventEmitter<Answer> for Asking {}

impl Answer {
    fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel",
            Self::SetUp => "Set it up",
            Self::Send => "Send",
            Self::Shrink => "Shrink to fit",
            Self::Trim => "Trim it",
        }
    }

    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Cancel | Self::SetUp => None,
            Self::Send => Some(icons::SEND),
            Self::Shrink => Some(icons::SHRINK),
            Self::Trim => Some(icons::TRIM),
        }
    }
}

impl Asking {
    /// The keyboard starts on "Cancel": whoever presses Enter too quickly has shown
    /// nothing to anybody.
    fn new(card: Card, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let back = window.focused(cx);
        let buttons = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
        window.focus(&buttons[0], cx);
        Self { card, buttons, back }
    }

    /// Something has changed while it asks.
    fn set(&mut self, card: Card, window: &mut Window, cx: &mut Context<Self>) {
        self.card = card;
        if self.at(window).is_none() {
            window.focus(&self.buttons[0], cx);
        }
        cx.notify();
    }

    /// Gives the keyboard back, if it has not gone elsewhere. For whoever takes the card
    /// away.
    fn leave(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = &self.back
            && self.buttons.iter().any(|button| button.is_focused(window))
        {
            window.focus(back, cx);
        }
    }

    /// What there is to answer besides "Cancel", and what comes of it where that has to be
    /// said.
    fn answers(&self) -> Vec<(Answer, Option<SharedString>)> {
        match &self.card.what {
            What::NoChannel => vec![(Answer::SetUp, None)],
            What::Fits => vec![(Answer::Send, None)],
            What::TooLarge { shrink, trim } => {
                let ways = [(Answer::Shrink, shrink), (Answer::Trim, trim)].into_iter();
                let ways = ways.map(|(way, text)| (way, text.clone().map(SharedString::from)));
                ways.filter(|(_, text)| text.is_some()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The button the keyboard is on.
    fn at(&self, window: &Window) -> Option<usize> {
        let there = &self.buttons[..=self.answers().len()];
        there.iter().position(|button| button.is_focused(window))
    }

    /// Tab stays inside.
    fn step(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.answers().len() + 1;
        let on = if forward { 1 } else { count - 1 };
        let next = self.at(window).map_or(0, |at| (at + on) % count);
        window.focus(&self.buttons[next], cx);
    }
}

impl Render for Asking {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on = |answer| cx.listener(move |_: &mut Self, _: &ClickEvent, _, cx| cx.emit(answer));
        let [cancel, others @ ..] = &self.buttons;
        let (mut ways, mut yes) = (Vec::new(), None);
        for ((answer, text), focus) in self.answers().into_iter().zip(others) {
            match text {
                Some(text) => ways.push(way(answer, text, focus, on(answer))),
                None => yes = Some(button(answer, focus).primary().on_click(on(answer))),
            }
        }
        let cancel = button(Answer::Cancel, cancel).on_click(on(Answer::Cancel));
        framed("asking", &self.card)
            .role(Role::AlertDialog)
            .aria_label(self.card.title)
            .aria_description(self.card.text.text.clone())
            .occlude()
            .child(words(&self.card.text))
            .children(ways)
            .child(answers().child(cancel).children(yes))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(Answer::Cancel)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                cx.stop_propagation();
                if event.keystroke.key == "escape" {
                    cx.emit(Answer::Cancel);
                }
            }))
            .on_action(cx.listener(|asking, _: &NextControl, window, cx| {
                asking.step(true, window, cx);
            }))
            .on_action(cx.listener(|asking, _: &PreviousControl, window, cx| {
                asking.step(false, window, cx);
            }))
    }
}

fn button(answer: Answer, focus: &FocusHandle) -> Button {
    let button = Button::new(answer.label(), answer.label()).snug().focus(focus);
    match answer.icon() {
        Some(path) => button.icon(path),
        None => button,
    }
}

/// A button that says what comes of it.
fn way(
    answer: Answer,
    text: SharedString,
    focus: &FocusHandle,
    press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let sign = answer.icon().map(|path| icon(path, 17.0, ACCENT));
    control(answer.label(), Role::Button, answer.label())
        .aria_description(text.clone())
        .track_focus(focus)
        .w_full()
        .px(px(S3))
        .py(px(11.0))
        .rounded(px(RADIUS_PICTURE))
        .bg(RAISED)
        .border_1()
        .border_color(EDGE)
        .hover(|style| style.bg(RAISED_HOVER))
        .flex()
        .gap(px(11.0))
        .on_click(press)
        .child(div().flex_none().pt(px(1.0)).children(sign))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(answer.label()))
                .child(div().mt(px(2.0)).text_size(px(12.5)).text_color(DIM).child(text)),
        )
}

impl Clips {
    /// The clip whose page is open.
    pub(super) fn on_page(&self) -> Option<&Clip> {
        self.library.clip(self.library.selected()).filter(|_| self.page)
    }

    /// Share was pressed on this clip.
    pub(super) fn share(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The question has its place on the page.
        if self.on_page().is_none_or(|clip| clip.meta.id != id) {
            self.open(id, window, cx);
        }
        self.discord.update(cx, |discord, cx| discord.change(|it| it.ask_about(id), cx));
    }

    /// Nobody is asked about a clip any more.
    pub(super) fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        self.discord.update(cx, |discord, cx| discord.change(Sharing::leave, cx));
    }

    /// Brings the page in line with what is shared, and says what nobody sees there.
    pub(super) fn follow_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.on_page().map(|clip| clip.meta.id.clone());
        let shown = shown.as_deref();
        if self.discord.read(cx).asks_about().is_some_and(|id| shown != Some(id)) {
            self.stop_sharing(cx);
        }
        let library = &self.library;
        let title = |id: &str| {
            let clip = library.clip(library.place_of(id)?)?;
            Some(clip.meta.title.as_str())
        };
        let news =
            self.discord.update(cx, |discord, _| discord.say(shown, title, library.is_complete()));
        news.into_iter().for_each(|toast| cx.emit(toast));

        let limit = self.on_page().and_then(|clip| self.discord.read(cx).trims(&clip.meta));
        self.stage.update(cx, |stage, cx| stage.choose_part(limit, cx));
        let card = self.share_card(cx);
        let asks = card.as_ref().filter(|card| card.asks() && self.confirm.is_none());
        match (asks, &self.asking) {
            (Some(card), Some(asking)) if asking.read(cx).card != *card => {
                asking.update(cx, |asking, cx| asking.set(card.clone(), window, cx));
            }
            (Some(card), None) => {
                let asking = cx.new(|cx| Asking::new(card.clone(), window, cx));
                cx.subscribe(&asking, |clips, _, answer, cx| clips.answer(*answer, cx)).detach();
                self.asking = Some(asking);
            }
            (None, Some(asking)) => {
                asking.update(cx, |asking, cx| asking.leave(window, cx));
                self.asking = None;
            }
            _ => {}
        }
        if self.card != card {
            self.card = card;
            cx.notify();
        }
    }

    fn share_card(&self, cx: &Context<Self>) -> Option<Card> {
        let clip = &self.on_page()?.meta;
        let discord = self.discord.read(cx);
        // Only the question needs to know, and it takes a while to find out.
        let is_asked = discord.asks_about() == Some(clip.id.as_str());
        let last = (is_asked && self.stage.read(cx).can_play()).then(|| {
            let cuts = self.library.cuts(&clip.id);
            Trim::last(clip.duration_ms, clip.bytes, cuts, discord.limit())
        });
        let last = last.flatten().map(|trim| trim.selected());
        discord.card(clip, last, (self.world.clock)())
    }

    fn answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Cancel => self.stop_sharing(cx),
            Answer::SetUp => {
                self.stop_sharing(cx);
                cx.emit(SetUpSharing);
            }
            Answer::Send => self.send(false, None, cx),
            Answer::Shrink => self.send(true, None, cx),
            Answer::Trim => {
                self.discord.update(cx, |discord, cx| discord.change(Sharing::begin_trimming, cx));
            }
        }
    }

    /// Sends the clip that was asked about.
    pub(super) fn send(&mut self, shrink: bool, part: Option<Part>, cx: &mut Context<Self>) {
        self.discord.update(cx, |discord, cx| {
            discord.perform(|sharing| sharing.send(shrink, part), cx);
        });
    }

    /// The card of this clip, if there is one that does not ask anything.
    pub(super) fn sharing(&self, clip: &Clip, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let card = self.card.as_ref()?;
        let id = SharedString::from(clip.meta.id.clone());
        let on = |what: fn(&mut Sharing, &str) -> Vec<Order>| {
            with_one(&id, cx, move |clips: &mut Self, id, _, _, cx| {
                clips.discord.update(cx, |discord, cx| {
                    discord.perform(|sharing| what(sharing, id), cx);
                });
            })
        };
        // Whoever cannot see the page hears how it ended. How far it is, they can look up.
        let ended = || {
            let text = card.text.text.clone();
            words(&card.text).id("ended").role(Role::Status).aria_label(text)
        };
        let framed = framed("sharing", card).role(Role::Group).aria_label(card.title);
        let framed = leave_keyboard(framed, &self.page_focus);
        Some(match &card.what {
            What::Trimming => framed.child(ended()),
            What::OnItsWay { done } => {
                let cancel = Button::new("cancel-sharing", "Cancel").snug().named("Cancel sending");
                let far = read_out("far", card.text.text.clone()).child(words(&card.text));
                framed
                    .child(far)
                    .child(progress(*done))
                    .child(answers().child(cancel.on_click(on(|it, id| it.cancel(id)))))
            }
            What::Failed => {
                let close = Button::new("close-failed", "Close").snug().named("Close this message");
                let again = Button::new("again", "Try again").snug().primary();
                framed.child(ended()).child(
                    answers()
                        .child(close.on_click(on(|it, id| it.cancel(id))))
                        .child(again.on_click(on(|it, id| it.try_again(id)))),
                )
            }
            What::Posted { .. } => {
                let delete = Button::new("delete-post", "Delete post").snug().danger();
                let open = Button::new("open-post", "Open").snug();
                let open = open.named("Open the post in Discord");
                let link = Button::new("copy-link", "Copy link").snug();
                let link = link.named("Copy the video's link");
                let post = clip.meta.shared.clone();
                let show = cx.listener(move |clips, _, _, cx| {
                    if let Some(post) = post.clone() {
                        clips.discord.update(cx, |discord, cx| discord.show_post(post, cx));
                    }
                });
                framed.child(ended()).child(
                    answers()
                        .child(delete.on_click(on(|it, id| it.delete_post(id))))
                        .child(open.on_click(show))
                        .child(link.on_click(on(|it, id| it.copy_link(id)))),
                )
            }
            // These are drawn by `Asking`.
            What::NoChannel | What::Fits | What::TooLarge { .. } => return None,
        })
    }
}

/// A card with its title. It looks like the question before a clip is deleted.
fn framed(id: &'static str, card: &Card) -> Stateful<Div> {
    let title = div()
        .font_family(display_font())
        .text_size(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(card.title);
    div()
        .id(id)
        .debug_selector(|| id.to_string())
        .w_full()
        .p(px(S4))
        .rounded(px(RADIUS_LARGE))
        .bg(SURFACE)
        .border_1()
        .border_color(EDGE)
        .flex()
        .flex_col()
        .gap(px(S2))
        .child(title)
}

fn words(marked: &Marked) -> Div {
    let bright = HighlightStyle {
        color: Some(TEXT.into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let strong = marked.strong.iter().map(|part| (part.clone(), bright));
    div().text_color(DIM).child(StyledText::new(marked.text.clone()).with_highlights(strong))
}

/// The row of buttons at the lower end of a card.
fn answers() -> Div {
    div().pt(px(S1)).flex().flex_wrap().justify_end().gap(px(S2))
}

fn progress(done: f32) -> impl IntoElement {
    const HIGH: f32 = 6.0;
    let part = div().h_full().w(relative(done)).rounded(px(HIGH / 2.0)).bg(ACCENT);
    div()
        .id("progress")
        .debug_selector(|| "progress".to_string())
        .role(Role::ProgressIndicator)
        .aria_label("Sent so far")
        .aria_numeric_value(f64::from((done * 100.0).round()))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .w_full()
        .h(px(HIGH))
        .rounded(px(HIGH / 2.0))
        .bg(CHOSEN)
        .child(part)
}
