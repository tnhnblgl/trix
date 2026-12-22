//! What can be done with all ticked clips at once.

use gpui::{Context, IntoElement, Role, div, prelude::*, px};

use super::super::controls::Button;
use super::super::icons;
use super::super::theme::*;
use super::Clips;
use crate::model::text;

const HEIGHT: f32 = 52.0;
const MARGIN: f32 = 12.0;

/// How much of the list it covers, with the space around it.
pub(super) const SELECT_BAR: f32 = HEIGHT + 2.0 * MARGIN;

impl Clips {
    /// Floats over the end of the list while Select mode is on.
    pub(super) fn select_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.library.is_selecting() {
            return None;
        }
        let (count, bytes) = self.library.ticked();
        let some = count > 0;
        let sum = format!("{count} selected · {}", text::size(bytes));
        let more = self.library.can_tick() && count < self.library.len();

        // The clips the filter hides are not meant, and the next button deletes.
        let which = match self.library.only_favourites() {
            true => "Select all favourites",
            false => "Select all",
        };
        let all = Button::new("tick-all", which).quiet().small();
        let all = all.when(more, |button| {
            button.on_click(cx.listener(|clips, _, window, cx| {
                clips.library.tick_all();
                clips.after(Vec::new(), window, cx);
            }))
        });
        let none = Button::new("untick-all", "Clear").quiet().small();
        let none = none.when(some, |button| {
            button.on_click(cx.listener(|clips, _, window, cx| {
                clips.library.untick_all();
                clips.after(Vec::new(), window, cx);
            }))
        });
        let delete = Button::new("delete-ticked", format!("Delete selected ({count})"));
        let delete = delete.icon(icons::TRASH).danger().small().when(some, |button| {
            button.on_click(cx.listener(|clips, _, window, cx| {
                clips.library.ask_to_delete_ticked();
                clips.after(Vec::new(), window, cx);
            }))
        });
        let done = cx.listener(|clips, _, window, cx| clips.toggle_select(window, cx));
        let done = Button::new("done", "Done").small().on_click(done);

        let sum = div()
            .id("sum")
            .role(Role::Status)
            .aria_label(sum.clone())
            .pl(px(S1))
            .pr(px(S2))
            .child(sum);
        let bar = div()
            .id("select-bar")
            .role(Role::Toolbar)
            .aria_label("Selected clips")
            .occlude()
            .h(px(HEIGHT))
            .px(px(S3))
            .flex()
            .items_center()
            .gap(px(S2))
            .rounded(px(RADIUS_LARGE))
            .bg(RAISED)
            .border_1()
            .border_color(EDGE)
            .shadow_lg()
            .child(sum)
            .child(all)
            .child(none)
            .child(delete)
            .child(done);
        let place = div().absolute().left_0().right_0().bottom(px(MARGIN));
        Some(place.flex().justify_center().child(bar))
    }
}
