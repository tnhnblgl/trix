//! What the stage looks like.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Div, FontWeight, HighlightStyle, IntoElement, ObjectFit,
    Pixels, Render, Role, Stateful, StyledText, Window, canvas, div, img, prelude::*, px,
};

use trix_proto::share::{Part, part_fits};

use super::fullscreen::BAR;
use super::{Stage, StageEvent, Trouble};
use crate::model::text;
use crate::model::trim::{Trim, clock};
use crate::video::Spot;
use crate::views::controls::{Button, leave_keyboard, read_out, silent_button};
use crate::views::fitted::{self, fitted};
use crate::views::icons::{self, icon};
use crate::views::in_sight::pressable;
use crate::views::theme::*;

const GAP: f32 = 14.0;

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = div().id("stage").flex_1().min_w_0().min_h_0();
        let Some(showing) = &self.showing else { return stage };
        let ratio = showing.ratio;
        let broken = showing.trouble.is_some();
        if self.is_full() {
            return stage.child(self.fullscreen(window, cx));
        }
        let picture = fitted(ratio, self.picture(RADIUS_LARGE, cx));
        // As high as the clip is, but no higher than there is room for.
        let picture = div().w_full().min_h_0().aspect_ratio(ratio).child(picture.size_full());
        let stage = leave_keyboard(stage, &self.page).flex().flex_col().gap(px(GAP));
        let stage = stage.child(picture);
        if broken {
            return stage;
        }
        stage.child(self.controls(window, cx)).children(self.trimming(cx))
    }
}

impl Stage {
    /// The video. Until it is there, and if it cannot be played, a picture of it.
    fn picture(
        &self,
        radius: f32,
        cx: &mut Context<Self>,
    ) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> AnyElement + use<> {
        let showing = self.showing.as_ref();
        let title = showing.map(|showing| showing.title.clone()).unwrap_or_default();
        let trouble = showing.and_then(|showing| showing.trouble);
        let video = showing.and_then(|showing| showing.film.as_ref());
        let video = video.map(|film| Rc::clone(&film.video));
        let image = self.picture.clone();
        let bar = if self.is_full() && self.is_bar_there() { BAR } else { 0.0 };
        let stage = cx.weak_entity();
        move |_, _, _| {
            let image = image.map(|image| {
                img(image).size_full().object_fit(ObjectFit::Cover).rounded(px(radius))
            });
            let video = video.map(|video| {
                let draw = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut _| {
                    let bar = window.viewport_size().height - px(bar);
                    let covered = f32::from(bounds.bottom() - bar).max(0.0);
                    video.place(Spot { bounds, radius, covered }, window.scale_factor());
                };
                canvas(|_, _, _| (), draw).absolute().inset_0()
            });
            let picture = div()
                .id("video")
                .debug_selector(|| "video".to_string())
                .role(Role::Video)
                .aria_label(title.clone())
                .relative()
                .size_full()
                .rounded(px(radius))
                .bg(SURFACE)
                .children(image)
                .children(video);
            let (toggle, show) = (stage.clone(), stage.clone());
            match trouble {
                None => pressable(picture)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        let _ = toggle.update(cx, |stage, cx| stage.toggle(cx));
                    })
                    .into_any_element(),
                Some(trouble) => picture
                    .child(fitted::trouble(why(trouble), radius).child(
                        Button::new("show-file", "Show in folder").icon(icons::FOLDER).on_click(
                            move |_, _, cx| {
                                let _ = show.update(cx, |_, cx| cx.emit(StageEvent::ShowInFolder));
                            },
                        ),
                    ))
                    .into_any_element(),
            }
        }
    }

    /// The row below the video.
    fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let band = self.band(window, cx);
        let row = div().flex_none().flex().items_start().gap(px(GAP));
        row.child(div().mt(px(3.0)).child(self.play_button(cx)))
            .children(band)
            .child(div().flex_none().mt(px(13.0)).children(self.clock()))
            .child(
                div()
                    .flex_none()
                    .mt(px(6.0))
                    .flex()
                    .gap(px(S1))
                    .child(self.speaker(window, cx))
                    .child(self.fullscreen_button(cx)),
            )
    }

    fn fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (ratio, broken) = match &self.showing {
            Some(showing) => (showing.ratio, showing.trouble.is_some()),
            None => (1.0, true),
        };
        let picture = fitted(ratio, self.picture(0.0, cx));
        let bar = self.is_bar_there().then(|| {
            let band = if broken { None } else { self.band(window, cx) };
            let bar = leave_keyboard(div().id("bar"), &self.page)
                .debug_selector(|| "bar".to_string())
                // Or the video below it would be clicked as well.
                .occlude()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(BAR))
                .px(px(S6))
                .flex()
                .items_center()
                .gap(px(GAP))
                .bg(BACKGROUND)
                .border_t_1()
                .border_color(LINE);
            // Below the band are its keyframes. Everything else is level with the band.
            let bar = match band {
                Some(band) => bar
                    .child(self.play_button(cx))
                    .child(div().flex_1().min_w_0().flex().mt(px(11.0)).child(band))
                    .child(div().flex_none().children(self.clock()))
                    .child(self.speaker_with_slider(cx)),
                None => bar.child(div().flex_1()),
            };
            bar.child(self.fullscreen_button(cx))
        });
        let full = div().id("full").size_full().relative().bg(BLACK);
        leave_keyboard(full, &self.page)
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .capture_any_mouse_down(cx.listener(|stage, _, window, cx| stage.wake(window, cx)))
            .child(picture.absolute().inset_0())
            .children(bar)
    }

    fn play_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let playing = self.showing.as_ref().is_some_and(|showing| showing.playback.is_on());
        let (path, label) =
            if playing { (icons::PAUSE, "Pause") } else { (icons::PLAY_ROUND, "Play") };
        let toggle = cx.listener(|stage, _, _, cx| stage.toggle(cx));
        silent_button("play", label, icon(path, 18.0, BACKGROUND), 40.0, toggle)
            .rounded_full()
            .bg(TEXT)
            .hover(|style| style.bg(WHITE))
    }

    fn fullscreen_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (path, label) = if self.is_full() {
            (icons::FULLSCREEN_EXIT, "Exit fullscreen")
        } else {
            (icons::FULLSCREEN, "Fullscreen")
        };
        let toggle = cx.listener(|stage, _, window, cx| {
            if !stage.leave_fullscreen(window, cx) {
                stage.enter_fullscreen(window, cx);
            }
        });
        silent_button("fullscreen", label, icon(path, 18.0, DIM), 34.0, toggle)
            .rounded(px(RADIUS_CONTROL))
            .hover(|style| style.bg(WASH_HOVER))
    }

    /// "0:05.7 / 0:12.4"
    fn clock(&self) -> Option<impl IntoElement + use<>> {
        let playback = &self.showing.as_ref()?.playback;
        let at = clock(playback.at());
        let all = format!("{at} / {}", clock(playback.length()));
        let bright = HighlightStyle { color: Some(TEXT.into()), ..Default::default() };
        let text = StyledText::new(all).with_highlights([(0..at.len(), bright)]);
        Some(div().whitespace_nowrap().text_color(DIM).child(text))
    }

    /// What the trim is, and the button that saves it, or sends it.
    fn trimming(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let showing = self.showing.as_ref()?;
        let trim = showing.trim.as_ref()?;
        let limit = showing.choosing.as_ref().map(|choosing| choosing.limit);
        let Words { text, numbers, verdict } = words_of(trim, limit);
        let bright = HighlightStyle {
            color: Some(TEXT.into()),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let problem = verdict.as_ref().is_some_and(|(_, good)| !good);
        let color = if problem { DANGER_TEXT } else { GOOD };
        let lit = HighlightStyle { color: Some(color.into()), ..Default::default() };
        let highlights = numbers.into_iter().map(|number| (number, bright));
        let highlights = highlights.chain(verdict.map(|(part, _)| (part, lit)));
        let drawn = StyledText::new(text.clone()).with_highlights(highlights);

        let buttons = if limit.is_some() {
            let part = Part { start_ms: trim.from(), end_ms: trim.to() };
            let send = Button::new("send-part", "Send this part").icon(icons::SEND).primary();
            let send = if problem {
                send
            } else {
                send.on_click(cx.listener(move |_, _, _, cx| cx.emit(StageEvent::Send(part))))
            };
            let cancel = Button::new("keep-part", "Cancel").named("Cancel sending a part");
            let cancel =
                cancel.on_click(cx.listener(|_, _, _, cx| cx.emit(StageEvent::KeepToOneself)));
            vec![cancel, send.large()]
        } else {
            let label = if self.exporting { "Exporting…" } else { "Export trimmed" };
            let export = Button::new("export", label).icon(icons::TRIM).primary().large();
            let rests = self.exporting || problem;
            vec![if rests {
                export
            } else {
                export.on_click(cx.listener(|stage, _, _, cx| stage.export(cx)))
            }]
        };
        let words = if problem {
            div().id("selected").role(Role::Status).aria_label(text)
        } else {
            read_out("selected", text)
        };
        let words = words.flex_1().min_w_0().text_color(DIM).child(drawn);
        Some(
            div()
                .flex_none()
                .h(px(38.0))
                .flex()
                .items_center()
                .gap(px(S2))
                .child(words.mr(px(S1)))
                .children(buttons),
        )
    }
}

fn why(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Missing => "The video is missing from the clips folder.",
        Trouble::Broken => "This clip can't be played. The file may be damaged.",
    }
}

/// What a trim is, in words.
struct Words {
    text: String,
    numbers: Vec<Range<usize>>,
    /// The end of the text, if that says whether it will do.
    verdict: Option<(Range<usize>, bool)>,
}

/// "In 0:02.0 · Out 0:10.4 · 0:08.4 selected". If that cannot be saved, the end of it
/// says why. If it is to be sent, and no more than `limit` can be, the end says how large
/// it is.
fn words_of(trim: &Trim, limit: Option<u64>) -> Words {
    let mut text = String::new();
    let mut numbers = Vec::new();
    let mut number = |text: &mut String, at: u64| {
        let start = text.len();
        text.push_str(&clock(at));
        numbers.push(start..text.len());
    };
    text.push_str("In ");
    number(&mut text, trim.from());
    text.push_str(" · Out ");
    number(&mut text, trim.to());
    text.push_str(" · ");
    let wrong = trim.wrong().map(|why| (why.to_string(), false));
    if wrong.is_none() {
        number(&mut text, trim.selected());
        text.push_str(" selected");
    }
    let verdict = wrong.or_else(|| {
        let (size, fits) = (trim.size(), part_fits(trim.size(), limit?));
        text.push_str(" · ");
        Some((format!("{}, {}", text::size(size), if fits { "fits" } else { "too large" }), fits))
    });
    let verdict = verdict.map(|(says, good)| {
        let start = text.len();
        text.push_str(&says);
        (start..text.len(), good)
    });
    Words { text, numbers, verdict }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_name_the_points_or_the_problem() {
        let mut trim = Trim::new(12_000, 0).unwrap();
        trim.set_from(2_000);
        trim.set_to(10_400);
        let Words { text, numbers, verdict } = words_of(&trim, None);
        assert_eq!(text, "In 0:02.0 · Out 0:10.4 · 0:08.4 selected");
        let numbers: Vec<_> = numbers.into_iter().map(|number| &text[number]).collect();
        assert_eq!(numbers, ["0:02.0", "0:10.4", "0:08.4"]);
        assert_eq!(verdict, None);

        trim.set_to(1_000);
        for limit in [None, Some(5)] {
            let Words { text, numbers, verdict } = words_of(&trim, limit);
            assert_eq!(text, "In 0:02.0 · Out 0:01.0 · Set the out point after the in point.");
            assert_eq!(numbers.len(), 2);
            let (part, good) = verdict.unwrap();
            assert_eq!((&text[part], good), ("Set the out point after the in point.", false));
        }
    }

    #[test]
    fn a_part_to_send_says_whether_it_fits() {
        const MB: u64 = 1024 * 1024;
        let mut trim = Trim::new(10_000, 40 * MB).unwrap();
        let verdict = |trim: &Trim| {
            let Words { text, numbers, verdict } = words_of(trim, Some(20 * MB));
            assert_eq!(numbers.len(), 3);
            let (part, good) = verdict.unwrap();
            assert!(text.starts_with("In ") && text.contains(" selected · "), "{text}");
            (text[part].to_string(), good)
        };
        assert_eq!(verdict(&trim), ("40.0\u{a0}MB, too large".to_string(), false));
        trim.set_from(5_100);
        assert_eq!(verdict(&trim), ("19.6\u{a0}MB, fits".to_string(), true));
    }
}
