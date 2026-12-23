//! The Clips screen: the latest clip, and all the others by day. And the page of
//! each of them.
//!
//! What there is and what becomes of it is decided by [`Library`]. This brings
//! it what the recorder says and what the user does, and carries out what it
//! orders. The other files in this folder draw it.

mod card;
mod details;
mod latest;
mod page;
mod preview;
mod screen;
mod select_bar;
mod share;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Pixels, Point,
    SharedString, Task, Window, prelude::*,
};
use serde_json::Value;
use trix_proto::Event;

use super::confirm::{Confirm, ConfirmEvent};
use super::controls::key_of;
use super::discord::Discord;
use super::gallery::{Gallery, OpenMenu};
use super::icons;
use super::menu::{Item, Menu, MenuEvent};
use super::stage::Stage;
use super::text_field::{TextField, TextFieldEvent};
use crate::model::keys::OnClips;
use crate::model::library::{Ask, Library, Order, Question};
use crate::model::sharing::Card;
use crate::model::time;
use crate::model::toasts::Toast;
use crate::world::World;
use preview::Preview;
use select_bar::SELECT_BAR;
use share::Asking;
pub use share::SetUpSharing;

pub struct Clips {
    world: World,
    discord: Entity<Discord>,
    library: Library,
    gallery: Gallery,
    menu: Option<OpenMenu>,
    renaming: Option<Renaming>,
    confirm: Option<Entity<Confirm>>,
    /// What stands on the page about sharing the clip.
    card: Option<Card>,
    /// The same card, as long as it asks something.
    asking: Option<Entity<Asking>>,
    preview: Option<Preview>,
    /// The page of the selected clip is open instead of the list.
    page: bool,
    /// Has the keyboard there while no control does.
    page_focus: FocusHandle,
    stage: Entity<Stage>,
    /// Both wait for a moment at which time alone changes what is shown.
    /// Dropping one calls it off.
    look: Option<Task<()>>,
    words: Option<Task<()>>,
}

/// What can be done with a clip in the list.
#[derive(Clone, Copy)]
enum Choice {
    Share,
    Favourite,
    Rename,
    ShowInFolder,
    Delete,
}

struct Renaming {
    id: SharedString,
    field: Entity<TextField>,
}

impl EventEmitter<Toast> for Clips {}

impl Clips {
    pub fn new(
        world: World,
        discord: Entity<Discord>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // A video nobody looks at would cost the game behind it frames.
        cx.observe_window_activation(window, |clips, window, cx| {
            if !window.is_window_active() {
                clips.stop_preview(cx);
            }
        })
        .detach();
        let page_focus = cx.focus_handle();
        let stage = cx.new(|cx| Stage::new(world.clone(), page_focus.clone(), window, cx));
        cx.subscribe_in(&stage, window, Self::stage_wants).detach();
        cx.observe_in(&discord, window, |clips, _, window, cx| {
            clips.follow_sharing(window, cx);
            cx.notify();
        })
        .detach();
        let mut clips = Self {
            world,
            discord,
            library: Library::new(cx.background_executor().now()),
            gallery: Gallery::new(cx),
            menu: None,
            renaming: None,
            confirm: None,
            card: None,
            asking: None,
            preview: None,
            page: false,
            page_focus,
            stage,
            look: None,
            words: None,
        };
        clips.look_again(window, cx);
        clips
    }

    /// Where the keyboard is while it is on no button of this screen. `None`
    /// while there is nothing to have it.
    pub fn focus(&self) -> Option<&FocusHandle> {
        if self.page {
            return Some(&self.page_focus);
        }
        (!self.library.is_empty()).then_some(&self.gallery.focus)
    }

    /// Something else comes in its place.
    pub fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_preview(cx);
        self.close_page(window, cx);
        self.gallery.rest(window);
    }

    // What the recorder says.

    pub fn connected(&mut self, status: &Value, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.thumbs.try_again();
        let orders = self.library.connected(status, cx.background_executor().now());
        self.after(orders, window, cx);
    }

    pub fn disconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.disconnected();
        self.after(Vec::new(), window, cx);
    }

    pub fn event(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        let orders = self.library.event(event, cx.background_executor().now());
        self.after(orders, window, cx);
    }

    /// Carries out what the library wants and brings everything else in line with
    /// it. Comes after whatever has happened to it.
    fn after(&mut self, orders: Vec<Order>, window: &mut Window, cx: &mut Context<Self>) {
        for order in orders {
            match order {
                Order::Say(toast) => cx.emit(toast),
                Order::Ask(ask) => self.ask(ask, window, cx),
            }
        }
        let gone = |id: &SharedString| self.library.place_of(id).is_none();
        if self.menu.as_ref().is_some_and(|menu| gone(&menu.id)) {
            self.menu = None;
        }
        if self.renaming.as_ref().is_some_and(|renaming| gone(&renaming.id)) {
            self.renaming = None;
        }
        self.follow_question(window, cx);
        self.follow_page(window, cx);
        self.follow_sharing(window, cx);
        self.watch_preview();
        self.look_again(window, cx);
        cx.notify();
    }

    fn ask(&self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let link = Arc::clone(&self.world.link);
        let (command, args) = ask.request();
        let answer = cx.background_spawn(async move { link.ask(command, args) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |clips, window, cx| {
                let orders = clips.library.answered(ask, answer);
                clips.after(orders, window, cx);
            });
        })
        .detach();
    }

    fn look_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.look = self.library.next_look(now).map(|at| {
            let moment = cx.background_executor().timer(at.saturating_duration_since(now));
            cx.spawn_in(window, async move |this, cx| {
                moment.await;
                let _ = this.update_in(cx, |clips, window, cx| {
                    let orders = clips.library.time_passed(cx.background_executor().now());
                    clips.after(orders, window, cx);
                });
            })
        });
        // "2 min ago" does not stay true, and neither does "Today".
        let latest = self.library.clip(0).filter(|_| !self.library.only_favourites());
        let until = time::next_change(latest.map(|clip| clip.made), (self.world.clock)().0);
        let moment = cx.background_executor().timer(until);
        self.words = Some(cx.spawn_in(window, async move |this, cx| {
            moment.await;
            let _ = this.update_in(cx, |clips, window, cx| clips.after(Vec::new(), window, cx));
        }));
    }

    // Where everything is.

    /// How much at the lower end of the screen the Select bar covers.
    pub fn covered(&self) -> f32 {
        if self.library.is_selecting() { SELECT_BAR } else { 0.0 }
    }

    fn lay_out(&mut self, window: &Window) {
        self.gallery.lay_out(&self.library, !self.library.only_favourites(), window);
    }

    /// Scrolls until the selected clip can be seen.
    fn reveal(&mut self, window: &Window) {
        self.lay_out(window);
        self.gallery.reveal(self.library.selected(), self.covered());
    }

    // What the user does.

    /// A key nobody else wanted.
    pub fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.menu.is_some() || self.confirm.is_some() || self.asking.is_some();
        let typing = |renaming: &Renaming| renaming.field.read(cx).has_keyboard(window);
        if busy || self.renaming.as_ref().is_some_and(typing) {
            return;
        }
        if self.page {
            return self.page_key(event, window, cx);
        }
        if let Some(what) = OnClips::of(key_of(event), self.library.is_selecting())
            && !self.library.is_empty()
        {
            cx.stop_propagation();
            // Space is a switch. Held down it would flicker.
            let switch = matches!(what, OnClips::Preview | OnClips::Tick { .. });
            if !(switch && event.is_held) {
                self.perform(what, window, cx);
            }
        }
    }

    fn perform(&mut self, what: OnClips, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.library.selected();
        let id = self.library.clip(here).map(|clip| SharedString::from(clip.meta.id.clone()));
        match (what, id) {
            (OnClips::Go(to), _) => {
                let marked = self.library.is_selected(here);
                self.library.select(self.gallery.step(here, to, marked, self.covered()));
                self.go_on(window, cx);
            }
            (OnClips::Extend(to), _) => {
                self.library.extend(self.gallery.step(here, to, true, self.covered()));
                self.go_on(window, cx);
            }
            (OnClips::Tick { range }, _) => {
                self.library.tick(here, range);
                self.go_on(window, cx);
            }
            (OnClips::TickAll, _) => self.library.tick_all(),
            (OnClips::Delete, _) if self.library.is_selecting() => {
                self.library.ask_to_delete_ticked();
            }
            (OnClips::Delete, _) => self.library.ask_to_delete(here),
            (OnClips::Escape, _) if self.preview.is_some() => self.stop_preview(cx),
            (OnClips::Escape, _) if self.library.is_selecting() => self.library.stop_selecting(),
            (OnClips::Escape, _) => self.library.unselect(),
            (OnClips::Open, Some(id)) => self.open(&id, window, cx),
            (OnClips::Preview, Some(id)) => {
                self.library.select(here);
                self.go_on(window, cx);
                self.toggle_preview(id, window, cx);
            }
            (OnClips::Menu, Some(id)) => {
                self.library.select(here);
                self.go_on(window, cx);
                self.open_menu(&id, None, true, window, cx);
            }
            (OnClips::Preview | OnClips::Open | OnClips::Menu, _) => {}
        }
        self.after(Vec::new(), window, cx);
    }

    /// The keys went to a clip: it is shown, and they stay with the list.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal(window);
        window.focus(&self.gallery.focus, cx);
    }

    /// Tab may have led to the list. Then it shows which clip the keys are on.
    pub fn tabbed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page {
            return self.stage.update(cx, |stage, cx| stage.wake(window, cx));
        }
        let here = self.library.selected();
        if self.gallery.focus.is_focused(window) && !self.library.is_selected(here) {
            self.library.select(here);
            self.reveal(window);
            self.after(Vec::new(), window, cx);
        }
    }

    fn click(&mut self, id: &str, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.library.place_of(id) else { return };
        let held = event.modifiers();
        if self.library.is_selecting() || held.control || held.shift {
            self.library.tick(place, held.shift);
        } else if event.click_count() > 1 {
            return self.open(id, window, cx);
        } else {
            self.library.select(place);
        }
        self.after(Vec::new(), window, cx);
    }

    /// The picture of the latest clip, and what else opens a clip with one click.
    fn click_to_open(
        &mut self,
        id: &str,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = event.modifiers();
        if self.library.is_selecting() || held.control || held.shift {
            self.click(id, event, window, cx);
        } else {
            self.open(id, window, cx);
        }
    }

    /// A screen reader chose the clip.
    fn press(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.library.place_of(id) else { return };
        if self.library.is_selecting() {
            self.library.tick(place, false);
        } else {
            self.library.select(place);
        }
        self.after(Vec::new(), window, cx);
    }

    /// On the list, but on none of its clips. Enter and Space arrive here as
    /// well, long after they have been dealt with.
    fn click_beside(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, ClickEvent::Mouse(_)) && !self.library.is_selecting() {
            self.library.unselect();
            self.after(Vec::new(), window, cx);
        }
    }

    fn toggle_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.is_selecting() {
            self.library.stop_selecting();
        } else {
            self.library.start_selecting();
        }
        self.after(Vec::new(), window, cx);
    }

    fn toggle_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.show_favourites(!self.library.only_favourites());
        self.gallery.rewind();
        if self.library.is_selected(self.library.selected()) {
            self.reveal(window);
        }
        self.after(Vec::new(), window, cx);
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery.thumbs.try_again();
        let orders = self.library.retry();
        self.after(orders, window, cx);
    }

    fn show_in_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let orders = self.library.reveal(id);
        self.after(orders, window, cx);
    }

    /// `at` is where the clip was clicked, if it was not its own button.
    fn open_menu(
        &mut self,
        id: &str,
        at: Option<Point<Pixels>>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.library.place_of(id) else { return };
        let Some(clip) = self.library.clip(place) else { return };
        let star = if clip.meta.favorite {
            Item::new("Unfavourite").icon(icons::STAR_FILLED)
        } else {
            Item::new("Favourite").icon(icons::STAR)
        };
        let share = (Choice::Share, Item::new("Share").icon(icons::SEND));
        let share = self.discord.read(cx).is_offered().then_some(share);
        let (choices, items): (Vec<_>, _) = share
            .into_iter()
            .chain([
                (Choice::Favourite, star),
                (Choice::Rename, Item::new("Rename").icon(icons::PENCIL)),
                (Choice::ShowInFolder, Item::new("Show in folder").icon(icons::FOLDER)),
                (Choice::Delete, Item::new("Delete").icon(icons::TRASH).danger()),
            ])
            .unzip();
        self.library.select(place);
        if !by_key {
            // Otherwise the next Space would press the button again.
            window.focus(&self.gallery.focus, cx);
        }
        let menu = cx.new(|cx| Menu::new(items, by_key, window, cx));
        cx.subscribe_in(&menu, window, move |clips, menu, event, window, cx| {
            let Some(open) = clips.menu.take_if(|open| open.menu == *menu) else { return };
            let chosen = match event {
                MenuEvent::Chosen(item) => choices.get(*item),
                MenuEvent::Closed => None,
            };
            match chosen {
                Some(what) => clips.choose(*what, &open.id, window, cx),
                None => cx.notify(),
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

    fn choose(&mut self, what: Choice, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let orders = match what {
            Choice::Share => return self.share(id, window, cx),
            Choice::Favourite => self.library.toggle_favourite(id),
            Choice::Rename => return self.begin_rename(id, window, cx),
            Choice::ShowInFolder => self.library.reveal(id),
            Choice::Delete => {
                if let Some(place) = self.library.place_of(id) {
                    self.library.ask_to_delete(place);
                }
                Vec::new()
            }
        };
        self.after(orders, window, cx);
    }

    fn begin_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let clip = self.library.place_of(id).and_then(|place| self.library.clip(place));
        let Some(title) = clip.map(|clip| clip.meta.title.clone()) else { return };
        let field = cx.new(|cx| TextField::new("Title", &title, window, cx));
        cx.subscribe_in(&field, window, |clips, field, event, window, cx| {
            let Some(renaming) = clips.renaming.take_if(|it| it.field == *field) else { return };
            let field = field.read(cx);
            let orders = match event {
                TextFieldEvent::Finished => clips.library.rename(&renaming.id, field.text()),
                TextFieldEvent::Cancelled => Vec::new(),
            };
            if field.has_keyboard(window)
                && let Some(focus) = clips.focus()
            {
                window.focus(focus, cx);
            }
            clips.after(orders, window, cx);
        })
        .detach();
        self.renaming = Some(Renaming { id: SharedString::from(id.to_string()), field });
        cx.notify();
    }

    /// Asks what the library wants to know before it deletes anything, and shows
    /// how far it is.
    fn follow_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let progress = self.library.deletion();
        match (self.library.question(), &self.confirm) {
            (Some(question), None) => {
                let (title, mut text, mut strong) = words_of(question);
                let yes = match question.count() {
                    1 => "Delete".to_string(),
                    count => format!("Delete all {count}"),
                };
                let in_panel = self.page;
                if in_panel {
                    // The title of the clip stands above it.
                    let stays = if question.posted { " Its post on Discord stays." } else { "" };
                    text = format!(
                        "This removes the video, its metadata and its thumbnail, and cannot be \
                         undone.{stays}"
                    );
                    strong = 0..0;
                }
                let confirm = cx.new(|cx| {
                    let confirm = Confirm::new(title, text, strong, yes, window, cx);
                    if in_panel { confirm.in_panel() } else { confirm }
                });
                cx.subscribe_in(&confirm, window, |clips, _, event, window, cx| {
                    let orders = match event {
                        ConfirmEvent::Yes if clips.page => return clips.delete_this(window, cx),
                        ConfirmEvent::Yes => clips.library.delete(),
                        ConfirmEvent::No => {
                            clips.library.keep();
                            Vec::new()
                        }
                    };
                    clips.after(orders, window, cx);
                })
                .detach();
                self.confirm = Some(confirm);
            }
            (Some(_), Some(confirm)) => {
                if let Some((done, total)) = progress {
                    let busy = match total {
                        1 => "Deleting…".to_string(),
                        _ => format!("Deleting {done} of {total}…"),
                    };
                    confirm.update(cx, |confirm, cx| confirm.set_busy(busy, window, cx));
                }
            }
            (None, Some(confirm)) => {
                confirm.update(cx, |confirm, cx| confirm.leave(window, cx));
                self.confirm = None;
            }
            (None, None) => {}
        }
    }
}

/// Title and text of the question, and which part of the text says what it is
/// about.
fn words_of(question: &Question) -> (String, String, Range<usize>) {
    let count = question.count();
    let (title, before, what, rest, stays) = match &question.title {
        Some(title) => (
            "Delete this clip?".to_string(),
            "Deleting ",
            title.clone(),
            "removes the video, its metadata and its thumbnail.",
            " Its post on Discord stays.",
        ),
        None => (
            format!("Delete {count} clips?"),
            "Deleting these ",
            format!("{count} clips"),
            "removes the videos, their metadata and their thumbnails.",
            " What was shared on Discord stays there.",
        ),
    };
    // Whoever deletes a clip so that nobody sees it has to delete its post as well.
    let stays = if question.posted { stays } else { "" };
    let strong = before.len()..before.len() + what.len();
    (title, format!("{before}{what} {rest}{stays} This cannot be undone."), strong)
}
