//! What clicks and keys do with the games on the Settings page.

use std::time::Duration;

use gpui::{TestAppContext, point, px, size};
use serde_json::{Value, json};

use super::super::super::shell::Tab;
use super::super::super::tests::{Opened, open_after, what_is_told};
use super::super::Settings;
use crate::dialogs::Pick;
use crate::memory::Memory;
use crate::model::settings::Section;
use crate::stand_in::{program, sample_games};

const FORTNITE: &str = "FortniteClient-Win64-Shipping.exe";

impl Opened<'_> {
    /// The game that has the page.
    fn game(&mut self) -> Option<String> {
        self.settings(|page| page.games.open().map(str::to_string))
    }

    /// What the rows show, of a game or of everything.
    fn stands_at(&mut self, key: &str) -> Value {
        self.shell.read_with(self.cx, |shell, cx| {
            shell.settings().read(cx).shown(cx).get(key).cloned().unwrap_or_default()
        })
    }

    /// The games the recorder was told to put on its list since the last time this was
    /// asked. It must not have been told anything else.
    fn set(&mut self) -> Vec<Value> {
        let told = self.told().into_iter();
        let games = told.map(|(command, mut arguments)| {
            assert_eq!(command, "games.set", "{arguments}");
            arguments["game"].take()
        });
        games.collect()
    }

    /// The same for one game, of which only what it has of its own has changed.
    fn own(&mut self) -> Value {
        let mut games = self.set();
        let game = games.pop().unwrap_or_default();
        assert!(games.is_empty() && !game.is_null(), "{games:?} and {game}");
        game["settings"].clone()
    }

    fn listed(&mut self) -> Vec<String> {
        self.recorder.recorder().games.iter().map(|game| game.exe.clone()).collect()
    }

    /// What a screen reader hears about the control with this name.
    fn reads(&mut self, name: &str) -> Value {
        let nodes = what_is_told(self);
        let mut found =
            nodes.iter().filter(|node| node["label"] == name && node["role"] != "Group");
        found.next().cloned().unwrap_or_else(|| panic!("nobody says {name:?}"))
    }
}

/// The Settings page of somebody with three games, while two other programs and one of
/// the three are open.
fn open_games(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open_after(cx, Vec::new(), Memory::default(), |recorder, props| {
        recorder.recorder().games = sample_games();
        *props.desk.open.lock().unwrap() = vec![
            program(FORTNITE, "Fortnite"),
            program("Discord.exe", "Discord"),
            program("CS2.exe", "cs2"),
        ];
    });
    window.click("Settings");
    window.click("to-games");
    window
}

/// The same with the page of the first one.
fn open_page(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open_games(cx);
    window.click("game cs2.exe");
    assert_eq!(window.game().as_deref(), Some("cs2.exe"));
    window
}

// The list.

#[gpui::test]
fn the_list_says_what_each_game_has(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.cx.simulate_accessibility_activation();
    for (name, has) in [
        ("Counter-Strike 2", "60 s · 120 fps · Extra high · Microphone 140"),
        ("VALORANT", "Desktop Duplication"),
        ("Minecraft", "Nothing of its own, only its name on the clips"),
    ] {
        let row = window.reads(name);
        assert_eq!((&row["role"], &row["description"]), (&json!("Button"), &json!(has)));
    }
}

#[gpui::test]
fn a_program_that_is_open_is_added_and_its_page_opens(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.click("add-game");
    assert!(window.is_there("Discord") && window.is_there("Choose its file…"));
    window.click("Fortnite");
    let wire = json!({
        "exe": FORTNITE, "name": "Fortnite", "path": format!(r"C:\Games\{FORTNITE}"), "settings": {},
    });
    assert_eq!(window.set(), [wire]);
    assert_eq!(window.game().as_deref(), Some(FORTNITE));
    assert!(!window.is_there("Discord"), "the menu is closed");
    // The rows of a game, and none of the others.
    assert!(window.is_there("row fps") && window.is_there("row mic_volume"));
    assert!(!window.is_there("row monitor_index") && !window.is_there("row mic_device"));
    assert!(!window.is_there("reset-fps"), "it has nothing of its own yet");

    window.click("back");
    assert!(window.is_there(&format!("game {FORTNITE}")) && window.is_there("row mic_device"));
}

/// It is the same game, wherever it is by now.
#[gpui::test]
fn one_that_is_known_keeps_what_it_has(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.click("add-game");
    window.click("cs2");
    let game = window.set().remove(0);
    assert_eq!((&game["exe"], &game["name"]), (&json!("cs2.exe"), &json!("Counter-Strike 2")));
    assert_eq!(game["path"], r"C:\Games\CS2.exe");
    assert_eq!(game["settings"], json!(sample_games()[0].settings));
    assert_eq!(window.stands_at("fps"), 120);
    assert_eq!(window.listed().len(), 3);
}

#[gpui::test]
fn one_that_is_not_open_is_added_by_its_file(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.click("add-game");
    window.click("Choose its file…");
    // Where the last one was. Of Minecraft that is not known.
    assert_eq!(window.picker.asked.take(), [Pick::Program(r"C:\Games".into())]);
    assert!(window.set().is_empty() && window.game().is_none(), "they changed their mind");

    *window.picker.answer.borrow_mut() = Some(r"D:\Hades\Hades.exe".to_string());
    window.click("add-game");
    window.click("Choose its file…");
    let game = window.set().remove(0);
    assert_eq!((&game["exe"], &game["path"]), (&json!("Hades.exe"), &json!(r"D:\Hades\Hades.exe")));
    assert_eq!(window.game().as_deref(), Some("Hades.exe"));
}

#[gpui::test]
fn with_nothing_open_there_is_still_the_file(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.desk.open.lock().unwrap().clear();
    window.click("add-game");
    window.click("Nothing else is open");
    assert!(window.is_there("Choose its file…"), "that one is no choice");
    window.keys("end enter");
    assert_eq!(window.picker.asked.take().len(), 1);
}

#[gpui::test]
fn the_menu_goes_when_the_page_moves_or_goes(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.click("add-game");
    window.wheel(point(px(400.0), px(600.0)), 1.0);
    assert!(!window.is_there("Discord"));
    window.click("to-games");
    window.click("add-game");
    window.keys("escape");
    assert!(!window.is_there("Discord"));
    // A click beside it is for the menu only.
    window.click("add-game");
    window.click("game cs2.exe");
    assert!(!window.is_there("Discord") && window.game().is_none());
    window.click("add-game");
    let shell = window.shell.clone();
    shell.update_in(window.cx, |shell, window, cx| shell.show(Tab::Clips, window, cx));
    window.click("Settings");
    assert!(!window.is_there("Discord") && window.is_there("add-game"));
}

/// Somebody has clicked on "Clips" before Windows had said what is open.
#[gpui::test]
fn no_menu_comes_up_on_another_screen(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    let shell = window.shell.clone();
    shell.update_in(window.cx, |shell, window, cx| {
        shell.settings().clone().update(cx, |page, cx| page.look_for_programs(false, window, cx));
        shell.show(Tab::Clips, window, cx);
    });
    window.cx.run_until_parked();
    assert!(!window.is_there("Discord") && window.settings(|page| page.games.offer.is_none()));
}

#[gpui::test]
fn a_game_that_is_refused_is_not_there(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.recorder.recorder().refuses = Some("games.set: the disk is full");
    window.click("add-game");
    window.click("Fortnite");
    assert_eq!(window.said(), ["games.set: the disk is full"]);
    assert_eq!(window.game(), None);
    assert!(!window.is_there(&format!("game {FORTNITE}")));
}

// Its page.

#[gpui::test]
fn what_is_changed_there_counts_for_that_game_only(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    assert_eq!((window.stands_at("fps"), window.shows("fps")), (json!(120), json!(60)));
    window.click("fps-more");
    assert_eq!(window.own()["fps"], 121);
    window.click("fps-value");
    window.write("90");
    window.keys("enter");
    assert_eq!(window.own()["fps"], 90);
    window.click("CBR");
    assert_eq!(window.own()["rate_control"], "cbr");
    window.click("capture_method");
    window.click("Desktop Duplication");
    assert_eq!(window.own()["capture_method"], "dd");
    window.click("bitrate_kbps");
    window.click("Custom…");
    window.write("17000");
    window.keys("enter");
    assert_eq!(window.own()["bitrate_kbps"], 17_000);

    // A slider: with the keys, and with the mouse.
    window.click("system_volume");
    window.keys("right");
    assert_eq!(window.own()["system_volume"], 101);
    let slider = window.place("mic_volume");
    window.grab(slider.center());
    window.pull(point(slider.left(), slider.center().y));
    assert!(window.set().is_empty(), "it is still held");
    window.let_go(slider.origin);
    assert_eq!(window.own()["mic_volume"], 0);

    assert_eq!((window.shows("fps"), window.shows("mic_volume")), (json!(60), json!(100)));
    window.click("back");
    window.bring("fps");
    window.click("fps-more");
    assert_eq!(window.saved(), [json!({ "fps": 61 })], "and here for all others");
}

#[gpui::test]
fn reset_has_it_follow_the_usual_ones_again(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("reset-fps");
    let own = window.own();
    assert!(own.get("fps").is_none() && own["replay_seconds"] == 60, "{own}");
    assert_eq!(window.stands_at("fps"), 60);
    assert!(!window.is_there("reset-fps") && window.is_there("reset-replay_seconds"));
    // The keyboard is where the button was.
    window.keys("tab up");
    assert_eq!(window.own()["fps"], 61);

    // Of a number of one's own nothing is left either.
    window.click("bitrate_kbps");
    window.click("Custom…");
    window.keys("escape");
    assert!(window.is_there("bitrate_kbps-value"));
    window.click("reset-bitrate_kbps");
    assert!(!window.is_there("bitrate_kbps-value"));
    assert_eq!(window.stands_at("bitrate_kbps"), 8000);
}

/// Otherwise the game would keep the usual value of today for ever.
#[gpui::test]
fn whoever_only_looks_changes_nothing(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    for keys in ["enter", "escape"] {
        window.click("max_bitrate_kbps-value");
        window.keys(keys);
    }
    window.click("max_bitrate_kbps-value");
    window.click("name");
    window.click("VBR");
    window.click("capture_method");
    window.click("Automatic");
    let slider = window.place("system_volume");
    window.grab(slider.center());
    window.let_go(slider.center());
    assert!(window.set().is_empty());
    assert!(!window.is_there("reset-max_bitrate_kbps") && !window.is_there("reset-system_volume"));
}

#[gpui::test]
fn a_game_can_be_called_something_else(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("rename-game");
    window.write("CS ağır");
    window.keys("enter");
    assert_eq!(window.set()[0]["name"], "CS ağır");
    // The keyboard is on the button again.
    window.keys("enter");
    window.write("Something");
    window.keys("escape");
    window.click("rename-game");
    window.write("   ");
    window.keys("enter");
    assert!(window.set().is_empty());
    assert_eq!(window.game().as_deref(), Some("cs2.exe"), "Esc was not for the page");

    window.click("rename-game");
    window.write("By a click");
    window.click("remove-game");
    assert_eq!(window.told()[0].1["game"]["name"], "By a click");
}

/// The click that leads away can come before anybody has heard that the field has lost the
/// keyboard.
#[gpui::test]
fn whoever_goes_away_has_meant_what_they_typed(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    let shell = window.shell.clone();
    let leave = |window: &mut Opened<'_>| {
        shell.update_in(window.cx, |shell, window, cx| {
            shell.settings().clone().update(cx, |page, cx| page.close_game(window, cx));
        });
        window.cx.run_until_parked();
    };
    window.click("rename-game");
    window.write("Half a name");
    leave(&mut window);
    assert_eq!(window.set()[0]["name"], "Half a name");
    window.click("game cs2.exe");
    window.click("fps-value");
    window.write("75");
    leave(&mut window);
    assert_eq!(window.own()["fps"], 75);
}

#[gpui::test]
fn a_game_is_taken_off_the_list(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("remove-game");
    assert_eq!(window.told(), [("games.remove".to_string(), json!({ "exe": "cs2.exe" }))]);
    assert_eq!(window.game(), None);
    assert!(!window.is_there("game cs2.exe") && window.is_there("game javaw.exe"));
    // The keyboard is on the button that brings it back.
    window.keys("enter");
    assert!(window.is_there("Discord"));
}

#[gpui::test]
fn somebody_else_can_take_it_off_as_well(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("fps-value");
    window.write("75");
    window.recorder.tell("games_changed", json!({ "games": sample_games()[1..] }));
    window.cx.run_until_parked();
    assert_eq!(window.game(), None);
    assert!(window.is_there("game VALORANT-Win64-Shipping.exe"));
    assert!(window.told().is_empty(), "what was being typed there is of no use to anybody");
}

#[gpui::test]
fn without_a_recorder_its_page_rests(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.recorder.disconnect();
    window.cx.run_until_parked();
    for control in ["fps-more", "reset-fps", "CBR", "capture_method", "rename-game", "remove-game"]
    {
        window.click(control);
    }
    assert_eq!((window.stands_at("fps"), window.game().is_some()), (json!(120), true));
    window.recorder.connect();
    window.cx.run_until_parked();
    assert!(window.set().is_empty());
    window.click("fps-more");
    assert_eq!(window.own()["fps"], 121);
}

#[gpui::test]
fn without_a_recorder_the_list_is_only_to_look_at(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.recorder.disconnect();
    window.cx.run_until_parked();
    window.click("add-game");
    assert!(!window.is_there("Discord"));
    window.click("game cs2.exe");
    assert_eq!(window.stands_at("fps"), 120);
}

// Going about.

#[gpui::test]
fn there_are_many_ways_back(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.wheel(point(px(700.0), px(600.0)), 1.0);
    let place = window.settings(Settings::scrolled);
    let ways: [fn(&mut Opened<'_>); 4] = [
        |window| window.keys("escape"),
        |window| window.keys("backspace"),
        |window| window.click("back"),
        |window| window.click("Settings"),
    ];
    for (number, way) in ways.into_iter().enumerate() {
        window.click("game cs2.exe");
        assert_eq!(window.settings(Settings::here), Section::Games);
        assert!(window.game().is_some());
        way(&mut window);
        assert_eq!(window.game(), None, "{number}");
        assert_eq!(window.settings(Settings::scrolled), place, "{number}");
        // The keyboard is on the row it came from, or on the tab.
        window.keys("enter");
        assert_eq!(window.game().is_some(), number < 3, "{number}");
        window.keys("escape");
    }
    // On the list there is nothing left to do for Esc.
    assert_eq!(window.settings(Settings::scrolled), place);
}

/// From one with much to scroll to the next.
#[gpui::test]
fn each_page_begins_at_its_top(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    window.cx.simulate_resize(size(px(900.0), px(420.0)));
    window.click("to-games");
    let list = window.settings(Settings::scrolled);
    window.click("game cs2.exe");
    assert_eq!(window.settings(Settings::scrolled), 0.0);
    window.keys("end");
    let end = window.settings(Settings::scrolled);
    assert!(end > 200.0 && window.place("row mic_volume").bottom() < px(420.0), "{end}");
    window.keys("pageup home");
    assert_eq!(window.settings(Settings::scrolled), 0.0);
    window.keys("end escape");
    assert_eq!(window.settings(Settings::scrolled), list);
    window.click("game cs2.exe");
    assert_eq!(window.settings(Settings::scrolled), 0.0);
}

/// Whoever looks at a clip in between finds the page as it was.
#[gpui::test]
fn its_page_stays_open_behind_another_screen(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("Clips");
    window.click("Settings");
    assert_eq!(window.game().as_deref(), Some("cs2.exe"));
}

#[gpui::test]
fn the_links_lead_away_from_it(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.click("to-audio");
    assert_eq!(window.game(), None);
    assert_eq!(window.settings(Settings::here), Section::Audio);
    assert!(window.is_in_sight("row system_volume"));
    window.click("to-games");
    window.click("game cs2.exe");
    window.click("to-games");
    assert_eq!((window.game(), window.settings(Settings::here)), (None, Section::Games));
    assert!(window.is_in_sight("add-game"));

    // With the keys: from the page backwards to the link in front of it. The keyboard comes
    // along.
    window.click("game cs2.exe");
    window.keys("shift-tab shift-tab shift-tab enter");
    assert_eq!(window.game(), None);
    assert_eq!(window.settings(Settings::here), Section::Trix);
    window.keys("tab enter");
    assert!(window.is_waiting_for_keys("clip_hotkey"));
}

#[gpui::test]
fn the_bar_leads_away_from_it_to_the_monitor(cx: &mut TestAppContext) {
    let mut window = open_page(cx);
    window.recorder.tell(
        "state_changed",
        json!({
            "state": "not_recording",
            "problem": { "reason": "monitor", "message": "monitor 3 is gone" },
        }),
    );
    window.cx.run_until_parked();
    window.click("fix");
    assert_eq!(window.game(), None);
    assert!(window.is_in_sight("row monitor_index"));
    window.keys("tab enter");
    assert!(window.settings(|page| page.list.is_some()), "the keyboard is there as well");
}

#[gpui::test]
fn the_keys_alone_will_do(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    // So low that not everything fits.
    window.cx.simulate_resize(size(px(1180.0), px(420.0)));
    // From the link to the section, to its button, into the menu.
    window.keys("enter tab enter");
    assert!(window.is_there("Discord"));
    window.keys("down enter");
    assert_eq!(window.game().as_deref(), Some("Discord.exe"));
    window.set();
    window.keys("tab tab enter");
    window.write("My game");
    window.keys("enter");
    assert_eq!(window.set()[0]["name"], "My game");
    // Past "Remove" to the first row, and on to the last.
    window.keys("tab tab up");
    assert_eq!(window.own()["replay_seconds"], 16);
    for _ in 0..20 {
        window.keys("tab");
        let on_last = window.shell.clone().update_in(window.cx, |shell, window, cx| {
            let page = shell.settings().read(cx);
            page.spots["mic_volume"].focus.contains_focused(window, cx)
        });
        if on_last {
            break;
        }
    }
    let (row, pencil) = (window.place("row mic_volume"), window.place("rename-game"));
    assert!(row.bottom() < px(420.0) && pencil.bottom() < px(48.0), "{row:?} {pencil:?}");
    window.keys("right");
    assert_eq!(window.own()["mic_volume"], 101);

    // The way back is in sight again as soon as the keyboard is there.
    for _ in 0..20 {
        window.keys("shift-tab");
        if window.settings(Settings::scrolled) == 0.0 {
            break;
        }
    }
    assert!(window.is_in_sight("back"));
}

/// However many there are.
#[gpui::test]
fn tab_brings_every_game_into_sight(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    let games: Vec<_> = (10..30)
        .map(|number| program(&format!("game{number}.exe"), &format!("Game {number}")))
        .collect();
    window.recorder.tell("games_changed", json!({ "games": games }));
    window.cx.run_until_parked();
    window.keys("enter tab");
    for game in &games {
        window.keys("tab");
        assert!(window.is_in_sight(&format!("row game {}", game.exe)), "{}", game.exe);
    }
    window.keys("enter");
    assert_eq!(window.game().as_deref(), Some("game29.exe"));
    window.keys("escape");
    for game in games.iter().rev() {
        assert!(window.is_in_sight(&format!("row game {}", game.exe)), "{}", game.exe);
        window.keys("shift-tab");
    }
    assert!(window.is_in_sight("add-game"));
}

// Its picture.

#[gpui::test]
fn a_picture_is_read_once_and_as_large_as_it_is_drawn(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    let seen = |window: &mut Opened<'_>| {
        let mut seen = std::mem::take(&mut *window.desk.seen.lock().unwrap());
        seen.sort();
        let seen = seen.into_iter();
        let seen = seen.map(|(path, size)| (path.to_string_lossy().into_owned(), size));
        seen.collect::<Vec<_>>()
    };
    let of = |exe: &str, size: u32| (format!(r"C:\Games\{exe}"), size);
    // The screen of the tests has two pixels for each one of the design. Where Minecraft
    // is, nobody knows.
    let listed = [of("VALORANT-Win64-Shipping.exe", 64), of("cs2.exe", 64)];
    assert_eq!(seen(&mut window), listed);
    window.click("game cs2.exe");
    assert_eq!(seen(&mut window), [of("cs2.exe", 88)]);
    window.click("back");
    window.click("game cs2.exe");
    window.click("back");
    assert!(seen(&mut window).is_empty());
    window.click("add-game");
    let open = ["CS2.exe", "Discord.exe", FORTNITE].map(|exe| of(exe, 48));
    assert_eq!(seen(&mut window), open);
    window.keys("escape");
    window.click("add-game");
    assert_eq!(seen(&mut window), open, "another one may have come, or a newer version");
    window.keys("escape");

    // They are kept only while the page is on the screen.
    window.click("Clips");
    window.click("Settings");
    assert_eq!(seen(&mut window), listed);
}

// The microphone.

/// The meter is on the page of all sections.
#[gpui::test]
fn nobody_listens_while_a_game_has_the_page(cx: &mut TestAppContext) {
    let mut window = open_games(cx);
    // So high that the list can be seen as well.
    window.cx.simulate_resize(size(px(1180.0), px(1600.0)));
    window.bring("mic_device");
    window.wait(Duration::from_secs(1));
    let asks = |window: &mut Opened<'_>| window.recorder.recorder().levels;
    assert!(asks(&mut window) > 5);
    window.click("game cs2.exe");
    assert!(window.game().is_some());
    window.wait(Duration::from_millis(200));
    let before = asks(&mut window);
    window.wait(Duration::from_secs(1));
    assert_eq!(asks(&mut window), before);
    window.click("back");
    window.wait(Duration::from_secs(1));
    assert!(asks(&mut window) > before + 5);
}
