//! The screen for when the window has stopped trying by itself: what happened,
//! and one button that tries again.

use gpui::{Context, FontWeight, IntoElement, Role, div, prelude::*, px, text};

use super::controls::Button;
use super::icons::{self, icon};
use super::shell::Shell;
use super::theme::*;
use crate::model::recorder::{Input, Stopped};

pub fn stopped(stopped: &Stopped, cx: &mut Context<Shell>) -> impl IntoElement {
    div()
        .id("stopped")
        .role(Role::Alert)
        .aria_label(stopped.title)
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(S2))
        .p(px(S6))
        .text_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(56.0))
                .mb(px(S2))
                .rounded_full()
                .bg(WARNING.at(0x1A))
                .child(icon(icons::POWER, 24.0, WARNING)),
        )
        .child(
            div()
                .font_family(display_font())
                .text_size(px(T_HEAD))
                .font_weight(FontWeight::SEMIBOLD)
                .child(stopped.title),
        )
        .child(div().max_w(px(480.0)).text_color(DIM).child(text!(stopped.text)))
        .children(stopped.detail.clone().map(|detail| {
            div().max_w(px(480.0)).text_size(px(T_META)).text_color(FAINT).child(text!(detail))
        }))
        .child(div().pt(px(S3)).child(
            Button::new("start", "Start").icon(icons::POWER).primary().on_click(
                cx.listener(|shell, _, window, cx| shell.on(Input::StartClicked, window, cx)),
            ),
        ))
}
