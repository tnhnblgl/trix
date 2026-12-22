//! A video or a picture, as large as there is room for.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Canvas, Pixels, Role, Size, Stateful, Window, canvas,
    div, point, prelude::*, px, size,
};

use super::icons::{self, icon};
use super::theme::*;

/// Draws something of this shape in the middle of what there is. `what` is told
/// where.
pub fn fitted(
    ratio: f32,
    what: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> AnyElement + 'static,
) -> Canvas<AnyElement> {
    canvas(
        move |within, window, cx| {
            let place = fit(within, ratio, window.scale_factor());
            let mut element = what(place, window, cx);
            let space = place.size.map(AvailableSpace::Definite);
            element.prepaint_as_root(place.origin, space, window, cx);
            element
        },
        |_, mut element, window, cx| element.paint(window, cx),
    )
}

/// The largest place of this shape in the middle of what there is. Its edges are
/// those of pixels, so a picture that is as large as that stays sharp.
fn fit(within: Bounds<Pixels>, ratio: f32, scale: f32) -> Bounds<Pixels> {
    let whole = |length: Pixels| px((f32::from(length) * scale + 0.01).floor() / scale);
    let width = within.size.width.min(within.size.height * ratio);
    let place = size(whole(width), whole(width / ratio));
    let beside = (within.size.width - place.width) / 2.0;
    let above = (within.size.height - place.height) / 2.0;
    let corner = within.origin + point(beside, above);
    Bounds::new(corner.map(whole), place)
}

/// How many pixels of the screen that is.
pub fn in_pixels(place: Size<Pixels>, scale: f32) -> (u32, u32) {
    let whole = |length: Pixels| (f32::from(length) * scale).round().max(1.0) as u32;
    (whole(place.width), whole(place.height))
}

/// Lies over the place of something that cannot be shown, and says why. There is
/// room for a button below that.
pub fn trouble(why: &'static str, radius: f32) -> Stateful<gpui::Div> {
    div()
        .id("trouble")
        .role(Role::Status)
        .aria_label(why)
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .bg(BACKGROUND.at(0xC7))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(S3))
        .p(px(S4))
        .child(icon(icons::ALERT, 24.0, WARNING))
        .child(div().text_center().child(why))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
    }

    #[test]
    fn a_picture_is_as_large_as_it_can_be() {
        let within = place(10.0, 20.0, 800.0, 400.0);
        assert_eq!(fit(within, 2.0, 1.0), within);
        assert_eq!(fit(within, 1.0, 1.0), place(210.0, 20.0, 400.0, 400.0));
        assert_eq!(fit(within, 4.0, 1.0), place(10.0, 120.0, 800.0, 200.0));
    }

    #[test]
    fn its_edges_are_those_of_pixels() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for width in [801.0, 1003.3, 1116.0] {
                let within = place(32.0, 97.6, width, 611.0);
                let found = fit(within, 1.6, scale);
                for edge in [found.left(), found.top(), found.right(), found.bottom()] {
                    let edge = f32::from(edge) * scale;
                    assert!((edge - edge.round()).abs() < 0.01, "{edge} at {scale}");
                }
                assert!(found.size.width <= within.size.width);
                assert!(found.size.height <= within.size.height);
                let (across, down) = in_pixels(found.size, scale);
                assert_eq!(across, (f32::from(found.size.width) * scale).round() as u32);
                assert!((across as f32 / down as f32 - 1.6).abs() < 0.004);
            }
        }
    }
}
