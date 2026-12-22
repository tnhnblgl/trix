//! How loud it is: a button that mutes, and a slider that comes when somebody
//! wants to change it.

use std::time::Duration;

use gpui::{
    AccessibleAction, Anchor, App, Context, Div, FocusHandle, KeyDownEvent, ScrollEvent, Stateful,
    Task, Window, anchored, deferred, div, prelude::*, px,
};

use super::Stage;
use crate::model::keys::OnSlider;
use crate::model::volume::{Loudness, STEP, Volume, Wheel};
use crate::views::controls::{key_of, leave_keyboard, silent_button};
use crate::views::icons::{self, icon};
use crate::views::slider::{Grip, SET, Slide, set_to, slider};
use crate::views::theme::*;

/// The way from the button to the slider leads over nothing.
const GRACE: Duration = Duration::from_millis(250);

/// After a key or the wheel the slider shows for this long what has become of it.
const SHOWN: Duration = Duration::from_secs(1);

/// The level is written down once it has been left alone for this long.
const SETTLED: Duration = Duration::from_millis(500);

pub(super) struct Speaker {
    pub volume: Volume,
    wheel: Wheel,
    grip: Grip,
    /// Of the button.
    focus: FocusHandle,
    /// The pointer is on the button, or on the slider.
    on_button: bool,
    on_slider: bool,
    /// The slider stays until this is over.
    staying: Option<Task<()>>,
    /// Writes the level down.
    keeping: Option<Task<()>>,
}

impl Speaker {
    pub fn new(kept: Option<u8>, cx: &mut Context<Stage>) -> Self {
        Self {
            volume: Volume::new(kept),
            wheel: Wheel::default(),
            grip: Grip::default(),
            focus: cx.focus_handle().tab_stop(true),
            on_button: false,
            on_slider: false,
            staying: None,
            keeping: None,
        }
    }

    pub fn is_held(&self) -> bool {
        self.grip.is_held()
    }

    /// The level, if it is not written down yet.
    pub fn unkept(&self) -> Option<u8> {
        self.keeping.as_ref().map(|_| self.volume.level())
    }

    /// It is not on the screen any more, or somewhere else. The pointer does not
    /// say that it has left what is gone.
    pub fn rest(&mut self) {
        (self.on_button, self.on_slider) = (false, false);
        self.staying = None;
    }

    /// Whether the slider hangs below the button.
    fn is_open(&self, window: &Window) -> bool {
        self.on_button
            || self.on_slider
            || self.staying.is_some()
            || self.is_held()
            || (self.focus.is_focused(window) && window.last_input_was_keyboard())
    }
}

impl Stage {
    fn set_volume(&mut self, how: impl FnOnce(&mut Volume), cx: &mut Context<Self>) {
        let before = self.speaker.volume.level();
        how(&mut self.speaker.volume);
        if self.speaker.volume.level() != before {
            let settled = cx.background_executor().timer(SETTLED);
            self.speaker.keeping = Some(cx.spawn(async move |this, cx| {
                settled.await;
                let _ = this.update(cx, |stage, cx| stage.keep_volume(cx));
            }));
        }
        self.follow();
        cx.notify();
    }

    fn keep_volume(&mut self, cx: &mut Context<Self>) {
        if let Some(level) = self.speaker.unkept() {
            self.speaker.keeping = None;
            let memory = self.world.memory.clone();
            cx.background_spawn(async move { memory.keep_volume(level) }).detach();
        }
    }

    /// One step of a key or of the wheel.
    pub(super) fn turn(&mut self, louder: bool, cx: &mut Context<Self>) {
        self.set_volume(if louder { Volume::louder } else { Volume::quieter }, cx);
        self.stay(SHOWN, cx);
    }

    fn stay(&mut self, time: Duration, cx: &mut Context<Self>) {
        let over = cx.background_executor().timer(time);
        self.speaker.staying = Some(cx.spawn(async move |this, cx| {
            over.await;
            let _ = this.update(cx, |stage, cx| {
                stage.speaker.staying = None;
                cx.notify();
            });
        }));
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let line = window.line_height();
        let lines = event.delta.pixel_delta(line).y / line.max(px(1.0));
        if let Some(louder) = self.speaker.wheel.turn(lines) {
            self.turn(louder, cx);
        }
    }

    /// The pointer has come or gone. `place` is the button or the slider.
    fn pointed_at(
        &mut self,
        place: fn(&mut Speaker) -> &mut bool,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        *place(&mut self.speaker) = on;
        if !on {
            self.stay(GRACE, cx);
        }
        cx.notify();
    }

    /// On the page: the slider hangs below the button while it is wanted.
    pub(super) fn speaker(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = self.speaker.is_open(window).then(|| {
            let panel = div()
                .id("volume-panel")
                .occlude()
                .h(px(40.0))
                .pl(px(10.0))
                .pr(px(S3))
                .rounded(px(RADIUS_PICTURE))
                .bg(RAISED)
                .border_1()
                .border_color(EDGE)
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(S2))
                .on_hover(cx.listener(|stage, on, _, cx| {
                    stage.pointed_at(|speaker| &mut speaker.on_slider, *on, cx);
                }))
                .on_scroll(cx.listener(|stage, event, window, cx| {
                    cx.stop_propagation();
                    stage.wheel(event, window, cx);
                }))
                // Tab would only come to it after everything else on the page. With the
                // keyboard on the button, Up and Down do the same.
                .child(self.volume_slider(cx).tab_stop(false).w(px(130.0)))
                .child(self.level());
            let place = anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(S2));
            let place = place.child(leave_keyboard(panel, &self.page));
            let below = div().absolute().top_full().right_0().pt(px(S1));
            below.child(deferred(place).with_priority(1))
        });
        self.button(cx).relative().children(panel)
    }

    /// In the bar of fullscreen there is room for both.
    pub(super) fn speaker_with_slider(&self, cx: &mut Context<Self>) -> Div {
        let row = div().flex_none().flex().items_center().gap(px(S1));
        row.child(self.button(cx))
            .child(self.volume_slider(cx).w(px(110.0)))
            .child(div().pl(px(S1)).child(self.level()))
    }

    fn button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (path, label) = match self.speaker.volume.loudness() {
            Loudness::Silent => (icons::SPEAKER_OFF, "Unmute"),
            Loudness::Low => (icons::SPEAKER_LOW, "Mute"),
            Loudness::Full => (icons::SPEAKER, "Mute"),
        };
        let mute = cx.listener(|stage, _, _, cx| stage.set_volume(Volume::toggle_mute, cx));
        silent_button("speaker", label, icon(path, 18.0, DIM), 34.0, mute)
            .track_focus(&self.speaker.focus)
            .rounded(px(RADIUS_CONTROL))
            .hover(|style| style.bg(WASH_HOVER))
            .on_hover(cx.listener(|stage, on, _, cx| {
                stage.pointed_at(|speaker| &mut speaker.on_button, *on, cx);
            }))
            .on_scroll(cx.listener(|stage, event, window, cx| {
                cx.stop_propagation();
                stage.wheel(event, window, cx);
            }))
    }

    fn volume_slider(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let level = self.speaker.volume.heard();
        let stage = cx.weak_entity();
        let set = move |level: f32, cx: &mut App| {
            let level = level.round().clamp(0.0, 100.0) as u8;
            let _ = stage.update(cx, |stage, cx| stage.set_volume(|volume| volume.set(level), cx));
        };
        let slide = set.clone();
        let slide = move |what: Slide, cx: &mut App| {
            if let Slide::To(part) = what {
                slide(part * 100.0, cx);
            }
        };
        slider("volume", "Volume", f32::from(level) / 100.0, SET, &self.speaker.grip, slide)
            .aria_numeric_value(level.into())
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value_step(STEP.into())
            .on_a11y_action(AccessibleAction::SetValue, set_to(move |to, cx| set(to as f32, cx)))
            .on_key_down(cx.listener(|stage, event: &KeyDownEvent, _, cx| {
                if let Some(key) = OnSlider::of(key_of(event)) {
                    cx.stop_propagation();
                    stage.set_volume(|volume| volume.by_key(key), cx);
                }
            }))
    }

    /// The level in numbers. What stands beside it does not move with them.
    fn level(&self) -> Div {
        let level = self.speaker.volume.heard();
        div().w(px(24.0)).text_right().text_color(DIM).child(level.to_string())
    }
}
