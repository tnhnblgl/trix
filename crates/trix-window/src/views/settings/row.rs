//! One setting: its name, what it does, and what it is changed with.

use std::path::Path;

use gpui::{
    AccessibleAction, AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight,
    KeyDownEvent, Role, SharedString, Stateful, Window, canvas, div, prelude::*, px,
};

use super::super::choices::{HEIGHT, list_button, path_box, segments, switch};
use super::super::controls::{Button, key_of};
use super::super::icons::{self, icon};
use super::super::prefs::Prefs;
use super::super::slider::{FOLLOWING, SET, Slide, set_to, slider};
use super::super::theme::*;
use super::{DIAGNOSTICS, Settings, Spot, Test};
use crate::model::keys::OnSlider;
use crate::model::settings::{
    Choice, Config, Control, Hotkey, LEVEL, Options, Row, is_on, memory, number, rests, words,
};

/// The controls stand in a column of their own.
const COLUMN: f32 = 260.0;

impl Settings {
    pub(super) fn row(
        &mut self,
        row: &'static Row,
        config: &Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rest = !self.prefs.read(cx).usable() || rests(row.key, config);
        // Until the recorder has said what is set, there is nothing to show.
        let known = !config.is_empty();
        let control = known.then(|| self.control(row, config, rest, window, cx));
        let problem = self.prefs.read(cx).hotkey_problem(row);
        let problem = problem.or_else(|| self.trouble_with(row, cx));
        let words = about(row.name, row.help).children(problem.map(trouble));
        self.frame(row.key, words, column(control.unwrap_or_default()))
    }

    /// What it is about on the left, and what it is changed with at the other end.
    pub(super) fn frame(&self, key: &'static str, words: Div, control: Div) -> Stateful<Div> {
        placed(key, &self.spots[key])
            .flex()
            .items_start()
            .gap(px(32.0))
            .py(px(14.0))
            .child(words)
            .child(control)
    }

    pub(super) fn control(
        &mut self,
        row: &'static Row,
        config: &Config,
        rest: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (key, value) = (row.key, number(config, row.key));
        match row.control {
            Control::Switch => {
                let turn = on_prefs(self, move |prefs, on: bool, _, cx| prefs.set(key, on, cx));
                let switch = switch(key, row.name, is_on(config, key), rest, turn);
                vec![div().h(px(HEIGHT)).flex().items_center().child(switch).into_any_element()]
            }
            Control::Number(range) => {
                let number = self.number(row, range, value, row.name, rest, cx);
                let mut shown = vec![number.into_any_element()];
                if key == "replay_seconds" {
                    let costs = note(memory(config)).id("memory").role(Role::Status);
                    let costs = costs.aria_label(memory(config)).text_color(LIVE_TEXT);
                    shown.push(costs.into_any_element());
                }
                shown
            }
            Control::Level => vec![self.level(row, value, rest, cx).into_any_element()],
            Control::Segments(choices) => self.side_by_side(row, choices, config, rest, cx),
            Control::List(choices) => {
                let options = Options::fixed(choices, words(config, key));
                vec![self.list(row, options, rest, cx).into_any_element()]
            }
            Control::Monitor => {
                let options = Options::monitors(self.prefs.read(cx).monitors(), value);
                let unknown = options.labels.is_empty();
                vec![self.list(row, options, rest || unknown, cx).into_any_element()]
            }
            Control::Microphone => self.microphone(row, config, rest, window, cx),
            Control::Bitrate(range) => {
                let typing = self.typing.as_ref().is_some_and(|typing| typing.row.key == key);
                let options = Options::tiers(value, self.own_bitrate || typing);
                let own = options.chosen == Some(options.values.len() - 1);
                let mut shown = vec![self.list(row, options, rest, cx).into_any_element()];
                if own {
                    let name = "Target bitrate, custom value";
                    let number = self.number(row, range, value, name, rest, cx);
                    shown.push(number.into_any_element());
                }
                shown
            }
            Control::Folder => {
                let folder = words(config, "clip_dir_resolved").to_string();
                let choose = pressed(self, |prefs, window, cx| {
                    prefs.pick_folder(window, cx);
                });
                let reset = pressed(self, |prefs, _, cx| {
                    prefs.set("clip_dir", "", cx);
                });
                let is_own = !words(config, key).is_empty();
                let buttons = [
                    small("choose-folder", "Choose…", rest, choose).named("Choose a clips folder"),
                    small("reset-folder", "Reset", rest || !is_own, reset)
                        .named("Reset the clips folder"),
                ];
                let folder = path_box("folder", folder.clone(), folder, rest);
                vec![folder.into_any_element(), row_of(buttons)]
            }
            Control::Sound => {
                let path = words(config, key).to_string();
                let is_own = !path.is_empty();
                let name = Path::new(&path).file_name().map(|name| name.to_string_lossy());
                let name = match name {
                    Some(name) => name.into_owned(),
                    None => "Trix's built-in sound".to_string(),
                };
                let choose = pressed(self, |prefs, window, cx| {
                    prefs.pick_sound(window, cx);
                });
                let test = pressed(self, |prefs, _, cx| prefs.test_sound(cx));
                let reset = pressed(self, |prefs, _, cx| {
                    prefs.set("clip_sound_path", "", cx);
                });
                let buttons = [
                    small("test-sound", "Test", rest, test).named("Test the clip sound"),
                    small("choose-sound", "Choose…", rest, choose).named("Choose a clip sound"),
                    small("reset-sound", "Reset", rest || !is_own, reset)
                        .named("Reset the clip sound"),
                ];
                let sound = path_box("sound", name, path, rest);
                vec![sound.into_any_element(), row_of(buttons)]
            }
            Control::Hotkey(hotkey) => self.hotkey(row, hotkey, rest, cx),
        }
    }

    fn side_by_side(
        &self,
        row: &'static Row,
        choices: &'static [Choice],
        config: &Config,
        rest: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let options = Options::fixed(choices, words(config, row.key));
        let settings = cx.weak_entity();
        let choose = move |at: usize, _: &mut Window, cx: &mut App| {
            if let Some(choice) = choices.get(at) {
                let _ = settings.update(cx, |settings, cx| settings.set(row.key, choice.value, cx));
            }
        };
        let group = segments(row.key, row.name, &options, rest, choose);
        let chosen = options.chosen.and_then(|at| choices.get(at));
        // What a setting does is not explained once more on the page of a game.
        let explains = chosen.filter(|_| self.games.open().is_none());
        let note = explains.and_then(|choice| choice.note).map(|text| note(text.to_string()));
        let shown = [group.into_any_element()].into_iter();
        shown.chain(note.map(|note| note.into_any_element())).collect()
    }

    pub(super) fn list(
        &self,
        row: &'static Row,
        options: Options,
        rest: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chosen = options.chosen.and_then(|at| options.labels.get(at));
        let chosen = chosen.cloned().unwrap_or_else(|| "Loading…".to_string());
        let menu = self.list.as_ref().filter(|open| open.row.key == row.key);
        let settings = cx.weak_entity();
        let open = move |window: &mut Window, cx: &mut App| {
            let _ = settings.update(cx, |settings, cx| {
                settings.open_list(row, options.clone(), window, cx);
            });
        };
        list_button(row.key, row.name, chosen, menu.map(|open| &open.menu), rest, open)
    }

    /// Loudness: a slider, and its number.
    fn level(&self, row: &'static Row, set: u32, rest: bool, cx: &mut Context<Self>) -> Div {
        let sliding = self.sliding.filter(|(key, _)| *key == row.key);
        let value = sliding.map_or(set, |(_, value)| value);
        let settings = cx.weak_entity();
        let slide = move |what: Slide, cx: &mut App| {
            let _ = settings.update(cx, |settings, cx| settings.slide(row.key, what, cx));
        };
        let settings = cx.weak_entity();
        let put = move |to: f64, cx: &mut App| {
            let to = LEVEL.clamp(to.round() as u32);
            let _ = settings.update(cx, |settings, cx| settings.set(row.key, to, cx));
        };
        let paint = if sliding.is_none() && self.follows(row, cx) { FOLLOWING } else { SET };
        let grip = &self.spots[row.key].grip;
        let slider = slider(row.key, row.name, LEVEL.part(value), paint, grip, slide)
            .aria_numeric_value(value.into())
            .aria_min_numeric_value(LEVEL.least.into())
            .aria_max_numeric_value(LEVEL.most.into())
            .aria_numeric_value_step(1.0)
            .on_a11y_action(AccessibleAction::SetValue, set_to(put))
            .on_key_down(cx.listener(move |settings, event: &KeyDownEvent, _, cx| {
                if let Some(key) = OnSlider::of(key_of(event)) {
                    cx.stop_propagation();
                    let now = settings.current(row, cx);
                    settings.set(row.key, key.apply(now, LEVEL), cx);
                }
            }))
            .tab_stop(!rest)
            .flex_1();
        div()
            .w_full()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(S3))
            .when(rest, |level| level.opacity(0.5))
            .child(slider)
            .child(div().w(px(30.0)).text_right().child(value.to_string()))
    }

    /// Only the number follows the pointer. The recorder hears where it was let
    /// go.
    fn slide(&mut self, key: &'static str, what: Slide, cx: &mut Context<Self>) {
        match what {
            Slide::To(part) if self.prefs.read(cx).usable() => {
                self.sliding = Some((key, LEVEL.at(part)));
                cx.notify();
            }
            Slide::To(_) => {}
            Slide::Done => self.let_go(cx),
        }
    }

    pub(super) fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some((key, value)) = self.sliding.take() {
            self.set(key, value, cx);
            cx.notify();
        }
    }

    fn hotkey(
        &self,
        row: &'static Row,
        hotkey: Hotkey,
        rest: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let field = &self.hotkeys[row.key];
        if !hotkey.tested || field.read(cx).is_waiting() {
            return vec![div().w_full().child(field.clone()).into_any_element()];
        }
        let (label, name) = match self.test {
            Test::Waiting => ("Stop", "Stop testing the clip hotkey"),
            Test::Off | Test::Heard => ("Test", "Test the clip hotkey"),
        };
        let test = Button::new("test-hotkey", label).named(name);
        let test = if rest {
            test
        } else {
            test.on_click(cx.listener(|settings, _, _, cx| {
                let waits = settings.test == Test::Waiting;
                settings.test = if waits { Test::Off } else { Test::Waiting };
                cx.notify();
            }))
        };
        let line = div().w_full().flex().gap(px(S2));
        let line = line.child(div().flex_1().min_w_0().child(field.clone())).child(test);
        let says = match self.test {
            Test::Off => None,
            Test::Waiting => Some("Press the hotkey now…"),
            Test::Heard => Some("Trix received it."),
        };
        let says = says.map(|says| {
            let done = (self.test == Test::Heard).then(|| icon(icons::CHECK, 14.0, ACCENT));
            let line = div().id("heard").role(Role::Status).aria_label(says);
            let line = line.flex().items_center().gap(px(S1)).text_size(px(T_META));
            line.text_color(TEXT).children(done).child(says).into_any_element()
        });
        [line.into_any_element()].into_iter().chain(says).collect()
    }

    /// Not a setting: for whoever wants to report a problem.
    pub(super) fn diagnostics(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let copied = self.copied.is_some();
        let button = Button::new("copy-diagnostics", if copied { "Copied" } else { "Copy" })
            .named("Copy diagnostic info")
            .icon(if copied { icons::CHECK } else { icons::COPY })
            .on_click(cx.listener(|settings, _, _, cx| settings.copy_diagnostics(cx)));
        let words = about(
            "Diagnostic info",
            "Your screens, your graphics cards and how Trix is set up, for a bug report. No \
             folder and no name is in it. It goes to your clipboard and nowhere else.",
        );
        self.frame(DIAGNOSTICS, words, column(vec![button.into_any_element()]))
    }
}

/// The beginning of every row. Where it is has to be known when Tab comes to it.
pub(super) fn placed(name: &str, spot: &Spot) -> Stateful<Div> {
    let name = SharedString::from(format!("row {name}"));
    let bounds = spot.bounds.clone();
    let place = canvas(move |now, _, _| bounds.set(now), |_, _, _, _| ());
    div()
        .id(name.clone())
        .debug_selector(|| name.to_string())
        .track_focus(&spot.focus)
        .relative()
        .child(place.absolute().top_0().left_0().size_full())
}

/// The name of a row, and what there is to know about it.
pub(super) fn about(name: &'static str, help: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(name))
        .child(div().mt(px(2.0)).text_size(px(12.5)).text_color(FAINT).child(help.into()))
}

/// What is wrong with it. Stands below that.
pub(super) fn trouble(problem: String) -> Stateful<Div> {
    div()
        .id("problem")
        .debug_selector(|| "problem".to_string())
        .role(Role::Status)
        .aria_label(problem.clone())
        .mt(px(S1))
        .flex()
        .gap(px(6.0))
        .text_size(px(12.5))
        .text_color(WARNING_TEXT)
        .child(div().pt(px(1.0)).child(icon(icons::ALERT, 14.0, WARNING)))
        .child(div().flex_1().min_w_0().child(problem))
}

pub(super) fn column(control: Vec<AnyElement>) -> Div {
    let column = div().flex_none().w(px(COLUMN)).flex().flex_col().items_end();
    column.gap(px(6.0)).children(control)
}

/// Does something to the settings with whatever a control says.
fn on_prefs<T: 'static>(
    settings: &Settings,
    what: impl Fn(&mut Prefs, T, &mut Window, &mut Context<Prefs>) + 'static,
) -> impl Fn(T, &mut Window, &mut App) + 'static {
    let prefs = settings.prefs.downgrade();
    move |said, window, cx| {
        let _ = prefs.update(cx, |prefs, cx| what(prefs, said, window, cx));
    }
}

/// Does something to the settings when a button is pressed.
fn pressed(
    settings: &Settings,
    what: impl Fn(&mut Prefs, &mut Window, &mut Context<Prefs>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let press = on_prefs(settings, move |prefs, (), window, cx| what(prefs, window, cx));
    move |_, window, cx| press((), window, cx)
}

/// Below a control.
pub(super) fn note(text: String) -> Div {
    div().text_size(px(T_META)).text_color(FAINT).child(text)
}

pub(super) fn small(
    id: impl Into<ElementId>,
    label: &'static str,
    rests: bool,
    press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let button = Button::new(id, label).small();
    if rests { button } else { button.on_click(press) }
}

fn row_of<const N: usize>(buttons: [Button; N]) -> AnyElement {
    div().flex().gap(px(6.0)).children(buttons).into_any_element()
}
