//! The games that are recorded in their own way: the list of them, the programs one is
//! picked from, and the page of a game.
//!
//! That page has the usual rows, those of what can be different for a game. As long as
//! the game has no value of its own in one of them, it shows the usual value in grey.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, Pixels,
    RenderImage, Role, ScrollHandle, SharedString, Stateful, Task, Window, div, prelude::*, px,
    relative,
};
use trix_proto::Game;

use super::super::choices::HEIGHT;
use super::super::controls::{Button, control, read_out, resting, silent_button, tip};
use super::super::face::Face;
use super::super::icons::{self, icon};
use super::super::in_sight::scrolls;
use super::super::menu::{FACE, Item, Menu, MenuEvent};
use super::super::pager;
use super::super::text_field::{TextField, TextFieldEvent, in_place};
use super::super::theme::*;
use super::row::{about, column, placed, small};
use super::{GAMES, Going, HEAD, Settings, Spot, WIDEST, panel};
use crate::model::games;
use crate::model::settings::{Config, Control, Row};

/// How large the picture of a game is in the list, and on its own page.
const IN_LIST: f32 = 32.0;
const ON_PAGE: f32 = 44.0;

const HELP: &str = "Trix records a game from this list with the settings it has here, from the \
                    moment it comes to the front. After you close it, your usual ones are back. \
                    Its clips are named after it.";

#[derive(Default)]
pub(super) struct Games {
    page: Option<Page>,
    /// The rows of the list, by program.
    rows: HashMap<String, Spot>,
    /// Finds out which programs run right now.
    looking: Option<Task<()>>,
    offer: Option<Offer>,
    pictures: Pictures,
}

/// One game that has the whole page.
#[derive(Clone)]
struct Page {
    exe: String,
    /// Has the keyboard while none of its controls does.
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Of the button with the pencil.
    pencil: FocusHandle,
    /// Its name, while that is being changed.
    field: Option<Entity<TextField>>,
}

struct Offer {
    menu: Entity<Menu>,
    /// The programs in it. The file comes after them.
    found: Vec<Game>,
}

/// The pictures of programs, each as large as it is drawn. They are kept until the page
/// leaves the screen.
#[derive(Default)]
struct Pictures {
    /// `None` for a program that has none.
    known: HashMap<(PathBuf, u32), Option<Arc<RenderImage>>>,
    wanted: Vec<(PathBuf, u32)>,
    /// Reads them, one after the other.
    reading: Option<Task<()>>,
}

impl Pictures {
    /// `None` as long as nobody has looked.
    fn get(&mut self, path: &str, size: u32) -> Option<Option<Arc<RenderImage>>> {
        // Nobody knows where that program is.
        if path.is_empty() {
            return Some(None);
        }
        let which = (PathBuf::from(path), size);
        let known = self.known.get(&which).cloned();
        if known.is_none() && !self.wanted.contains(&which) {
            self.wanted.push(which);
        }
        known
    }

    fn put(&mut self, which: (PathBuf, u32), picture: Option<Arc<RenderImage>>) {
        self.wanted.retain(|other| *other != which);
        self.known.entry(which).or_insert(picture);
    }
}

/// To Windows, `CS2.exe` and `cs2.exe` are one file.
fn key(exe: &str) -> String {
    exe.to_lowercase()
}

fn pixels(size: f32, window: &Window) -> u32 {
    (size * window.scale_factor()).round() as u32
}

impl Games {
    /// The program of the game that has the page.
    pub fn open(&self) -> Option<&str> {
        self.page.as_ref().map(|page| page.exe.as_str())
    }

    pub fn scroll(&self) -> Option<&ScrollHandle> {
        self.page.as_ref().map(|page| &page.scroll)
    }

    pub fn spots(&self) -> impl Iterator<Item = &Spot> {
        self.rows.values()
    }

    /// Where the row of this game was drawn last.
    pub fn place_of(&self, exe: &str) -> Option<Bounds<Pixels>> {
        self.rows.get(&key(exe)).map(|spot| spot.bounds.get())
    }

    pub fn take_menu(&mut self) -> Option<Entity<Menu>> {
        self.offer.take().map(|offer| offer.menu)
    }
}

impl Settings {
    /// The one that has the page, as it stands.
    pub(super) fn game(&self, cx: &App) -> Option<Game> {
        self.prefs.read(cx).game(self.games.open()?)
    }

    /// Whether this row shows what is set for everything, and not what a game has of its
    /// own.
    pub(super) fn follows(&self, row: &Row, cx: &App) -> bool {
        self.game(cx).is_some_and(|game| !game.settings.contains_key(row.key))
    }

    /// The game may be gone: the recorder has refused it, or somebody else took it off
    /// the list.
    pub(super) fn look_after_the_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.games.open().is_some() && self.game(cx).is_none() {
            self.close_game(window, cx);
        }
    }

    // The programs one is picked from.

    fn look_for_programs(&mut self, by_key: bool, window: &Window, cx: &mut Context<Self>) {
        if self.games.looking.is_some() {
            return;
        }
        let (programs, size) = (Arc::clone(&self.world.programs), pixels(FACE, window));
        let looking = cx.background_spawn(async move {
            let found = programs.running();
            let pictures = found.iter().map(|game| {
                let path = PathBuf::from(&game.path);
                let picture = programs.picture(&path, size);
                ((path, size), picture)
            });
            let pictures: Vec<_> = pictures.collect();
            (found, pictures)
        });
        self.games.looking = Some(cx.spawn_in(window, async move |this, cx| {
            let (found, pictures) = looking.await;
            let _ = this.update_in(cx, |settings, window, cx| {
                for (which, picture) in pictures {
                    settings.games.pictures.put(which, picture);
                }
                settings.offer(found, by_key, window, cx);
            });
        }));
    }

    pub(super) fn stop_looking(&mut self) {
        self.games.looking = None;
    }

    fn offer(
        &mut self,
        found: Vec<Game>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_looking();
        let size = pixels(FACE, window);
        let items = found.iter().map(|game| {
            let picture = self.games.pictures.get(&game.path, size).flatten();
            let face = Face::new(&game.name, picture);
            Item::new(game.name.clone()).under(game.exe.clone()).face(face)
        });
        let mut items: Vec<_> = items.collect();
        if items.is_empty() {
            items.push(Item::new("Nothing else is open").resting(true));
        }
        items.push(Item::new("Choose its file…").icon(icons::FOLDER).apart());
        let menu = cx.new(|cx| Menu::offer("Running now", items, by_key, window, cx));
        cx.subscribe_in(&menu, window, |settings, menu, event, window, cx| {
            let Some(offer) = settings.games.offer.take_if(|offer| offer.menu == *menu) else {
                return;
            };
            if let MenuEvent::Chosen(at) = event {
                match offer.found.into_iter().nth(*at) {
                    Some(game) => settings.add(game, window, cx),
                    None => settings.add_by_file(window, cx),
                }
            }
            cx.notify();
        })
        .detach();
        self.games.offer = Some(Offer { menu, found });
        cx.notify();
    }

    /// For a game that does not run now.
    fn add_by_file(&mut self, window: &Window, cx: &mut Context<Self>) {
        let picked = self.prefs.update(cx, |prefs, cx| prefs.pick_program(window, cx));
        let programs = Arc::clone(&self.world.programs);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await else { return };
            let game = cx.background_spawn(async move { programs.in_file(&path) }).await;
            if let Some(game) = game {
                let _ = this.update_in(cx, |settings, window, cx| settings.add(game, window, cx));
            }
        })
        .detach();
    }

    /// Puts it on the list and opens its page. One that is there already keeps what it
    /// has.
    fn add(&mut self, game: Game, window: &mut Window, cx: &mut Context<Self>) {
        let exe = game.exe.clone();
        let game = match self.prefs.read(cx).game(&exe) {
            // It may have moved, and with it its picture.
            Some(known) => Game { path: game.path, ..known },
            None => game,
        };
        self.prefs.update(cx, |prefs, cx| prefs.set_game(game, cx));
        self.open_game(&exe, window, cx);
    }

    // The page of one.

    fn open_game(&mut self, exe: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.read(cx).game(exe).is_none() {
            return;
        }
        self.put_away(window, cx);
        let page = Page {
            exe: exe.to_string(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            pencil: cx.focus_handle().tab_stop(true),
            field: None,
        };
        // What was pressed is gone. Tab goes on from here.
        if self.open {
            window.focus(&page.focus, cx);
        }
        self.going = None;
        self.games.page = Some(page);
        cx.notify();
    }

    pub(super) fn close_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.games.open().is_none() {
            return;
        }
        self.put_away(window, cx);
        let Some(page) = self.games.page.take() else { return };
        if page.focus.contains_focused(window, cx) {
            let is_listed = self.prefs.read(cx).game(&page.exe).is_some();
            let row = if is_listed { self.row_of(&page.exe, cx) } else { &self.spots[GAMES] };
            let control = row.control.clone();
            window.focus(&control, cx);
        }
        self.going = Some(Going::Back(page.exe));
        cx.notify();
    }

    /// One that has just come on the list has never been drawn there.
    fn row_of(&mut self, exe: &str, cx: &mut App) -> &Spot {
        self.games.rows.entry(key(exe)).or_insert_with(|| Spot::new(cx))
    }

    fn begin_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.game(cx) else { return };
        let field = cx.new(|cx| TextField::new("Name", &game.name, window, cx));
        cx.subscribe_in(&field, window, |settings, field, event, window, cx| {
            let page = settings.games.page.as_ref();
            if page.is_some_and(|page| page.field.as_ref() == Some(field)) {
                let keep = matches!(event, TextFieldEvent::Finished);
                settings.finish_renaming(keep, window, cx);
            }
        })
        .detach();
        if let Some(page) = &mut self.games.page {
            page.field = Some(field);
        }
        cx.notify();
    }

    pub(super) fn finish_renaming(
        &mut self,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = &mut self.games.page else { return };
        let Some(field) = page.field.take() else { return };
        let (exe, pencil) = (page.exe.clone(), page.pencil.clone());
        let field = field.read(cx);
        let typed = field.text().to_string();
        // It may have ended because the keyboard is somewhere else already.
        if field.has_keyboard(window) {
            window.focus(&pencil, cx);
        }
        if keep {
            self.prefs.update(cx, |prefs, cx| prefs.rename_game(&exe, &typed, cx));
        }
        cx.notify();
    }

    /// The game follows the usual setting again.
    fn reset(&mut self, row: &'static Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(exe) = self.games.open().map(str::to_string) else { return };
        if let Control::Bitrate(_) = row.control {
            self.own_bitrate = false;
        }
        self.prefs.update(cx, |prefs, cx| prefs.set_of_game(&exe, row.key, None, cx));
        // The button is gone. Tab goes on with what stood beside it.
        window.focus(&self.spots[row.key].focus, cx);
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(exe) = self.games.open().map(str::to_string) {
            self.prefs.update(cx, |prefs, cx| prefs.remove_game(&exe, cx));
        }
    }

    // What there is to see.

    /// The rows of the section, the one with the button first.
    pub(super) fn list_of_games(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let games = self.prefs.read(cx).games();
        if self.games.rows.len() > games.len() {
            self.games.rows.retain(|exe, _| games.iter().any(|game| key(&game.exe) == *exe));
        }
        let first = self.first_row(cx).into_any_element();
        let rows = games.iter().map(|game| self.row_in_list(game, window, cx).into_any_element());
        [first].into_iter().chain(rows).collect()
    }

    fn first_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let menu = self.games.offer.as_ref().map(|offer| &offer.menu);
        let button = Button::new("add-game", "Add a game").icon(icons::PLUS).menu(menu);
        let button = if self.prefs.read(cx).takes_games() {
            let press = cx.listener(|settings, event: &ClickEvent, window, cx| {
                settings.look_for_programs(event.is_keyboard(), window, cx);
            });
            button.focus(&self.spots[GAMES].control).on_click(press)
        } else {
            button
        };
        let words = about("A game's own settings", HELP);
        self.frame(GAMES, words, div().flex_none().child(button))
    }

    fn row_in_list(
        &mut self,
        game: &Game,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // What shows that the pointer is on it goes a little beyond its letters, and stays
        // clear of the lines.
        const BEYOND: f32 = 10.0;
        const CLEAR: f32 = 4.0;
        let face = self.face(game, IN_LIST, window);
        let (exe, id) = (game.exe.clone(), SharedString::from(format!("game {}", game.exe)));
        let name = SharedString::from(game.name.clone());
        let summary = SharedString::from(games::summary(game));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.clone()),
            )
            .child(
                div()
                    .truncate()
                    .mt(px(2.0))
                    .text_size(px(12.5))
                    .text_color(FAINT)
                    .child(summary.clone()),
            );
        let open = cx.listener(move |settings: &mut Self, _: &ClickEvent, window, cx| {
            settings.open_game(&exe, window, cx);
        });
        let spot = self.row_of(&game.exe, cx);
        let row = control(id.clone(), Role::Button, name)
            .aria_description(summary)
            .track_focus(&spot.control)
            .mx(px(-BEYOND))
            .px(px(BEYOND))
            .py(px(9.0))
            .rounded(px(RADIUS_PICTURE))
            .hover(|style| style.bg(WASH_HOVER))
            .flex()
            .items_center()
            .gap(px(14.0))
            .on_click(open)
            .child(face)
            .child(words)
            .child(icon(icons::CHEVRON_RIGHT, 16.0, FAINT));
        placed(&id, spot).py(px(CLEAR)).child(row)
    }

    pub(super) fn page_of(
        &mut self,
        game: &Game,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(page) = self.games.page.clone() else { return div() };
        let usual = self.prefs.read(cx).shown();
        let config = games::in_force(&usual, game);
        let head = self.head(&page, game, window, cx);
        let rows = games::rows().map(|row| {
            let standing = games::standing(row, &usual, game);
            let own = game.settings.contains_key(row.key);
            self.row_on_page(row, standing, own, &config, window, cx).into_any_element()
        });
        let rows = panel(rows.collect());
        let all =
            div().max_w(px(WIDEST)).line_height(relative(LINE_HEIGHT)).child(head).child(rows);
        let shown = self
            .scrolling("game", 22.0, cx)
            .role(Role::Group)
            .aria_label(game.name.clone())
            .track_focus(&page.focus)
            .child(all);
        div().child(scrolls("game", &page.scroll, 0.0, shown))
    }

    /// The way back, which game this is, and what can be done with it as a whole.
    fn head(
        &mut self,
        page: &Page,
        game: &Game,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const PENCIL: f32 = 28.0;
        let rests = !self.prefs.read(cx).takes_games();
        let back = cx.listener(|settings, _, window, cx| settings.close_game(window, cx));
        let back = pager::back("Games", "Back to all games", back);
        let face = self.face(game, ON_PAGE, window);
        let line = div()
            .h(px(PENCIL))
            .flex()
            .items_center()
            .gap(px(S2))
            .font_family(display_font())
            .text_size(px(20.0))
            // Of a lower one the letters below the line would be cut off.
            .line_height(relative(1.35))
            .font_weight(HEAVY);
        let line = match &page.field {
            Some(field) => line.child(in_place(field)),
            None => {
                let name = SharedString::from(game.name.clone());
                let heading = div().id("name").debug_selector(|| "name".to_string());
                let heading = heading.role(Role::Heading).aria_level(2).aria_label(name.clone());
                let heading = heading.min_w_0().truncate().child(name);
                let sign = icon(icons::PENCIL, 16.0, DIM);
                let pencil = if rests {
                    let rest = resting("rename-game", Role::Button, "Rename").size(px(PENCIL));
                    rest.flex().items_center().justify_center().child(sign)
                } else {
                    let press = cx.listener(|settings, _, window, cx| {
                        settings.begin_renaming(window, cx);
                    });
                    silent_button("rename-game", "Rename", sign, PENCIL, press)
                        .track_focus(&page.pencil)
                        .tooltip(tip("Rename"))
                        .rounded(px(RADIUS_CONTROL))
                        .hover(|style| style.bg(WASH_HOVER))
                };
                line.child(heading).child(pencil.flex_none())
            }
        };
        let program = read_out("program", game.exe.clone())
            .truncate()
            .text_size(px(12.5))
            .text_color(FAINT)
            .child(game.exe.clone());
        let remove = cx.listener(|settings, _: &ClickEvent, _, cx| settings.remove(cx));
        let remove = small("remove-game", "Remove", rests, remove)
            .named(format!("Remove {} from the list", game.name));
        let about = div()
            .mt(px(S2))
            .mb(px(14.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(face)
            .child(div().flex_1().min_w_0().child(line).child(program))
            .child(remove);
        placed(HEAD, &self.spots[HEAD]).child(back).child(about)
    }

    fn row_on_page(
        &mut self,
        row: &'static Row,
        standing: String,
        own: bool,
        config: &Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rests = !self.prefs.read(cx).takes_games();
        let reset = own.then(|| {
            let press = cx.listener(move |settings: &mut Self, _: &ClickEvent, window, cx| {
                settings.reset(row, window, cx);
            });
            let id = SharedString::from(format!("reset-{}", row.key));
            let button = small(id, "Reset", rests, press).named(format!("Reset {}", row.name));
            // As high as what it stands beside.
            div().flex_none().h(px(HEIGHT)).flex().items_center().child(button)
        });
        let control = column(self.control(row, config, rests, window, cx));
        placed(row.key, &self.spots[row.key])
            .flex()
            .items_start()
            .gap(px(S4))
            .py(px(11.0))
            .child(about(row.name, standing))
            .children(reset)
            .child(control.when(!own, |control| control.text_color(DIM)))
    }

    fn face(&mut self, game: &Game, size: f32, window: &Window) -> Div {
        match self.games.pictures.get(&game.path, pixels(size, window)) {
            Some(picture) => Face::new(&game.name, picture).drawn(size),
            // It is there in a moment. A letter until then would only flicker.
            None => div().flex_none().size(px(size)),
        }
    }

    /// Reads the pictures that were missing when the page was drawn.
    pub(super) fn read_pictures(&mut self, cx: &mut Context<Self>) {
        let pictures = &mut self.games.pictures;
        if pictures.reading.is_some() || pictures.wanted.is_empty() {
            return;
        }
        let programs = Arc::clone(&self.world.programs);
        pictures.reading = Some(cx.spawn(async move |this, cx| {
            let next = |settings: &mut Self, _: &mut Context<Self>| {
                let pictures = &mut settings.games.pictures;
                let next = pictures.wanted.first().cloned();
                if next.is_none() {
                    pictures.reading = None;
                }
                next
            };
            while let Ok(Some((path, size))) = this.update(cx, next) {
                let (programs, file) = (Arc::clone(&programs), path.clone());
                let picture = cx.background_spawn(async move { programs.picture(&file, size) });
                let picture = picture.await;
                let _ = this.update(cx, |settings, cx| {
                    settings.games.pictures.put((path, size), picture);
                    cx.notify();
                });
            }
        }));
    }

    /// The graphics card has a copy of each, and forgets it here.
    pub(super) fn drop_pictures(&mut self, window: &mut Window) {
        let pictures = std::mem::take(&mut self.games.pictures);
        for picture in pictures.known.into_values().flatten() {
            let _ = window.drop_image(picture);
        }
    }
}
