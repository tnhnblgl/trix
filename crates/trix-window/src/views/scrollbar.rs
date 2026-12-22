//! The scroll bar: a thumb in the free space beside a list, which can be
//! dragged.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, DispatchPhase, Hitbox, HitboxBehavior, Hsla, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, ScrollHandle, Window, canvas, fill, point, prelude::*, px, size,
};

use super::theme::*;

/// What reacts to the pointer is wider than what is seen.
const WIDTH: f32 = 14.0;
const THUMB: f32 = 6.0;
/// However long the list is, the thumb can still be caught.
const SHORTEST: f32 = 36.0;

/// What the pointer does with a scroll bar. Lives as long as the list does.
#[derive(Debug, Clone, Default)]
pub struct Grip(Rc<State>);

#[derive(Debug, Default)]
struct State {
    /// How far below the top of the thumb it was caught.
    held: Cell<Option<Pixels>>,
    hovered: Cell<bool>,
}

/// Where the thumb is, and how far it can go.
#[derive(Debug, Clone, Copy)]
struct Place {
    thumb: Bounds<Pixels>,
    way: Pixels,
    /// How far the list scrolls.
    range: Pixels,
}

impl Place {
    /// `None` if everything fits on the screen.
    fn of(scroll: &ScrollHandle, rail: Bounds<Pixels>) -> Option<Self> {
        let range = scroll.max_offset().y;
        if range < px(1.0) {
            return None;
        }
        let seen = scroll.bounds().size.height;
        let length = (rail.size.height * (seen / (seen + range))).max(px(SHORTEST));
        let way = rail.size.height - length;
        let top = rail.top() + way * (-scroll.offset().y / range).clamp(0.0, 1.0);
        let left = rail.right() - px((WIDTH + THUMB) / 2.0);
        let thumb = Bounds::new(point(left, top), size(px(THUMB), length));
        Some(Self { thumb, way, range })
    }
}

/// Goes over the right edge of the list that `scroll` belongs to, outside of it.
pub fn scrollbar(scroll: &ScrollHandle, grip: &Grip) -> impl IntoElement {
    let (scroll, grip) = (scroll.clone(), Rc::clone(&grip.0));
    canvas(
        |rail, window, _| window.insert_hitbox(rail, HitboxBehavior::Normal),
        move |rail, hitbox, window, _| {
            if let Some(place) = Place::of(&scroll, rail) {
                let alpha = match (grip.held.get(), grip.hovered.get()) {
                    (Some(_), _) => 0x73,
                    (None, true) => 0x59,
                    (None, false) => 0x2E,
                };
                let color = Hsla::from(WHITE.at(alpha));
                window.paint_quad(fill(place.thumb, color).corner_radii(px(THUMB / 2.0)));
            }
            listen(scroll, grip, rail, hitbox, window);
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .h_full()
    .w(px(WIDTH))
}

fn listen(
    scroll: ScrollHandle,
    grip: Rc<State>,
    rail: Bounds<Pixels>,
    hitbox: Hitbox,
    window: &mut Window,
) {
    let drag = {
        let scroll = scroll.clone();
        move |pointer: Pixels, held: Pixels, window: &mut Window| {
            let Some(place) = Place::of(&scroll, rail) else { return };
            let down = ((pointer - held - rail.top()) / place.way.max(px(1.0))).clamp(0.0, 1.0);
            let offset = scroll.offset();
            scroll.set_offset(point(offset.x, -place.range * down));
            window.refresh();
        }
    };
    window.on_mouse_event({
        let (grip, hitbox, drag) = (Rc::clone(&grip), hitbox.clone(), drag.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !hitbox.is_hovered(window)
            {
                return;
            }
            let Some(place) = Place::of(&scroll, rail) else { return };
            // It is not a click on the list.
            cx.stop_propagation();
            let caught = event.position.y - place.thumb.top();
            let held = if (px(0.0)..place.thumb.size.height).contains(&caught) {
                caught
            } else {
                // Beside the thumb: it comes to the pointer.
                place.thumb.size.height / 2.0
            };
            grip.held.set(Some(held));
            drag(event.position.y, held, window);
        }
    });
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
        if phase != DispatchPhase::Capture {
            return;
        }
        match grip.held.get() {
            Some(held) if event.dragging() => drag(event.position.y, held, window),
            Some(_) => {
                grip.held.set(None);
                window.refresh();
            }
            None => {}
        }
        let hovered = hitbox.is_hovered(window);
        if grip.hovered.replace(hovered) != hovered {
            window.refresh();
        }
    });
}
