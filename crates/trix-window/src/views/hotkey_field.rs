//! A combination of keys that is changed by pressing another one.
//!
//! It is saved as soon as it has been pressed, like everything else that is set.
//! While it waits for one it has the keyboard to itself.

use gpui::{
    Context, Entity, FocusHandle, IntoElement, KeyDownEvent, Modifiers, ModifiersChangedEvent,
    Render, Role, Window, div, prelude::*, px,
};

use super::choices::HEIGHT;
use super::controls::{control, keycaps, resting};
use super::icons::{self, icon};
use super::prefs::Prefs;
use super::shell::{NextControl, PreviousControl};
use super::theme::*;
use crate::keyboard::Keyboard;
use crate::model::hotkey::{self, Down};
use crate::model::settings::{Row, words};
use crate::model::text;

pub struct HotkeyField {
    prefs: Entity<Prefs>,
    keyboard: Keyboard,
    row: &'static Row,
    focus: FocusHandle,
    waiting: Option<Waiting>,
}

/// For another combination.
#[derive(Default)]
struct Waiting {
    /// What is held down so far.
    held: Vec<&'static str>,
    /// Why the last keys were none.
    refused: Option<&'static str>,
}

impl HotkeyField {
    /// `row` is the setting that is changed.
    pub fn new(
        prefs: Entity<Prefs>,
        keyboard: Keyboard,
        row: &'static Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_blur(&focus, window, |field, _, cx| field.stop(cx)).detach();
        // The Windows key opens the start menu.
        cx.observe_window_activation(window, |field, window, cx| {
            if !window.is_window_active() {
                field.stop(cx);
            }
        })
        .detach();
        cx.observe(&prefs, |_, _, cx| cx.notify()).detach();
        Self { prefs, keyboard, row, focus, waiting: None }
    }

    /// Whether it wants every key there is.
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting.is_none() {
            window.focus(&self.focus, cx);
            self.waiting = Some(Waiting::default());
            cx.notify();
        }
    }

    /// It stays as it was.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.waiting.take().is_some() {
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(waiting) = &mut self.waiting else { return };
        cx.stop_propagation();
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            return self.stop(cx);
        }
        let down = (self.keyboard)(keystroke);
        match hotkey::read(&keystroke.key, &down) {
            Ok(combination) => {
                self.waiting = None;
                let key = self.row.key;
                self.prefs.update(cx, |prefs, cx| prefs.set(key, combination, cx));
            }
            Err(why) => *waiting = Waiting { held: down.held(), refused: Some(why) },
        }
        cx.notify();
    }

    /// Alt goes down before F10 does, and one wants to see that it was noticed.
    fn held(&mut self, event: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(waiting) = &mut self.waiting {
            let Modifiers { control: ctrl, alt, shift, platform: win, .. } = event.modifiers;
            waiting.held = Down { ctrl, alt, shift, win, ..Down::default() }.held();
            cx.notify();
        }
    }
}

impl Render for HotkeyField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.read(cx);
        let set = words(&prefs.shown(), self.row.key).to_string();
        let caps = text::keys(&set);
        let spoken = if caps.is_empty() { "None".to_string() } else { caps.join("+") };

        let field = if prefs.usable() {
            control(self.row.key, Role::Button, self.row.name)
                .track_focus(&self.focus)
                .aria_description("Press Enter, and then the keys you want.")
                .on_click(cx.listener(|field, _, window, cx| field.start(window, cx)))
                .on_key_down(cx.listener(Self::key))
                .on_modifiers_changed(cx.listener(Self::held))
                // Tab is no hotkey. It leads away from here as from anywhere else.
                .on_action(cx.listener(|field, _: &NextControl, _, cx| {
                    field.stop(cx);
                    cx.propagate();
                }))
                .on_action(cx.listener(|field, _: &PreviousControl, _, cx| {
                    field.stop(cx);
                    cx.propagate();
                }))
        } else {
            resting(self.row.key, Role::Button, self.row.name)
        };
        let field = field
            .w_full()
            .h(px(HEIGHT))
            .px(px(S3))
            .rounded(px(RADIUS_PICTURE))
            .border_1()
            .flex()
            .items_center()
            .gap(px(S2));
        let Some(waiting) = &self.waiting else {
            return field
                .aria_value(spoken)
                .bg(RAISED)
                .border_color(EDGE)
                .hover(|style| style.bg(RAISED_HOVER))
                .child(div().flex_1().min_w_0().child(keycaps(caps)))
                .child(icon(icons::PENCIL, 14.0, FAINT))
                .into_any_element();
        };
        let held = waiting.held.iter().flat_map(|key| text::keys(key)).collect::<Vec<_>>();
        let says = if held.is_empty() { "Press the keys…" } else { "+ …" };
        let field = field
            .aria_value("Waiting for keys")
            .bg(BACKGROUND)
            .border_color(ACCENT)
            .children((!held.is_empty()).then(|| keycaps(held)))
            .child(div().text_color(DIM).child(says));
        let hint = waiting.refused.unwrap_or("Esc leaves it as it is.");
        let color = if waiting.refused.is_some() { WARNING_TEXT } else { FAINT };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(S1))
            .child(field)
            .child(
                div()
                    .id("hint")
                    .debug_selector(|| "hint".to_string())
                    .role(Role::Status)
                    .aria_label(hint)
                    .text_size(px(T_META))
                    .text_color(color)
                    .child(hint),
            )
            .into_any_element()
    }
}
