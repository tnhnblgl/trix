//! What a setting is chosen with: a switch, a few choices side by side, and the
//! button of a list. And the box that shows where something is.
//!
//! None of them keeps what is chosen. They show it, and tell when somebody wants
//! something else.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, Entity, FontWeight, KeyDownEvent, Role, SharedString, Stateful, Toggled,
    Window, div, prelude::*, px,
};

use super::controls::{control, key_of, reachable, resting, tip};
use super::icons::{self, icon};
use super::in_sight::pressable;
use super::menu::{Menu, under_button};
use super::theme::*;
use crate::model::keys::OnChoice;
use crate::model::settings::Options;

/// All of them are this high.
pub const HEIGHT: f32 = 36.0;

pub fn switch(
    id: &'static str,
    label: &'static str,
    on: bool,
    rests: bool,
    turn: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    const KNOB: f32 = 16.0;
    const GAP: f32 = 3.0;
    let track = if rests {
        resting(id, Role::Switch, label)
    } else {
        control(id, Role::Switch, label).on_click(move |_, window, cx| turn(!on, window, cx))
    };
    let knob = div().size(px(KNOB)).rounded_full().bg(if on { WHITE } else { DIM });
    track
        .aria_toggled(Toggled::from(on))
        .flex_none()
        .w(px(40.0))
        .h(px(KNOB + 2.0 * GAP))
        .p(px(GAP))
        .rounded_full()
        .flex()
        .map(|track| if on { track.bg(ACCENT).justify_end() } else { track.bg(CHOSEN) })
        .child(knob)
}

/// A few choices side by side. They are one control: Tab comes to the group, and
/// the arrows go from one to the next.
pub fn segments(
    id: &'static str,
    label: &'static str,
    options: &Options,
    rests: bool,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let choose = Rc::new(choose);
    let (chosen, count) = (options.chosen, options.labels.len());
    let segments = options.labels.iter().enumerate().map(|(at, label)| {
        let (is_chosen, choose) = (chosen == Some(at), Rc::clone(&choose));
        let name = label.clone();
        let segment = div()
            .id((id, at))
            .debug_selector(|| name)
            .role(Role::RadioButton)
            .aria_label(label.clone())
            .aria_toggled(Toggled::from(is_chosen))
            .aria_position_in_set(at + 1)
            .aria_size_of_set(count)
            .h(px(28.0))
            .px(px(14.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .child(label.clone());
        let segment = if is_chosen {
            segment.aria_active_descendant().bg(CHOSEN).font_weight(FontWeight::SEMIBOLD)
        } else {
            segment.text_color(DIM)
        };
        if rests {
            return segment;
        }
        pressable(segment)
            .cursor_pointer()
            .when(!is_chosen, |segment| segment.hover(|style| style.text_color(TEXT)))
            .on_click(move |_, window, cx| choose(at, window, cx))
    });
    let segments: Vec<_> = segments.collect();
    let group = if rests {
        resting(id, Role::RadioGroup, label)
    } else {
        reachable(id, Role::RadioGroup, label).on_key_down(move |event, window, cx| {
            if let Some(key) = OnChoice::of(key_of(event)) {
                cx.stop_propagation();
                choose(key.apply(chosen.unwrap_or_default(), count), window, cx);
            }
        })
    };
    group
        .flex_none()
        .h(px(HEIGHT))
        .p(px(3.0))
        .rounded(px(RADIUS_PICTURE))
        .bg(RAISED)
        .border_1()
        .border_color(EDGE)
        .flex()
        .children(segments)
}

/// Shows what a list is set to, and opens it. `menu` is the list while it is
/// open.
pub fn list_button(
    id: &'static str,
    label: &'static str,
    chosen: impl Into<SharedString>,
    menu: Option<&Entity<Menu>>,
    rests: bool,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let chosen = chosen.into();
    let button = if rests {
        resting(id, Role::ComboBox, label)
    } else {
        let open = Rc::new(open);
        let by_key = Rc::clone(&open);
        control(id, Role::ComboBox, label)
            .hover(|style| style.bg(RAISED_HOVER))
            .on_click(move |_: &ClickEvent, window, cx| open(window, cx))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = key_of(event);
                if matches!(key.name, "down" | "up") && !(key.ctrl || key.win) {
                    cx.stop_propagation();
                    by_key(window, cx);
                }
            })
    };
    button
        .aria_value(chosen.clone())
        .aria_expanded(menu.is_some())
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .px(px(S3))
        .rounded(px(RADIUS_PICTURE))
        .bg(RAISED)
        .border_1()
        .border_color(EDGE)
        .flex()
        .items_center()
        .gap(px(S2))
        .child(div().flex_1().min_w_0().truncate().child(chosen))
        .child(icon(icons::CHEVRON_DOWN, 14.0, DIM))
        .children(menu.map(under_button))
}

/// Where something is. The whole of it is in the tooltip.
pub fn path_box(id: &'static str, shown: String, whole: String, rests: bool) -> Stateful<Div> {
    let shown = SharedString::from(shown);
    div()
        .id(id)
        .debug_selector(|| id.to_string())
        .role(Role::Label)
        .aria_label(shown.clone())
        .w_full()
        .h(px(HEIGHT))
        .px(px(S3))
        .rounded(px(RADIUS_PICTURE))
        .border_1()
        .border_color(EDGE)
        .flex()
        .items_center()
        .text_color(DIM)
        .when(rests, |path| path.opacity(0.5))
        .when(!whole.is_empty(), |path| path.tooltip(tip(whole)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .child(shown),
        )
}
