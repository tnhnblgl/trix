//! What clicks and keys do on the Settings page.

use std::time::Duration;

use gpui::{Context, TestAppContext, VisualTestContext, point, px};
use serde_json::{Value, json};

use super::super::shell::Tab;
use super::super::tests::{Opened, open, open_after};
use super::{Settings, Test};
use crate::dialogs::Pick;
use crate::memory::Memory;
use crate::model::settings::{ROWS, Section};
use crate::model::updates;
use crate::stand_in::FOLDER;

impl Settings {
    /// For a picture of it while Discord is asked about an address.
    pub fn pretend_to_connect(&self, cx: &mut Context<Self>) {
        self.discord.update(cx, |discord, cx| {
            discord.change(|sharing| drop(sharing.connect("an address")), cx);
        });
    }
}

impl Opened<'_> {
    pub(super) fn settings<R>(&mut self, read: impl FnOnce(&Settings) -> R) -> R {
        self.shell.read_with(self.cx, |shell, cx| read(shell.settings().read(cx)))
    }

    /// What the page shows a setting to be.
    pub(in crate::views) fn shows(&mut self, key: &str) -> Value {
        self.shell.read_with(self.cx, |shell, cx| {
            let shown = shell.settings().read(cx).prefs.read(cx).shown();
            shown.get(key).cloned().unwrap_or_default()
        })
    }

    /// What the recorder was told to save since the last time this was asked, all
    /// of it for the recording that runs as well.
    pub(super) fn saved(&mut self) -> Vec<Value> {
        let told = self.told().into_iter().filter(|(command, _)| command == "config.set");
        let saved = told.map(|(_, arguments)| {
            assert_eq!(arguments["restart"], json!(true));
            arguments["values"].clone()
        });
        saved.collect()
    }

    /// Scrolls until this row is in the middle of the page.
    pub(in crate::views) fn bring(&mut self, key: &str) {
        let row = self.place(&format!("row {key}"));
        let page = self.shell.read_with(self.cx, |shell, _| shell.settings().clone());
        page.update(self.cx, |page, cx| {
            let to = page.scrolled() + f32::from(row.center().y) - 400.0;
            page.scroll_to(to, cx);
        });
        self.cx.run_until_parked();
    }

    /// Whether it lies between the title bar and the lower edge.
    pub(super) fn is_in_sight(&mut self, name: &str) -> bool {
        let place = self.place(name);
        place.top() >= px(48.0) && place.bottom() <= px(760.0)
    }

    pub(super) fn is_waiting_for_keys(&mut self, key: &str) -> bool {
        self.shell.read_with(self.cx, |shell, cx| {
            shell.settings().read(cx).hotkeys[key].read(cx).is_waiting()
        })
    }
}

fn open_settings(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open(cx, Vec::new());
    window.click("Settings");
    window
}

#[gpui::test]
fn every_setting_has_its_row(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    for row in &ROWS {
        assert!(window.is_there(&format!("row {}", row.key)), "{}", row.key);
    }
    assert!(window.is_there("copy-diagnostics") && window.is_there("version"));
}

#[gpui::test]
fn a_switch_saves_at_once(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("discord_presence");
    window.click("discord_presence");
    assert_eq!(window.saved(), [json!({ "discord_presence": false })]);
    assert_eq!(window.shows("discord_presence"), json!(false));
    window.keys("space");
    assert_eq!(window.saved(), [json!({ "discord_presence": true })]);
}

/// The second is about nothing while the first is off.
#[gpui::test]
fn starting_with_windows_takes_being_ready_along(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("auto_arm");
    window.click("auto_arm");
    assert!(window.saved().is_empty(), "it rests");
    window.click("autostart");
    assert_eq!(window.saved(), [json!({ "autostart": true, "auto_arm": true })]);
    window.click("auto_arm");
    assert_eq!(window.saved(), [json!({ "auto_arm": false })]);
}

#[gpui::test]
fn a_number_goes_up_and_down(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("replay_seconds-more");
    window.click("replay_seconds-more");
    assert_eq!(window.shows("replay_seconds"), json!(17));
    window.click("replay_seconds-less");
    assert_eq!(window.saved().last().unwrap(), &json!({ "replay_seconds": 16 }));
    // The keys go on where the mouse was.
    window.keys("up up down home");
    assert_eq!(window.shows("replay_seconds"), json!(1));
    window.click("replay_seconds-less");
    assert_eq!(window.shows("replay_seconds"), json!(1), "there is nothing below");
    window.keys("end");
    assert_eq!(window.shows("replay_seconds"), json!(600));
}

#[gpui::test]
fn a_number_can_be_typed(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("fps-value");
    window.write("144");
    window.keys("enter");
    assert_eq!(window.saved(), [json!({ "fps": 144 })]);
    // The keyboard is back on the number, and a digit begins another one.
    window.keys("9");
    window.write("0");
    window.keys("enter");
    assert_eq!(window.saved(), [json!({ "fps": 90 })]);

    window.click("fps-value");
    window.write("9999");
    window.keys("escape");
    assert!(window.saved().is_empty());
    window.click("fps-value");
    window.write("9999");
    // Whoever clicks elsewhere means it as well.
    window.click("title");
    window.click("replay_seconds-value");
    assert_eq!(window.saved(), [json!({ "fps": 480 })]);
}

#[gpui::test]
fn a_list_offers_what_there_is(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("monitor_index");
    assert!(window.settings(|page| page.list.is_some()));
    window.click("Display 2 · right · 2560×1440");
    assert_eq!(window.saved(), [json!({ "monitor_index": 1 })]);
    assert!(window.settings(|page| page.list.is_none()));

    // With the keys: from the one that is chosen on.
    window.keys("down");
    window.keys("up enter");
    assert_eq!(window.saved(), [json!({ "monitor_index": 0 })]);
    window.keys("enter escape");
    assert!(window.settings(|page| page.list.is_none()) && window.saved().is_empty());
    window.keys("enter end space");
    assert_eq!(window.saved(), [json!({ "monitor_index": 1 })]);
    window.keys("enter home tab");
    assert!(window.settings(|page| page.list.is_none()) && window.saved().is_empty());

    window.click("capture_method");
    window.click("Desktop Duplication");
    assert_eq!(window.saved(), [json!({ "capture_method": "dd" })]);
}

#[gpui::test]
fn a_list_closes_when_the_page_moves_away_under_it(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("monitor_index");
    window.wheel(point(px(400.0), px(600.0)), 1.0);
    assert!(window.settings(|page| page.list.is_none()));
}

#[gpui::test]
fn a_bitrate_of_ones_own_is_typed(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("bitrate_kbps");
    assert!(!window.is_there("bitrate_kbps-value"));
    window.click("bitrate_kbps");
    window.click("High · 14000 kbps");
    assert_eq!(window.saved(), [json!({ "bitrate_kbps": 14_000 })]);

    window.click("bitrate_kbps");
    window.click("Custom…");
    assert!(window.saved().is_empty(), "that is no number yet");
    window.write("12000");
    window.keys("enter");
    assert_eq!(window.saved(), [json!({ "bitrate_kbps": 12_000 })]);
    assert!(window.is_there("bitrate_kbps-value"));
    window.click("bitrate_kbps-more");
    assert_eq!(window.saved(), [json!({ "bitrate_kbps": 12_500 })]);
}

#[gpui::test]
fn a_few_choices_lie_side_by_side(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("Normal");
    assert_eq!(window.saved(), [json!({ "gpu_priority": "normal" })]);
    window.click("Normal");
    assert!(window.saved().is_empty());
    window.bring("rate_control");
    window.click("CBR");
    assert_eq!(window.saved(), [json!({ "rate_control": "cbr" })]);
}

#[gpui::test]
fn the_recorder_hears_where_a_slider_was_let_go(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("system_volume");
    let slider = window.place("system_volume");
    window.grab(slider.center());
    window.pull(point(slider.left() + slider.size.width / 4.0, slider.center().y));
    window.pull(point(slider.left(), slider.center().y));
    assert!(window.saved().is_empty());
    assert_eq!(window.settings(|page| page.sliding), Some(("system_volume", 0)));
    window.let_go(slider.origin);
    assert_eq!(window.saved(), [json!({ "system_volume": 0 })]);
    assert_eq!(window.settings(|page| page.sliding), None);
}

#[gpui::test]
fn the_keys_move_a_slider(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("system_volume");
    window.click("system_volume");
    assert_eq!(window.shows("system_volume"), json!(100));
    let page = window.settings(Settings::scrolled);
    window.saved();
    for (keys, value) in [
        ("right up", 102),
        ("left down down", 99),
        ("pageup", 109),
        ("pagedown pagedown", 89),
        ("home", 0),
        ("left pagedown", 0),
        ("end", 200),
        ("right pageup", 200),
    ] {
        window.keys(keys);
        assert_eq!(window.shows("system_volume"), json!(value), "{keys}");
    }
    assert_eq!(window.saved().last(), Some(&json!({ "system_volume": 200 })));
    // None of them moved the page.
    assert_eq!(window.settings(Settings::scrolled), page);
}

/// Whoever goes away while the button is down has let go as well.
#[gpui::test]
fn a_slider_keeps_what_was_chosen_when_the_page_goes(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("mic_volume");
    let slider = window.place("mic_volume");
    window.grab(slider.center());
    window.pull(point(slider.right(), slider.center().y));
    let shell = window.shell.clone();
    shell.update_in(window.cx, |shell, window, cx| shell.show(Tab::Clips, window, cx));
    window.cx.run_until_parked();
    assert_eq!(window.saved(), [json!({ "mic_volume": 200 })]);
}

#[gpui::test]
fn a_hotkey_is_pressed_and_saved(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("clip_hotkey");
    window.click("clip_hotkey");
    assert!(window.is_waiting_for_keys("clip_hotkey"));
    window.keys("ctrl-f9");
    assert_eq!(window.saved(), [json!({ "clip_hotkey": "ctrl+f9" })]);
    assert!(!window.is_waiting_for_keys("clip_hotkey"));

    window.click("clip_hotkey");
    window.keys("a");
    assert!(window.is_waiting_for_keys("clip_hotkey") && window.is_there("hint"));
    window.keys("ctrl-shift-a");
    assert_eq!(window.saved(), [json!({ "clip_hotkey": "ctrl+shift+a" })]);

    // It stays as it is.
    window.click("clip_hotkey");
    window.keys("escape");
    assert!(!window.is_waiting_for_keys("clip_hotkey"));
    window.click("screenshot_hotkey");
    window.keys("tab");
    assert!(!window.is_waiting_for_keys("screenshot_hotkey"));
    assert!(window.saved().is_empty());
}

/// The recorder has the present one to itself. It never reaches the window.
#[gpui::test]
fn pressing_the_present_hotkey_changes_nothing(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("clip_hotkey");
    window.click("clip_hotkey");
    window.recorder.tell("hotkey_pressed", json!({}));
    window.cx.run_until_parked();
    assert!(!window.is_waiting_for_keys("clip_hotkey") && window.saved().is_empty());
}

#[gpui::test]
fn a_test_tells_whether_the_hotkey_gets_through(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("clip_hotkey");
    window.recorder.tell("hotkey_pressed", json!({}));
    window.cx.run_until_parked();
    assert_eq!(window.settings(|page| page.test), Test::Off, "nobody was testing it");
    window.click("test-hotkey");
    assert_eq!(window.settings(|page| page.test), Test::Waiting);
    window.recorder.tell("hotkey_pressed", json!({}));
    window.cx.run_until_parked();
    assert_eq!(window.settings(|page| page.test), Test::Heard);
    window.click("test-hotkey");
    window.click("test-hotkey");
    assert_eq!(window.settings(|page| page.test), Test::Off);
}

#[gpui::test]
fn a_hotkey_of_another_program_is_no_use(cx: &mut TestAppContext) {
    let mut window = open_after(cx, Vec::new(), Memory::default(), |recorder, _| {
        recorder.recorder().bound = false;
    });
    window.click("Settings");
    window.bring("clip_hotkey");
    window.click("clip_hotkey");
    window.keys("alt-f9");
    let said = window.said();
    assert_eq!(said, ["Windows would not give Trix alt+f9. Another app already owns it."]);
}

#[gpui::test]
fn the_folder_is_picked_in_a_dialog(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("clip_dir");
    window.click("choose-folder");
    assert_eq!(window.picker.asked.take(), [Pick::ClipsFolder(FOLDER.into())]);
    assert!(window.saved().is_empty(), "they changed their mind");

    *window.picker.answer.borrow_mut() = Some(r"D:\Clips".to_string());
    window.click("choose-folder");
    assert_eq!(window.saved(), [json!({ "clip_dir": r"D:\Clips" })]);
    assert_eq!(window.shows("clip_dir_resolved"), json!(r"D:\Clips"));
    window.click("reset-folder");
    assert_eq!(window.saved(), [json!({ "clip_dir": "" })]);
    window.click("reset-folder");
    assert!(window.saved().is_empty(), "there is nothing to go back from");
}

#[gpui::test]
fn the_sound_can_be_heard_and_exchanged(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("clip_sound_path");
    window.click("test-sound");
    assert_eq!(window.told(), [("sound.test".to_string(), json!({}))]);
    *window.picker.answer.borrow_mut() = Some(r"C:\sounds\ping.mp3".to_string());
    window.click("choose-sound");
    assert_eq!(window.picker.asked.take(), [Pick::ClipSound("".into())]);
    assert_eq!(window.saved(), [json!({ "clip_sound_path": r"C:\sounds\ping.mp3" })]);
    window.click("reset-sound");
    assert_eq!(window.saved(), [json!({ "clip_sound_path": "" })]);
    window.click("clip_sound");
    window.told();
    window.click("test-sound");
    assert!(window.told().is_empty(), "it rests while no sound is played");
}

#[gpui::test]
fn what_the_recorder_refuses_goes_back(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.recorder.recorder().refuses = Some("fps must be between 1 and 480");
    window.click("fps-more");
    assert_eq!(window.shows("fps"), json!(60));
    assert_eq!(window.said(), ["fps must be between 1 and 480"]);
}

#[gpui::test]
fn that_the_recording_began_anew_is_said(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.recorder.tell("restarted", json!({}));
    window.cx.run_until_parked();
    let said = window.said();
    assert_eq!(said, ["Applied. Recording restarted, so the last seconds were cleared."]);
}

#[gpui::test]
fn without_a_recorder_everything_rests(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.recorder.disconnect();
    window.cx.run_until_parked();
    window.click("fps-more");
    window.click("monitor_index");
    window.click("Normal");
    assert!(window.settings(|page| page.list.is_none()));
    assert_eq!((window.shows("fps"), window.shows("gpu_priority")), (json!(60), json!("low")));
    window.recorder.connect();
    window.cx.run_until_parked();
    window.click("fps-more");
    assert_eq!(window.shows("fps"), json!(61));
}

/// Something that was opened before there was anybody to ask.
#[gpui::test]
fn the_screens_are_listed_as_soon_as_somebody_is_there(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.click("Clips");
    window.recorder.disconnect();
    window.cx.run_until_parked();
    window.click("Settings");
    window.recorder.connect();
    window.cx.run_until_parked();
    window.click("monitor_index");
    assert!(window.is_there("Display 2 · right · 2560×1440"));
}

// Going about the page.

#[gpui::test]
fn the_links_lead_to_their_sections(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    assert_eq!(window.settings(Settings::here), Section::Capture);
    window.click("to-quality");
    assert_eq!(window.settings(Settings::here), Section::Quality);
    assert!(window.is_in_sight("row bitrate_kbps"));
    // This one can never be at the top.
    window.click("to-updates");
    assert_eq!(window.settings(Settings::here), Section::Updates);
    assert!(window.is_in_sight("row check_for_updates"));
    window.click("to-trix");
    assert_eq!(window.settings(Settings::here), Section::Trix);
    window.click("to-capture");
    assert_eq!(window.settings(Settings::scrolled), 0.0);
}

#[gpui::test]
fn keys_move_the_page(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.keys("pagedown");
    let page = window.settings(Settings::scrolled);
    assert!(page > 500.0, "{page}");
    window.keys("down");
    assert!(window.settings(Settings::scrolled) > page);
    window.keys("end");
    assert_eq!(window.settings(Settings::here), Section::Updates);
    window.keys("home");
    assert_eq!(window.settings(Settings::scrolled), 0.0);
}

#[gpui::test]
fn tab_brings_every_control_into_sight(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    // The letters of the tests are so wide that a row grows by what it has to say about
    // the microphone.
    window.recorder.tell("state_changed", json!({ "state": "paused", "problem": null }));
    window.click("to-capture");
    // Seven links, "Check now", and then the controls. Some of them have several
    // stops.
    let mut seen = Vec::new();
    for _ in 0..60 {
        window.keys("tab");
        let here = window.shell.clone().update_in(window.cx, |shell, window, cx| {
            let page = shell.settings().read(cx);
            let spots = page.spots.iter();
            let mut here = spots.filter(|(_, spot)| spot.focus.contains_focused(window, cx));
            here.next().map(|(key, _)| *key)
        });
        if let Some(key) = here
            && seen.last() != Some(&key)
        {
            if seen.first() == Some(&key) {
                break;
            }
            let row = format!("row {key}");
            assert!(window.is_in_sight(&row), "{key}");
            // From the top of the page to its end.
            if let Some(before) = seen.last() {
                let before = window.place(&format!("row {before}"));
                assert!(before.bottom() <= window.place(&row).top(), "{key}");
            }
            seen.push(key);
        }
    }
    for row in &ROWS {
        // Those two rest, so there is nothing to go to.
        assert!(seen.contains(&row.key) || row.key == "auto_arm", "{}", row.key);
    }
}

#[gpui::test]
fn the_bar_leads_to_the_monitor(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.keys("end");
    window.click("Clips");
    window.recorder.tell(
        "state_changed",
        json!({
            "state": "not_recording",
            "problem": { "reason": "monitor", "message": "monitor 3 is gone" },
        }),
    );
    window.cx.run_until_parked();
    window.click("fix");
    let tab = window.shell.read_with(window.cx, |shell, _| shell.tab());
    assert_eq!(tab, Tab::Settings);
    assert!(window.is_in_sight("row monitor_index"));
    window.keys("tab enter");
    assert!(window.settings(|page| page.list.is_some()), "the keyboard is there as well");
}

// The microphone.

/// How often the recorder is asked how loud it is.
fn asks(window: &mut Opened<'_>) -> usize {
    window.recorder.recorder().levels
}

#[gpui::test]
fn the_level_is_asked_for_only_while_one_can_see_it(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.wait(Duration::from_secs(1));
    assert_eq!(asks(&mut window), 0, "it is further down");
    window.bring("mic_device");
    window.wait(Duration::from_secs(1));
    let heard = asks(&mut window);
    assert!((8..=12).contains(&heard), "{heard}");

    let stays = |window: &mut Opened<'_>, when: &str| {
        window.wait(Duration::from_millis(200));
        let before = asks(window);
        window.wait(Duration::from_secs(1));
        assert_eq!(asks(window), before, "{when}");
    };
    window.click("to-capture");
    stays(&mut window, "scrolled away");
    window.bring("mic_device");
    window.wait(Duration::from_secs(1));
    assert!(asks(&mut window) > heard + 5, "and back");
    window.click("Clips");
    stays(&mut window, "another tab");
    window.click("Settings");
    window.wait(Duration::from_secs(1));
    window.recorder.tell("state_changed", json!({ "state": "paused", "problem": null }));
    window.cx.run_until_parked();
    stays(&mut window, "nothing is recorded");
}

#[gpui::test]
fn a_microphone_is_chosen_by_its_name(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("mic_device");
    window.click("mic_device");
    window.click("Headset (Arctis Nova 7)");
    assert_eq!(window.saved(), [json!({ "mic_device": "{two}" })]);
    window.click("refresh");
    window.click("mic_device");
    assert!(window.is_there("Windows default"));
}

// Which Trix this is.

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default()
}

#[gpui::test]
fn diagnostics_go_to_the_clipboard(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    window.bring("diagnostics");
    window.click("copy-diagnostics");
    let copied = clipboard(window.cx);
    assert!(copied.contains(env!("CARGO_PKG_VERSION")), "{copied}");
    assert!(!copied.contains("clip_dir") && !copied.contains(FOLDER), "{copied}");
    assert!(window.settings(|page| page.copied.is_some()));
    window.wait(Duration::from_secs(3));
    assert!(window.settings(|page| page.copied.is_none()));
}

#[gpui::test]
fn one_can_look_for_a_newer_trix(cx: &mut TestAppContext) {
    let mut window = open_settings(cx);
    assert_eq!(*window.shelf.looks.lock().unwrap(), 1, "it has looked by itself");
    assert!(window.said().is_empty());
    window.click("check-now");
    assert_eq!(*window.shelf.looks.lock().unwrap(), 2);
    assert_eq!(window.said(), ["Trix is up to date."]);
    *window.shelf.newest.lock().unwrap() = Some(updates::sample("2.1.0"));
    window.click("check-now");
    assert!(window.is_there("install"));
}
