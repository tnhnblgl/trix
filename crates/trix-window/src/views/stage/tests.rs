//! What the stage does with the mouse, the keys, and what the player says.

use std::path::Path;
use std::time::Duration;

use gpui::{
    KeyDownEvent, Keystroke, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    WindowVisibility, point, px,
};
use serde_json::json;

use super::Trouble;
use super::band::{END, HIGH};
use crate::memory::Memory;
use crate::model::playback::Playback;
use crate::model::text::sample;
use crate::model::trim::part_of;
use crate::stand_in::{FOLDER, Film, sample_library};
use crate::video::{How, Said, Spot};
use crate::views::tests::{Opened, open, open_with};

/// What a user can do in several ways.
type Deed = fn(&mut Opened<'_>);

impl Opened<'_> {
    pub(in crate::views) fn playback(&mut self) -> Playback {
        self.stage(|stage| stage.showing.as_ref().unwrap().playback.clone())
    }

    /// In and Out.
    pub(in crate::views) fn trim(&mut self) -> (u64, u64) {
        self.stage(|stage| {
            let trim = stage.showing.as_ref().unwrap().trim.as_ref().unwrap();
            (trim.from(), trim.to())
        })
    }

    fn volume(&mut self) -> u8 {
        self.stage(|stage| stage.speaker.volume.heard())
    }

    fn is_full(&mut self) -> bool {
        let window = self.cx.update(|window, _| window.is_fullscreen());
        assert_eq!(self.stage(|stage| stage.is_full()), window);
        window
    }

    /// The one that is being played.
    pub(in crate::views) fn film(&self) -> Film {
        self.cinema.last()
    }

    fn spot(&self) -> Spot {
        self.film().spot.unwrap()
    }

    /// What the player says next.
    pub(in crate::views) fn says(&mut self, said: Said) {
        self.film().says(said);
        self.cx.run_until_parked();
    }

    /// Where this moment of the clip is on the band.
    fn moment(&mut self, at: u64) -> Point<Pixels> {
        let (band, length) = (self.place("band"), self.playback().length());
        let wide = band.size.width - px(2.0 * END);
        band.origin + point(px(END) + wide * part_of(at, length), px(HIGH / 2.0))
    }

    /// Takes what is there with the mouse, and holds it.
    pub(in crate::views) fn grab(&mut self, at: Point<Pixels>) {
        self.point_at(at);
        self.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    pub(in crate::views) fn pull(&mut self, to: Point<Pixels>) {
        self.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    pub(in crate::views) fn let_go(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }
}

/// A window with the page of this clip.
fn on_page(cx: &mut TestAppContext, place: usize) -> Opened<'_> {
    let mut window = open(cx, sample_library());
    window.turn_to(place);
    window
}

/// A pixel of the band is about 20 ms.
fn is_about(at: u64, wanted: u64) -> bool {
    at.abs_diff(wanted) <= 25
}

// Playing.

#[gpui::test]
fn a_clip_plays_as_soon_as_its_page_is_open(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let (film, picture) = (window.film(), window.place("video"));
    let file = Path::new(FOLDER).join(format!("{}.mp4", window.id(2)));
    assert_eq!((film.file, film.how), (file, How::Page { volume: 100 }));
    assert!(film.playing);
    let spot = window.spot();
    assert_eq!((spot.bounds, spot.covered), (picture, 0.0));
    assert!((picture.size.width / picture.size.height - 1.6).abs() < 0.01, "{picture:?}");
    // Not before there is something to see.
    assert!(!film.shown);
    window.says(Said::Ready);
    assert!(window.film().shown);
    assert_eq!(window.cinema.films().len(), 1);
}

#[gpui::test]
fn the_file_knows_its_shape_and_the_library_its_length(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let before = window.place("video");
    window.says(Said::Opened { length: 14_983, size: (1080, 1920) });
    let picture = window.spot().bounds;
    assert!((picture.size.height / picture.size.width - 16.0 / 9.0).abs() < 0.01, "{picture:?}");
    // In the middle, and the row below it still has room.
    assert!((picture.center().x - before.center().x).abs() < px(1.0));
    assert!(picture.bottom() < window.place("band").top());
    assert!(window.place("export").bottom() <= px(760.0));
    // The recorder trims by what the library says.
    assert_eq!(window.playback().length(), 15_000);
}

#[gpui::test]
fn space_the_video_and_the_button_pause_it(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 1);
    let deeds: [(&str, Deed); 3] = [
        ("Space", |window| window.keys("space")),
        ("a click on the video", |window| window.click("video")),
        ("the button", |window| window.click("play")),
    ];
    for (name, deed) in deeds {
        deed(&mut window);
        assert!(!window.film().playing && !window.playback().is_on(), "{name}");
        deed(&mut window);
        assert!(window.film().playing && window.playback().is_on(), "{name}");
        assert!(window.page_has_the_keyboard(), "{name}");
    }
    assert_eq!((window.film().seeks.len(), window.cinema.films().len()), (0, 1));
}

#[gpui::test]
fn a_held_space_bar_pauses_once(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 1);
    window.keys("space");
    for _ in 0..3 {
        window.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("space").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    }
    assert!(!window.film().playing);
}

#[gpui::test]
fn at_its_end_a_clip_stops_and_can_start_over(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.says(Said::At { at: 14_983, seek: 0 });
    window.says(Said::Ended { seek: 0 });
    let playback = window.playback();
    assert_eq!((playback.at(), playback.is_on()), (15_000, false));
    window.keys("space");
    assert_eq!(window.film().seeks, [(0, 1)]);
    assert!(window.film().playing);
    // The player said that before it was sent back.
    window.says(Said::At { at: 14_999, seek: 0 });
    assert_eq!(window.playback().at(), 0);
    window.says(Said::At { at: 33, seek: 1 });
    assert_eq!(window.playback().at(), 33);
}

#[gpui::test]
fn the_playhead_goes_along(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    for at in [0, 5_700, 14_990] {
        window.says(Said::At { at, seek: 0 });
        let (there, wanted) = (window.place("playhead").center().x, window.moment(at).x);
        assert!((there - wanted).abs() < px(1.0), "{at}: {there:?} {wanted:?}");
    }
}

/// The game it made room for needs what a video takes, also one that is paused.
#[gpui::test]
fn a_minimised_window_has_no_video(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let show = |window: &mut Opened<'_>, visibility| {
        window.cx.simulate_visibility_change(visibility);
        window.cx.run_until_parked();
    };
    let films = |window: &Opened<'_>| window.cinema.films().len();
    window.says(Said::At { at: 5_700, seek: 0 });
    show(&mut window, WindowVisibility::Hidden);
    assert!(window.film().over);
    assert_eq!((films(&window), window.playback().at()), (1, 5_700));
    // It goes on where it was.
    show(&mut window, WindowVisibility::Visible);
    let film = window.film();
    assert_eq!((films(&window), film.playing, film.seeks), (2, true, vec![(5_700, 1)]));

    // What the user has paused stays like that.
    window.keys("space");
    show(&mut window, WindowVisibility::Hidden);
    show(&mut window, WindowVisibility::Visible);
    let film = window.film();
    assert_eq!((films(&window), film.playing, film.seeks), (3, false, vec![(5_700, 2)]));

    // One that is put on meanwhile waits as well.
    show(&mut window, WindowVisibility::Hidden);
    window.wait(Duration::from_secs(1));
    window.keys("right");
    window.wait(Duration::from_secs(1));
    assert_eq!(films(&window), 3);
    show(&mut window, WindowVisibility::Visible);
    let film = window.film();
    assert_eq!((films(&window), film.playing, film.over), (4, true, false));
    assert!(film.file.to_string_lossy().contains(&window.id(1)), "{:?}", film.file);
}

#[gpui::test]
fn a_clip_that_cannot_be_played_says_why(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 1);
    window.says(Said::Failed("0x80070002".to_string()));
    assert!(window.film().over);
    let trouble = window.stage(|stage| stage.showing.as_ref().unwrap().trouble);
    assert_eq!(trouble, Some(Trouble::Missing), "there is no such folder");
    for control in ["play", "band", "speaker", "fullscreen", "export"] {
        assert!(!window.is_there(control), "{control}");
    }
    window.keys("space i o ctrl-e");
    assert_eq!(window.told(), []);
    window.click("show-file");
    let args = json!({ "clip_id": window.id(1) });
    assert_eq!(window.told(), [("library.reveal".to_string(), args)]);

    window.wait(Duration::from_secs(1));
    window.keys("right");
    assert!(window.is_there("play") && !window.film().over);
}

// The band.

#[gpui::test]
fn a_press_on_the_band_leads_there(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let there = window.moment(9_000);
    window.click_at(there, Modifiers::none());
    let film = window.film();
    assert_eq!((film.seeks.len(), film.playing), (1, true));
    assert!(is_about(film.seeks[0].0, 9_000), "{:?}", film.seeks);
    // It is drawn there before the player has got that far.
    assert!((window.place("playhead").center().x - there.x).abs() < px(1.0));
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn the_video_stands_still_while_the_playhead_is_dragged(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let (five, nine) = (window.moment(5_000), window.moment(9_000));
    window.grab(five);
    // The button does not change: it will go on.
    assert!(!window.film().playing && window.playback().is_on());
    window.pull(nine);
    let there = window.playback().at();
    assert!(is_about(there, 9_000), "{there}");
    assert_eq!(window.film().seeks.last(), Some(&(there, 2)));
    window.let_go(nine);
    assert!(window.film().playing);
    assert_eq!(window.film().seeks.len(), 2);

    // Past the end there is nothing more to play.
    window.grab(nine);
    let outside = nine + point(px(2_000.0), px(-300.0));
    window.pull(outside);
    window.let_go(outside);
    let playback = window.playback();
    assert_eq!((playback.at(), playback.is_on()), (15_000, false));
    assert!(!window.film().playing);
}

/// The button was let go of over another window. Nobody said so.
#[gpui::test]
fn a_lost_mouse_button_does_not_drag_for_ever(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let (five, nine) = (window.moment(5_000), window.moment(9_000));
    window.grab(five);
    window.point_at(nine);
    assert!(window.film().playing);
    assert!(is_about(window.playback().at(), 5_000));
}

#[gpui::test]
fn both_ends_are_dragged_along_the_band(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    assert_eq!(window.trim(), (0, 15_000));
    let half = point(px(END / 2.0), px(0.0));
    let (from, to) = (window.moment(0) - half, window.moment(3_400) - half);
    window.grab(from);
    assert_eq!(window.trim(), (0, 15_000), "a press alone moves nothing");
    window.pull(to);
    window.let_go(to);
    // Where the recorder can cut.
    assert_eq!(window.trim(), (3_000, 15_000));

    let (from, to) = (window.moment(15_000) + half, window.moment(10_400) + half);
    window.grab(from);
    window.pull(to);
    window.let_go(to);
    let (from, to) = window.trim();
    assert!(from == 3_000 && is_about(to, 10_400), "{to}");
    // The clip has played on.
    assert!(window.film().playing && window.film().seeks.is_empty());
}

#[gpui::test]
fn the_playhead_and_both_ends_listen_to_keys(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let page = window.page();
    // Past the way back, the next clip, and the play button.
    window.keys("tab tab tab tab");
    window.keys("right shift-right end shift-left home");
    let seeks: Vec<u64> = window.film().seeks.iter().map(|(to, _)| *to).collect();
    assert_eq!(seeks, [5_000, 6_000, 15_000, 14_000, 0]);

    window.keys("tab right right left");
    assert_eq!(window.trim(), (1_000, 15_000));
    window.keys("end");
    assert_eq!(window.trim(), (14_000, 15_000));
    window.keys("home tab left shift-left");
    assert_eq!(window.trim(), (0, 13_900));
    // They are no arrows of the page meanwhile. Its other keys go on.
    assert_eq!(window.page(), page);
    window.keys("space");
    assert!(!window.film().playing);
}

// The trim.

#[gpui::test]
fn the_ends_are_set_at_the_playhead_and_saved(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 2);
    let id = window.id(2);
    window.says(Said::At { at: 2_900, seek: 0 });
    window.keys("i");
    window.says(Said::At { at: 10_400, seek: 0 });
    window.keys("o");
    assert_eq!(window.trim(), (2_000, 10_400));
    window.keys("ctrl-e");
    let args = json!({ "clip_id": id, "start_ms": 2_000, "end_ms": 10_400, "mode": "fast" });
    assert_eq!(window.told(), [("library.export".to_string(), args)]);
    assert_eq!(window.said(), ["Saved Untitled clip (trimmed)"]);
    // The new clip is before this one now, but this one is still what is being looked at.
    assert_eq!((window.page(), window.id(3)), (Some(id.clone()), id));
    assert_eq!((window.trim(), window.cinema.films().len()), ((2_000, 10_400), 1));
}

#[gpui::test]
fn what_is_wrong_is_not_saved(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.says(Said::At { at: 5_000, seek: 0 });
    window.keys("i");
    window.says(Said::At { at: 3_000, seek: 0 });
    window.keys("o ctrl-e");
    assert_eq!(window.trim(), (5_000, 3_000));
    window.click("export");
    assert_eq!(window.told(), []);

    window.says(Said::At { at: 8_000, seek: 0 });
    window.keys("o");
    window.click("export");
    assert_eq!(window.told().len(), 1);
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn a_clip_of_unknown_length_plays_but_is_not_trimmed(cx: &mut TestAppContext) {
    let mut clip = sample("20261220_135000");
    clip.duration_ms = 0;
    let mut window = open(cx, vec![clip]);
    window.turn_to(0);
    window.click("band");
    assert_eq!(window.film().seeks, [], "there is nowhere to go yet");
    assert!(!window.is_there("playhead"));

    window.says(Said::Opened { length: 8_000, size: (1920, 1080) });
    window.click("band");
    assert!(is_about(window.film().seeks[0].0, 4_000));
    assert!(window.is_there("playhead"));
    assert!(!window.is_there("trim-start") && !window.is_there("export"));
    window.keys("i o ctrl-e");
    assert_eq!(window.told(), []);
    assert_eq!(window.said(), ["This clip has no duration to trim."]);
}

// The volume.

#[gpui::test]
fn up_and_down_change_the_volume(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    assert!(!window.is_there("volume"));
    window.keys("down down up");
    assert_eq!((window.volume(), window.film().volume), (95, Some(95)));
    // For a moment it shows what has become of it.
    assert!(window.is_there("volume"));
    window.wait(Duration::from_secs(1));
    assert!(!window.is_there("volume"));
    window.keys("right");
    assert_eq!(window.film().how, How::Page { volume: 95 });
}

#[gpui::test]
fn the_wheel_changes_the_volume_on_the_speaker_only(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let (speaker, video) = (window.place("speaker").center(), window.place("video").center());
    window.wheel(speaker, 2.0);
    assert_eq!(window.volume(), 95);
    window.wheel(video, 1.0);
    assert_eq!(window.volume(), 95);
    window.wheel(speaker, -1.0);
    assert_eq!(window.volume(), 100);
}

#[gpui::test]
fn the_speaker_mutes(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.keys("down");
    window.click("speaker");
    assert_eq!(window.film().volume, Some(0));
    window.keys("down");
    assert_eq!(window.volume(), 0, "quieter is not louder");
    window.click("speaker");
    assert_eq!(window.film().volume, Some(95));
    // Louder is never silent.
    window.click("speaker");
    window.keys("up");
    assert_eq!(window.film().volume, Some(100));
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn the_slider_stays_as_long_as_it_is_wanted(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    let speaker = window.place("speaker");
    window.point_at(speaker.center());
    let slider = window.place("volume");
    assert!(slider.top() > speaker.bottom(), "nothing can be drawn over the video");
    // The way from one to the other leads over nothing.
    window.point_at(point(speaker.center().x, speaker.bottom() + px(2.0)));
    window.wait(Duration::from_millis(200));
    window.point_at(slider.center());
    window.wait(Duration::from_secs(5));
    assert!(window.is_there("volume"));

    window.grab(slider.center());
    assert_eq!(window.volume(), 50);
    let outside = slider.origin - point(px(200.0), px(100.0));
    window.pull(outside);
    window.wait(Duration::from_secs(5));
    assert!(window.is_there("volume"));
    assert_eq!(window.film().volume, Some(0));
    window.let_go(outside);
    window.wait(Duration::from_millis(250));
    assert!(!window.is_there("volume"));
}

#[gpui::test]
fn with_the_keyboard_on_the_speaker_the_slider_is_there(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.keys("tab tab tab tab tab tab tab");
    window.wait(Duration::from_secs(5));
    assert!(window.is_there("volume"));
    window.keys("down enter");
    assert_eq!(window.volume(), 0);
    window.wait(Duration::from_secs(5));
    window.keys("tab");
    assert!(!window.is_there("volume"));
}

#[gpui::test]
fn the_volume_is_the_one_of_last_time(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("trix-volume-{}.json", std::process::id()));
    let memory = Memory::from(file.as_path());
    memory.keep_volume(40);
    let mut window = open_with(cx, sample_library(), memory.clone());
    window.turn_to(0);
    assert_eq!(window.film().how, How::Page { volume: 40 });
    window.keys("up up");
    // Not at each step.
    assert_eq!(memory.volume(), Some(40));
    window.wait(Duration::from_millis(500));
    assert_eq!(memory.volume(), Some(50));
    // A clip that opens silent because of last week would look broken.
    window.click("speaker");
    window.wait(Duration::from_secs(1));
    assert_eq!((window.volume(), memory.volume()), (0, Some(50)));

    // And the window may be closed before that.
    window.keys("up");
    assert_eq!(memory.volume(), Some(50));
    let Opened { shell, cx, .. } = window;
    drop(shell);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(memory.volume(), Some(55));
    std::fs::remove_file(&file).unwrap();
}

// Fullscreen.

#[gpui::test]
fn in_fullscreen_there_is_only_the_video(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.click("fullscreen");
    assert!(window.is_full());
    for rest in ["Shots", "back", "favourite", "export"] {
        assert!(!window.is_there(rest), "{rest}");
    }
    let (bar, spot) = (window.place("bar"), window.spot());
    assert_eq!((spot.bounds.size.width, spot.radius), (px(1180.0), 0.0));
    assert_eq!(bar.bottom(), px(760.0));
    // Where the bar is, the video leaves room for it.
    assert_eq!(spot.covered, f32::from(spot.bounds.bottom() - bar.top()));
    assert!(spot.covered > 0.0);
    window.keys("down");
    assert_eq!(window.film().volume, Some(95));

    // One thing at a time.
    window.keys("escape");
    assert!(!window.is_full() && window.page().is_some());
    assert!(window.is_there("Shots"));
    assert_eq!(window.spot().covered, 0.0);
    assert_eq!((window.cinema.films().len(), window.film().over), (1, false));
    window.keys("escape");
    assert_eq!(window.page(), None);
}

#[gpui::test]
fn the_bar_goes_while_nothing_happens(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.click("fullscreen");
    window.wait(Duration::from_millis(1_900));
    assert!(window.is_there("bar"));
    window.wait(Duration::from_millis(100));
    assert!(!window.is_there("bar"));
    assert_eq!(window.spot().covered, 0.0);

    let (one, other) = (point(px(300.0), px(300.0)), point(px(301.0), px(300.0)));
    window.point_at(one);
    assert!(window.is_there("bar"));
    window.wait(Duration::from_secs(2));
    // Windows also says so when only what is under the pointer has changed.
    window.point_at(one);
    assert!(!window.is_there("bar"));
    window.point_at(other);
    assert!(window.is_there("bar"));
    window.wait(Duration::from_secs(2));
    window.keys("space");
    assert!(window.is_there("bar") && !window.film().playing);
    // Also one that does nothing else, and Tab, which would have nowhere to go.
    for key in ["a", "tab"] {
        window.wait(Duration::from_secs(2));
        assert!(!window.is_there("bar"), "{key}");
        window.keys(key);
        assert!(window.is_there("bar"), "{key}");
    }
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn a_click_on_the_bar_is_none_on_the_video_below_it(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.click("fullscreen");
    let (nine, bar) = (window.moment(9_000), window.place("bar"));
    window.click_at(nine, Modifiers::none());
    assert!(window.film().playing && window.film().seeks.len() == 1);
    window.click_at(bar.origin + point(px(4.0), px(4.0)), Modifiers::none());
    assert!(window.film().playing);
    // And the keys go on doing what they do on the page.
    window.click("speaker");
    window.keys("space");
    assert_eq!((window.volume(), window.film().playing), (0, false));
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn the_bar_does_not_go_away_from_under_anyone(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.click("fullscreen");
    let five = window.moment(5_000);
    window.grab(five);
    window.wait(Duration::from_secs(10));
    assert!(window.is_there("bar"));
    window.let_go(five);
    // The keyboard on one of its buttons.
    window.keys("tab");
    window.wait(Duration::from_secs(10));
    assert!(window.is_there("bar"));
    window.keys("enter");
    assert!(!window.film().playing);
    window.click("video");
    window.wait(Duration::from_secs(2));
    assert!(!window.is_there("bar"));
}

#[gpui::test]
fn the_keyboard_alone_leads_to_fullscreen_and_back(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.keys("tab tab tab tab tab tab tab tab enter");
    // The button it was on is gone, and so nothing keeps the bar there.
    assert!(window.is_full() && window.page_has_the_keyboard());
    window.wait(Duration::from_secs(2));
    assert!(!window.is_there("bar"));
    // The first one finds nowhere to go yet.
    window.keys("tab tab tab tab tab tab tab tab enter");
    assert!(!window.is_full() && window.page_has_the_keyboard());
    assert!(window.film().playing);
}

#[gpui::test]
fn one_can_go_on_to_the_next_clip_in_fullscreen(cx: &mut TestAppContext) {
    let mut window = on_page(cx, 0);
    window.click("fullscreen");
    window.wait(Duration::from_secs(1));
    window.keys("right");
    let second = window.id(1);
    assert!(window.is_full() && window.page() == Some(second));
    // The question stands in the panel.
    window.keys("delete");
    assert!(!window.is_full() && window.is_asking());
}
