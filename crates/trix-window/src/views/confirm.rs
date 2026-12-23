//! The question before something that cannot be undone.
//!
//! Over the window: nothing behind it reacts while it is open. The window itself
//! still does: it can be moved, minimised and closed.
//!
//! In the panel of a page, because nothing can be drawn over a video: keys are only
//! for the question there as well, and whoever presses the mouse elsewhere has
//! thought better of it.

use std::ops::Range;

use gpui::{
    Context, Div, EventEmitter, FocusHandle, FontWeight, HighlightStyle, IntoElement, KeyDownEvent,
    MouseButton, Render, Role, SharedString, Stateful, StyledText, Window, WindowControlArea,
    anchored, deferred, div, point, prelude::*, px,
};

use super::controls::Button;
use super::shell::{NextControl, PreviousControl};
use super::theme::*;

pub struct Confirm {
    in_panel: bool,
    title: SharedString,
    text: SharedString,
    /// The part of the text that says what it is about.
    strong: Range<usize>,
    yes: SharedString,
    /// What is being done since the answer was yes. There is no way back then.
    busy: Option<SharedString>,
    keep: FocusHandle,
    go: FocusHandle,
    /// Where the keyboard is while neither button can have it.
    focus: FocusHandle,
    back: Option<FocusHandle>,
}

pub enum ConfirmEvent {
    Yes,
    No,
}

impl EventEmitter<ConfirmEvent> for Confirm {}

impl Confirm {
    /// The keyboard starts on "Keep": whoever presses Enter too quickly loses
    /// nothing.
    pub fn new(
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        strong: Range<usize>,
        yes: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let back = window.focused(cx);
        let keep = cx.focus_handle();
        window.focus(&keep, cx);
        Self {
            in_panel: false,
            title: title.into(),
            text: text.into(),
            strong,
            yes: yes.into(),
            busy: None,
            keep,
            go: cx.focus_handle(),
            focus: cx.focus_handle(),
            back,
        }
    }

    /// Stands in a panel instead of over the window, and is as wide as that.
    pub fn in_panel(mut self) -> Self {
        self.in_panel = true;
        self
    }

    pub fn is_in_panel(&self) -> bool {
        self.in_panel
    }

    pub fn set_busy(
        &mut self,
        busy: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(busy.into());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Gives the keyboard back, if it has not gone elsewhere. For whoever takes the
    /// question away.
    pub fn leave(&self, window: &mut Window, cx: &mut Context<Self>) {
        let mine = [&self.keep, &self.go, &self.focus];
        if let Some(back) = &self.back
            && mine.into_iter().any(|focus| focus.is_focused(window))
        {
            window.focus(back, cx);
        }
    }

    fn no(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            cx.emit(ConfirmEvent::No);
        }
    }

    /// Tab stays inside.
    fn other_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            let next = if self.keep.is_focused(window) { &self.go } else { &self.keep };
            window.focus(next, cx);
        }
    }
}

impl Confirm {
    /// What is asked, and the two answers.
    fn card(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let bright = HighlightStyle {
            color: Some(TEXT.into()),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let text = StyledText::new(self.text.clone());
        let text = text.with_highlights([(self.strong.clone(), bright)]);
        let title = div()
            .font_family(display_font())
            .text_size(px(if self.in_panel { 16.0 } else { T_HEAD }))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.title.clone());
        let answer = |id: &'static str, label: SharedString, focus: &FocusHandle| {
            let button = Button::new(id, label).focus(focus);
            if self.in_panel { button.snug() } else { button }
        };
        let answers = div().flex().items_center().gap(px(S2));
        let answers = match self.busy.clone() {
            Some(busy) => answers.child(div().text_color(DIM).child(busy)),
            None => answers
                .child(div().flex_1())
                .child(
                    answer("keep", "Keep".into(), &self.keep)
                        .on_click(cx.listener(|confirm, _, _, cx| confirm.no(cx))),
                )
                .child(
                    answer("go", self.yes.clone(), &self.go)
                        .danger()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ConfirmEvent::Yes))),
                ),
        };
        let card = div()
            .id("confirm")
            .role(Role::AlertDialog)
            .aria_label(self.title.clone())
            .aria_description(self.text.clone())
            .track_focus(&self.focus)
            .occlude()
            .rounded(px(RADIUS_LARGE))
            .bg(SURFACE)
            .border_1()
            .border_color(EDGE)
            .flex()
            .flex_col()
            .child(title)
            .child(div().text_color(DIM).child(text));
        if self.in_panel {
            let card = card.w_full().p(px(S4)).gap(px(S2));
            card.child(answers.pt(px(S1)).min_h(px(40.0)))
        } else {
            let card = card.w(px(400.0)).p(px(S6)).shadow_xl().gap(px(S3));
            card.child(answers.pt(px(S2)).min_h(px(44.0)))
        }
    }

    /// The question, over a window that has stepped back.
    fn over_the_window(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let whole = window.viewport_size();
        let buttons = px(3.0 * CAPTION_BUTTON);
        div()
            .id("scrim")
            .w(whole.width)
            .h(whole.height)
            .font_family(font())
            .text_size(px(T_BODY))
            .text_color(TEXT)
            .bg(SCRIM)
            .flex()
            .flex_col()
            .child(
                div().flex_none().h(px(TITLE_BAR)).flex().child(
                    div()
                        .w(whole.width - buttons)
                        .h_full()
                        .occlude()
                        .window_control_area(WindowControlArea::Drag),
                ),
            )
            .child(
                div()
                    .id("beside")
                    .flex_1()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .pb(px(TITLE_BAR))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|confirm, _, _, cx| confirm.no(cx)))
                    .child(self.card(cx).on_click(|_, _, cx| cx.stop_propagation())),
            )
    }
}

impl Render for Confirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let question = if self.in_panel {
            let card = self.card(cx);
            card.on_mouse_down_out(cx.listener(|confirm, _, _, cx| confirm.no(cx)))
        } else {
            self.over_the_window(window, cx)
        };
        let question = question
            .on_key_down(cx.listener(|confirm, event: &KeyDownEvent, _, cx| {
                cx.stop_propagation();
                if event.keystroke.key == "escape" {
                    confirm.no(cx);
                }
            }))
            .on_action(cx.listener(|confirm, _: &NextControl, window, cx| {
                confirm.other_button(window, cx);
            }))
            .on_action(cx.listener(|confirm, _: &PreviousControl, window, cx| {
                confirm.other_button(window, cx);
            }));
        if self.in_panel {
            return question.into_any_element();
        }
        let question = anchored().position(point(px(0.0), px(0.0))).child(question);
        deferred(question).with_priority(2).into_any_element()
    }
}
