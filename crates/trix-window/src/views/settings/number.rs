//! A number between two buttons. A click on it, or a digit, and it can be typed.

use accesskit::ActionData;
use gpui::{
    AccessibleAction, App, Context, Div, FontWeight, KeyDownEvent, Role, SharedString, Window, div,
    prelude::*, px,
};

use super::super::choices::HEIGHT;
use super::super::controls::{control, key_of, leave_keyboard, resting, silent_button};
use super::super::icons::{self, icon};
use super::super::text_field::{TextField, TextFieldEvent};
use super::super::theme::*;
use super::{Settings, Typing};
use crate::model::keys::OnStepper;
use crate::model::settings::{Range, Row, number};

impl Settings {
    pub(super) fn current(&self, row: &Row, cx: &Context<Self>) -> u32 {
        number(&self.shown(cx), row.key)
    }

    /// Changes it from what it is now. That need not be what was drawn: a second
    /// click can come before the window is drawn again.
    fn change(&mut self, row: &'static Row, how: impl FnOnce(u32) -> u32, cx: &mut Context<Self>) {
        let value = how(self.current(row, cx));
        self.set(row.key, value, cx);
    }

    /// `typed` is the digit it began with. Without one, everything is selected.
    pub(super) fn start_typing(
        &mut self,
        row: &'static Row,
        range: Range,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.current(row, cx).to_string();
        let field = cx.new(|cx| {
            let field = TextField::new(row.name, &value, window, cx);
            match typed {
                Some(typed) => field.typed(typed),
                None => field,
            }
        });
        cx.subscribe_in(&field, window, move |settings, field, event, window, cx| {
            if settings.typing.as_ref().is_some_and(|typing| typing.field == *field) {
                let keep = matches!(event, TextFieldEvent::Finished);
                settings.finish_typing(range, keep, |value| value, window, cx);
            }
        })
        .detach();
        self.typing = Some(Typing { row, range, field });
        cx.notify();
    }

    /// `then` is what happens to the number after that.
    pub(super) fn finish_typing(
        &mut self,
        range: Range,
        keep: bool,
        then: impl FnOnce(u32) -> u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Typing { row, field, .. }) = self.typing.take() else { return };
        let field = field.read(cx);
        let typed = range.typed(field.text()).filter(|_| keep);
        // It may have ended because the keyboard is somewhere else already.
        if field.has_keyboard(window) {
            window.focus(&self.spots[row.key].control, cx);
        }
        self.change(row, |value| then(typed.unwrap_or(value)), cx);
        cx.notify();
    }

    fn key_on_number(
        &mut self,
        row: &'static Row,
        range: Range,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = key_of(event);
        let step = OnStepper::of(key).map(|step| {
            move |value| match step {
                OnStepper::Less => range.less(value),
                OnStepper::More => range.more(value),
                OnStepper::Least => range.least,
                OnStepper::Most => range.most,
            }
        });
        let is_digit = key.name.len() == 1 && key.name.bytes().all(|key| key.is_ascii_digit());
        let plain = !(key.ctrl || key.alt || key.win || key.shift);
        match step {
            Some(step) if self.typing.is_some() => {
                self.finish_typing(range, true, step, window, cx);
            }
            Some(step) => self.change(row, step, cx),
            None if is_digit && plain && self.typing.is_none() => {
                self.start_typing(row, range, Some(key.name), window, cx);
            }
            None => return,
        }
        cx.stop_propagation();
    }

    /// `name` is what a screen reader calls it.
    pub(super) fn number(
        &self,
        row: &'static Row,
        range: Range,
        value: u32,
        name: &'static str,
        rests: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = |part: &str| SharedString::from(format!("{}-{part}", row.key));
        let focus = &self.spots[row.key].control;
        let button = |part: &'static str, does, sign, to: u32, step: fn(Range, u32) -> u32| {
            let label = SharedString::from(format!("{name}: {does}"));
            // It rests at the end of the range.
            if rests || to == value {
                let rest = resting(id(part), Role::Button, label).size(px(HEIGHT - 2.0)).flex();
                let rest = rest.items_center().justify_center().child(icon(sign, 14.0, DIM));
                // One click too many leaves the keys where they are.
                return if rests { rest } else { leave_keyboard(rest, focus) };
            }
            let press = cx.listener(move |settings: &mut Self, _, _, cx| {
                settings.change(row, |value| step(range, value), cx);
            });
            let button = silent_button(id(part), label, icon(sign, 14.0, DIM), HEIGHT - 2.0, press);
            // The number is one control. Its keys are Up and Down.
            leave_keyboard(button.tab_stop(false), focus)
                .rounded(px(RADIUS_PICTURE - 1.0))
                .hover(|style| style.bg(WASH_HOVER))
        };
        let less = button("less", "decrease", icons::MINUS, range.less(value), Range::less);
        let more = button("more", "increase", icons::PLUS, range.more(value), Range::more);

        let typing = self.typing.as_ref().filter(|typing| typing.row.key == row.key);
        let listen = cx.listener(move |settings: &mut Self, event, window, cx| {
            settings.key_on_number(row, range, event, window, cx);
        });
        // For a screen reader, which can set it without typing.
        let settings = cx.weak_entity();
        let set_to = move |to: Option<&ActionData>, _: &mut Window, cx: &mut App| {
            let to = match to {
                Some(ActionData::NumericValue(to)) => range.typed(&to.round().to_string()),
                Some(ActionData::Value(to)) => range.typed(to),
                _ => None,
            };
            let Some(to) = to else { return };
            let _ = settings.update(cx, |settings, cx| settings.change(row, |_| to, cx));
        };
        let middle = match typing {
            Some(typing) => {
                let field = div()
                    .w(px(58.0))
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .bg(BACKGROUND)
                    .shadow(vec![ring(ACCENT, 1.0)])
                    .child(typing.field.clone());
                let unit = div().text_color(DIM).child(range.unit);
                let field = div().px(px(S1)).flex().items_center().gap(px(S1)).child(field);
                field.child(unit).on_key_down(listen).into_any_element()
            }
            None => {
                let words = format!("{value} {}", range.unit);
                let number = if rests {
                    resting(id("value"), Role::SpinButton, name)
                } else {
                    control(id("value"), Role::SpinButton, name)
                        .track_focus(focus)
                        .cursor_text()
                        .on_key_down(listen)
                        .on_a11y_action(AccessibleAction::SetValue, set_to)
                        .on_click(cx.listener(move |settings, _, window, cx| {
                            settings.start_typing(row, range, None, window, cx);
                        }))
                };
                number
                    .aria_numeric_value(value.into())
                    .aria_min_numeric_value(range.least.into())
                    .aria_max_numeric_value(range.most.into())
                    .aria_value(words.clone())
                    .min_w(px(76.0))
                    .px(px(S1))
                    .rounded(px(6.0))
                    .text_center()
                    .font_weight(FontWeight::MEDIUM)
                    .child(words)
                    .into_any_element()
            }
        };
        div()
            .h(px(HEIGHT))
            .flex_none()
            .rounded(px(RADIUS_PICTURE))
            .bg(RAISED)
            .border_1()
            .border_color(EDGE)
            .flex()
            .items_center()
            .child(less)
            .child(middle)
            .child(more)
    }
}
