//! The line under the title bar that says why nothing is being recorded, with the
//! button that does something about it.

use gpui::{Context, FontWeight, IntoElement, Role, div, prelude::*, px};

use super::controls::Button;
use super::icons::{self, icon};
use super::shell::Shell;
use super::theme::*;
use crate::model::recorder::{Bar, Input};

pub fn problem_bar(bar: Bar, cx: &mut Context<Shell>) -> impl IntoElement {
    let spoken = match &bar.detail {
        Some(detail) => format!("{} {detail}", bar.sentence),
        None => bar.sentence.to_string(),
    };
    div()
        .id("problem")
        .role(Role::Alert)
        .aria_label(spoken)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(S3))
        .px(px(S4))
        .py(px(S2))
        .min_h(px(44.0))
        .bg(WARNING.at(0x1A))
        .border_b_1()
        .border_color(WARNING.at(0x33))
        .child(icon(icons::ALERT, 16.0, WARNING))
        // The recorder's own words can be long. They wrap: half a reason helps
        // nobody.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(bar.sentence))
                .children(bar.detail.map(|detail| div().text_color(DIM).child(detail))),
        )
        .children(bar.button.map(|button| {
            let fix = Button::new("fix", button.label).small();
            if button.enabled {
                fix.on_click(
                    cx.listener(|shell, _, window, cx| shell.on(Input::FixClicked, window, cx)),
                )
            } else {
                fix
            }
        }))
}
