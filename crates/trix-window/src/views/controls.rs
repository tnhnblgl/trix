//! The controls every screen is made of.

use std::rc::Rc;

use gpui::{
    AnyView, App, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, Role, SharedString, Stateful, Toggled, Window, div, prelude::*, px,
};

use super::icons::{self, icon};
use super::in_sight::{pressable, showable};
use super::menu::{Menu, under_button};
use super::theme::*;
use crate::model::keys::Key;

/// What the model has to know about a key.
pub fn key_of(event: &KeyDownEvent) -> Key<'_> {
    let held = &event.keystroke.modifiers;
    Key {
        name: &event.keystroke.key,
        ctrl: held.control,
        alt: held.alt,
        shift: held.shift,
        win: held.platform,
    }
}

/// The beginning of everything the keyboard can be on: it has a name for screen
/// readers, Tab reaches it, and it shows when the keyboard is on it.
pub fn reachable(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    showable(named_stop(id, role, label))
}

fn named_stop(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let id = id.into();
    let name = id.clone();
    div()
        .id(id)
        .debug_selector(|| name.to_string())
        .role(role)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .focus_visible(|style| style.shadow(focus_ring()))
}

/// The beginning of everything that can be clicked. gpui turns Enter and Space
/// into a click by itself, so the screen behind it must not get them as well.
pub fn control(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    pressable(named_stop(id, role, label)).cursor_pointer().on_key_down(|event, _, cx| {
        let key = &event.keystroke;
        if matches!(key.key.as_str(), "enter" | "space") && !key.modifiers.modified() {
            cx.stop_propagation();
        }
    })
}

/// What cannot be used right now: drawn faded, and neither the mouse nor the
/// keyboard reaches it.
pub fn resting(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let id = id.into();
    let name = id.clone();
    let rest = div().id(id).debug_selector(|| name.to_string());
    rest.role(role).aria_label(label).opacity(0.5)
}

/// Words that only stand there. Windows reads those from their value: a label on them
/// is never heard.
pub fn read_out(id: impl Into<ElementId>, words: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).role(Role::Label).aria_value(words)
}

/// For what is clicked again and again beside a video: the mouse does not take
/// the keyboard to it, so the keys go on doing what they do on the page. `page`
/// has the keyboard while nothing else does.
pub fn leave_keyboard<E: InteractiveElement>(element: E, page: &FocusHandle) -> E {
    let page = page.clone();
    element.capture_any_mouse_down(move |_, window, cx| {
        window.focus(&page, cx);
        window.prevent_default();
    })
}

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A click that is nobody else's: a button on a card does not click the card.
fn only_here(handler: OnClick) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        handler(event, window, cx);
        cx.stop_propagation();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Primary,
    Danger,
    Quiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    Small,
    Snug,
    Normal,
    Large,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    /// What a screen reader says instead.
    name: Option<SharedString>,
    icon: Option<(&'static str, Option<Color>)>,
    kind: Kind,
    size: Size,
    pressed: Option<bool>,
    /// It opens a menu, and this is it while it is open.
    menu: Option<Option<Entity<Menu>>>,
    focus: Option<FocusHandle>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: None,
            icon: None,
            kind: Kind::Plain,
            size: Size::Normal,
            pressed: None,
            menu: None,
            focus: None,
            on_click: None,
        }
    }

    /// For whoever does not see where the button stands.
    pub fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some((path, None));
        self
    }

    /// An icon with a colour of its own.
    pub fn lit_icon(mut self, path: &'static str, color: Color) -> Self {
        self.icon = Some((path, Some(color)));
        self
    }

    /// The one thing a screen is there for.
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }

    /// Something that cannot be undone.
    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self
    }

    /// Only letters until the pointer is on it, for what stands beside a
    /// heading.
    pub fn quiet(mut self) -> Self {
        self.kind = Kind::Quiet;
        self
    }

    /// For a place that is only one line high.
    pub fn small(mut self) -> Self {
        self.size = Size::Small;
        self
    }

    /// For the panel beside a video, which is narrow.
    pub fn snug(mut self) -> Self {
        self.size = Size::Snug;
        self
    }

    /// For the latest clip.
    pub fn large(mut self) -> Self {
        self.size = Size::Large;
        self
    }

    /// A switch, and whether it is on.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    /// For one that opens a menu. It hangs below while it is open.
    pub fn menu(mut self, menu: Option<&Entity<Menu>>) -> Self {
        self.menu = Some(menu.cloned());
        self
    }

    /// For whoever has to know whether the keyboard is on it, or puts it there.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Without this the button rests: it is drawn faded, and neither the mouse
    /// nor the keyboard reaches it.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let pressed = self.pressed == Some(true);
        let open = self.menu.as_ref().is_some_and(Option::is_some);
        let (color, hover) = match self.kind {
            Kind::Plain => (TEXT, RAISED_HOVER),
            Kind::Primary => (ON_ACCENT, ACCENT_HOVER),
            Kind::Danger => (DANGER_TEXT, DANGER.at(0x24)),
            Kind::Quiet if pressed => (TEXT, WASH),
            Kind::Quiet => (DIM, WASH_HOVER),
        };
        let quiet = self.kind == Kind::Quiet;
        let (height, padding, radius) = match self.size {
            Size::Small if quiet => (30.0, 10.0, RADIUS_CONTROL),
            Size::Small => (28.0, S3, RADIUS_CONTROL),
            Size::Snug => (36.0, 14.0, RADIUS_CONTROL),
            Size::Normal => (36.0, S4, RADIUS_CONTROL),
            Size::Large => (38.0, S4, RADIUS_PICTURE),
        };
        let snug = self.size == Size::Snug;
        let (gap, sign) = match self.size {
            _ if quiet => (6.0, 16.0),
            Size::Snug => (7.0, 15.0),
            _ => (S2, 16.0),
        };
        let name = self.name.unwrap_or_else(|| self.label.clone());
        let base = match self.on_click {
            Some(handler) => control(self.id, Role::Button, name)
                .hover(move |style| style.bg(hover))
                .on_click(only_here(handler)),
            None => resting(self.id, Role::Button, name),
        };
        base.flex_none()
            .h(px(height))
            .px(px(padding))
            .when(snug && self.icon.is_some(), |button| button.pl(px(11.0)).pr(px(13.0)))
            .rounded(px(radius))
            .flex()
            .items_center()
            .gap(px(gap))
            .whitespace_nowrap()
            .text_color(color)
            .when_some(self.focus, |button, focus| button.track_focus(&focus))
            .when_some(self.pressed, |button, pressed| button.aria_toggled(Toggled::from(pressed)))
            .when_some(self.menu.as_ref(), |button, menu| button.aria_expanded(menu.is_some()))
            .map(|button| match self.kind {
                Kind::Plain if open => button.bg(RAISED_HOVER).border_1().border_color(EDGE),
                Kind::Plain => button.bg(RAISED).border_1().border_color(EDGE),
                Kind::Primary => button.bg(ACCENT).font_weight(FontWeight::SEMIBOLD),
                Kind::Danger => button.border_1().border_color(DANGER.at(0x59)),
                Kind::Quiet if pressed => button.bg(WASH),
                Kind::Quiet => button,
            })
            .children(self.icon.map(|(path, lit)| icon(path, sign, lit.unwrap_or(color))))
            .child(self.label)
            .when_some(self.menu.flatten(), |button, menu| {
                button.relative().child(under_button(&menu))
            })
    }
}

/// A square button with only an icon. `label` is its tooltip and its name.
pub fn icon_button(
    id: impl Into<ElementId>,
    label: &'static str,
    path: &'static str,
    size: f32,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    silent_button(id, label, icon(path, 16.0, TEXT), size, handler).tooltip(tip(label))
}

/// The same without a tooltip: beside a video it would lie under it.
pub fn silent_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: impl IntoElement,
    size: f32,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    control(id, Role::Button, label)
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .on_click(only_here(Rc::new(handler)))
        .child(icon)
}

/// The box that shows whether a clip is ticked. The card around it takes the
/// click.
pub fn tick_box(ticked: bool) -> Div {
    div().size(px(22.0)).rounded(px(7.0)).flex().items_center().justify_center().map(|tick| {
        if ticked {
            tick.bg(ACCENT).child(icon(icons::CHECK, 15.0, ON_ACCENT))
        } else {
            tick.bg(ON_PICTURE).border_1().border_color(WHITE.at(0x99))
        }
    })
}

/// Keys as they are printed on a keyboard.
pub fn keycaps(keys: Vec<String>) -> Div {
    let cap = |key: String| {
        div()
            .px(px(7.0))
            .py(px(1.0))
            .rounded(px(6.0))
            .bg(RAISED)
            .border_1()
            .border_color(WHITE.at(0x24))
            .text_color(TEXT)
            .text_size(px(T_META))
            .font_weight(FontWeight::SEMIBOLD)
            .child(key)
    };
    let mut row = div().flex().items_center().gap(px(S1));
    for (at, key) in keys.into_iter().enumerate() {
        if at > 0 {
            row = row.child(div().text_color(FAINT).child("+"));
        }
        row = row.child(cap(key));
    }
    row
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family(font())
            .text_size(px(T_META))
            .text_color(TEXT)
            .px(px(S2))
            .py(px(S1))
            .rounded(px(6.0))
            .bg(RAISED_HOVER)
            .border_1()
            .border_color(EDGE)
            .shadow_md()
            .child(self.0.clone())
    }
}

/// For `.tooltip(…)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}
