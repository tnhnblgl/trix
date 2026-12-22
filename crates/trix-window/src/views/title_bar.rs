//! The top of the window: logo, tabs, the state of the recording, and the
//! window's own buttons.
//!
//! Windows moves the window by the areas marked `Drag` and presses the window
//! buttons itself, which is also what makes the snap layouts of Windows 11 open
//! over the maximise button. Such an area takes every click on what is inside
//! it, so the drag areas are beside the controls here, never around them.

use gpui::{
    AccessibleAction, Context, Div, FontWeight, Hsla, IntoElement, Role, SharedString, Stateful,
    Window, WindowControlArea, div, prelude::*, px, transparent_black,
};

use super::controls::{control, tip};
use super::icons::{self, logo};
use super::shell::{Shell, Tab};
use super::theme::*;
use crate::model::recorder::{Input, Pill, Tone};
use crate::toggle_maximized;

/// The most room the state of the recording takes. In the smallest window there is
/// still enough left to drag it by.
const PILL: f32 = 300.0;

pub fn title_bar(shell: &Shell, window: &Window, cx: &mut Context<Shell>) -> impl IntoElement {
    // During the first run there is nothing to go to, and that nothing is
    // recorded is as it should be.
    let known = !shell.is_setting_up();
    let tabs = known.then(|| {
        div()
            .id("tabs")
            .role(Role::TabList)
            .aria_label("Trix")
            .flex()
            .gap(px(2.0))
            .children(Tab::ALL.map(|one| tab(one, one == shell.tab(), cx)))
    });
    let pill = known.then(|| pill(shell.recorder().pill(cx.background_executor().now()), cx));
    div()
        .flex_none()
        .h(px(TITLE_BAR))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(LINE)
        .child(
            drag_area()
                .flex()
                .items_center()
                .gap(px(S2))
                .px(px(S4))
                .child(logo(20.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("Trix")),
        )
        .children(tabs)
        .child(drag_area().flex_1())
        .children(pill)
        .child(drag_area().w(px(S3)))
        .children(window_buttons(window))
}

fn drag_area() -> Div {
    div().h_full().window_control_area(WindowControlArea::Drag)
}

fn tab(tab: Tab, open: bool, cx: &mut Context<Shell>) -> Stateful<Div> {
    control(tab.label(), Role::Tab, tab.label())
        .aria_selected(open)
        .px(px(S3))
        .py(px(6.0))
        .rounded(px(RADIUS_CONTROL))
        .map(|item| {
            if open {
                item.bg(WASH).font_weight(FontWeight::SEMIBOLD)
            } else {
                item.text_color(DIM).hover(|style| style.text_color(TEXT).bg(WASH_HOVER))
            }
        })
        .on_click(cx.listener(move |shell, _, window, cx| shell.show(tab, window, cx)))
        .child(tab.label())
}

/// Whether Trix records, and the switch for it.
///
/// It stays a button while there is nothing to click, so that whoever just
/// pressed it with the keyboard is still on it when the answer comes.
fn pill(pill: Pill, cx: &mut Context<Shell>) -> Stateful<Div> {
    let (dot, text) = match pill.tone {
        Tone::Live => (LIVE, LIVE_TEXT),
        Tone::Quiet => (FAINT, DIM),
        Tone::Warning => (WARNING, WARNING_TEXT),
    };
    let (fill, edge, hover): (Hsla, Hsla, Hsla) = match pill.tone {
        Tone::Quiet => (WHITE.at(0x0A).into(), WHITE.at(0x24).into(), WHITE.at(0x14).into()),
        Tone::Live | Tone::Warning => {
            (dot.at(0x14).into(), dot.at(0x52).into(), dot.at(0x29).into())
        }
    };
    let label = SharedString::from(pill.label);
    control("recording", Role::Button, label.clone())
        .h(px(28.0))
        .px(px(S3))
        .flex()
        .items_center()
        .gap(px(S2))
        .rounded_full()
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_size(px(T_META))
        .text_color(text)
        .font_weight(FontWeight::SEMIBOLD)
        .map(|button| match pill.click {
            Some(click) => button
                .aria_description(click)
                .tooltip(tip(click))
                .hover(move |style| style.bg(hover)),
            None => button.cursor_default(),
        })
        .on_click(cx.listener(|shell, _, window, cx| shell.on(Input::PillClicked, window, cx)))
        .child(div().flex_none().size(px(8.0)).rounded_full().bg(dot))
        // The name of a game can be as long as it likes.
        .max_w(px(PILL))
        .child(div().min_w_0().truncate().child(label))
}

fn window_buttons(window: &Window) -> [Stateful<Div>; 3] {
    let (size, icon) = if window.is_maximized() {
        ("Restore", icons::RESTORE)
    } else {
        ("Maximize", icons::MAXIMIZE)
    };
    [
        window_button("Minimize", icons::MINIMIZE, WindowControlArea::Min, WASH)
            .on_a11y_action(AccessibleAction::Click, |_, window, _| window.minimize_window()),
        window_button(size, icon, WindowControlArea::Max, WASH)
            .on_a11y_action(AccessibleAction::Click, |_, window, _| toggle_maximized(window)),
        window_button("Close", icons::CLOSE, WindowControlArea::Close, CLOSE_HOVER)
            .on_a11y_action(AccessibleAction::Click, |_, window, _| window.remove_window()),
    ]
}

/// One of the three that every window has. As everywhere in Windows, Tab does
/// not stop at them: Alt+Space and Alt+F4 are their keys.
fn window_button(
    name: &'static str,
    icon: &'static str,
    area: WindowControlArea,
    hover: Color,
) -> Stateful<Div> {
    div()
        .id(name)
        .group(name)
        .role(Role::Button)
        .aria_label(name)
        .w(px(CAPTION_BUTTON))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(transparent_black())
        .window_control_area(area)
        .hover(move |style| style.bg(hover))
        .child(icons::icon(icon, 10.0, DIM).group_hover(name, |style| style.text_color(WHITE)))
}
