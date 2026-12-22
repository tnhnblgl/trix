//! Which microphone, and how loud it is right now.
//!
//! The recorder says how loud when it is asked, ten times a second. That is only
//! done while somebody can see it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, Div, Hsla, Pixels, Role, Task, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use serde_json::Map;

use super::super::icons;
use super::super::theme::*;
use super::Settings;
use super::row::{note, small};
use crate::model::level::{Around, Level, Meter, meter};
use crate::model::library::Answer;
use crate::model::preferences::Listing;
use crate::model::settings::{Config, Control, Options, Row, number, words};

const EVERY: Duration = Duration::from_millis(100);

/// The meter is made of pieces this wide, with a gap between them.
const PIECE: f32 = 5.0;
const BETWEEN: f32 = 2.0;

#[derive(Default)]
pub(super) struct Ear {
    level: Option<Level>,
    /// The recorder could not say.
    failed: bool,
    /// The meter is within the part of the page that can be seen.
    in_sight: Rc<Cell<bool>>,
    /// Asks again and again. Dropping it ends that.
    listening: Option<Task<()>>,
}

impl Ear {
    /// What it heard was another recording's.
    pub fn forget(&mut self) {
        (self.level, self.failed) = (None, false);
    }

    /// The page has left the screen, and with it the meter.
    pub fn stop(&mut self) {
        self.in_sight.set(false);
        self.listening = None;
        self.forget();
    }
}

impl Settings {
    /// Begins to listen to the microphone, or stops, whichever is right now.
    pub(super) fn listen(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.wants_to_hear(window, cx) {
            self.ear.listening = None;
        } else if self.ear.listening.is_none() {
            self.ear.listening = Some(self.keep_asking(window, cx));
        }
    }

    fn wants_to_hear(&self, window: &Window, cx: &Context<Self>) -> bool {
        let prefs = self.prefs.read(cx);
        self.open
            && self.recording
            && self.ear.in_sight.get()
            && !self.ear.failed
            && window.visibility().is_visible()
            && prefs.usable()
            && number(&prefs.shown(), "mic_volume") > 0
    }

    fn keep_asking(&self, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        let link = Arc::clone(&self.world.link);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let link = Arc::clone(&link);
                let answer =
                    cx.background_spawn(async move { link.ask("audio.input_level", Map::new()) });
                let answer = answer.await;
                let go_on = this.update_in(cx, |settings, window, cx| {
                    settings.hear(answer, cx);
                    settings.wants_to_hear(window, cx)
                });
                if !go_on.unwrap_or(false) {
                    // It does not know yet that this is over.
                    let _ = this.update(cx, |settings, _| settings.ear.listening = None);
                    return;
                }
                cx.background_executor().timer(EVERY).await;
            }
        })
    }

    fn hear(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let before = (self.ear.level.clone(), self.ear.failed);
        match answer {
            Some(Ok(level)) => match serde_json::from_value(level) {
                Ok(level) => self.ear.level = Some(level),
                Err(_) => self.ear.failed = true,
            },
            Some(Err(_)) => self.ear.failed = true,
            // That the recorder is gone is told in another way.
            None => self.ear.level = None,
        }
        if before != (self.ear.level.clone(), self.ear.failed) {
            cx.notify();
        }
    }

    /// Why there are no microphones to choose from.
    pub(super) fn trouble_with(&self, row: &Row, cx: &Context<Self>) -> Option<String> {
        match (row.control, self.prefs.read(cx).listing()) {
            (Control::Microphone, Listing::Failed(why)) => {
                Some(format!("Could not list microphones. {why}"))
            }
            _ => None,
        }
    }

    pub(super) fn microphone(
        &self,
        row: &'static Row,
        config: &Config,
        rest: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let prefs = self.prefs.read(cx);
        let options = Options::microphones(prefs.microphones(), words(config, row.key));
        let loading = *prefs.listing() == Listing::Loading;
        let meter = meter(Around {
            connected: prefs.usable(),
            recording: self.recording,
            volume: number(config, "mic_volume"),
            level: self.ear.level.as_ref(),
            failed: self.ear.failed,
        });
        let refresh = cx.listener(|settings, _, window, cx| {
            settings.ear.forget();
            settings.listen(window, cx);
            settings.prefs.update(cx, |prefs, cx| prefs.list_microphones(cx));
            cx.notify();
        });
        let refresh = small("refresh", "Refresh", rest || loading, refresh)
            .named("Look for microphones again")
            .icon(icons::REFRESH);
        let color = if meter.too_loud { WARNING_TEXT } else { FAINT };
        let says = note(meter.says.to_string()).id("microphone").role(Role::Status);
        // Room for two lines, whatever it says. Otherwise the page would jump whenever
        // somebody begins to speak.
        let says = says.aria_label(meter.says).flex_1().min_w_0().text_color(color);
        let says = says.min_h(px(2.0 * T_META * LINE_HEIGHT));
        let below = div().w_full().flex().items_start().gap(px(S2)).child(says).child(refresh);
        vec![
            self.list(row, options, rest, cx).into_any_element(),
            self.scale(&meter, window, cx).into_any_element(),
            below.into_any_element(),
        ]
    }

    /// The level itself, and in numbers.
    fn scale(&self, meter: &Meter, _: &Window, cx: &mut Context<Self>) -> Div {
        let (part, color) = (meter.part, if meter.too_loud { WARNING } else { LIVE });
        let (in_sight, settings) = (Rc::clone(&self.ear.in_sight), cx.weak_entity());
        let pieces = canvas(
            move |bounds, window, cx| {
                let seen = window.content_mask().bounds.intersects(&bounds);
                if in_sight.replace(seen) != seen {
                    // Not now: the window is being drawn.
                    let settings = settings.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = settings.update(cx, |settings, cx| settings.listen(window, cx));
                    });
                }
            },
            move |bounds, (), window, _| paint(bounds, part, color, window),
        );
        let reading = if meter.reading.is_empty() { "–" } else { &meter.reading };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(S2))
            .child(
                div()
                    .id("level")
                    .debug_selector(|| "level".to_string())
                    .role(Role::Meter)
                    .aria_label("Captured input level")
                    .aria_numeric_value(f64::from((part * 100.0).round()))
                    .aria_min_numeric_value(0.0)
                    .aria_max_numeric_value(100.0)
                    .aria_value(reading.to_string())
                    .flex_1()
                    .h(px(6.0))
                    .child(pieces.size_full()),
            )
            .child(note(reading.to_string()).w(px(40.0)).text_right())
    }
}

fn paint(bounds: Bounds<Pixels>, part: f32, color: Color, window: &mut Window) {
    let count = (f32::from(bounds.size.width) + BETWEEN) / (PIECE + BETWEEN);
    let count = count.max(0.0) as usize;
    let lit = (part * count as f32).round() as usize;
    for at in 0..count {
        let left = bounds.left() + px(at as f32 * (PIECE + BETWEEN));
        let piece = Bounds::new(point(left, bounds.top()), size(px(PIECE), bounds.size.height));
        let color = if at < lit { color } else { CHOSEN };
        window.paint_quad(fill(piece, Hsla::from(color)).corner_radii(px(1.0)));
    }
}
