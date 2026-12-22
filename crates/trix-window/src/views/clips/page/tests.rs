//! The page of a clip: how one gets there, on and away, and what its panel does.

use std::path::Path;
use std::time::Duration;

use gpui::{KeyDownEvent, Keystroke, TestAppContext, px};
use serde_json::json;

use super::super::super::tests::{Opened, open};
use crate::model::text::sample;
use crate::stand_in::sample_library;
use crate::video::Said;

type Deed = fn(&mut Opened<'_>);

/// A window with the page of this clip.
fn on_page(cx: &mut TestAppContext, place: usize) -> Opened<'_> {
    let mut window = open(cx, sample_library());
    window.turn_to(place);
    window
}

fn is_of(file: &Path, id: &str) -> bool {
    file.file_stem().is_some_and(|name| name == id)
}

#[gpui::test]
fn arrows_and_buttons_lead_to_the_clips_beside(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let deeds: [(&str, Deed, usize); 7] = [
        ("Left at the first clip", |window| window.keys("left"), 0),
        ("its button there", |window| window.click("previous"), 0),
        ("Right", |window| window.keys("right"), 1),
        ("the next one", |window| window.click("next"), 2),
        ("the previous one", |window| window.click("previous"), 1),
        ("Left", |window| window.keys("left"), 0),
        ("Right again", |window| window.keys("right"), 1),
    ];
    let mut films = 1;
    let mut before = 0;
    for (name, deed, there) in deeds {
        window.wait(Duration::from_secs(1));
        deed(&mut window);
        let id = window.id(there);
        assert_eq!(window.page().as_ref(), Some(&id), "{name}");
        films += usize::from(std::mem::replace(&mut before, there) != there);
        assert_eq!(window.cinema.films().len(), films, "{name}");
        assert!(is_of(&window.film().file, &id), "{name}");
        // Only one is ever playing.
        let playing = window.cinema.films().iter().filter(|film| !film.over).count();
        assert_eq!(playing, 1, "{name}");
        assert!(window.page_has_the_keyboard(), "{name}");
    }
    window.turn_to(20);
    window.keys("right");
    window.click("next");
    let last = window.id(20);
    assert_eq!(window.page(), Some(last));
}

#[gpui::test]
fn whoever_hurries_past_clips_opens_none_of_them(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    for _ in 0..6 {
        window.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("right").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
        window.wait(Duration::from_millis(30));
    }
    let id = window.id(6);
    assert_eq!(window.page().as_ref(), Some(&id));
    assert_eq!((window.cinema.films().len(), window.film().over), (1, true));
    // Paused before it is there: then it does not begin to play.
    window.keys("space");
    window.wait(Duration::from_millis(200));
    assert_eq!(window.cinema.films().len(), 2);
    assert!(is_of(&window.film().file, &id) && !window.film().playing);
}

#[gpui::test]
fn the_panel_does_what_the_menu_of_the_clip_does(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let id = window.id(2);
    window.click("favourite");
    window.click("show");
    let told = [
        ("library.favorite".to_string(), json!({ "clip_id": id, "favorite": true })),
        ("library.reveal".to_string(), json!({ "clip_id": id })),
    ];
    assert_eq!(window.told(), told);
    assert!(window.page_has_the_keyboard());

    window.click("rename");
    assert!(window.is_renaming());
    // The keys of the page type letters now.
    window.write("In i o");
    window.keys("space left delete enter");
    assert!(!window.is_renaming());
    assert_eq!(window.title(2).trim(), "In i o");
    assert!(window.page_has_the_keyboard());
    assert!(window.film().playing && window.cinema.films().len() == 1);
    assert_eq!(window.page(), Some(id));

    // Esc belongs to the title first.
    window.click("rename");
    window.write("Nothing");
    window.keys("escape");
    assert!(!window.is_renaming() && window.page().is_some());
    assert_eq!(window.title(2).trim(), "In i o");
}

#[gpui::test]
fn the_question_stands_in_the_panel(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let id = window.id(2);
    let buttons = window.place("favourite");
    let answers: [(&str, Deed); 4] = [
        ("Enter", |window| window.keys("enter")),
        ("Esc", |window| window.keys("escape")),
        ("Keep", |window| window.click("keep")),
        ("a press elsewhere", |window| window.click("title")),
    ];
    for (name, answer) in answers {
        window.keys("delete");
        assert!(window.is_asking(), "{name}");
        // Where the button was that asks, and the others.
        assert!(!window.is_there("favourite") && !window.is_there("delete"), "{name}");
        let keep = window.place("keep");
        assert!(keep.left() > buttons.left() && keep.top() > buttons.top(), "{name}");
        assert!(keep.top() < buttons.top() + px(150.0), "{name}");
        // The keys are only for the question.
        window.keys("right delete");
        assert_eq!(window.page().as_ref(), Some(&id), "{name}");
        answer(&mut window);
        assert!(!window.is_asking(), "{name}");
        assert!(window.page_has_the_keyboard(), "{name}");
    }
    assert_eq!(window.told(), []);
    assert!(!window.film().over);
}

#[gpui::test]
fn the_file_is_let_go_of_before_it_is_deleted(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let (id, next) = (window.id(2), window.id(3));
    window.cinema.holds_on.set(true);
    window.click("delete");
    window.click("go");
    let film = window.film();
    assert!(film.over && window.is_asking());
    assert_eq!(window.told(), [], "Windows would refuse");
    film.lets_go();
    window.cx.run_until_parked();
    assert_eq!(window.told(), [("library.delete".to_string(), json!({ "clip_id": id }))]);
    // It goes on with the one that comes after it.
    assert_eq!(window.page().as_ref(), Some(&next));
    assert!(!window.is_asking() && window.page_has_the_keyboard());
    window.wait(Duration::from_secs(1));
    assert!(is_of(&window.film().file, &next) && !window.film().over);
}

#[gpui::test]
fn windows_is_not_waited_for_for_ever(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    window.cinema.holds_on.set(true);
    window.keys("delete tab enter");
    window.wait(Duration::from_millis(1_900));
    assert_eq!(window.told(), []);
    window.wait(Duration::from_millis(100));
    assert_eq!(window.told().len(), 1);
}

#[gpui::test]
fn what_could_not_be_deleted_plays_on_where_it_was(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 1);
    let id = window.id(1);
    window.recorder.recorder().stuck = Some(id.clone().leak());
    window.says(Said::At { at: 4_000, seek: 0 });
    window.keys("delete tab enter");
    assert_eq!((window.told().len(), window.said().len()), (1, 1));
    assert_eq!(window.page(), Some(id));
    assert!(!window.is_asking());
    let films = window.cinema.films();
    assert_eq!((films.len(), films[0].over, films[1].over), (2, true, false));
    assert_eq!(films[1].seeks, [(4_000, 1)]);
    assert!(films[1].playing);
}

#[gpui::test]
fn after_the_last_clip_there_is_no_page(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library()[..1].to_vec());
    window.turn_to(0);
    window.keys("delete tab enter");
    assert_eq!(window.page(), None);
    assert!(window.clips(|clips| clips.library.is_empty()));
    assert!(window.film().over);
}

#[gpui::test]
fn the_last_one_of_the_list_is_followed_by_the_one_before_it(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 20);
    let before = window.id(19);
    window.keys("delete tab enter");
    assert_eq!(window.page(), Some(before));
}

#[gpui::test]
fn whoever_leaves_the_page_stops_the_video(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let deeds: [(&str, Deed); 5] = [
        ("Esc", |window| window.keys("escape")),
        ("the way back", |window| window.click("back")),
        ("the tab it belongs to", |window| window.click("Clips")),
        ("another tab", |window| window.click("Shots")),
        ("the end of the recorder", |window| {
            window.recorder.disconnect();
            window.wait(Duration::from_secs(60));
            assert!(
                window
                    .shell
                    .read_with(window.cx, |shell, _| { shell.recorder().stopped().is_some() })
            );
        }),
    ];
    for (name, deed) in deeds {
        window.turn_to(5);
        assert!(!window.film().over, "{name}");
        deed(&mut window);
        assert!(window.film().over, "{name} does not stop it");
        assert_eq!(window.page(), None, "{name}");
        window.recorder.connect();
        window.cx.run_until_parked();
        window.click("Clips");
        // The list is where the clip is.
        let marked = window.clips(|clips| clips.library.is_selected(5));
        assert!(marked, "{name}");
        let id = window.id(5);
        assert!(window.is_there(&id), "{name}");
    }
}

#[gpui::test]
fn a_new_clip_does_not_turn_the_page(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let (id, before) = (window.id(2), window.id(1));
    window.recorder.save(sample("20261220_140000"));
    window.cx.run_until_parked();
    assert_eq!((window.page(), window.id(3)), (Some(id.clone()), id));
    assert_eq!(window.cinema.films().len(), 1);
    window.keys("left");
    assert_eq!(window.page(), Some(before));
}
