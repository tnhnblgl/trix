//! The short messages in the corner of the window.

use gpui::{IntoElement, Role, deferred, div, prelude::*, px};

use super::icons::{self, icon};
use super::theme::*;
use crate::model::toasts::{Toast, Toasts, Tone};

const MARGIN: f32 = 18.0;

/// Where the messages stand: how far from the right and from the lower edge of the
/// window, and how wide they may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corner {
    pub right: f32,
    pub below: f32,
    pub width: f32,
}

impl Corner {
    /// The usual place. So much at the lower end of the window is taken.
    pub fn above(taken: f32) -> Self {
        Self { right: MARGIN, below: MARGIN.max(taken), width: 380.0 }
    }
}

/// Lies over everything else, but takes no clicks away from it.
pub fn toasts(toasts: &Toasts, corner: Corner) -> impl IntoElement + use<> {
    let Corner { right, below, width } = corner;
    let shown: Vec<_> = toasts.iter().map(|(number, toast)| one(number, toast, width)).collect();
    let corner = div().absolute().right(px(right)).bottom(px(below));
    deferred(corner.flex().flex_col().items_end().gap(px(S2)).children(shown)).with_priority(3)
}

fn one(number: u64, toast: &Toast, width: f32) -> impl IntoElement + use<> {
    let problem = toast.tone == Tone::Problem;
    div()
        .id(("toast", number))
        .role(if problem { Role::Alert } else { Role::Status })
        .aria_label(toast.text.clone())
        .max_w(px(width))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(RADIUS_PICTURE))
        .bg(RAISED)
        .border_1()
        .border_color(if problem { DANGER.at(0x73) } else { EDGE })
        .shadow_lg()
        .flex()
        .items_start()
        .gap(px(S2))
        .when(problem, |row| row.child(div().pt(px(1.0)).child(icon(icons::ALERT, 16.0, DANGER))))
        .child(div().min_w_0().child(toast.text.clone()))
}
