//! What clicks and keys do on the Clips screen.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Bounds, Context, KeyDownEvent, Keystroke, Modifiers, Pixels, Point, TestAppContext, Window,
    point, px, size,
};
use serde_json::json;

use super::super::stage::Stage;
use super::super::tests::{Opened, open, what_is_told};
use super::Clips;
use crate::model::text::sample;
use crate::stand_in::{FOLDER, Film, sample_library};
use crate::video::{How, Said};

impl Clips {
    /// For a picture of the question while it is busy.
    pub fn pretend_to_delete(
        &self,
        how_far: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let confirm = self.confirm.as_ref().unwrap();
        confirm.update(cx, |confirm, cx| confirm.set_busy(how_far, window, cx));
    }

    /// Presses Share on the clip whose page is open.
    pub fn press_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.on_page().unwrap().meta.id.clone();
        self.share(&id, window, cx);
    }
}

impl Opened<'_> {
    pub(super) fn clips<R>(&mut self, read: impl FnOnce(&Clips) -> R) -> R {
        self.shell.read_with(self.cx, |shell, cx| read(shell.clips().read(cx)))
    }

    /// What is on the page of a clip.
    pub(in crate::views) fn stage<R>(&mut self, read: impl FnOnce(&Stage) -> R) -> R {
        self.shell.read_with(self.cx, |shell, cx| read(shell.clips().read(cx).stage.read(cx)))
    }

    /// Opens the page of this clip.
    pub(in crate::views) fn turn_to(&mut self, place: usize) {
        let id = self.id(place);
        let clips = self.shell.read_with(self.cx, |shell, _| shell.clips().clone());
        clips.update_in(self.cx, |clips, window, cx| clips.open(&id, window, cx));
        self.cx.run_until_parked();
    }

    /// The keys do there what the page does with them.
    pub(in crate::views) fn page_has_the_keyboard(&mut self) -> bool {
        let clips = self.shell.read_with(self.cx, |shell, _| shell.clips().clone());
        self.cx.update(|window, cx| clips.read(cx).page_focus.is_focused(window))
    }

    pub(in crate::views) fn id(&self, place: usize) -> String {
        self.recorder.recorder().clips[place].id.clone()
    }

    pub(super) fn title(&mut self, place: usize) -> String {
        self.clips(|clips| clips.library.clip(place).unwrap().meta.title.clone())
    }

    /// The clip with a ring around it.
    fn marked(&mut self) -> Option<usize> {
        self.clips(|clips| {
            let place = clips.library.selected();
            clips.library.is_selected(place).then_some(place)
        })
    }

    fn ticked(&mut self) -> Vec<usize> {
        self.clips(|clips| {
            (0..clips.library.len()).filter(|&place| clips.library.is_ticked(place)).collect()
        })
    }

    fn is_selecting(&mut self) -> bool {
        self.clips(|clips| clips.library.is_selecting())
    }

    /// The clip whose page is open.
    pub(in crate::views) fn page(&mut self) -> Option<String> {
        self.clips(|clips| {
            let clip = clips.library.clip(clips.library.selected());
            clips.page.then(|| clip.unwrap().meta.id.clone())
        })
    }

    /// The page of a clip plays it as well.
    fn previews(&self) -> Vec<Film> {
        let films = self.cinema.films().into_iter();
        films.filter(|film| film.how == How::Preview).collect()
    }

    fn scrolled(&mut self) -> f32 {
        self.clips(|clips| clips.gallery.scrolled())
    }

    fn has_menu(&mut self) -> bool {
        self.clips(|clips| clips.menu.is_some())
    }

    pub(super) fn is_renaming(&mut self) -> bool {
        self.clips(|clips| clips.renaming.is_some())
    }

    pub(in crate::views) fn is_asking(&mut self) -> bool {
        self.clips(|clips| clips.confirm.is_some())
    }

    /// Arrow keys would move the selection.
    fn list_has_the_keyboard(&mut self) -> bool {
        let clips = self.shell.read_with(self.cx, |shell, _| shell.clips().clone());
        self.cx.update(|window, cx| clips.read(cx).gallery.focus.is_focused(window))
    }

    /// On the picture of a clip, but on none of its buttons.
    fn on(&mut self, place: usize) -> Point<Pixels> {
        let id = self.id(place);
        self.place(&id).origin + point(px(44.0), px(44.0))
    }
}

/// In the middle of the picture of a card.
fn circle(card: Bounds<Pixels>) -> Point<Pixels> {
    card.origin + point(card.size.width / 2.0, px(83.0))
}

#[gpui::test]
fn one_click_selects_a_clip_and_two_open_it(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    assert_eq!(window.marked(), None);
    let at = window.on(2);
    window.click_at(at, Modifiers::none());
    assert_eq!((window.marked(), window.page()), (Some(2), None));
    assert!(window.list_has_the_keyboard());

    window.click_twice_at(at);
    let id = window.id(2);
    assert_eq!(window.page(), Some(id));
}

#[gpui::test]
fn the_circle_and_the_large_picture_open_with_one_click(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let id = window.id(1);
    let card = window.place(&id);
    window.click_at(circle(card), Modifiers::none());
    assert_eq!(window.page(), Some(id));

    window.keys("escape");
    let at = window.on(0);
    window.click_at(at, Modifiers::none());
    let id = window.id(0);
    assert_eq!(window.page(), Some(id));
}

#[gpui::test]
fn the_latest_clip_has_its_own_buttons(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let id = window.id(0);
    window.click("play-latest");
    assert_eq!(window.page().as_ref(), Some(&id));
    window.click("back");
    assert_eq!(window.page(), None);
    window.click("show-latest");
    assert_eq!(window.told(), [("library.reveal".to_string(), json!({ "clip_id": id }))]);
}

#[gpui::test]
fn esc_leads_back_to_where_the_list_was_left(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let middle = window.on(2);
    window.wheel(middle, 5.0);
    let scrolled = window.scrolled();
    assert!(scrolled > 200.0, "{scrolled}");
    let at = window.on(9);
    window.click_twice_at(at);
    assert!(window.page().is_some());
    window.keys("escape");
    assert_eq!((window.page(), window.marked()), (None, Some(9)));
    assert_eq!(window.scrolled(), scrolled);
    assert!(window.list_has_the_keyboard());
}

#[gpui::test]
fn the_right_button_opens_the_menu_at_the_pointer(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let at = window.on(3);
    window.right_click_at(at);
    assert!(window.has_menu());
    assert_eq!(window.marked(), Some(3));
    let first = window.place("Share");
    assert!(first.left() > at.x && first.left() < at.x + px(20.0), "{first:?}");
    assert!(first.top() > at.y && first.top() < at.y + px(20.0), "{first:?}");

    window.click("Favourite");
    let id = window.id(3);
    let said = json!({ "clip_id": id, "favorite": true });
    assert_eq!(window.told(), [("library.favorite".to_string(), said)]);
    assert!(!window.has_menu());
    assert!(window.list_has_the_keyboard());
}

#[gpui::test]
fn the_menu_never_leaves_the_window(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let last = window.id(4);
    let last = window.place(&last);
    window.right_click_at(last.top_right() + point(px(-4.0), px(44.0)));
    let first = window.place("Share");
    assert!(first.right() < px(1180.0), "{first:?}");
    window.right_click_at(point(px(60.0), px(745.0)));
    assert_eq!(window.marked(), Some(5));
    let last = window.place("Delete");
    assert!(last.bottom() < px(760.0), "{last:?}");
}

#[gpui::test]
fn the_button_of_a_card_opens_the_menu_under_it(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let id = window.id(2);
    let button = format!("more {id}");
    let at = window.on(2);
    window.point_at(at);
    window.click(&button);
    assert!(window.has_menu());
    let (button, first) = (window.place(&button), window.place("Share"));
    assert!(first.top() > button.bottom(), "{button:?} {first:?}");
    assert!(first.right() <= button.right(), "{button:?} {first:?}");

    // Another click on it closes the menu and opens no new one.
    window.click_at(button.center(), Modifiers::none());
    assert!(!window.has_menu());
    assert_eq!(window.marked(), Some(2));
}

#[gpui::test]
fn a_click_elsewhere_only_closes_the_menu(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let (one, other) = (window.on(1), window.on(4));
    window.right_click_at(one);
    window.click_at(other, Modifiers::none());
    assert_eq!((window.has_menu(), window.marked()), (false, Some(1)));

    // The right button opens the next one.
    window.right_click_at(one);
    window.right_click_at(other);
    assert_eq!((window.has_menu(), window.marked()), (true, Some(4)));

    window.wheel(one, 1.0);
    assert!(!window.has_menu());
    assert!(window.list_has_the_keyboard());
}

#[gpui::test]
fn the_menu_listens_to_keys(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("right right menu");
    assert_eq!((window.has_menu(), window.marked()), (true, Some(1)));
    // Down to the fourth, then a key the list would want.
    window.keys("down down down left enter");
    let id = window.id(1);
    assert_eq!(window.told(), [("library.reveal".to_string(), json!({ "clip_id": id }))]);
    assert_eq!((window.has_menu(), window.marked()), (false, Some(1)));

    window.keys("shift-f10");
    assert!(window.has_menu());
    window.keys("escape");
    assert_eq!((window.has_menu(), window.marked()), (false, Some(1)));
    window.keys("menu tab");
    assert!(!window.has_menu());
    assert!(window.list_has_the_keyboard());
    assert_eq!(window.told(), []);

    // Up from the last one, and Space chooses as Enter does.
    window.keys("menu end up space");
    let shown = ("library.reveal".to_string(), json!({ "clip_id": window.id(1) }));
    assert_eq!((window.has_menu(), window.told()), (false, vec![shown]));
}

#[gpui::test]
fn ctrl_and_shift_tick_clips(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let (one, four) = (window.on(1), window.on(4));
    window.click_at(one, Modifiers::control());
    assert!(window.is_selecting());
    assert_eq!(window.ticked(), [1]);
    window.click_at(four, Modifiers::shift());
    assert_eq!(window.ticked(), [1, 2, 3, 4]);
    // While clips are ticked, a plain click ticks as well.
    window.click_at(one, Modifiers::none());
    assert_eq!(window.ticked(), [2, 3, 4]);
    let card = window.id(1);
    let card = window.place(&card);
    window.click_at(circle(card), Modifiers::none());
    assert_eq!((window.ticked(), window.page()), (vec![1, 2, 3, 4], None));
}

#[gpui::test]
fn select_mode_has_a_bar_with_everything_it_can_do(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    assert!(!window.is_there("done"));
    window.click("select");
    assert!(window.is_selecting());
    window.click("tick-all");
    assert_eq!(window.ticked().len(), 21);
    window.click("untick-all");
    assert!(window.ticked().is_empty());
    // Resting buttons do nothing.
    window.click("delete-ticked");
    assert!(!window.is_asking());
    window.click("play-latest");
    assert_eq!(window.page(), None);
    window.click("done");
    assert!(!window.is_selecting());
    assert!(!window.is_there("done"));
}

/// The button that was pressed disappears together with Select mode. Where the
/// keyboard is now has to be drawn as well, or a screen reader does not know.
#[gpui::test]
fn after_deleting_several_the_keyboard_is_back_on_the_list(cx: &mut TestAppContext) {
    // Few enough to be on the screen all at once. Otherwise others would move up, and
    // their pictures would have everything drawn again anyway.
    let mut window = open(cx, sample_library()[..6].to_vec());
    let drawn = Rc::new(Cell::new(0));
    let clips = window.shell.read_with(window.cx, |shell, _| shell.clips().clone());
    clips.update_in(window.cx, |clips, window, cx| {
        let (drawn, list) = (Rc::clone(&drawn), clips.gallery.focus.clone());
        cx.on_focus(&list, window, move |_, _, _| drawn.set(drawn.get() + 1)).detach();
    });
    window.click("select");
    window.keys("right right space right space");
    window.click("delete-ticked");
    assert!(window.is_asking() && !window.list_has_the_keyboard());
    drawn.set(0);
    window.click("go");
    assert!(!window.is_selecting());
    assert!(window.list_has_the_keyboard());
    assert_eq!(drawn.get(), 1);
}

#[gpui::test]
fn the_keys_of_select_mode(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("shift-right shift-right");
    assert!(window.is_selecting());
    let ticked = window.ticked();
    assert_eq!(window.marked(), ticked.last().copied());
    window.keys("space");
    assert_eq!(window.ticked().len(), ticked.len() - 1);
    // Enter opens nothing by accident.
    window.keys("enter");
    assert_eq!(window.page(), None);
    window.keys("ctrl-a");
    assert_eq!(window.ticked().len(), 21);
    window.keys("escape");
    assert!(!window.is_selecting());
    assert!(window.ticked().is_empty());

    // The arrows only go. With Shift, Space ticks all on the way from the last one.
    window.click("select");
    window.keys("home right space right right right");
    assert_eq!((window.ticked(), window.marked()), (vec![1], Some(4)));
    window.keys("shift-space");
    assert_eq!(window.ticked(), [1, 2, 3, 4]);
}

#[gpui::test]
fn arrows_walk_through_the_clips_and_the_list_follows(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    // The first one only shows where the keys are.
    window.keys("right");
    assert_eq!(window.marked(), Some(0));
    window.keys("right down");
    assert_eq!(window.marked(), Some(5));
    window.keys("end");
    assert_eq!(window.marked(), Some(20));
    let last = window.id(20);
    let last = window.place(&last);
    assert!(last.bottom() <= px(760.0), "{last:?}");
    window.keys("escape");
    assert_eq!(window.marked(), None);
    window.keys("home enter");
    let first = window.id(0);
    assert_eq!(window.page(), Some(first));
}

#[gpui::test]
fn tab_stops_at_the_list_and_at_the_button_of_the_selected_clip(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let mut tabs = 0;
    while !window.list_has_the_keyboard() {
        window.keys("tab");
        tabs += 1;
        assert!(tabs < 12, "Tab never reaches the list");
    }
    // It shows where the keys are.
    assert_eq!(window.marked(), Some(0));
    window.keys("tab enter");
    let first = window.id(0);
    assert_eq!(window.page(), Some(first));

    // Past the three buttons of the latest clip and the two beside "Today".
    window.keys("escape right");
    window.keys("tab tab tab tab tab tab enter");
    let second = window.id(1);
    assert_eq!(
        window.clips(|clips| clips.menu.as_ref().map(|menu| menu.id.to_string())),
        Some(second)
    );
    // And no other card comes after it.
    window.keys("escape tab");
    for _ in 1..tabs {
        assert!(!window.list_has_the_keyboard());
        window.keys("tab");
    }
    assert!(window.list_has_the_keyboard());
}

#[gpui::test]
fn a_clip_is_renamed_in_its_place(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let id = window.id(2);
    let at = window.on(2);
    window.right_click_at(at);
    window.click("Rename");
    assert!(window.is_renaming());
    // Everything is selected, and the keys of the list type letters.
    window.write("a b");
    window.keys("left delete enter");
    assert!(!window.is_renaming());
    let said = json!({ "clip_id": id, "title": "a " });
    let told = window.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].0, "library.rename");
    assert!(told[0].1 == said || told[0].1["title"] == "a", "{told:?}");
    assert_eq!(window.title(2).trim(), "a");
    assert!(window.list_has_the_keyboard());
    assert_eq!(window.marked(), Some(2));
}

#[gpui::test]
fn esc_leaves_the_title_as_it_was_and_everything_else_saves_it(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let before = window.title(1);
    window.keys("right right menu down down enter");
    assert!(window.is_renaming());
    window.write("Nothing");
    window.keys("escape");
    assert_eq!((window.is_renaming(), window.title(1)), (false, before));
    assert_eq!(window.told(), []);
    assert!(window.list_has_the_keyboard());

    window.keys("menu down down enter");
    window.write("By a click");
    let other = window.on(4);
    window.click_at(other, Modifiers::none());
    assert_eq!((window.is_renaming(), window.title(1)), (false, "By a click".to_string()));
    assert_eq!(window.marked(), Some(4));

    window.keys("menu down down enter");
    window.write("By another window");
    window.cx.deactivate_window();
    window.cx.run_until_parked();
    assert_eq!((window.is_renaming(), window.title(4)), (false, "By another window".to_string()));
}

#[gpui::test]
fn the_field_has_a_menu_of_its_own(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("right right menu down down enter");
    let field = window.place("text").center();
    window.right_click_at(field);
    assert!(window.is_there("Select all"));
    window.click("Cut");
    assert!(window.is_renaming());
    window.write("New ");
    window.keys("ctrl-v enter");
    assert_eq!(window.title(1), "New Ace with the Deagle");
}

#[gpui::test]
fn deleting_asks_first(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let (id, next) = (window.id(2), window.id(3));
    let at = window.on(2);
    window.click_at(at, Modifiers::none());
    window.keys("delete");
    assert!(window.is_asking());
    // Enter keeps it, and so do Esc and a click beside the question. Keys and
    // clicks do nothing to the list meanwhile.
    window.keys("down enter");
    assert_eq!((window.is_asking(), window.marked()), (false, Some(2)));
    assert!(window.list_has_the_keyboard());
    window.keys("delete escape");
    assert!(!window.is_asking());
    window.keys("delete");
    let other = window.on(4);
    window.click_at(other, Modifiers::none());
    assert_eq!((window.is_asking(), window.marked()), (false, Some(2)));
    // Tab goes round between the two answers, in both directions.
    window.keys("delete tab tab enter");
    assert!(!window.is_asking());
    window.keys("delete shift-tab shift-tab enter");
    assert!(!window.is_asking());
    assert_eq!(window.told(), []);

    window.keys("delete tab enter");
    assert!(!window.is_asking());
    assert_eq!(window.told(), [("library.delete".to_string(), json!({ "clip_id": id }))]);
    // The next one takes its place.
    assert_eq!((window.marked(), window.id(2)), (Some(2), next));
    assert!(window.list_has_the_keyboard());
}

#[gpui::test]
fn what_could_not_be_deleted_stays_ticked(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let stuck = window.id(3);
    window.recorder.recorder().stuck = Some(stuck.clone().leak());
    let (one, four) = (window.on(1), window.on(4));
    window.click_at(one, Modifiers::control());
    window.click_at(four, Modifiers::shift());
    window.click("delete-ticked");
    assert!(window.is_asking());
    window.click("go");
    assert!(!window.is_asking());
    assert_eq!(window.told().len(), 4);
    assert_eq!(window.recorder.recorder().clips.len(), 18);
    let ticked = window.ticked();
    assert_eq!(ticked.len(), 1);
    assert_eq!(window.id(ticked[0]), stuck);
    let said = window.said();
    assert_eq!(said.len(), 1, "{said:?}");
}

#[gpui::test]
fn the_filter_shows_favourites_only(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.click("favourites");
    let favourites = window.clips(|clips| {
        assert!(clips.library.clips().all(|clip| clip.meta.favorite));
        clips.library.len()
    });
    assert_eq!(favourites, 4);
    // The latest of them is a card like all the others.
    assert!(!window.is_there("play-latest"));
    window.click("favourites");
    assert!(window.is_there("play-latest"));
}

#[gpui::test]
fn all_that_can_be_selected_is_what_the_filter_shows(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.cx.simulate_accessibility_activation();
    let is_offered = |window: &mut Opened<'_>, what: &str| {
        what_is_told(window).iter().any(|node| node["label"] == what)
    };
    window.click("select");
    assert!(is_offered(&mut window, "Select all"));
    window.click("favourites");
    window.click("select");
    assert!(is_offered(&mut window, "Select all favourites"));
    window.click("tick-all");
    assert_eq!(window.clips(|clips| clips.library.ticked().0), 4);
}

#[gpui::test]
fn without_favourites_there_is_a_way_back(cx: &mut TestAppContext) {
    let mut clips = sample_library();
    clips.iter_mut().for_each(|clip| clip.favorite = false);
    let mut window = open(cx, clips);
    window.click("favourites");
    assert!(window.clips(|clips| clips.library.is_empty()));
    window.click("all");
    assert_eq!(window.clips(|clips| clips.library.len()), 21);
}

#[gpui::test]
fn a_new_clip_does_not_move_what_is_being_looked_at(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let middle = window.on(2);
    window.wheel(middle, 5.0);
    let seen = window.id(8);
    let before = window.place(&seen);
    window.recorder.save(sample("20261220_140000"));
    window.cx.run_until_parked();
    assert_eq!(window.clips(|clips| clips.library.len()), 22);
    assert_eq!(window.place(&seen), before);

    // At the very top it is the new one that has to be seen.
    window.keys("home escape");
    window.recorder.save(sample("20261220_140100"));
    window.cx.run_until_parked();
    assert_eq!(window.scrolled(), 0.0);
    assert!(window.is_there("20261220_140100"));
}

/// It shows far more clips than it keeps the pictures of otherwise. Should it read
/// them again and again, the processor would never come to rest.
#[gpui::test]
fn a_very_large_window_comes_to_rest(cx: &mut TestAppContext) {
    let clips = (0..300).map(|number| {
        let (hour, minute) = (23 - number / 60, 59 - number % 60);
        sample(&format!("20261219_{hour:02}{minute:02}00"))
    });
    let mut window = open(cx, clips.collect());
    window.cx.simulate_resize(size(px(2560.0), px(1440.0)));
    let steps = (0..2_000).take_while(|_| window.cx.executor().tick()).count();
    let far_down = window.id(40);
    assert!(window.is_there(&far_down));
    assert!(steps < 2_000, "it is still reading");
}

#[gpui::test]
fn what_belongs_to_a_clip_goes_with_it(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let keep = window.recorder.recorder().clips[..2].to_vec();
    let folder = Path::new(r"D:\clips");

    window.keys("end menu");
    assert!(window.has_menu());
    window.recorder.use_folder(folder, keep.clone());
    window.cx.run_until_parked();
    assert!(!window.has_menu());
    window.keys("home");
    assert_eq!(window.marked(), Some(0));

    window.keys("enter");
    assert!(window.page().is_some());
    window.recorder.use_folder(Path::new(r"E:\clips"), Vec::new());
    window.cx.run_until_parked();
    assert_eq!(window.page(), None);
    assert!(window.clips(|clips| clips.library.is_empty()));
}

#[gpui::test]
fn a_list_that_could_not_be_read_can_be_asked_for_again(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.recorder.recorder().blind = true;
    window.recorder.save(sample("20261220_140000"));
    window.wait(Duration::from_secs(1));
    assert!(window.is_there("retry"));
    window.recorder.recorder().blind = false;
    window.click("retry");
    assert!(!window.is_there("retry"));
    assert_eq!(window.clips(|clips| clips.library.len()), 22);
}

#[gpui::test]
fn a_click_beside_the_clips_takes_the_mark_away(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let at = window.on(5);
    window.click_at(at, Modifiers::none());
    assert_eq!(window.marked(), Some(5));
    window.click_at(at + point(px(400.0), px(0.0)), Modifiers::none());
    assert_eq!(window.marked(), None);
}

/// What a user can do while a clip is playing in the list.
type Deed = fn(&mut Opened<'_>);

#[gpui::test]
fn space_plays_the_selected_clip_where_it_is(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("right right space");
    let films = window.cinema.films();
    assert_eq!(films.len(), 1);
    let id = window.id(1);
    assert_eq!(films[0].file, Path::new(FOLDER).join(format!("{id}.mp4")));
    let card = window.place(&id);
    let place = films[0].place();
    assert_eq!((place.origin, place.size.width), (card.origin, card.size.width));
    assert!(place.size.height < card.size.height, "the title stays in sight");
    // Not before there is something to see.
    assert!(!films[0].shown);
    films[0].says(Said::Ready);
    window.cx.run_until_parked();
    assert!(window.cinema.films()[0].shown);

    // It lies over the buttons. Nobody clicks what cannot be seen.
    window.click_at(circle(card), Modifiers::none());
    assert_eq!((window.page(), window.marked()), (None, Some(1)));
    assert!(!window.cinema.films()[0].over);

    window.keys("space");
    assert!(window.cinema.films()[0].over);
    assert_eq!(window.marked(), Some(1));
}

#[gpui::test]
fn the_latest_clip_plays_in_its_large_picture(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("space");
    let films = window.cinema.films();
    assert_eq!(films[0].place().size.width, px(460.0));
    assert_eq!(window.marked(), Some(0));
}

#[gpui::test]
fn a_clip_comes_into_sight_before_it_plays(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("end");
    let at = window.on(20);
    window.wheel(at, -20.0);
    window.keys("space");
    assert_eq!(window.marked(), Some(20));
    let place = window.cinema.films()[0].place();
    assert!(place.top() >= px(48.0) && place.bottom() <= px(760.0), "{place:?}");
    assert!(!window.cinema.films()[0].over);
}

#[gpui::test]
fn whatever_else_happens_stops_the_preview(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    let deeds: [(&str, Deed); 14] = [
        ("an arrow", |window| window.keys("right")),
        ("Esc", |window| window.keys("escape")),
        ("the menu", |window| window.keys("menu escape")),
        ("the question", |window| window.keys("delete escape")),
        ("Select mode", |window| window.keys("ctrl-a escape")),
        ("the page of the clip", |window| window.keys("enter escape")),
        ("the wheel", |window| {
            let at = window.on(2);
            window.wheel(at, 1.0);
        }),
        ("a click on another clip", |window| {
            let at = window.on(2);
            window.click_at(at, Modifiers::none());
        }),
        ("the filter", |window| {
            window.click("favourites");
            window.click("favourites");
        }),
        ("another screen", |window| {
            window.click("Shots");
            window.click("Clips");
        }),
        ("a message", |window| {
            window.recorder.tell("error", json!({ "cmd": "clip", "error": "disk full" }));
            window.cx.run_until_parked();
        }),
        ("a new clip", |window| {
            window.recorder.save(sample("20261220_140000"));
            window.cx.run_until_parked();
        }),
        ("another size of the window", |window| {
            window.cx.simulate_resize(size(px(900.0), px(700.0)));
            window.cx.run_until_parked();
        }),
        ("another window", |window| {
            window.cx.deactivate_window();
            window.cx.run_until_parked();
        }),
    ];
    for (number, (name, deed)) in deeds.into_iter().enumerate() {
        window.keys("home right space");
        let previews = window.previews();
        assert_eq!(previews.len(), number + 1, "{name}");
        assert!(!previews[number].over, "{name}");
        deed(&mut window);
        assert!(window.previews()[number].over, "{name} does not stop it");
    }
    // Of all of them only Esc leaves the mark where it was.
    window.keys("home right space escape");
    assert_eq!(window.marked(), Some(1));
    window.keys("escape");
    assert_eq!(window.marked(), None);
}

#[gpui::test]
fn a_held_space_bar_is_pressed_once(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("space");
    for _ in 0..3 {
        window.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("space").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    }
    let films = window.cinema.films();
    assert_eq!((films.len(), films[0].over), (1, false));
}

#[gpui::test]
fn a_clip_that_cannot_be_played_says_so(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.keys("space");
    window.cinema.films()[0].says(Said::Failed("0xC00D36C4".to_string()));
    window.cx.run_until_parked();
    assert!(window.cinema.films()[0].over);
    let said = window.said();
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("Clutch 1v3 on B site"), "{said:?}");
}
