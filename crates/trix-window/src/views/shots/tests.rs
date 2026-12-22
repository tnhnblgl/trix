//! What clicks and keys do on the Shots screen.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{Modifiers, Pixels, Point, TestAppContext, point, px, size};
use serde_json::json;

use super::super::tests::{Opened, open_after};
use super::super::thumbs::Extent;
use super::viewer::REST;
use super::{Screenshots, list};
use crate::memory::Memory;
use crate::stand_in::{sample_library, sample_shots};
use crate::video::sample::picture;

impl Opened<'_> {
    fn shots<R>(&mut self, read: impl FnOnce(&Screenshots) -> R) -> R {
        self.shell.read_with(self.cx, |shell, cx| read(shell.shots().read(cx)))
    }

    fn shot(&self, place: usize) -> String {
        self.recorder.recorder().shots[place].id.clone()
    }

    /// The one with a ring around it.
    fn marked_shot(&mut self) -> Option<usize> {
        self.shots(|screen| {
            let place = screen.shots.selected();
            screen.shots.is_selected(place).then_some(place)
        })
    }

    /// The place of the one that is shown large.
    fn viewed(&mut self) -> Option<usize> {
        self.shots(|screen| screen.shots.viewed().map(|_| screen.shots.selected()))
    }

    fn is_asking_about_a_shot(&mut self) -> bool {
        self.shots(|screen| screen.confirm.is_some())
    }

    fn shots_have_the_keyboard(&mut self) -> bool {
        let shots = self.shell.read_with(self.cx, |shell, _| shell.shots().clone());
        self.cx.update(|window, cx| {
            shots.read(cx).focus().is_some_and(|focus| focus.is_focused(window))
        })
    }

    /// On the picture of one of them, but on none of its buttons.
    fn on_shot(&mut self, place: usize) -> Point<Pixels> {
        let id = self.shot(place);
        self.place(&id).origin + point(px(44.0), px(44.0))
    }
}

fn some(place: usize) -> Option<usize> {
    Some(place)
}

/// The Shots tab of a window whose recorder has 17 of them.
fn open_shots(cx: &mut TestAppContext) -> Opened<'_> {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().shots = sample_shots();
    });
    window.click("Shots");
    window
}

/// The same with their files, in a folder of this name.
fn open_real_shots<'a>(cx: &'a mut TestAppContext, name: &str) -> (Opened<'a>, PathBuf) {
    let folder = std::env::temp_dir().join(format!("trix-{name}-{}", std::process::id()));
    let shots = folder.join("Screenshots");
    std::fs::create_dir_all(&shots).unwrap();
    for (number, shot) in sample_shots().iter().enumerate().take(4) {
        picture(&shots.join(format!("{}.jpg", shot.id)), (320, 200), number);
    }
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        let mut recorder = recorder.recorder();
        recorder.shots = sample_shots();
        recorder.folder = folder.clone();
    });
    window.click("Shots");
    (window, folder)
}

#[gpui::test]
fn they_are_read_when_somebody_comes_to_see_them(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().shots = sample_shots();
    });
    assert_eq!(window.shots(|screen| screen.shots.len()), 0);
    window.click("Shots");
    assert_eq!(window.shots(|screen| screen.shots.len()), 17);
    // Somebody deletes one in the Explorer. Nobody tells.
    let gone = window.shot(3);
    window.recorder.recorder().shots.remove(3);
    window.click("Clips");
    window.click("Shots");
    assert!(!window.is_there(&gone));
}

#[gpui::test]
fn one_click_shows_it_large_and_esc_leads_back(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    assert_eq!((window.marked_shot(), window.viewed()), (None, None));
    let at = window.on_shot(2);
    window.click_at(at, Modifiers::none());
    assert_eq!(window.viewed(), some(2));
    assert!(window.is_there("picture") && window.shots_have_the_keyboard());

    window.keys("escape");
    assert_eq!((window.marked_shot(), window.viewed()), (some(2), None));
    assert!(window.shots_have_the_keyboard());
    window.keys("enter");
    assert_eq!(window.viewed(), some(2));
    window.click("back");
    assert_eq!(window.viewed(), None);
}

#[gpui::test]
fn the_keys_go_from_one_to_the_next(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    window.keys("right");
    assert_eq!(window.marked_shot(), some(0), "the first only shows where they are");
    window.keys("right right left down");
    // Five are of today, four in a row.
    assert_eq!(window.marked_shot(), some(4));
    window.keys("end");
    assert_eq!(window.marked_shot(), some(16));
    assert!(window.shots(|screen| screen.gallery.scrolled()) > 100.0);
    window.keys("home enter left");
    assert_eq!(window.viewed(), some(0), "there is none before the first");
    window.keys("right right");
    assert_eq!(window.viewed(), some(2));
    window.click("previous");
    window.keys("left right");
    assert_eq!(window.viewed(), some(1), "the button leaves the keys where they were");
    window.keys("escape escape");
    assert_eq!((window.marked_shot(), window.viewed()), (None, None));
}

#[gpui::test]
fn each_card_copies_with_one_click(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    let id = window.shot(1);
    let at = window.on_shot(1);
    window.point_at(at);
    window.click(&format!("copy {id}"));
    assert_eq!(window.viewed(), None);
    assert_eq!(window.told(), [("shots.copy".to_string(), json!({ "shot_id": id }))]);
    assert_eq!(window.said(), ["Screenshot copied"]);
}

#[gpui::test]
fn the_menu_opens_with_the_right_button_and_from_the_card(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    let id = window.shot(1);
    let at = window.on_shot(1);
    window.right_click_at(at);
    assert_eq!(window.marked_shot(), some(1));
    window.click("Show in folder");
    window.click(&format!("more {id}"));
    window.click("Copy");
    let asked = |command: &str| (command.to_string(), json!({ "shot_id": id }));
    assert_eq!(window.told(), [asked("shots.reveal"), asked("shots.copy")]);
    window.keys("menu");
    assert!(window.shots(|screen| screen.menu.is_some()));
    window.keys("escape");
    assert!(window.shots(|screen| screen.menu.is_none()));
    assert!(window.shots_have_the_keyboard());
    // It would stay where it is while the list moves away from under it.
    let at = window.on_shot(1);
    window.right_click_at(at);
    let beside = window.on_shot(3);
    window.wheel(beside, 2.0);
    assert!(window.shots(|screen| screen.menu.is_none()));
}

#[gpui::test]
fn deleting_asks_first(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    let (first, second) = (window.shot(0), window.shot(1));
    window.keys("right delete");
    assert!(window.is_asking_about_a_shot());
    window.keys("enter");
    assert!(!window.is_asking_about_a_shot(), "the keys start on Keep");
    assert!(window.told().is_empty() && window.is_there(&first));

    window.keys("delete tab enter");
    assert_eq!(window.told(), [("shots.delete".to_string(), json!({ "shot_id": first }))]);
    assert!(!window.is_asking_about_a_shot() && !window.is_there(&first));
    assert_eq!(window.said(), ["Screenshot deleted"]);
    let marked = window.marked_shot().unwrap();
    assert_eq!(window.shot(marked), second);
    assert!(window.shots_have_the_keyboard());
}

#[gpui::test]
fn after_one_that_is_deleted_the_viewer_shows_the_next(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().shots = sample_shots().split_off(15);
    });
    window.click("Shots");
    let last = window.shot(1);
    window.keys("right enter delete");
    window.click("go");
    assert_eq!(window.viewed(), some(0));
    assert_eq!(window.shot(0), last);
    assert!(window.shots_have_the_keyboard());
    window.click("delete");
    window.click("go");
    assert_eq!(window.viewed(), None);
    assert!(window.is_there("headline"));
}

#[gpui::test]
fn one_that_cannot_be_deleted_stays(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    let id = window.shot(0);
    window.recorder.recorder().stuck = Some(id.clone().leak());
    window.keys("right delete tab enter");
    assert!(window.is_there(&id) && !window.is_asking_about_a_shot());
    assert_eq!(window.said(), ["file in use"]);
}

#[gpui::test]
fn a_new_one_moves_nothing_that_is_looked_at(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    window.keys("right right enter");
    window.recorder.shoot("20261220_135100");
    window.cx.run_until_parked();
    assert_eq!(window.viewed(), some(2), "the same one, further down");
    assert_eq!(window.said(), ["Screenshot saved"]);
    window.keys("escape end");
    let last = window.shot(17);
    let before = window.place(&last);
    window.recorder.shoot("20261220_135130");
    window.cx.run_until_parked();
    assert_eq!(window.place(&last), before);
}

#[gpui::test]
fn whoever_leaves_comes_back_to_the_list(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    window.keys("right enter");
    window.click("Clips");
    window.click("Shots");
    assert_eq!(window.viewed(), None);
    // The tab leads there as well.
    window.keys("enter");
    let at = window.on_shot(1);
    window.click_at(at, Modifiers::none());
    assert_eq!(window.viewed(), some(1));
    window.click("Shots");
    assert_eq!(window.viewed(), None);
}

#[gpui::test]
fn a_folder_that_cannot_be_read_can_be_tried_again(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        let mut recorder = recorder.recorder();
        recorder.shots = sample_shots();
        recorder.blind = true;
    });
    window.click("Shots");
    let first = window.shot(0);
    assert!(window.is_there("retry") && !window.is_there(&first));
    window.recorder.recorder().blind = false;
    window.click("retry");
    assert!(window.is_there(&first) && !window.is_there("retry"));
}

#[gpui::test]
fn without_a_recorder_nothing_is_lost(cx: &mut TestAppContext) {
    let mut window = open_shots(cx);
    window.keys("right enter");
    window.recorder.disconnect();
    window.cx.run_until_parked();
    assert_eq!(window.viewed(), some(0));
    window.recorder.connect();
    window.cx.run_until_parked();
    assert_eq!(window.viewed(), some(0));
}

// The picture itself.

/// How many pixels of the screen the picture covers.
fn room(window: &mut Opened<'_>) -> (u32, u32) {
    let place = window.place("picture").size;
    let scale = window.cx.update(|window, _| window.scale_factor());
    super::super::fitted::in_pixels(place, scale)
}

/// How many pixels the one that was read has.
fn has(window: &mut Opened<'_>) -> Option<(i32, i32)> {
    window.shots(|screen| {
        let picture = screen.viewer.picture.as_ref()?.size(0);
        Some((picture.width.0, picture.height.0))
    })
}

#[gpui::test]
fn it_is_as_large_as_the_place_it_covers(cx: &mut TestAppContext) {
    let (mut window, folder) = open_real_shots(cx, "shots-size");
    // Pixels are few in a test: the pictures are of 320 by 200.
    window.cx.simulate_resize(size(px(200.0), px(190.0)));
    window.cx.run_until_parked();
    window.keys("right enter");
    let covers = room(&mut window);
    assert!(covers.0 < 320, "{covers:?}");
    let found = has(&mut window).unwrap();
    assert!((found.0 - covers.0 as i32).abs() <= 1, "{found:?} for {covers:?}");
    assert!((found.1 - covers.1 as i32).abs() <= 1, "{found:?} for {covers:?}");

    // The window gets smaller, and keeps getting smaller for a while.
    window.cx.simulate_resize(size(px(180.0), px(170.0)));
    window.cx.run_until_parked();
    assert_eq!(has(&mut window), Some(found), "it is stretched until then");
    window.wait(REST);
    let smaller = has(&mut window).unwrap();
    assert!(smaller.0 < found.0, "{smaller:?}");
    assert_eq!(smaller.0 as u32, room(&mut window).0);

    window.keys("escape");
    assert_eq!(has(&mut window), None, "it takes no memory in the list");
    std::fs::remove_dir_all(folder).unwrap();
}

#[gpui::test]
fn the_last_one_wins(cx: &mut TestAppContext) {
    let (mut window, folder) = open_real_shots(cx, "shots-hurry");
    window.keys("right enter");
    // An arrow is held down: they come faster than any picture can be read.
    window.cx.update(|window, cx| {
        for _ in 0..3 {
            window.dispatch_keystroke(gpui::Keystroke::parse("right").unwrap(), cx);
        }
    });
    window.cx.run_until_parked();
    assert_eq!(window.viewed(), some(3));
    let shown = window.shots(|screen| {
        let viewer = &screen.viewer;
        (viewer.made_of.clone().unwrap().0, viewer.wanted.clone().unwrap(), viewer.is_there())
    });
    assert_eq!(shown.0, shown.1);
    assert!(shown.2 && has(&mut window).is_some());

    // There is no file for the fifth.
    window.keys("right");
    assert_eq!(has(&mut window), None);
    assert!(window.told().is_empty());
    let id = window.shot(4);
    window.click("show-file");
    assert_eq!(window.told(), [("shots.reveal".to_string(), json!({ "shot_id": id }))]);
    window.keys("left");
    assert!(has(&mut window).is_some() && !window.is_there("show-file"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[gpui::test]
fn a_card_without_a_small_picture_shows_the_large_one(cx: &mut TestAppContext) {
    let (mut window, folder) = open_real_shots(cx, "shots-thumbs");
    let small =
        window.shots(|screen| screen.shots.thumbnail(&screen.shots.shot(0).unwrap().meta.id));
    assert!(!small.exists());
    let size = Extent::exactly((160, 100));
    let read = |file: &PathBuf| list::read(file, size).map(|picture| picture.size(0).width.0);
    assert_eq!(read(&small), Some(160), "out of the large one");
    picture(&small, (170, 100), 0);
    assert_eq!(read(&small), Some(170));
    std::fs::remove_dir_all(folder).unwrap();
}

#[gpui::test]
fn it_says_after_a_while_that_they_are_on_their_way(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |_, _| {});
    window.recorder.disconnect();
    window.cx.run_until_parked();
    window.click("Shots");
    assert!(!window.is_there("headline"));
    window.wait(Duration::from_millis(400));
    window.recorder.connect();
    window.cx.run_until_parked();
    assert!(window.is_there("headline"), "there are none");
}
