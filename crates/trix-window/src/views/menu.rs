//! A menu: a few things to do with whatever it was opened for. Or a list: what
//! a setting can be set to. Or an offer: things with a picture, to take one of.
//!
//! It has the keyboard while it is open and gives it back when it closes. Who
//! opens it decides where it stands, and does what was chosen.

use gpui::{
    Anchor, Context, Entity, EventEmitter, FocusHandle, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Role, ScrollHandle, SharedString, Window, anchored,
    deferred, div, prelude::*, px, relative,
};

use super::face::Face;
use super::icons::{self, icon};
use super::in_sight::{pressable, scrolls};
use super::shell::{NextControl, PreviousControl};
use super::theme::*;

const WIDTH: f32 = 196.0;
/// A list is as wide as the button it hangs from, and wider for a long name.
pub const LIST_WIDTH: f32 = 260.0;
const WIDEST_LIST: f32 = 400.0;
/// What is higher than this scrolls.
const HIGHEST_LIST: f32 = 332.0;
const OFFER_WIDTH: f32 = 330.0;
/// How large the pictures of an offer are.
pub const FACE: f32 = 24.0;
/// How close it may come to the edge of the window.
const MARGIN: f32 = 8.0;

/// The menu with a corner at the pointer, or at whatever else is in the middle of
/// the attention.
pub fn at_pointer(menu: &Entity<Menu>, at: Point<Pixels>) -> impl IntoElement {
    let place = anchored().position(at).snap_to_window_with_margin(px(MARGIN));
    deferred(place.child(menu.clone())).with_priority(1)
}

/// The menu under the button that opened it: a child of that button.
pub fn under_button(menu: &Entity<Menu>) -> impl IntoElement {
    let place = anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(MARGIN));
    div()
        .absolute()
        .top_full()
        .right_0()
        .pt(px(S1))
        .child(deferred(place.child(menu.clone())).with_priority(1))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: SharedString,
    /// Stands below that, and tells two with the same name apart.
    pub under: Option<SharedString>,
    pub face: Option<Face>,
    pub icon: Option<&'static str>,
    /// What does the same on the keyboard.
    pub keys: Option<&'static str>,
    pub danger: bool,
    /// It stands at the end of an offer, below what scrolls.
    pub apart: bool,
    /// Faded, and nothing happens on a click.
    pub resting: bool,
}

impl Item {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            under: None,
            face: None,
            icon: None,
            keys: None,
            danger: false,
            apart: false,
            resting: false,
        }
    }

    pub fn under(mut self, under: impl Into<SharedString>) -> Self {
        self.under = Some(under.into());
        self
    }

    pub fn face(mut self, face: Face) -> Self {
        self.face = Some(face);
        self
    }

    pub fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some(path);
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = Some(keys);
        self
    }

    /// Cannot be undone, so it stands apart, under a line.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Something else than the others.
    pub fn apart(mut self) -> Self {
        self.apart = true;
        self
    }

    pub fn resting(mut self, resting: bool) -> Self {
        self.resting = resting;
        self
    }
}

/// What a list has that a menu has not.
struct List {
    label: SharedString,
    /// Which one it is set to.
    chosen: Option<usize>,
    scroll: ScrollHandle,
}

/// What an offer has that a menu has not.
struct Offer {
    heading: SharedString,
    scroll: ScrollHandle,
}

pub struct Menu {
    items: Vec<Item>,
    list: Option<List>,
    offer: Option<Offer>,
    active: Option<usize>,
    focus: FocusHandle,
    /// What had the keyboard before.
    back: Option<FocusHandle>,
    closed: bool,
}

pub enum MenuEvent {
    /// The number of the item. The menu is closed by then.
    Chosen(usize),
    Closed,
}

impl EventEmitter<MenuEvent> for Menu {}

impl Menu {
    /// `by_key`: the first item is marked at once, because an arrow key is what
    /// comes next.
    pub fn new(
        items: Vec<Item>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let back = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.on_blur(&focus, window, |menu, window, cx| menu.close(None, window, cx)).detach();
        cx.observe_window_activation(window, |menu, window, cx| {
            if !window.is_window_active() {
                menu.close(None, window, cx);
            }
        })
        .detach();
        let active = by_key.then_some(0);
        Self { items, list: None, offer: None, active, focus, back, closed: false }
    }

    /// A list of which one is `chosen`. The keys start from there.
    pub fn list(
        label: impl Into<SharedString>,
        items: Vec<Item>,
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut menu = Self::new(items, true, window, cx);
        let scroll = ScrollHandle::new();
        menu.active = chosen.or(menu.active);
        scroll.scroll_to_item(menu.active.unwrap_or_default());
        menu.list = Some(List { label: label.into(), chosen, scroll });
        menu
    }

    /// Something to take one of. What stands [`Item::apart`] can always be seen, however
    /// many others there are.
    pub fn offer(
        heading: impl Into<SharedString>,
        items: Vec<Item>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut menu = Self::new(items, by_key, window, cx);
        menu.offer = Some(Offer { heading: heading.into(), scroll: ScrollHandle::new() });
        menu
    }

    fn close(&mut self, chosen: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.closed {
            self.leave(window, cx);
            cx.emit(chosen.map_or(MenuEvent::Closed, MenuEvent::Chosen));
        }
    }

    /// Gives the keyboard back, if it has not gone elsewhere. For whoever takes
    /// the menu away.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closed = true;
        if self.focus.is_focused(window)
            && let Some(back) = &self.back
        {
            window.focus(back, cx);
        }
    }

    fn choose(&mut self, item: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.get(item).is_some_and(|item| !item.resting) {
            self.close(Some(item), window, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Whatever it is, it is not for the screen behind.
        cx.stop_propagation();
        let last = self.items.len().saturating_sub(1);
        self.active = match event.keystroke.key.as_str() {
            "down" => Some(self.active.map_or(0, |active| (active + 1).min(last))),
            "up" => Some(self.active.map_or(last, |active| active.saturating_sub(1))),
            "home" | "pageup" => Some(0),
            "end" | "pagedown" => Some(last),
            "enter" | "space" => {
                if let Some(active) = self.active {
                    self.choose(active, window, cx);
                }
                return;
            }
            "escape" => return self.close(None, window, cx),
            _ => return,
        };
        if let Some(active) = self.active {
            if let Some(list) = &self.list {
                list.scroll.scroll_to_item(active);
            }
            // The heading comes along with the first one.
            if let Some(offer) = &self.offer {
                offer.scroll.scroll_to_item(if active == 0 { 0 } else { active + 1 });
            }
        }
        cx.notify();
    }

    /// Tab closes it. From a list it goes on to the next control as well, because
    /// a list is a control itself.
    fn tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(None, window, cx);
        if self.list.is_some() {
            cx.propagate();
        }
    }

    fn item(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.active == Some(at);
        let color = if item.danger { DANGER_TEXT } else { TEXT };
        let chosen = self.list.as_ref().map(|list| list.chosen == Some(at));
        let height = match (&self.offer, &item.under) {
            (_, Some(_)) => 49.0,
            (Some(_), None) => 36.0,
            (None, None) => 32.0,
        };
        let sign = item.icon.map(|path| {
            let sign = icon(path, 16.0, if item.danger { color } else { DIM });
            // Under the pictures, if there are any.
            let place = div().flex_none().when(self.offer.is_some(), |it| it.w(px(FACE)));
            place.flex().justify_center().child(sign)
        });
        let under = item
            .under
            .clone()
            .map(|under| div().truncate().text_size(px(T_META)).text_color(FAINT).child(under));
        let row = div()
            .id((item.label.clone(), at))
            .debug_selector(|| item.label.to_string())
            .role(if chosen.is_some() { Role::ListBoxOption } else { Role::MenuItem })
            .aria_label(item.label.clone())
            .when_some(item.under.clone(), |row, under| row.aria_description(under))
            .when_some(chosen, |row, chosen| row.aria_selected(chosen))
            .when(active, |row| row.aria_active_descendant().bg(WASH))
            .when(item.resting, |row| row.opacity(0.45))
            .flex_none()
            .h(px(height))
            .px(px(10.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .text_color(color)
            .on_mouse_move(cx.listener(move |menu, _, _, cx| {
                if menu.active != Some(at) {
                    menu.active = Some(at);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |menu, _, window, cx| menu.choose(at, window, cx)))
            .children(item.face.as_ref().map(|face| face.drawn(FACE)))
            .children(sign)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(relative(LINE_HEIGHT))
                    .child(div().truncate().child(item.label.clone()))
                    .children(under),
            )
            .children(item.keys.map(|keys| div().text_color(FAINT).child(keys)))
            .children(chosen.map(|chosen| {
                let place = div().flex_none().size(px(16.0));
                place.children(chosen.then(|| icon(icons::CHECK, 16.0, ACCENT)))
            }));
        pressable(row)
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        let mut below = Vec::new();
        for (at, item) in self.items.iter().enumerate() {
            let rows = if item.apart { &mut below } else { &mut rows };
            if (item.danger || item.apart) && at > 0 {
                rows.push(div().h(px(1.0)).mx(px(S1)).my(px(5.0)).bg(LINE).into_any_element());
            }
            rows.push(self.item(at, item, cx).into_any_element());
        }
        if let Some(offer) = &self.offer {
            let heading = div()
                .flex_none()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(S1))
                .text_size(px(T_META))
                .text_color(FAINT)
                .child(offer.heading.clone());
            let part = div()
                .id("offers")
                .max_h(px(HIGHEST_LIST))
                .overflow_y_scroll()
                .track_scroll(&offer.scroll)
                .flex()
                .flex_col()
                .child(heading)
                .children(std::mem::take(&mut rows));
            rows.push(scrolls("offers", &offer.scroll, 0.0, part).into_any_element());
        }
        rows.append(&mut below);
        let menu = div().id("menu").track_focus(&self.focus).occlude().flex().flex_col();
        let menu = match (&self.list, &self.offer) {
            (None, Some(offer)) => {
                menu.role(Role::Menu).aria_label(offer.heading.clone()).w(px(OFFER_WIDTH))
            }
            (None, None) => menu.role(Role::Menu).aria_label("Actions").w(px(WIDTH)),
            (Some(list), _) => menu
                .role(Role::ListBox)
                .aria_label(list.label.clone())
                .min_w(px(LIST_WIDTH))
                .max_w(px(WIDEST_LIST))
                .max_h(px(HIGHEST_LIST))
                .overflow_y_scroll()
                .track_scroll(&list.scroll),
        };
        let menu = menu
            .p(px(6.0))
            .rounded(px(RADIUS_PICTURE))
            .bg(RAISED)
            .border_1()
            .border_color(EDGE)
            .shadow_lg()
            .font_family(font())
            .text_size(px(T_BODY))
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|menu, _: &NextControl, window, cx| menu.tab(window, cx)))
            .on_action(cx.listener(|menu, _: &PreviousControl, window, cx| menu.tab(window, cx)))
            .on_mouse_down_out(cx.listener(|menu, event: &MouseDownEvent, window, cx| {
                // Only closes the menu, as everywhere in Windows. A click with
                // the right button may open the next one.
                if event.button == MouseButton::Left {
                    cx.stop_propagation();
                }
                menu.close(None, window, cx);
            }))
            .children(rows);
        match &self.list {
            None => menu.into_any_element(),
            Some(list) => scrolls("list", &list.scroll, 0.0, menu).into_any_element(),
        }
    }
}
