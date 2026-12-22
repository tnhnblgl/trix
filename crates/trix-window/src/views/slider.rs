//! A slider: a line, the part of it that is full, and a knob to drag.

use std::cell::Cell;
use std::rc::Rc;

use accesskit::ActionData;
use gpui::{
    App, Bounds, DispatchPhase, Div, ElementId, Hitbox, HitboxBehavior, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation, Pixels, Role, SharedString,
    Stateful, Window, canvas, fill, point, prelude::*, px, size,
};

use super::controls::reachable;
use super::theme::*;

const HEIGHT: f32 = 22.0;
const THIN: f32 = 4.0;
const KNOB: f32 = 14.0;

/// Whether the knob is being dragged. Lives as long as the slider does.
#[derive(Debug, Clone, Default)]
pub struct Grip(Rc<Cell<bool>>);

impl Grip {
    pub fn is_held(&self) -> bool {
        self.0.get()
    }
}

/// What the pointer does with the knob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slide {
    /// It has been dragged there, from 0 to 1.
    To(f32),
    /// It was let go.
    Done,
}

/// The colours of the part that is full, and of the knob.
#[derive(Debug, Clone, Copy)]
pub struct Paint(pub Color, pub Color);

pub const SET: Paint = Paint(ACCENT, WHITE);
/// For one that shows what is set elsewhere, and is not set itself.
pub const FOLLOWING: Paint = Paint(FOLLOWS, DIM);

/// `part` is where the knob stands, from 0 to 1, and `on_slide` hears what becomes
/// of it. Keys are left to whoever shows it, because a step is something else
/// everywhere, and so is what a screen reader says.
pub fn slider(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    part: f32,
    colors: Paint,
    grip: &Grip,
    on_slide: impl Fn(Slide, &mut App) + 'static,
) -> Stateful<Div> {
    let held = Rc::clone(&grip.0);
    let line = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            paint(bounds, part.clamp(0.0, 1.0), colors, window);
            listen(bounds, hitbox, held, on_slide, window);
        },
    );
    reachable(id, Role::Slider, label)
        .aria_orientation(Orientation::Horizontal)
        .cursor_pointer()
        .h(px(HEIGHT))
        .rounded(px(6.0))
        .child(line.size_full())
}

/// For `.on_a11y_action(AccessibleAction::SetValue, …)`: a screen reader, or
/// whoever else works Trix from outside, has moved a slider.
pub fn set_to(
    how: impl Fn(f64, &mut App) + 'static,
) -> impl Fn(Option<&ActionData>, &mut Window, &mut App) + 'static {
    move |to, _, cx| {
        if let Some(ActionData::NumericValue(to)) = to {
            how(*to, cx);
        }
    }
}

/// The middle of the knob goes from here, and this far.
fn way(bounds: Bounds<Pixels>) -> (Pixels, Pixels) {
    (bounds.left() + px(KNOB / 2.0), (bounds.size.width - px(KNOB)).max(px(1.0)))
}

fn paint(bounds: Bounds<Pixels>, part: f32, Paint(full, knob): Paint, window: &mut Window) {
    let ((start, way), middle) = (way(bounds), bounds.center().y);
    let mut line = |from: Pixels, width: Pixels, height: f32, color: Color| {
        let origin = point(from, middle - px(height / 2.0));
        let quad = fill(Bounds::new(origin, size(width, px(height))), Hsla::from(color));
        window.paint_quad(quad.corner_radii(px(height / 2.0)));
    };
    line(start, way, THIN, WHITE.at(0x2E));
    line(start, way * part, THIN, full);
    line(start + way * part - px(KNOB / 2.0), px(KNOB), KNOB, knob);
}

fn listen(
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    held: Rc<Cell<bool>>,
    on_slide: impl Fn(Slide, &mut App) + 'static,
    window: &mut Window,
) {
    let on_slide = Rc::new(on_slide);
    let slide = {
        let on_slide = Rc::clone(&on_slide);
        move |x: Pixels, cx: &mut App| {
            let (start, way) = way(bounds);
            on_slide(Slide::To(((x - start) / way).clamp(0.0, 1.0)), cx);
        }
    };
    let done = move |window: &mut Window, cx: &mut App| {
        on_slide(Slide::Done, cx);
        window.refresh();
    };
    window.on_mouse_event({
        let (held, slide) = (Rc::clone(&held), slide.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                held.set(true);
                slide(event.position.x, cx);
            }
        }
    });
    window.on_mouse_event({
        let (held, done) = (Rc::clone(&held), done.clone());
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && held.get() {
                if event.dragging() {
                    slide(event.position.x, cx);
                } else {
                    // Let go where nobody told this window.
                    held.set(false);
                    done(window, cx);
                }
            }
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && held.replace(false) {
            done(window, cx);
        }
    });
}
