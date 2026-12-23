//! The Settings page: everything that can be set, one section below the other,
//! with a list of the sections beside it.
//!
//! What there is to set is listed in `model::settings`, and what it is set to is
//! known by [`Prefs`]. Here is where it stands, and what is open: one list, one
//! number that is being typed, one slider that is being dragged. The other files
//! in this folder draw a row with its control.
//!
//! A game has a page of its own, which takes the place of all sections. Its rows are
//! the same ones: see `games`.

mod games;
mod microphone;
mod number;
mod row;
mod sharing;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, IntoElement,
    KeyDownEvent, Pixels, Render, Role, ScrollHandle, Stateful, Task, Window, canvas, div, point,
    prelude::*, px, relative,
};
use serde_json::Value;
use trix_client::update::current_version;
use trix_proto::Event;

use super::controls::{control, key_of};
use super::discord::Discord;
use super::hotkey_field::HotkeyField;
use super::in_sight::scrolls;
use super::menu::{Item, Menu, MenuEvent};
use super::prefs::Prefs;
use super::scrollbar::{self, scrollbar};
use super::slider;
use super::text_field::TextField;
use super::theme::*;
use super::updating::Updating;
use crate::model::settings::{Config, Control, Options, ROWS, Range, Row, Section};
use crate::model::sharing::Sharing;
use crate::world::World;
use games::Games;
use microphone::Ear;

/// One notch of the wheel scrolls three lines of this height.
const WHEEL_LINE: f32 = 34.0;

const SIDE: f32 = 32.0;
const TOP: f32 = 28.0;
/// Between two sections.
const GAP: f32 = 18.0;
/// On a wide screen the control should not be a day's journey from its name.
const WIDEST: f32 = 980.0;

// What is none of the settings and has to be in sight as well once the keyboard is on it:
// the last row of "Trix", the first one of "Games", the upper end of a game's page, and
// both rows of "Sharing".
const DIAGNOSTICS: &str = "diagnostics";
const GAMES: &str = "games";
const HEAD: &str = "head";
const CHANNEL: &str = "discord";
const BOOST: &str = "boost_level";

pub struct Settings {
    world: World,
    prefs: Entity<Prefs>,
    updating: Entity<Updating>,
    discord: Entity<Discord>,
    /// It is what the window shows.
    open: bool,
    /// Something is being recorded, so the microphone is open.
    recording: bool,
    scroll: ScrollHandle,
    grip: scrollbar::Grip,
    /// The section that was clicked, and how far the page was scrolled by that. A
    /// short one at the end never gets to the top.
    went_to: Option<(Section, f32)>,
    /// Where to go once the sections are drawn again. Until then nobody knows where
    /// that is.
    going: Option<Going>,
    games: Games,
    spots: HashMap<&'static str, Spot>,
    list: Option<OpenList>,
    typing: Option<Typing>,
    /// "Custom…" was chosen. The number stays open, also if it is one that has a
    /// name.
    own_bitrate: bool,
    sliding: Option<(&'static str, u32)>,
    hotkeys: HashMap<&'static str, Entity<HotkeyField>>,
    /// The address of a channel is being typed.
    address: Option<Entity<TextField>>,
    test: Test,
    ear: Ear,
    /// "Copied" is shown until this is over.
    copied: Option<Task<()>>,
}

/// What has to be known about a row between two frames.
struct Spot {
    /// Of the row itself. Whatever it is changed with is inside.
    focus: FocusHandle,
    /// Of the one control the keyboard is brought to: a number between its two
    /// buttons, or a button.
    control: FocusHandle,
    grip: slider::Grip,
    /// Where it was drawn last.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Spot {
    fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            control: cx.focus_handle().tab_stop(true),
            grip: slider::Grip::default(),
            bounds: Rc::default(),
        }
    }
}

/// From a game's page.
enum Going {
    /// The keyboard comes along, or not.
    To(Section, bool),
    /// Back to the row of the game with this program.
    Back(String),
}

struct OpenList {
    row: &'static Row,
    menu: Entity<Menu>,
    values: Vec<Option<Value>>,
}

struct Typing {
    row: &'static Row,
    range: Range,
    field: Entity<TextField>,
}

/// Whether the clip hotkey gets through.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Test {
    #[default]
    Off,
    Waiting,
    Heard,
}

impl Settings {
    pub fn new(
        world: World,
        prefs: Entity<Prefs>,
        updating: Entity<Updating>,
        discord: Entity<Discord>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&prefs, window, |settings, _, window, cx| {
            settings.look_after_the_page(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe(&updating, |_, _, cx| cx.notify()).detach();
        cx.observe(&discord, |_, _, cx| cx.notify()).detach();
        // Nobody sees the level of a minimised window. Once it is back, it is
        // listened to again.
        cx.observe_window_visibility(window, |settings, _, window, cx| settings.listen(window, cx))
            .detach();
        let others = [DIAGNOSTICS, GAMES, HEAD, CHANNEL, BOOST];
        let keys = ROWS.iter().map(|row| row.key).chain(others);
        let spots = keys.map(|key| (key, Spot::new(cx))).collect();
        let hotkeys = ROWS.iter().filter(|row| matches!(row.control, Control::Hotkey(_)));
        let hotkeys = hotkeys.map(|row| {
            let (prefs, keyboard) = (prefs.clone(), world.keyboard.clone());
            (row.key, cx.new(|cx| HotkeyField::new(prefs, keyboard, row, window, cx)))
        });
        let hotkeys = hotkeys.collect();
        Self {
            world,
            prefs,
            updating,
            discord,
            open: false,
            recording: false,
            scroll: ScrollHandle::new(),
            grip: scrollbar::Grip::default(),
            went_to: None,
            going: None,
            games: Games::default(),
            spots,
            list: None,
            typing: None,
            own_bitrate: false,
            sliding: None,
            hotkeys,
            address: None,
            test: Test::Off,
            ear: Ear::default(),
            copied: None,
        }
    }

    #[cfg(test)]
    pub fn height_of(&self, row: &str) -> Pixels {
        self.spots[row].bounds.get().size.height
    }

    // What happens.

    /// It comes on the screen.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.ear.forget();
        self.prefs.update(cx, |prefs, cx| prefs.opened(cx));
        cx.notify();
    }

    /// Something else is on the screen now.
    pub fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.open) {
            self.put_away(window, cx);
            self.drop_pictures(window);
        }
    }

    /// What is on the page goes, and with it whatever was open or under way there.
    fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever goes elsewhere has meant what they did.
        self.let_go(cx);
        if let Some(range) = self.typing.as_ref().map(|typing| typing.range) {
            self.finish_typing(range, true, |value| value, window, cx);
        }
        self.finish_renaming(true, window, cx);
        self.close_address(window, cx);
        self.discord.update(cx, |discord, cx| discord.change(Sharing::forget_refusal, cx));
        self.ear.stop();
        self.close_list(window, cx);
        self.stop_looking();
        (self.own_bitrate, self.test) = (false, Test::Off);
        for field in self.hotkeys.values() {
            field.update(cx, |field, cx| field.stop(cx));
        }
    }

    pub fn event(&mut self, event: &Event, cx: &mut Context<Self>) {
        if event.event != "hotkey_pressed" {
            return;
        }
        // Windows gives a hotkey to the recorder and to nobody else. So this is
        // all that is ever heard here of the one that is set already.
        for field in self.hotkeys.values() {
            field.update(cx, |field, cx| field.stop(cx));
        }
        if self.test == Test::Waiting {
            self.test = Test::Heard;
            cx.notify();
        }
    }

    pub fn set_recording(&mut self, is: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.recording, is) != is {
            self.ear.forget();
            cx.notify();
        }
    }

    /// What the rows show.
    fn shown(&self, cx: &App) -> Config {
        let usual = self.prefs.read(cx).shown();
        match self.game(cx) {
            Some(game) => crate::model::games::in_force(&usual, &game),
            None => usual,
        }
    }

    /// Changes what the rows show: for one game while its page is open, for everything
    /// otherwise.
    fn set(&mut self, key: &str, value: impl Into<Value>, cx: &mut Context<Self>) {
        let value = value.into();
        let Some(exe) = self.games.open().map(str::to_string) else {
            return self.prefs.update(cx, |prefs, cx| prefs.set(key, value, cx));
        };
        // Whoever only looks at a number and leaves it as it is has not given the game
        // one of its own.
        if self.shown(cx).get(key) != Some(&value) {
            self.prefs.update(cx, |prefs, cx| prefs.set_of_game(&exe, key, Some(value), cx));
        }
    }

    /// Has the user choose from a list.
    fn open_list(
        &mut self,
        row: &'static Row,
        options: Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = options.labels.into_iter().map(Item::new).collect();
        let menu = cx.new(|cx| Menu::list(row.name, items, options.chosen, window, cx));
        cx.subscribe_in(&menu, window, |settings, menu, event, window, cx| {
            let Some(open) = settings.list.take_if(|open| open.menu == *menu) else { return };
            if let MenuEvent::Chosen(at) = event
                && let Some(value) = open.values.get(*at)
            {
                settings.choose(open.row, value.clone(), window, cx);
            }
            cx.notify();
        })
        .detach();
        self.list = Some(OpenList { row, menu, values: options.values });
        cx.notify();
    }

    fn choose(
        &mut self,
        row: &'static Row,
        value: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Without a value it is one of one's own, and that is typed.
        if let Control::Bitrate(range) = row.control {
            self.own_bitrate = value.is_none();
            if value.is_none() {
                self.start_typing(row, range, None, window, cx);
            }
        }
        if let Some(value) = value {
            self.set(row.key, value, cx);
        }
    }

    /// It would stay where it is while the page moves away from under it.
    fn close_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = [self.list.take().map(|open| open.menu), self.games.take_menu()];
        for menu in open.into_iter().flatten() {
            menu.update(cx, |menu, cx| menu.leave(window, cx));
            cx.notify();
        }
    }

    // Where everything is.

    /// Of whatever is on the page now.
    fn scroll(&self) -> &ScrollHandle {
        self.games.scroll().unwrap_or(&self.scroll)
    }

    fn scrolled(&self) -> f32 {
        f32::from(-self.scroll().offset().y)
    }

    fn scroll_to(&mut self, to: f32, cx: &mut Context<Self>) {
        let to = to.clamp(0.0, f32::from(self.scroll().max_offset().y));
        self.scroll().set_offset(point(px(0.0), px(-to)));
        cx.notify();
    }

    fn show_spot(&mut self, row: Bounds<Pixels>, cx: &mut Context<Self>) {
        let view = self.scroll().bounds();
        let above = f32::from(view.top() - row.top()) + S4;
        let below = f32::from(row.bottom() - view.bottom()) + S4;
        if above > 0.0 {
            self.scroll_to(self.scrolled() - above, cx);
        } else if below > 0.0 {
            self.scroll_to(self.scrolled() + below, cx);
        }
    }

    /// How far down a section begins.
    fn top_of(&self, section: Section) -> Option<f32> {
        let bounds = self.scroll.bounds_for_item(section as usize)?;
        Some(f32::from(bounds.top() - self.scroll.bounds().top()) - TOP)
    }

    /// The section that is being looked at.
    fn here(&self) -> Section {
        if self.games.open().is_some() {
            return Section::Games;
        }
        let scrolled = self.scrolled();
        if let Some((section, at)) = self.went_to
            && (scrolled - at).abs() < 1.0
        {
            return section;
        }
        let [first, .., last] = Section::ALL;
        let most = f32::from(self.scroll.max_offset().y);
        if most >= 1.0 && scrolled >= most - 1.0 {
            return last;
        }
        // One whose heading has come close to the top.
        let begun =
            |section: &Section| self.top_of(*section).is_some_and(|at| at <= scrolled + 60.0);
        Section::ALL.into_iter().rev().find(begun).unwrap_or(first)
    }

    /// Whoever comes `by_key` goes on from there.
    fn go_to(
        &mut self,
        section: Section,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.games.open().is_some() {
            self.close_game(window, cx);
            self.going = Some(Going::To(section, by_key));
            return;
        }
        let Some(top) = self.top_of(section) else { return };
        self.scroll_to(top, cx);
        self.went_to = Some((section, self.scrolled()));
        if by_key {
            let other = if section == Section::Sharing { CHANNEL } else { GAMES };
            let first = section.rows().next().map_or(other, |row| row.key);
            window.focus(&self.spots[first].focus, cx);
        }
    }

    /// The sections are drawn again after a game had the page.
    fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.going.take() {
            Some(Going::To(section, by_key)) => self.go_to(section, by_key, window, cx),
            Some(Going::Back(exe)) => {
                if let Some(bounds) = self.games.place_of(&exe) {
                    self.show_spot(bounds, cx);
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// From the page of a game back to all sections.
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_game(window, cx);
    }

    /// Something is wrong with the screen that is recorded, and here one chooses
    /// another. It is one of the first settings.
    pub fn show_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_game(window, cx);
        (self.going, self.went_to) = (None, None);
        self.scroll_to(0.0, cx);
        window.focus(&self.spots["monitor_index"].focus, cx);
    }

    /// Tab went somewhere: that has to be seen.
    pub fn tabbed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = |spot: &&Spot| spot.focus.contains_focused(window, cx);
        let spot = self.spots.values().chain(self.games.spots()).find(here);
        if let Some(bounds) = spot.map(|spot| spot.bounds.get()) {
            self.show_spot(bounds, cx);
        }
    }

    /// A key no control wanted moves the page.
    pub fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = key_of(event);
        if key.ctrl || key.alt || key.shift || key.win {
            return;
        }
        let view = f32::from(self.scroll().bounds().size.height);
        let to = match key.name {
            "escape" | "backspace" if self.games.open().is_some() => {
                cx.stop_propagation();
                return self.close_game(window, cx);
            }
            "up" => self.scrolled() - WHEEL_LINE,
            "down" => self.scrolled() + WHEEL_LINE,
            "pageup" => self.scrolled() - view * 0.9,
            "pagedown" => self.scrolled() + view * 0.9,
            "home" => 0.0,
            "end" => f32::MAX,
            _ => return,
        };
        cx.stop_propagation();
        self.scroll_to(to, cx);
    }

    /// For a bug report.
    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        const SHOWN: Duration = Duration::from_secs(2);
        let copying = super::diagnostics::copy(self.world.link.clone(), cx);
        self.copied = Some(cx.spawn(async move |this, cx| {
            copying.await;
            let _ = this.update(cx, |_, cx| cx.notify());
            cx.background_executor().timer(SHOWN).await;
            let _ = this.update(cx, |settings, cx| {
                settings.copied = None;
                cx.notify();
            });
        }));
    }

    // What there is to see.

    fn sections(&self, cx: &mut Context<Self>) -> Div {
        let here = self.here();
        let title = div()
            .id("title")
            .debug_selector(|| "title".to_string())
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Settings")
            .mb(px(14.0))
            .font_family(display_font())
            .text_size(px(26.0))
            .line_height(relative(1.2))
            .font_weight(HEAVY)
            .child("Settings");
        let link = |section: Section| {
            let open = section == here;
            control(name_of_link(section), Role::Link, section.name())
                // Not `aria_selected`: a screen reader cannot press a link that has it.
                .when(open, |link| link.aria_description("You are here"))
                .px(px(S3))
                .py(px(S2))
                .rounded(px(RADIUS_CONTROL))
                .map(|link| {
                    if open {
                        link.bg(WASH).font_weight(gpui::FontWeight::SEMIBOLD)
                    } else {
                        link.text_color(DIM).hover(|style| style.text_color(TEXT).bg(WASH_HOVER))
                    }
                })
                .on_click(cx.listener(move |settings, event: &ClickEvent, window, cx| {
                    settings.go_to(section, event.is_keyboard(), window, cx);
                }))
                .child(section.name())
        };
        div()
            .flex_none()
            .w(px(180.0))
            .pt(px(TOP))
            .pb(px(S6))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(title)
            .children(Section::ALL.map(link))
            .child(div().flex_1())
            .child(self.version(cx))
    }

    /// Which Trix this is, and whether there is a newer one.
    fn version(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let updating = self.updating.read(cx);
        let standing = updating.standing();
        let version = format!("Trix {}", current_version());
        // It stays a button while Trix is looking, so that whoever just pressed it with the
        // keyboard is still on it when the answer comes.
        let check = control("check-now", Role::Button, "Check for updates now")
            .text_color(TEXT)
            .rounded(px(S1))
            .map(|check| {
                if updating.can_look() {
                    check.hover(|style| style.text_color(ACCENT_HOVER))
                } else {
                    check.opacity(0.5).cursor_default()
                }
            })
            .on_click(cx.listener(|settings, _, _, cx| {
                settings.updating.update(cx, |updating, cx| updating.check_now(cx));
            }))
            .child("Check now");
        let known = (!standing.is_empty()).then(|| div().child(standing.clone()));
        div()
            .id("version")
            .debug_selector(|| "version".to_string())
            .role(Role::Status)
            .aria_label(format!("{version}. {standing}"))
            .px(px(14.0))
            .py(px(S3))
            .rounded(px(S3))
            .bg(SURFACE)
            .text_size(px(12.5))
            .text_color(DIM)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.0))
            .child(div().text_color(TEXT).child(version))
            .children(known)
            .child(check)
    }

    fn section(
        &mut self,
        section: Section,
        config: &Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let heading = div()
            .id(section.name())
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(section.name())
            .mb(px(10.0))
            .text_size(px(15.0))
            .font_weight(HEAVY)
            .child(section.name());
        let mut rows: Vec<_> = section
            .rows()
            .map(|row| self.row(row, config, window, cx).into_any_element())
            .collect();
        match section {
            Section::Games => rows = self.list_of_games(window, cx),
            Section::Sharing => rows = self.sharing(cx),
            Section::Trix => rows.push(self.diagnostics(cx).into_any_element()),
            _ => {}
        }
        div()
            .flex_none()
            .max_w(px(WIDEST))
            .line_height(relative(LINE_HEIGHT))
            .child(heading)
            .child(panel(rows))
    }

    /// All sections, one below the other.
    fn everything(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let config = self.prefs.read(cx).shown();
        let sections = Section::ALL.map(|section| self.section(section, &config, window, cx));
        let page = self.scrolling("settings", TOP, cx).flex().flex_col().gap(px(GAP));
        // What is about to jump elsewhere is not shown before it has.
        let jumps = matches!(self.going, Some(Going::To(..)));
        let page = page.children(sections).when(jumps, |page| page.invisible());
        let arrive = self.going.is_some().then(|| {
            let settings = cx.weak_entity();
            let drawn = move |_, window: &mut Window, cx: &mut App| {
                // Not now: the window is being drawn.
                window.defer(cx, move |window, cx| {
                    let _ = settings.update(cx, |settings, cx| settings.arrive(window, cx));
                });
            };
            canvas(drawn, |_, (), _, _| ()).absolute().size_0()
        });
        div().child(scrolls("settings", &self.scroll, 0.0, page)).children(arrive)
    }

    /// What the page consists of, for as long as it is this.
    fn scrolling(&self, id: &'static str, top: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(self.scroll())
            .line_height(px(WHEEL_LINE))
            .on_scroll(cx.listener(|settings, _, window, cx| {
                settings.close_list(window, cx);
                // Which section this is may have changed by it.
                cx.notify();
            }))
            .pt(px(top))
            .pb(px(40.0))
            .pr(px(SIDE))
    }
}

/// Rows that belong together, with a line between them.
fn panel(rows: Vec<AnyElement>) -> Div {
    let last = rows.len().saturating_sub(1);
    let rows = rows.into_iter().enumerate().map(|(at, row)| {
        let line = (at < last).then(|| div().h(px(1.0)).bg(WHITE.at(0x0D)));
        div().child(row).children(line)
    });
    div().rounded(px(RADIUS_LARGE)).bg(SURFACE).px(px(20.0)).children(rows)
}

/// The heading has the name itself.
fn name_of_link(section: Section) -> &'static str {
    match section {
        Section::Capture => "to-capture",
        Section::Audio => "to-audio",
        Section::Quality => "to-quality",
        Section::Games => "to-games",
        Section::Clips => "to-clips",
        Section::Sharing => "to-sharing",
        Section::Trix => "to-trix",
        Section::Updates => "to-updates",
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.listen(window, cx);
        let page = match self.game(cx) {
            Some(game) => self.page_of(&game, window, cx),
            None => self.everything(window, cx),
        };
        self.read_pictures(cx);
        let page = page.relative().flex_1().min_w_0().h_full();
        div()
            .id("screen")
            .role(Role::TabPanel)
            .aria_label("Settings")
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(40.0))
            .pl(px(SIDE))
            .child(self.sections(cx))
            .child(page.child(scrollbar(self.scroll(), &self.grip)))
    }
}
