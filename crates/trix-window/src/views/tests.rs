//! The whole window, driven with keys and clicks, against a recorder that exists
//! in memory only. Nothing appears on the screen.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    Bounds, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use serde_json::{Value, json};
use trix_client::daemon::Notice;
use trix_proto::ClipMeta;
use trix_proto::share::{Channel, Stage as Far};

use super::shell::{Shell, Tab, bind_keys};
use crate::dialogs::Pick;
use crate::memory::Memory;
use crate::model::updates;
use crate::stand_in::{
    Cinema, Desk, FOLDER, Picker, Props, Shelf, StandIn, program, sample_games, sample_library,
    sample_shots,
};
use crate::world::World;

pub(super) struct Opened<'a> {
    pub recorder: Arc<StandIn>,
    pub cinema: Cinema,
    pub shelf: Arc<Shelf>,
    pub picker: Picker,
    pub desk: Arc<Desk>,
    pub shell: Entity<Shell>,
    pub cx: &'a mut VisualTestContext,
}

/// A window whose recorder has answered.
pub(super) fn open(cx: &mut TestAppContext, clips: Vec<ClipMeta>) -> Opened<'_> {
    open_with(cx, clips, Memory::default())
}

/// The same with what the window remembers from last time.
pub(super) fn open_with(
    cx: &mut TestAppContext,
    clips: Vec<ClipMeta>,
    memory: Memory,
) -> Opened<'_> {
    open_after(cx, clips, memory, |_, _| {})
}

/// The same after something was done to the recorder, or put on the shelf.
pub(super) fn open_after(
    cx: &mut TestAppContext,
    clips: Vec<ClipMeta>,
    memory: Memory,
    prepare: impl FnOnce(&StandIn, &Props),
) -> Opened<'_> {
    let (recorder, told) = StandIn::new(clips);
    let props = Props::default();
    prepare(&recorder, &props);
    let world = World { memory, ..props.world(&recorder) };
    let window = open_in(cx, world, told, recorder, props);
    window.recorder.connect();
    window.cx.run_until_parked();
    window
}

/// A window that has not heard anything yet.
pub(super) fn open_in(
    cx: &mut TestAppContext,
    world: World,
    told: UnboundedReceiver<Notice>,
    recorder: Arc<StandIn>,
    props: Props,
) -> Opened<'_> {
    cx.update(bind_keys);
    let Props { cinema, shelf, picker, desk } = props;
    let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(world, told, window, cx));
    cx.simulate_resize(size(px(1180.0), px(760.0)));
    // Only the window in front hears that the keyboard went elsewhere.
    cx.update(|window, _| window.activate_window());
    Opened { recorder, cinema, shelf, picker, desk, shell, cx }
}

impl Opened<'_> {
    fn pill(&mut self) -> String {
        let now = self.cx.executor().now();
        self.shell.read_with(self.cx, |shell, _| shell.recorder().pill(now).label)
    }

    /// What the messages in the corner say.
    pub fn said(&mut self) -> Vec<String> {
        self.shell.read_with(self.cx, |shell, _| shell.said())
    }

    /// What the recorder was told to do since the last time this was asked.
    pub fn told(&self) -> Vec<(String, Value)> {
        let mut told = std::mem::take(&mut self.recorder.recorder().told);
        told.retain(|(command, _)| command != "arm");
        told
    }

    pub fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// Presses each of these keys and lets go of it. A button is only clicked by
    /// the latter.
    pub fn keys(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            self.cx.simulate_keystrokes(key);
            let keystroke = Keystroke::parse(key).unwrap();
            self.cx.simulate_event(KeyUpEvent { keystroke });
            self.cx.run_until_parked();
        }
    }

    pub fn write(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    pub fn is_there(&mut self, name: &str) -> bool {
        self.cx.debug_bounds(name.to_string().leak()).is_some()
    }

    /// Where the control with this id is, or the clip with it.
    pub fn place(&mut self, name: &str) -> Bounds<Pixels> {
        let bounds = self.cx.debug_bounds(name.to_string().leak());
        bounds.unwrap_or_else(|| panic!("there is no {name:?}"))
    }

    pub fn click(&mut self, name: &str) {
        let middle = self.place(name).center();
        self.click_at(middle, Modifiers::none());
    }

    pub fn click_at(&mut self, at: Point<Pixels>, held: Modifiers) {
        self.press(at, MouseButton::Left, 1, held);
    }

    pub fn click_twice_at(&mut self, at: Point<Pixels>) {
        self.press(at, MouseButton::Left, 1, Modifiers::none());
        self.press(at, MouseButton::Left, 2, Modifiers::none());
    }

    pub fn right_click_at(&mut self, at: Point<Pixels>) {
        self.press(at, MouseButton::Right, 1, Modifiers::none());
    }

    pub fn point_at(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn press(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        click_count: usize,
        modifiers: Modifiers,
    ) {
        // The pointer comes from somewhere, and what it is on may change by that.
        self.point_at(position);
        let first_mouse = false;
        let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse };
        self.cx.simulate_event(down);
        self.cx.simulate_event(MouseUpEvent { button, position, modifiers, click_count });
        self.cx.run_until_parked();
    }

    /// Notches of the wheel, downwards.
    pub fn wheel(&mut self, at: Point<Pixels>, notches: f32) {
        let delta = ScrollDelta::Lines(point(0.0, -3.0 * notches));
        self.cx.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_pill_follows_the_recorder(cx: &mut TestAppContext) {
    let mut window = open(cx, Vec::new());
    assert_eq!(window.pill(), "Ready");
    window.recorder.disconnect();
    window.cx.run_until_parked();
    assert_ne!(window.pill(), "Ready");
    window.recorder.connect();
    window.cx.run_until_parked();
    assert_eq!(window.pill(), "Ready");
}

/// Whoever comes from a game sees that its own settings are in force. Its name may be as
/// long as it likes.
#[gpui::test]
fn the_pill_names_the_game(cx: &mut TestAppContext) {
    let mut window = open(cx, Vec::new());
    let alone = window.place("recording");
    let play = |window: &mut Opened<'_>, game: Option<&str>| {
        let state = json!({ "state": "ready", "problem": null, "game": game });
        window.recorder.tell("state_changed", state);
        window.cx.run_until_parked();
        window.place("recording")
    };
    let pill = play(&mut window, Some("Counter-Strike 2"));
    assert_eq!(window.pill(), "Ready · Counter-Strike 2");
    assert!(pill.size.width > alone.size.width);
    let widest = play(&mut window, Some(&"A very long name ".repeat(6)));
    assert!(widest.size.width >= pill.size.width && widest.right() == alone.right());
    assert!(widest.left() > window.place("Settings").right(), "{widest:?}");
    assert_eq!(play(&mut window, None), alone);
}

#[gpui::test]
fn a_clip_says_which_game_it_is_from(cx: &mut TestAppContext) {
    let mut clips = sample_library();
    clips[1].game = Some("Counter-Strike 2".to_string());
    let mut window = open(cx, clips);
    window.cx.simulate_accessibility_activation();
    let says = |window: &mut Opened<'_>| {
        let nodes = what_is_told(window);
        nodes.iter().any(|node| node["label"] == "Game: Counter-Strike 2")
    };
    window.keys("enter");
    assert!(!says(&mut window));
    window.keys("escape right enter");
    assert!(says(&mut window));
}

#[gpui::test]
fn the_tabs_lead_from_one_screen_to_the_next(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let latest = window.recorder.recorder().clips[0].id.clone();
    assert!(window.is_there(&latest));
    window.click("Shots");
    assert_eq!(window.shell.read_with(window.cx, |shell, _| shell.tab()), Tab::Shots);
    assert!(!window.is_there(&latest));
    window.click("Clips");
    assert!(window.is_there(&latest));
}

#[gpui::test]
fn what_the_recorder_could_not_do_stands_in_the_corner_for_a_while(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.recorder.tell("error", json!({ "cmd": "clip", "error": "disk full" }));
    window.cx.run_until_parked();
    let said = window.said();
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("disk full"), "{said:?}");
    window.wait(Duration::from_secs(5));
    assert_eq!(window.said().len(), 1);
    window.wait(Duration::from_secs(2));
    assert!(window.said().is_empty());
}

/// What a screen reader is told about the window.
pub(super) fn what_is_told(window: &mut Opened<'_>) -> Vec<Value> {
    window.cx.run_until_parked();
    let tree = window.cx.update(|window, _| window.debug_a11y_tree_json()).unwrap();
    let tree: Value = serde_json::from_str(&tree).unwrap();
    let nodes = tree["nodes"].as_object().unwrap().values();
    nodes.map(|node| node["aria"].clone()).collect()
}

fn can(node: &Value, action: &str) -> bool {
    node["on_action"].as_array().is_some_and(|all| all.iter().any(|one| one == action))
}

/// To something that says whether it is selected, Windows offers a screen reader no way
/// to press it, unless it is one of several to choose from.
fn can_be_pressed(node: &Value) -> bool {
    let one_of_several = ["ListBoxOption", "ListItem", "Tab"].map(Value::from);
    node["selected"].is_null() || one_of_several.contains(&node["role"])
}

/// Everything that can be clicked has a name of its own, and is clicked where it is and
/// not where it was: see `in_sight`.
#[gpui::test]
fn a_screen_reader_can_press_what_it_reads(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, props| {
        let mut recorder = recorder.recorder();
        recorder.shots = sample_shots();
        recorder.games = sample_games();
        recorder.share.channel = Some(Channel { name: "Trix clips".to_string() });
        *props.desk.open.lock().unwrap() = vec![program("Fortnite.exe", "Fortnite")];
    });
    window.cx.simulate_accessibility_activation();
    // Beside a picture that cannot be shown it stands twice, and does the same.
    let twice = "Show in folder";
    let titles: Vec<String> =
        window.recorder.recorder().clips.iter().map(|clip| clip.title.clone()).collect();
    let check = |window: &mut Opened<'_>, screen: &str, least: usize| {
        let mut names = HashSet::new();
        for node in what_is_told(window) {
            let of_every_window = ["Minimize", "Maximize", "Close"].map(Value::from);
            let other = node["role"] == "ListBox" || of_every_window.contains(&node["label"]);
            if can(&node, "Click") && !other {
                let name = node["label"].as_str().unwrap_or_default();
                assert!(!name.is_empty() && can(&node, "ScrollIntoView"), "{screen}: {node}");
                assert!(can_be_pressed(&node), "{screen}: {node}");
                // Two clips may have the same title.
                let is_own = names.insert((node["role"].to_string(), name.to_string()))
                    || name == twice
                    || titles.iter().any(|title| name.ends_with(title));
                assert!(is_own, "{screen}: twice {node}");
            }
        }
        assert!(names.len() >= least, "{screen}: {names:?}");
    };
    check(&mut window, "the clips", 30);
    window.keys("right menu");
    check(&mut window, "a menu", 35);
    window.keys("escape enter");
    check(&mut window, "a clip", 15);
    window.keys("delete");
    check(&mut window, "a question", 12);
    window.keys("escape right");
    window.click("share");
    check(&mut window, "a clip that is too large", 13);
    window.click("Trim it");
    check(&mut window, "the part to send", 11);
    window.click("send-part");
    check(&mut window, "a clip on its way", 11);
    let id = window.id(1);
    window.recorder.arrives(&id);
    window.cx.run_until_parked();
    check(&mut window, "a clip on Discord", 18);
    window.click("share");
    window.click("Shrink to fit");
    window.recorder.gets_to(&id, Far::Failed { why: "No.".to_string() });
    window.cx.run_until_parked();
    check(&mut window, "a clip that was not sent", 12);
    window.click("Shots");
    check(&mut window, "the screenshots", 40);
    window.keys("right enter");
    check(&mut window, "a screenshot", 9);
    window.click("Settings");
    check(&mut window, "the settings", 54);
    window.click("capture_method");
    check(&mut window, "a list", 57);
    let settings = what_is_told(&mut window);
    let list = settings.iter().find(|node| node["label"] == "Capture method").unwrap();
    assert!(can(list, "Expand") && can(list, "Collapse"), "{list}");
    window.keys("escape");
    window.click("to-games");
    window.click("add-game");
    check(&mut window, "the programs", 56);
    window.keys("escape");
    window.click("game cs2.exe");
    check(&mut window, "a game", 30);
}

/// What is no control is read out all the same: see `read_out`.
#[gpui::test]
fn a_screen_reader_reads_the_words_between_the_controls(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().shots = sample_shots();
        recorder.recorder().games = sample_games();
    });
    window.cx.simulate_accessibility_activation();
    let read = |window: &mut Opened<'_>| -> Vec<String> {
        let nodes = what_is_told(window).into_iter().filter(|node| node["role"] == "Label");
        let mut words: Vec<_> =
            nodes.map(|node| node["value"].as_str().unwrap_or_default().to_string()).collect();
        words.sort();
        words
    };
    window.keys("right right enter");
    let trim = "In 0:00.0 · Out 0:14.3 · 0:14.3 selected";
    assert_eq!(read(&mut window), ["Clip 2 of 21", trim]);
    window.click("Shots");
    window.keys("right enter");
    assert_eq!(read(&mut window), ["Screenshot 1 of 17"]);
    window.click("Settings");
    assert_eq!(read(&mut window), [FOLDER, "Trix's built-in sound"]);
    window.click("to-games");
    window.click("game cs2.exe");
    assert_eq!(read(&mut window), ["cs2.exe"]);
}

#[gpui::test]
fn it_can_go_through_the_first_run_as_well(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    window.cx.simulate_accessibility_activation();
    for _ in 0..3 {
        let nodes = what_is_told(&mut window);
        let pressed: Vec<_> = nodes.iter().filter(|node| can(node, "Click")).collect();
        assert!(pressed.iter().all(|node| node["label"].is_string()), "{pressed:?}");
        window.click("step-on");
    }
}

// The first run.

/// A window whose recorder has never been set up.
fn open_first(cx: &mut TestAppContext) -> Opened<'_> {
    open_after(cx, Vec::new(), Memory::default(), |recorder, _| {
        let mut recorder = recorder.recorder();
        recorder.set_up = false;
        recorder.state = "idle";
    })
}

/// Everything the recorder was told, whether to record as well.
fn all_told(window: &Opened<'_>) -> Vec<String> {
    let told = std::mem::take(&mut window.recorder.recorder().told);
    told.into_iter().map(|(command, _)| command).collect()
}

#[gpui::test]
fn the_first_run_asks_three_things_and_then_records(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    assert!(window.is_there("screens"));
    assert!(!window.is_there("Settings") && !window.is_there("recording"));
    assert!(all_told(&window).is_empty(), "nothing is recorded before the end");

    window.click("Display 2 · right · 2560×1440");
    window.click("step-on");
    assert!(window.is_there("clip_hotkey"));
    window.click("step-on");
    assert!(window.is_there("choose-folder"));
    assert!(window.recorder.recorder().told.is_empty());
    window.click("step-on");
    let told = std::mem::take(&mut window.recorder.recorder().told);
    let saved = json!({
        "values": { "monitor_index": 1, "clip_hotkey": "alt+f10" },
        "restart": true,
    });
    assert_eq!(told, [("config.set".to_string(), saved), ("arm".to_string(), json!({}))]);
    assert!(window.is_there("headline") && window.is_there("Settings"));
    assert_eq!(window.pill(), "Ready");
}

#[gpui::test]
fn the_first_run_can_be_done_with_the_keys(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    // Backwards from the button that goes on, to the screens.
    window.keys("shift-tab down");
    window.keys("tab enter enter");
    assert!(window.is_there("choose-folder"));
    window.keys("shift-tab enter");
    assert!(window.is_there("clip_hotkey"), "back");
    window.keys("enter enter");
    let told = std::mem::take(&mut window.recorder.recorder().told);
    assert_eq!(told[0].1["values"]["monitor_index"], json!(1));
    assert!(window.is_there("headline"));
}

#[gpui::test]
fn the_first_run_hears_the_hotkey(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    window.click("step-on");
    // Another one is wanted. It is saved at once, or nobody would know whether it
    // gets through.
    window.click("clip_hotkey");
    window.keys("ctrl-f9");
    let told = std::mem::take(&mut window.recorder.recorder().told);
    assert_eq!(told[0].1["values"], json!({ "clip_hotkey": "ctrl+f9" }));
    assert!(window.is_there("step-on"), "that is not the end of it");
    window.recorder.tell("hotkey_pressed", json!({}));
    window.cx.run_until_parked();
    window.click("step-on");
    window.click("step-back");
    assert!(window.is_there("clip_hotkey"));
}

#[gpui::test]
fn a_hotkey_that_is_taken_is_said_once(cx: &mut TestAppContext) {
    let mut window = open_after(cx, Vec::new(), Memory::default(), |recorder, _| {
        let mut recorder = recorder.recorder();
        recorder.set_up = false;
        recorder.state = "idle";
        recorder.bound = false;
    });
    window.click("step-on");
    window.click("clip_hotkey");
    window.keys("ctrl-f9");
    assert!(window.said().is_empty(), "it stands below the keys");
}

#[gpui::test]
fn the_first_run_ends_only_when_it_is_saved(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    window.click("step-on");
    window.click("step-on");
    *window.picker.answer.borrow_mut() = Some(r"D:\Clips".to_string());
    window.click("choose-folder");
    assert_eq!(window.picker.asked.take(), [Pick::ClipsFolder(FOLDER.into())]);
    assert_eq!(all_told(&window), ["config.set"]);

    window.recorder.recorder().refuses = Some("access denied");
    window.click("step-on");
    assert_eq!(window.said(), ["access denied"]);
    assert_eq!(all_told(&window), ["config.set"]);
    assert!(window.is_there("step-on"));
    window.recorder.recorder().refuses = None;
    window.click("step-on");
    assert_eq!(all_told(&window), ["config.set", "arm"]);
    assert!(!window.is_there("step-on"));
}

#[gpui::test]
fn the_first_run_waits_for_a_recorder_that_went_away(cx: &mut TestAppContext) {
    let mut window = open_first(cx);
    window.click("step-on");
    window.recorder.disconnect();
    window.cx.run_until_parked();
    window.recorder.connect();
    window.cx.run_until_parked();
    assert!(window.is_there("clip_hotkey"), "it is still on the second step");
    window.click("step-on");
    window.click("step-on");
    assert!(window.is_there("headline"));
}

// A newer Trix.

fn open_with_newer(cx: &mut TestAppContext) -> Opened<'_> {
    open_after(cx, sample_library(), Memory::default(), |_, props| {
        *props.shelf.newest.lock().unwrap() = Some(updates::sample("2.1.0"));
    })
}

#[gpui::test]
fn a_newer_trix_is_offered_and_nothing_more(cx: &mut TestAppContext) {
    let mut window = open_with_newer(cx);
    assert!(window.is_there("install") && window.said().is_empty());
    window.click("notes");
    let pages = window.shelf.pages.lock().unwrap().clone();
    assert!(pages.len() == 1 && pages[0].ends_with("v2.1.0"), "{pages:?}");
}

#[gpui::test]
fn nobody_looks_for_one_who_does_not_want_to(cx: &mut TestAppContext) {
    let window = open_after(cx, Vec::new(), Memory::default(), |recorder, _| {
        recorder.recorder().config.insert("check_for_updates".to_string(), json!(false));
    });
    assert_eq!(*window.shelf.looks.lock().unwrap(), 0);
}

#[gpui::test]
fn the_window_closes_for_the_newer_one(cx: &mut TestAppContext) {
    let mut window = open_with_newer(cx);
    let windows = |window: &mut Opened<'_>| window.cx.update(|_, cx| cx.windows().len());
    assert_eq!(windows(&mut window), 1);
    let install = window.place("install").center();
    // The window is gone after that, and nothing more can be asked of it.
    window.cx.simulate_click(install, Modifiers::none());
    let left = window.cx.cx.update(|cx| cx.windows().len());
    assert_eq!(left, 0);
}

#[gpui::test]
fn an_update_that_fails_can_be_done_by_hand(cx: &mut TestAppContext) {
    let mut window = open_with_newer(cx);
    *window.shelf.closed.lock().unwrap() = Some("The download was damaged.".to_string());
    window.click("install");
    assert!(window.is_there("again") && !window.is_there("install"));
    window.click("by-hand");
    assert_eq!(window.shelf.pages.lock().unwrap().len(), 1);
    window.click("again");
    assert!(window.is_there("again"));
    assert_eq!(window.pill(), "Ready", "the recorder has nothing to do with it");
}
