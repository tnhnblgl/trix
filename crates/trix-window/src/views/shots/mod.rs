//! The Shots screen: all screenshots by day, and each of them large.
//!
//! What there is and what becomes of it is decided by [`Shots`]. This brings it
//! what the recorder says and what the user does, and carries out what it orders.
//! The other files in this folder draw it.

mod list;
#[cfg(test)]
mod tests;
mod viewer;

use std::sync::Arc;

use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Pixels, Point,
    SharedString, Task, Window, prelude::*,
};
use serde_json::Value;
use trix_proto::Event;

use super::confirm::{Confirm, ConfirmEvent};
use super::controls::key_of;
use super::gallery::{Gallery, OpenMenu};
use super::icons;
use super::menu::{Item, Menu, MenuEvent};
use super::prefs::Prefs;
use crate::model::keys::OnShots;
use crate::model::shots::{Ask, Order, Shots};
use crate::model::time;
use crate::model::toasts::Toast;
use crate::world::World;
use viewer::Viewer;

pub struct Screenshots {
    world: World,
    /// They know which keys make one.
    prefs: Entity<Prefs>,
    shots: Shots,
    gallery: Gallery,
    menu: Option<OpenMenu>,
    confirm: Option<Entity<Confirm>>,
    viewer: Viewer,
    /// Both wait for a moment at which time alone changes what is shown.
    /// Dropping one calls it off.
    look: Option<Task<()>>,
    words: Option<Task<()>>,
}

impl EventEmitter<Toast> for Screenshots {}

impl Screenshots {
    pub fn new(world: World, prefs: Entity<Prefs>, cx: &mut Context<Self>) -> Self {
        cx.observe(&prefs, |_, _, cx| cx.notify()).detach();
        Self {
            world,
            prefs,
            shots: Shots::default(),
            gallery: Gallery::new(cx),
            menu: None,
            confirm: None,
            viewer: Viewer::new(cx),
            look: None,
            words: None,
        }
    }

    /// Where the keyboard is while it is on no button of this screen. `None`
    /// while there is nothing to have it.
    pub fn focus(&self) -> Option<&FocusHandle> {
        if self.shots.viewed().is_some() {
            return Some(&self.viewer.focus);
        }
        (!self.shots.is_empty()).then_some(&self.gallery.focus)
    }

    // What the recorder says.

    pub fn connected(&mut self, status: &Value, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.thumbs.try_again();
        let orders = self.shots.connected(status);
        self.after(orders, window, cx);
    }

    pub fn disconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shots.disconnected();
        self.after(Vec::new(), window, cx);
    }

    pub fn event(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        let orders = self.shots.event(event);
        self.after(orders, window, cx);
    }

    /// Carries out what the model wants and brings everything else in line with
    /// it. Comes after whatever has happened to it.
    fn after(&mut self, orders: Vec<Order>, window: &mut Window, cx: &mut Context<Self>) {
        for order in orders {
            match order {
                Order::Say(toast) => cx.emit(toast),
                Order::Ask(ask) => self.ask(ask, window, cx),
            }
        }
        if self.menu.as_ref().is_some_and(|menu| self.shots.place_of(&menu.id).is_none()) {
            self.menu = None;
        }
        self.follow_question(window, cx);
        self.follow_viewer(window, cx);
        self.look_again(window, cx);
        cx.notify();
    }

    fn ask(&self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let link = Arc::clone(&self.world.link);
        let (command, args) = ask.request();
        let answer = cx.background_spawn(async move { link.ask(command, args) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |screen, window, cx| {
                let orders = screen.shots.answered(&ask, answer);
                screen.after(orders, window, cx);
            });
        })
        .detach();
    }

    fn look_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.look = self.shots.next_look(now).map(|at| {
            let moment = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn_in(window, async move |this, cx| {
                moment.await;
                let _ =
                    this.update_in(cx, |screen, window, cx| screen.after(Vec::new(), window, cx));
            })
        });
        // "Today" does not stay true.
        let until = time::next_change(None, (self.world.clock)().0);
        let moment = cx.background_executor().timer(until);
        self.words = Some(cx.spawn_in(window, async move |this, cx| {
            moment.await;
            let _ = this.update_in(cx, |screen, window, cx| screen.after(Vec::new(), window, cx));
        }));
    }

    // Coming and going.

    /// It is what the window shows from now on.
    pub fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.thumbs.try_again();
        let orders = self.shots.opened(cx.background_executor().now());
        self.after(orders, window, cx);
    }

    /// Something else comes in its place.
    pub fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.shots.close();
        self.shots.keep();
        self.after(Vec::new(), window, cx);
        self.gallery.rest(window);
    }

    // What the user does.

    fn lay_out(&mut self, window: &Window) {
        self.gallery.lay_out(&self.shots, false, window);
    }

    /// Scrolls until the selected one can be seen.
    fn reveal(&mut self, window: &Window) {
        self.lay_out(window);
        self.gallery.reveal(self.shots.selected(), 0.0);
    }

    /// A key nobody else wanted.
    pub fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() || self.confirm.is_some() {
            return;
        }
        if self.shots.viewed().is_some() {
            return self.viewer_key(event, window, cx);
        }
        if let Some(what) = OnShots::of(key_of(event))
            && !self.shots.is_empty()
        {
            cx.stop_propagation();
            self.perform(what, window, cx);
        }
    }

    fn perform(&mut self, what: OnShots, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.shots.selected();
        let id = self.shots.shot(here).map(|shot| SharedString::from(shot.meta.id.clone()));
        match (what, id) {
            (OnShots::Go(to), _) => {
                let marked = self.shots.is_selected(here);
                self.shots.select(self.gallery.step(here, to, marked, 0.0));
                self.go_on(window, cx);
            }
            (OnShots::Escape, _) => self.shots.unselect(),
            (OnShots::Open, Some(id)) => return self.open(&id, window, cx),
            (OnShots::Delete, Some(id)) => self.shots.ask_to_delete(&id),
            (OnShots::Menu, Some(id)) => {
                self.shots.select(here);
                self.go_on(window, cx);
                self.open_menu(&id, None, true, window, cx);
            }
            (_, None) => {}
        }
        self.after(Vec::new(), window, cx);
    }

    /// The keys went to one of them: it is shown, and they stay with the list.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal(window);
        window.focus(&self.gallery.focus, cx);
    }

    /// Tab may have led to the list. Then it shows which one the keys are on.
    pub fn tabbed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.shots.selected();
        if self.gallery.focus.is_focused(window) && !self.shots.is_selected(here) {
            self.shots.select(here);
            self.reveal(window);
            self.after(Vec::new(), window, cx);
        }
    }

    /// On the list, but on none of them. Enter arrives here as well, long after it
    /// has been dealt with.
    fn click_beside(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, ClickEvent::Mouse(_)) {
            self.shots.unselect();
            self.after(Vec::new(), window, cx);
        }
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.thumbs.try_again();
        let orders = self.shots.retry();
        self.after(orders, window, cx);
    }

    fn copy(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let orders = self.shots.copy(id);
        self.after(orders, window, cx);
    }

    fn show_in_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let orders = self.shots.reveal(id);
        self.after(orders, window, cx);
    }

    fn ask_to_delete(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.shots.ask_to_delete(id);
        self.after(Vec::new(), window, cx);
    }

    /// `at` is where it was clicked, if that was not its own button.
    fn open_menu(
        &mut self,
        id: &str,
        at: Option<Point<Pixels>>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.shots.place_of(id) else { return };
        let items = vec![
            Item::new("Copy").icon(icons::COPY),
            Item::new("Show in folder").icon(icons::FOLDER),
            Item::new("Delete").icon(icons::TRASH).danger(),
        ];
        self.shots.select(place);
        if !by_key {
            // Otherwise the next Space would press the button again.
            window.focus(&self.gallery.focus, cx);
        }
        let menu = cx.new(|cx| Menu::new(items, by_key, window, cx));
        cx.subscribe_in(&menu, window, |screen, menu, event, window, cx| {
            let Some(open) = screen.menu.take_if(|open| open.menu == *menu) else { return };
            match event {
                MenuEvent::Chosen(0) => screen.copy(&open.id, window, cx),
                MenuEvent::Chosen(1) => screen.show_in_folder(&open.id, window, cx),
                MenuEvent::Chosen(_) => screen.ask_to_delete(&open.id, window, cx),
                MenuEvent::Closed => cx.notify(),
            }
        })
        .detach();
        self.menu = Some(OpenMenu { menu, id: SharedString::from(id.to_string()), at });
        self.after(Vec::new(), window, cx);
    }

    /// The list moves away from under it.
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            window.focus(&self.gallery.focus, cx);
            cx.notify();
        }
    }

    /// Asks what the model wants to know before it deletes one.
    fn follow_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.shots.question(), &self.confirm) {
            (Some(shot), None) => {
                let (now, hours) = (self.world.clock)();
                let (before, when) =
                    ("Deleting the screenshot from ", shot.made.in_words(now.day(), hours));
                let strong = before.len()..before.len() + when.len();
                let text = format!(
                    "{before}{when} removes the image and its thumbnail. This cannot be undone."
                );
                let title = "Delete this screenshot?";
                let confirm = cx.new(|cx| Confirm::new(title, text, strong, "Delete", window, cx));
                cx.subscribe_in(&confirm, window, |screen, _, event, window, cx| {
                    let orders = match event {
                        ConfirmEvent::Yes => screen.shots.delete(),
                        ConfirmEvent::No => {
                            screen.shots.keep();
                            Vec::new()
                        }
                    };
                    screen.after(orders, window, cx);
                })
                .detach();
                self.confirm = Some(confirm);
            }
            (Some(_), Some(confirm)) if self.shots.is_deleting() => {
                confirm.update(cx, |confirm, cx| confirm.set_busy("Deleting…", window, cx));
            }
            (None, Some(confirm)) => {
                confirm.update(cx, |confirm, cx| confirm.leave(window, cx));
                self.confirm = None;
            }
            (Some(_), Some(_)) | (None, None) => {}
        }
    }
}
