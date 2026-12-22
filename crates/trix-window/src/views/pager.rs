//! What stands over one clip or screenshot: the way back to the list, and to the
//! ones beside this one.

use gpui::{App, ClickEvent, Div, Role, Stateful, Window, div, prelude::*, px};

use super::controls::{Button, read_out, resting, silent_button};
use super::icons::{self, icon};
use super::theme::*;

/// What things are called there.
pub struct Names {
    /// The list, as on its tab.
    pub list: &'static str,
    pub back: &'static str,
    /// One of them.
    pub one: &'static str,
    pub previous: &'static str,
    pub next: &'static str,
}

const HEIGHT: f32 = 32.0;

pub fn head() -> Div {
    div().flex_none().h(px(HEIGHT)).flex().items_center().gap(px(S2))
}

/// `list` is what one gets back to. A screen reader says `named`.
pub fn back(
    list: &'static str,
    named: &'static str,
    go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let back = Button::new("back", list).named(named);
    let back = back.icon(icons::CHEVRON_LEFT).quiet().small().on_click(go);
    // So that the letters and not the button stand at the edge.
    div().flex_none().ml(px(-10.0)).child(back)
}

/// "4 / 12". `place` counts from 0.
pub fn position(names: &Names, place: usize, count: usize) -> Stateful<Div> {
    let place = place + 1;
    read_out("position", format!("{} {place} of {count}", names.one))
        .flex_none()
        .mr(px(S1))
        .text_size(px(12.5))
        .text_color(FAINT)
        .child(format!("{place} / {count}"))
}

/// To the one before or after. It rests where there is none.
pub fn step(
    names: &Names,
    forward: bool,
    (place, count): (usize, usize),
    go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (id, label, path, can) = if forward {
        ("next", names.next, icons::CHEVRON_RIGHT, place + 1 < count)
    } else {
        ("previous", names.previous, icons::CHEVRON_LEFT, place > 0)
    };
    let sign = icon(path, 16.0, TEXT);
    let button = if can {
        silent_button(id, label, sign, HEIGHT, go).hover(|style| style.bg(RAISED_HOVER))
    } else {
        let rest = resting(id, Role::Button, label).opacity(0.4);
        rest.flex_none().size(px(HEIGHT)).flex().items_center().justify_center().child(sign)
    };
    button.rounded(px(RADIUS_CONTROL)).bg(RAISED).border_1().border_color(EDGE)
}
