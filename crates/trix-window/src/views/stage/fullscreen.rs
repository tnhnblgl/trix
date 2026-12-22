//! The video alone on the screen.
//!
//! Its controls are in a bar at the lower edge. The bar goes, and the pointer
//! with it, once nothing has happened for a while. Any sign of life brings both
//! back. Nothing can be drawn over a video, so as long as the bar is there, the
//! video leaves this strip of itself to it.

use std::time::{Duration, Instant};

use gpui::{Context, MouseMoveEvent, Pixels, Point, Task, Window, px};

use super::Stage;
use crate::pointer;

const REST: Duration = Duration::from_secs(2);

/// How high the bar is.
pub(super) const BAR: f32 = 84.0;

pub(super) struct Full {
    /// When the last sign of life was.
    sign: Instant,
    /// Where the pointer was then.
    pointer: Option<Point<Pixels>>,
    /// Waits until the bar can go. `None` once it has gone.
    watch: Option<Task<()>>,
    hidden: Option<pointer::Hidden>,
}

impl Stage {
    pub fn is_full(&self) -> bool {
        self.full.is_some()
    }

    /// Whether the controls can be seen. On the page they always can.
    pub(super) fn is_bar_there(&self) -> bool {
        self.full.as_ref().is_none_or(|full| full.watch.is_some())
    }

    pub(super) fn enter_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_full() || self.showing.is_none() {
            return;
        }
        if !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        let sign = cx.background_executor().now();
        self.full = Some(Full { sign, pointer: None, watch: None, hidden: None });
        self.speaker.rest();
        self.watch(window, cx);
        cx.notify();
    }

    /// Says whether there was something to leave.
    pub fn leave_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.full.take().is_none() {
            return false;
        }
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.speaker.rest();
        cx.notify();
        true
    }

    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(full) = &mut self.full else { return };
        let left = (full.sign + REST).saturating_duration_since(cx.background_executor().now());
        let rest = cx.background_executor().timer(left);
        full.watch = Some(cx.spawn_in(window, async move |this, cx| {
            rest.await;
            let _ = this.update_in(cx, |stage, window, cx| stage.doze(window, cx));
        }));
    }

    /// Takes the bar away, unless somebody is still at it.
    fn doze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let lower = window.viewport_size().height - px(BAR);
        let on_bar = window.is_window_hovered() && window.mouse_position().y >= lower;
        // A control that has the keyboard must not go away from under it.
        let reached = window.focused(cx).is_some_and(|focus| focus != self.page);
        let busy = self.band.is_held() || self.speaker.is_held() || on_bar || reached;
        let Some(full) = &mut self.full else { return };
        if busy {
            full.sign = now;
        }
        if now < full.sign + REST {
            return self.watch(window, cx);
        }
        full.watch = None;
        full.hidden = Some(pointer::Hidden::new());
        cx.notify();
    }

    /// Somebody is there.
    pub fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(full) = &mut self.full else { return };
        full.sign = cx.background_executor().now();
        if full.watch.is_none() {
            full.hidden = None;
            self.watch(window, cx);
            cx.notify();
        }
    }

    pub(super) fn pointer_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(full) = &mut self.full else { return };
        // Windows also says so when only what lies under the pointer has changed, and
        // the video does that each time the bar goes.
        if full.pointer.replace(event.position) != Some(event.position) {
            self.wake(window, cx);
        }
    }
}
