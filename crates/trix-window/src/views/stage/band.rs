//! The clip from left to right: where it is playing, and which part of it is to
//! be kept.
//!
//! It is drawn and dragged as one thing. For the keyboard and for screen readers
//! it is three sliders: the playhead and the two ends of the trim. The ends stand
//! outside of what they mark, so that they never cover a moment that is kept.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AccessibleAction, AnyElement, Bounds, Context, Corners, DispatchPhase, Div, Hitbox,
    HitboxBehavior, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Orientation, Pixels, Role, Stateful, WeakEntity, Window, canvas, div, fill, point, prelude::*,
    px, relative, size,
};

use super::Stage;
use crate::model::keys::OnHandle;
use crate::model::trim::{Trim, clock, moment, part_of};
use crate::views::controls::{key_of, reachable};
use crate::views::slider::set_to;
use crate::views::theme::*;

pub(super) const HIGH: f32 = 46.0;
const RADIUS: f32 = 9.0;
/// The width of an end of the trim, and what is free for it beside the clip.
pub(super) const END: f32 = 12.0;
/// Between the band and the keyframes below it.
const BELOW: f32 = 5.0;
const TICK: f32 = 6.0;
/// How far the playhead sticks out.
const OUT: f32 = 5.0;
const HEAD: f32 = 10.0;
const LINE_WIDTH: f32 = 2.0;
/// Free between the head of the playhead and the ring around it.
const AROUND: f32 = 4.0;
/// A press this close to the middle of an end takes it. Any other goes to the
/// moment it is on.
const NEAR: f32 = 10.0;

/// How far Left and Right move the playhead, without Shift and with it.
const STEP: u64 = 5000;
const SMALL_STEP: u64 = 1000;

/// What is cut off, and what is kept.
const CUT: Color = SURFACE;
const KEPT: Color = RAISED_HOVER;

#[derive(Default)]
pub(super) struct Band {
    /// Where the clip was drawn last.
    axis: Rc<Cell<Axis>>,
    held: Option<Held>,
    /// What the playhead and the clock showed then.
    drawn: Option<(i32, u64)>,
}

/// One of the three points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Playhead,
    From,
    To,
}

/// What is being dragged, and how far beside it the mouse has caught it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    which: Which,
    beside: f32,
}

/// Where a clip of this length begins on the screen, and how wide it is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Axis {
    left: f32,
    width: f32,
    length: u64,
    /// Pixels of the screen for each logical one.
    scale: f32,
}

impl Axis {
    fn x(&self, at: u64) -> f32 {
        self.left + part_of(at, self.length) * self.width
    }

    fn at(&self, x: f32) -> u64 {
        moment((x - self.left) / self.width.max(1.0), self.length)
    }

    /// What a press there takes.
    fn taken(&self, x: f32, trim: Option<&Trim>) -> Held {
        let ends = trim.map(|trim| {
            let (from, to) = (self.x(trim.from()), self.x(trim.to()));
            [(Which::From, from, from - END / 2.0), (Which::To, to, to + END / 2.0)]
        });
        let ends = ends.into_iter().flatten().map(|(which, point, middle)| {
            let held = Held { which, beside: x - point };
            (held, (x - middle).abs())
        });
        let near = ends.filter(|(_, away)| *away <= NEAR).min_by(|a, b| a.1.total_cmp(&b.1));
        near.map_or(Held { which: Which::Playhead, beside: 0.0 }, |(held, _)| held)
    }
}

impl Band {
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    pub fn let_go(&mut self) {
        self.held = None;
    }
}

impl Stage {
    /// The playhead has moved by at least a pixel, or the clock shows another
    /// tenth of a second, and somebody can see that.
    pub(super) fn has_moved(&self) -> bool {
        self.is_bar_there() && self.looks() != self.band.drawn
    }

    fn looks(&self) -> Option<(i32, u64)> {
        let (at, axis) = (self.showing.as_ref()?.playback.at(), self.band.axis.get());
        Some(((axis.x(at) * axis.scale).round() as i32, at / 100))
    }

    // The mouse.

    fn press(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let axis = self.band.axis.get();
        let Some(showing) = self.playable().filter(|showing| showing.playback.length() > 0) else {
            return;
        };
        let held = axis.taken(x.into(), showing.trim.as_ref());
        // An end only moves with the mouse. The press itself must not move it.
        if held.which == Which::Playhead {
            showing.playback.hold();
            showing.playback.seek(axis.at(x.into()));
        }
        self.band.held = Some(held);
        self.follow();
        cx.notify();
    }

    fn drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let axis = self.band.axis.get();
        let Some(Held { which, beside }) = self.band.held else { return };
        let x = f32::from(x) - beside;
        // Half a pixel more, or a number rounded down would take it back by a whole
        // keyframe.
        let at = axis.at(if which == Which::From { x + 0.5 } else { x });
        self.move_to(which, at, cx);
    }

    /// The mouse button is up again, or was let go of somewhere else.
    fn release(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.band.held.take() else { return };
        if held.which == Which::Playhead
            && let Some(showing) = &mut self.showing
        {
            showing.playback.let_go();
        }
        self.follow();
        cx.notify();
    }

    fn move_to(&mut self, which: Which, at: u64, cx: &mut Context<Self>) {
        let Some(showing) = self.playable() else { return };
        match (which, &mut showing.trim) {
            (Which::Playhead, _) if showing.playback.at() != at => showing.playback.seek(at),
            (Which::From, Some(trim)) => trim.set_from(at),
            (Which::To, Some(trim)) => trim.set_to(at),
            _ => return,
        }
        self.follow();
        cx.notify();
    }

    // The keyboard.

    fn step(&mut self, which: Which, how: OnHandle, shift: bool, cx: &mut Context<Self>) {
        let Some(showing) = self.playable() else { return };
        let playback = &mut showing.playback;
        match (which, &mut showing.trim) {
            (Which::Playhead, _) => {
                let step = if shift { SMALL_STEP } else { STEP };
                playback.seek(how.apply(playback.at(), step, playback.length()));
            }
            (Which::From, Some(trim)) => trim.move_from(how),
            (Which::To, Some(trim)) => trim.move_to(how, shift),
            (_, None) => {}
        }
        self.follow();
        cx.notify();
    }

    // What it looks like.

    pub(super) fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let showing = self.showing.as_ref()?;
        let (at, length) = (showing.playback.at(), showing.playback.length());
        let trim = showing.trim.clone();
        let scale = window.scale_factor();
        // Where it was drawn last is where it will be drawn now, nearly always.
        self.band.axis.set(Axis { length, scale, ..self.band.axis.get() });
        self.band.drawn = self.looks();

        let mut points = Vec::new();
        if length > 0 {
            points.push(self.point(Which::Playhead, at, length, cx));
        }
        if let Some(trim) = &trim {
            points.push(self.point(Which::From, trim.from(), length, cx));
            points.push(self.point(Which::To, trim.to(), length, cx));
        }
        let (axis, stage) = (Rc::clone(&self.band.axis), cx.weak_entity());
        let drawing = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds: Bounds<Pixels>, hitbox, window, _| {
                let left = f32::from(bounds.left()) + END;
                let width = (f32::from(bounds.size.width) - 2.0 * END).max(1.0);
                let place = Axis { left, width, length, scale };
                axis.set(place);
                paint(&place, bounds.top().into(), at, trim.as_ref(), window);
                listen(hitbox, stage, window);
            },
        );
        let band = div()
            .id("band")
            .debug_selector(|| "band".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(HIGH + BELOW + TICK))
            .cursor_pointer()
            .child(drawing.absolute().inset_0())
            .child(
                div().absolute().top_0().bottom_0().left(px(END)).right(px(END)).children(points),
            );
        Some(band.into_any_element())
    }

    /// What the keyboard can be on. It draws nothing but a line around it then. The
    /// usual ring would cover what is drawn below it.
    fn point(&self, which: Which, at: u64, length: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, name) = match which {
            Which::Playhead => ("playhead", "Playhead"),
            Which::From => ("trim-start", "Trim start"),
            Which::To => ("trim-end", "Trim end"),
        };
        let stage = cx.weak_entity();
        let set = set_to(move |seconds, cx| {
            let at = ((seconds * 1000.0).round() as u64).min(length);
            let _ = stage.update(cx, |stage, cx| stage.move_to(which, at, cx));
        });
        let seconds = |at: u64| at as f64 / 1000.0;
        let point = reachable(id, Role::Slider, name)
            .aria_orientation(Orientation::Horizontal)
            .aria_numeric_value(seconds(at))
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(seconds(length))
            .aria_value(clock(at))
            .on_a11y_action(AccessibleAction::SetValue, set)
            .on_key_down(cx.listener(move |stage, event: &KeyDownEvent, _, cx| {
                let key = key_of(event);
                if let Some(how) = OnHandle::of(key) {
                    cx.stop_propagation();
                    stage.step(which, how, key.shift, cx);
                }
            }))
            .absolute()
            .left(relative(part_of(at, length)));
        let line = if which == Which::Playhead { ACCENT } else { WHITE };
        let point = point.focus_visible(|style| style.border_2().border_color(line));
        let end = |point: Stateful<Div>| point.w(px(END)).top_0().h(px(HIGH)).cursor_ew_resize();
        match which {
            Which::Playhead => {
                let (wide, above) = (HEAD + 2.0 * AROUND, OUT + HEAD / 2.0 - 1.0 + AROUND);
                let high = above + HIGH + OUT + AROUND;
                let point = point.w(px(wide)).ml(px(-wide / 2.0)).rounded(px(wide / 2.0));
                point.top(px(-above)).h(px(high))
            }
            Which::From => end(point).ml(px(-END)).rounded_l(px(RADIUS)),
            Which::To => end(point).rounded_r(px(RADIUS)),
        }
    }
}

fn paint(axis: &Axis, top: f32, at: u64, trim: Option<&Trim>, window: &mut Window) {
    // On whole pixels of the screen, or thin lines would be blurred.
    let sharp = |x: f32| (x * axis.scale).round() / axis.scale;
    let mut rectangle =
        |left: f32, top: f32, (width, height): (f32, f32), color: Color, corners: Corners<f32>| {
            let place = Bounds::new(point(px(left), px(top)), size(px(width), px(height)));
            window.paint_quad(fill(place, Hsla::from(color)).corner_radii(corners.map(|r| px(*r))));
        };
    let round = Corners::all;
    let (left, right, top) = (sharp(axis.left), sharp(axis.left + axis.width), sharp(top));

    // The whole clip, with the room for the ends of the trim.
    let whole = (right - left + 2.0 * END, HIGH);
    let color = if trim.is_some() { CUT } else { KEPT };
    rectangle(left - END, top, whole, color, round(RADIUS));

    if let Some(trim) = trim {
        let (from, to) = (sharp(axis.x(trim.from())), sharp(axis.x(trim.to())));
        let kept = (to - from).max(0.0);
        rectangle(from, top, (kept, HIGH), KEPT, round(0.0));
        for line in [top, top + HIGH - LINE_WIDTH] {
            rectangle(from, line, (kept, LINE_WIDTH), ACCENT, round(0.0));
        }
        let left_end = Corners { top_left: RADIUS, bottom_left: RADIUS, ..Default::default() };
        let right_end = Corners { top_right: RADIUS, bottom_right: RADIUS, ..Default::default() };
        for (x, corners) in [(from - END, left_end), (to, right_end)] {
            rectangle(x, top, (END, HIGH), ACCENT, corners);
            let notch = (x + (END - 2.0) / 2.0, top + (HIGH - 14.0) / 2.0);
            rectangle(notch.0, notch.1, (2.0, 14.0), ON_ACCENT.at(0xBF), round(1.0));
        }
        let hair = axis.scale.floor().max(1.0) / axis.scale;
        for tick in trim.ticks(axis.width) {
            let x = sharp(axis.left + tick * axis.width - hair / 2.0);
            rectangle(x, top + HIGH + BELOW, (hair, TICK), WHITE.at(0x3D), round(0.0));
        }
    }

    if axis.length > 0 {
        let x = sharp(axis.x(at) - LINE_WIDTH / 2.0);
        rectangle(x, top - OUT, (LINE_WIDTH, HIGH + 2.0 * OUT), WHITE, round(1.0));
        let head = (x + (LINE_WIDTH - HEAD) / 2.0, top - OUT - HEAD / 2.0 + 1.0);
        rectangle(head.0, head.1, (HEAD, HEAD), WHITE, round(HEAD / 2.0));
    }
}

fn listen(hitbox: Hitbox, stage: WeakEntity<Stage>, window: &mut Window) {
    window.on_mouse_event({
        let stage = stage.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                let _ = stage.update(cx, |stage, cx| stage.press(event.position.x, cx));
            }
        }
    });
    window.on_mouse_event({
        let stage = stage.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                let _ = stage.update(cx, |stage, cx| match stage.band.held {
                    Some(_) if event.dragging() => stage.drag(event.position.x, cx),
                    Some(_) => stage.release(cx),
                    None => {}
                });
            }
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            let _ = stage.update(cx, |stage, cx| stage.release(cx));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 12 s on 600 px from 100 on: 50 px for each second.
    const AXIS: Axis = Axis { left: 100.0, width: 600.0, length: 12_000, scale: 1.0 };

    fn trim(from: u64, to: u64) -> Trim {
        let mut trim = Trim::new(AXIS.length, 0).unwrap();
        trim.set_from(from);
        trim.set_to(to);
        trim
    }

    fn taken(x: f32, from: u64, to: u64) -> Which {
        AXIS.taken(x, Some(&trim(from, to))).which
    }

    #[test]
    fn a_moment_is_where_it_is_drawn() {
        assert_eq!(AXIS.x(0), 100.0);
        assert_eq!(AXIS.x(6_000), 400.0);
        assert_eq!(AXIS.at(400.0), 6_000);
        // Beside the clip is its beginning or its end.
        assert_eq!(AXIS.at(0.0), 0);
        assert_eq!(AXIS.at(5_000.0), 12_000);
        // Nothing to divide by.
        assert_eq!(Axis::default().x(1_000), 0.0);
        assert_eq!(Axis::default().at(1_000.0), 0);
    }

    #[test]
    fn a_press_takes_an_end_only_if_it_is_close() {
        // The ends stand at 188 to 200 and at 500 to 512.
        for (x, which) in [
            (183.0, Which::Playhead),
            (184.0, Which::From),
            (199.0, Which::From),
            (204.0, Which::From),
            (205.0, Which::Playhead),
            (350.0, Which::Playhead),
            (495.0, Which::Playhead),
            (496.0, Which::To),
            (516.0, Which::To),
            (517.0, Which::Playhead),
        ] {
            assert_eq!(taken(x, 2_000, 8_000), which, "{x}");
        }
        assert_eq!(AXIS.taken(101.0, None).which, Which::Playhead, "there are no ends");
    }

    #[test]
    fn of_two_ends_side_by_side_each_can_be_taken() {
        assert_eq!(taken(298.0, 4_000, 4_000), Which::From);
        assert_eq!(taken(302.0, 4_000, 4_000), Which::To);
        // Past each other: what is wrong has to be put right again.
        assert_eq!(taken(390.0, 6_000, 4_000), Which::From);
        assert_eq!(taken(310.0, 6_000, 4_000), Which::To);
    }

    #[test]
    fn an_end_is_caught_where_the_mouse_is() {
        let held = AXIS.taken(194.0, Some(&trim(2_000, 8_000)));
        assert_eq!(held, Held { which: Which::From, beside: -6.0 });
        // Without moving, nothing moves.
        assert_eq!(AXIS.at(194.0 - held.beside), 2_000);
    }
}
