//! What clicks and keys do in the section about sharing.

use std::time::Duration;

use gpui::TestAppContext;
use serde_json::{Value, json};

use trix_proto::share::Channel;

use super::super::super::tests::{Opened, open, open_after};
use super::{CHANNEL, Settings};
use crate::memory::Memory;
use crate::model::settings::Section;
use crate::stand_in::{sample_games, sample_library};

const URL: &str = "https://discord.com/api/webhooks/1/a-secret";

type Deed = fn(&mut Opened<'_>);

/// The section of the settings, without a channel.
fn on_section(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open(cx, sample_library());
    window.click("Settings");
    window.click("to-sharing");
    window
}

/// The same with one.
fn on_section_with_channel(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        let name = "A channel".to_string();
        recorder.recorder().share.channel = Some(Channel { name });
    });
    window.click("Settings");
    window.click("to-sharing");
    window
}

fn command(name: &str, args: Value) -> (String, Value) {
    (name.to_string(), args)
}

fn connects() -> Vec<(String, Value)> {
    vec![command("share.connect", json!({ "address": URL }))]
}

impl Opened<'_> {
    /// Whether the address is being typed.
    fn is_typing(&mut self) -> bool {
        self.settings(|page| page.address.is_some())
    }

    /// What is wrong with the last address, as it stands on the page.
    fn refusal(&mut self) -> Option<String> {
        let settings = self.shell.read_with(self.cx, |shell, _| shell.settings().clone());
        let refusal = self
            .cx
            .update(|_, cx| settings.read(cx).discord.read(cx).refusal().map(str::to_string));
        assert_eq!(self.is_there("problem"), refusal.is_some());
        refusal
    }
}

#[gpui::test]
fn a_channel_is_connected_by_its_address(cx: &mut TestAppContext) {
    let ways: [(&str, Deed); 3] = [
        ("Enter", |window| window.keys("enter")),
        ("its button", |window| window.click("connect")),
        ("a click elsewhere", |window| window.click("title")),
    ];
    for (name, finish) in ways {
        let mut window = on_section(cx);
        assert!(window.is_there("webhook") && !window.is_there("channel"), "{name}");
        window.click("connect");
        assert!(!window.is_typing(), "{name}: there is nothing to connect with yet");
        window.click("webhook");
        assert!(window.is_typing(), "{name}");
        window.click("connect");
        assert!(window.is_typing() && window.told().is_empty(), "{name}: and still nothing");
        window.write(&format!(" {URL}\n"));
        finish(&mut window);
        assert_eq!(window.told(), connects(), "{name}");
        assert!(window.is_there("channel") && !window.is_there("webhook"), "{name}");
        assert_eq!((window.is_typing(), window.refusal()), (false, None), "{name}");
    }
}

/// The keyboard goes on where it was, through all of it.
#[gpui::test]
fn a_channel_is_connected_changed_and_removed_with_the_keys(cx: &mut TestAppContext) {
    let mut window = on_section(cx);
    let settings = window.shell.read_with(window.cx, |shell, _| shell.settings().clone());
    let is_there = |window: &mut Opened<'_>| {
        window.cx.update(|window, cx| settings.read(cx).spots[CHANNEL].control.is_focused(window))
    };
    // Somewhere behind everything that comes before it on the page.
    let tabs = (0..60).take_while(|_| {
        !is_there(&mut window) && {
            window.keys("tab");
            true
        }
    });
    assert!(tabs.count() < 60);
    window.keys("enter");
    window.write(URL);
    window.keys("enter");
    assert_eq!(window.told(), connects());
    // Now it is on "Change…".
    window.keys("enter");
    assert!(window.is_typing());
    window.keys("escape tab enter");
    assert_eq!(window.told(), [command("share.disconnect", json!({}))]);
    window.keys("space");
    assert!(window.is_typing(), "on the field for another address");
}

#[gpui::test]
fn nothing_is_connected_that_nobody_meant(cx: &mut TestAppContext) {
    let mut window = on_section(cx);
    window.click("webhook");
    window.write(URL);
    window.keys("escape");
    assert_eq!((window.is_typing(), window.told()), (false, vec![]));
    // What was typed is forgotten.
    window.click("webhook");
    window.click("title");
    assert_eq!((window.is_typing(), window.told()), (false, vec![]));
}

/// The address is in Discord. Whoever goes there and comes back can paste it at once.
#[gpui::test]
fn the_field_waits_for_whoever_is_in_discord(cx: &mut TestAppContext) {
    let mut window = on_section(cx);
    window.click("webhook");
    window.cx.deactivate_window();
    window.wait(Duration::from_secs(60));
    assert!(window.is_typing());
    window.cx.update(|window, _| window.activate_window());
    window.cx.run_until_parked();
    window.write(URL);
    assert_eq!(window.told(), []);
    window.keys("enter");
    assert_eq!(window.told(), connects());
}

#[gpui::test]
fn a_wrong_address_says_what_is_wrong(cx: &mut TestAppContext) {
    let mut window = on_section_with_channel(cx);
    let why = "Discord doesn’t know this webhook. Copy its URL again.";
    window.recorder.recorder().refuses = Some(why);
    window.click("change-channel");
    window.write(URL);
    window.keys("enter");
    assert_eq!(window.refusal().as_deref(), Some(why));
    assert!(window.is_there("channel"), "the one from before is still there");
    // Beside the field, and not in the corner.
    assert!(window.said().is_empty());
    window.click("change-channel");
    assert_eq!(window.refusal(), None);
    window.write(URL);
    window.keys("enter");
    assert!(window.refusal().is_some());
    window.click("Clips");
    window.click("Settings");
    window.click("to-sharing");
    assert_eq!(window.refusal(), None);
}

#[gpui::test]
fn a_channel_is_exchanged_or_removed(cx: &mut TestAppContext) {
    let mut window = on_section_with_channel(cx);
    assert!(window.is_there("channel") && !window.is_there("connect"));
    // Nobody presses "Cancel" to have it changed.
    window.click("change-channel");
    window.write(URL);
    window.click("keep-channel");
    assert_eq!((window.is_typing(), window.told()), (false, vec![]));
    assert!(window.is_there("channel"));

    window.click("change-channel");
    window.write(URL);
    window.click("connect");
    assert_eq!(window.told(), connects());
    window.click("remove-channel");
    assert_eq!(window.told(), [command("share.disconnect", json!({}))]);
    assert!(window.is_there("webhook") && !window.is_there("channel"));
}

#[gpui::test]
fn the_level_of_the_server_is_chosen(cx: &mut TestAppContext) {
    let mut window = on_section(cx);
    let set = |level: u8| command("share.set", json!({ "boost_level": level }));
    window.click("2");
    assert_eq!(window.told(), [set(2)]);
    assert_eq!(window.recorder.recorder().share.limit_bytes, 50 * 1024 * 1024);
    window.click("2");
    assert_eq!(window.told(), [], "it is that already");
    window.click("3");
    window.click("None");
    assert_eq!(window.told(), [set(3), set(0)]);

    // It could not be kept: then the page says what it is.
    window.recorder.recorder().refuses = Some("No room on the disk.");
    window.click("3");
    assert_eq!(window.said(), ["No room on the disk."]);
    let settings = window.shell.read_with(window.cx, |shell, _| shell.settings().clone());
    let level = window.cx.update(|_, cx| settings.read(cx).discord.read(cx).level());
    assert_eq!(level, 0);
}

#[gpui::test]
fn without_a_recorder_it_rests(cx: &mut TestAppContext) {
    let mut window = on_section_with_channel(cx);
    window.recorder.disconnect();
    window.cx.run_until_parked();
    for button in ["change-channel", "remove-channel", "2"] {
        window.click(button);
    }
    assert!(!window.is_typing() && window.is_there("channel"));
    window.recorder.connect();
    window.cx.run_until_parked();
    assert_eq!(window.told(), []);

    // One that has nothing to send with.
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().share.available = false;
    });
    window.click("Settings");
    window.click("to-sharing");
    window.click("webhook");
    assert!(!window.is_typing());
}

/// Straight from the clip somebody wants to share to the field for the address.
#[gpui::test]
fn whoever_has_no_channel_yet_is_brought_here(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().games = sample_games();
    });
    // The page of a game is in the way.
    window.click("Settings");
    window.click("to-games");
    window.click("game cs2.exe");
    window.click("Clips");
    window.turn_to(0);
    window.click("share");
    window.click("Set it up");
    assert_eq!(window.settings(Settings::here), Section::Sharing);
    assert!(window.is_in_sight("row discord") && window.is_typing());
    window.write(URL);
    window.keys("enter");
    assert_eq!(window.told(), connects());
    window.click("Clips");
    window.turn_to(0);
    window.click("share");
    assert!(window.is_there("Send"));
}
