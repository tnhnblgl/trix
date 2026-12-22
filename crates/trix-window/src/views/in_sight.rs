//! What a screen reader is on may have been scrolled out of sight.
//!
//! It reads the whole page, and it can press what it reads. gpui then clicks where the
//! middle of that is. Right above every page stand the tabs, the button that pauses and
//! the one that closes the window, and one of those would get the click. So a control
//! notes what of it can be seen. If that is not all, it is scrolled into sight before it
//! is clicked.

use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Div, Element, ElementId, Global, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, ScrollHandle, Stateful, Window, canvas, point,
    prelude::*, px,
};

use super::theme::S4;

/// What is known while the window is being drawn.
#[derive(Default)]
struct Around {
    /// What is drawn right now stands in this, if in anything that scrolls.
    scroll: Option<Scroll>,
    /// What stands there, in the one of that name, is to be clicked.
    wanted: Option<(&'static str, Bounds<Pixels>)>,
}

impl Global for Around {}

#[derive(Clone)]
struct Scroll {
    name: &'static str,
    handle: ScrollHandle,
    /// So much of its lower end lies under something else.
    covered: Pixels,
}

/// Where a control was drawn the last time.
#[derive(Clone)]
struct Place {
    all: Bounds<Pixels>,
    /// What of it can be seen.
    seen: Bounds<Pixels>,
    scroll: Option<Scroll>,
}

type Noted = Rc<RefCell<Option<Place>>>;

impl Place {
    /// Scrolls until all of it can be seen. Returns how far down it goes by that.
    fn show(&self, window: &mut Window) -> Pixels {
        let is_in_sight = self.seen.size.height > self.all.size.height - px(0.5);
        let Some(Scroll { handle, covered, .. }) = self.scroll.as_ref().filter(|_| !is_in_sight)
        else {
            return px(0.0);
        };
        let (view, beside) = (handle.bounds(), px(S4));
        // How far down the page its top is, and how far its end is beyond the page.
        let top = self.all.top() - beside - view.top();
        let beyond = self.all.bottom() + beside - (view.bottom() - *covered);
        // Of what is higher than the page, the beginning is shown.
        let on = if top < px(0.0) { top } else { beyond.min(top).max(px(0.0)) };
        let before = handle.offset();
        let after = (before.y - on).clamp(-handle.max_offset().y, px(0.0));
        handle.set_offset(point(before.x, after));
        window.refresh();
        after - before.y
    }

    fn press(&self, window: &mut Window, cx: &mut App) {
        let down = self.show(window);
        match &self.scroll {
            // It is clicked when it is there.
            Some(scroll) if down != px(0.0) => {
                let place = self.all + point(px(0.0), down);
                cx.default_global::<Around>().wanted = Some((scroll.name, place));
            }
            _ if !self.seen.is_empty() => click(self.seen.center(), window, cx),
            _ => {}
        }
    }
}

/// What gpui does by itself with a press by a screen reader.
fn click(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
    let up = MouseUpEvent { button, position, modifiers, click_count: 1 };
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}

/// Goes into a control and is as large as that.
fn note(noted: &Noted) -> impl IntoElement + use<> {
    let noted = Rc::clone(noted);
    let note = move |all: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        if !window.is_a11y_active() {
            return;
        }
        let mut seen = all.intersect(&window.content_mask().bounds);
        let around = cx.default_global::<Around>();
        let scroll = around.scroll.clone();
        if let Some(Scroll { name, handle, covered }) = &scroll {
            let end = handle.bounds().bottom() - *covered;
            seen.size.height = seen.size.height.min(end - seen.top());
            let is_here = |wanted: &mut (&str, Bounds<Pixels>)| {
                let (from, to) = (wanted.1.origin - all.origin, wanted.1.size - all.size);
                let apart = [from.x, from.y, to.width, to.height];
                wanted.0 == *name && apart.iter().all(|apart| apart.abs() < px(1.0))
            };
            if around.wanted.take_if(is_here).is_some() {
                window.defer(cx, move |window, cx| click(seen.center(), window, cx));
            }
        }
        *noted.borrow_mut() = Some(Place { all, seen, scroll });
    };
    canvas(note, |_, (), _, _| ()).absolute().top_0().left_0().size_full()
}

/// For what a screen reader can be on: it can have it shown.
pub fn showable(control: Stateful<Div>) -> Stateful<Div> {
    show_and_press(control, [])
}

/// For what can be clicked. To open a list or to close it is a click as well.
pub fn pressable(control: Stateful<Div>) -> Stateful<Div> {
    let clicks = [AccessibleAction::Click, AccessibleAction::Expand, AccessibleAction::Collapse];
    show_and_press(control, clicks)
}

fn show_and_press<const N: usize>(
    control: Stateful<Div>,
    clicks: [AccessibleAction; N],
) -> Stateful<Div> {
    let noted = Noted::default();
    let place = {
        let noted = Rc::clone(&noted);
        move || noted.borrow().clone()
    };
    let show = place.clone();
    let control = control.child(note(&noted)).on_a11y_action(
        AccessibleAction::ScrollIntoView,
        move |_, window, _| {
            if let Some(place) = show() {
                place.show(window);
            }
        },
    );
    clicks.into_iter().fold(control, |control, action| {
        let place = place.clone();
        control.on_a11y_action(action, move |_, window, cx| {
            if let Some(place) = place() {
                place.press(window, cx);
            }
        })
    })
}

/// Something that is scrolled by `handle`. So much of its lower end is `covered` by
/// something else.
pub fn scrolls(
    name: &'static str,
    handle: &ScrollHandle,
    covered: f32,
    what: impl IntoElement,
) -> Scrolls {
    let scroll = Scroll { name, handle: handle.clone(), covered: px(covered) };
    Scrolls { scroll, what: what.into_any_element() }
}

/// Draws what is in it, and lets that know where it is.
pub struct Scrolls {
    scroll: Scroll,
    what: AnyElement,
}

impl Element for Scrolls {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.what.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = self.scroll.name;
        let outer = cx.default_global::<Around>().scroll.replace(self.scroll.clone());
        self.what.prepaint(window, cx);
        let around = cx.default_global::<Around>();
        around.scroll = outer;
        // Whatever was to be clicked in here has gone meanwhile.
        around.wanted.take_if(|(wanted, _)| *wanted == name);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.what.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Entity, Render, TestAppContext, VisualTestContext, div};

    use super::*;

    const HIGH: f32 = 60.0;

    /// Four controls on a page with room for hardly two, and a bar above it, where
    /// nobody wants to click.
    #[derive(Default)]
    struct Page {
        scroll: ScrollHandle,
        covered: f32,
        noted: [Noted; 4],
        gone: bool,
        clicked: Vec<usize>,
    }

    const BAR: usize = 99;

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let count = if self.gone { 0 } else { self.noted.len() };
            let one = |at: usize| {
                let click = cx.listener(move |page: &mut Self, _, _, _| page.clicked.push(at));
                div().id(at).flex_none().h(px(HIGH)).child(note(&self.noted[at])).on_click(click)
            };
            let page = div()
                .id("page")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .children((0..count).map(one));
            let bar = cx.listener(|page: &mut Self, _, _, _| page.clicked.push(BAR));
            div()
                .w(px(200.0))
                .child(div().id("bar").h(px(60.0)).on_click(bar))
                .child(div().h(px(100.0)).child(scrolls("page", &self.scroll, self.covered, page)))
        }
    }

    fn page(cx: &mut TestAppContext, covered: f32) -> (Entity<Page>, &mut VisualTestContext) {
        let (page, cx) = cx.add_window_view(|_, _| Page { covered, ..Page::default() });
        cx.simulate_accessibility_activation();
        (page, cx)
    }

    fn press(page: &Entity<Page>, at: usize, cx: &mut VisualTestContext) {
        let place = page.read_with(cx, |page, _| page.noted[at].borrow().clone()).unwrap();
        cx.update(|window, cx| place.press(window, cx));
        cx.run_until_parked();
    }

    fn scrolled(page: &Entity<Page>, cx: &mut VisualTestContext) -> f32 {
        page.read_with(cx, |page, _| f32::from(-page.scroll.offset().y))
    }

    fn scroll_to(page: &Entity<Page>, to: f32, cx: &mut VisualTestContext) {
        page.update(cx, |page, cx| {
            page.scroll.set_offset(point(px(0.0), px(-to)));
            cx.notify();
        });
        cx.run_until_parked();
    }

    #[track_caller]
    fn assert_clicked(page: &Entity<Page>, expected: &[usize], cx: &mut VisualTestContext) {
        let clicked = page.update(cx, |page, _| std::mem::take(&mut page.clicked));
        assert_eq!(clicked, expected);
    }

    #[gpui::test]
    fn what_can_be_seen_is_clicked_where_it_is(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 0.0);
        press(&page, 0, cx);
        assert_clicked(&page, &[0], cx);
        assert_eq!(scrolled(&page, cx), 0.0);
    }

    #[gpui::test]
    fn what_is_out_of_sight_is_shown_first(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 0.0);
        press(&page, 2, cx);
        assert_clicked(&page, &[2], cx);
        // Its end, and a little beside it.
        assert_eq!(scrolled(&page, cx), 3.0 * HIGH + S4 - 100.0);
        press(&page, 3, cx);
        assert_clicked(&page, &[3], cx);
        assert_eq!(scrolled(&page, cx), 4.0 * HIGH - 100.0, "there is no more");
        press(&page, 0, cx);
        assert_clicked(&page, &[0], cx);
        assert_eq!(scrolled(&page, cx), 0.0);
    }

    /// Its middle is under the bar.
    #[gpui::test]
    fn what_can_be_seen_in_part_is_shown_as_well(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 0.0);
        scroll_to(&page, 50.0, cx);
        press(&page, 0, cx);
        assert_clicked(&page, &[0], cx);
        assert_eq!(scrolled(&page, cx), 0.0);
    }

    #[gpui::test]
    fn what_lies_under_something_is_out_of_sight(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 30.0);
        press(&page, 0, cx);
        assert_clicked(&page, &[0], cx);
        assert_eq!(scrolled(&page, cx), 0.0);
        // Of the page 70 are left. That is not enough for something beside it on both
        // sides.
        press(&page, 1, cx);
        assert_clicked(&page, &[1], cx);
        assert_eq!(scrolled(&page, cx), HIGH - S4);
    }

    #[gpui::test]
    fn what_has_gone_meanwhile_is_not_clicked(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 0.0);
        let place = page.read_with(cx, |page, _| page.noted[2].borrow().clone()).unwrap();
        cx.update(|window, cx| {
            place.press(window, cx);
            page.update(cx, |page, _| page.gone = true);
        });
        cx.run_until_parked();
        page.update(cx, |page, cx| {
            page.gone = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert_clicked(&page, &[], cx);
    }

    #[gpui::test]
    fn it_can_be_shown_and_nothing_else(cx: &mut TestAppContext) {
        let (page, cx) = page(cx, 0.0);
        let place = page.read_with(cx, |page, _| page.noted[1].borrow().clone()).unwrap();
        cx.update(|window, _| place.show(window));
        cx.run_until_parked();
        assert_eq!(scrolled(&page, cx), 2.0 * HIGH + S4 - 100.0);
        assert_clicked(&page, &[], cx);
    }
}
