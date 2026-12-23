//! What the page of a clip does about Discord, and what is said about it elsewhere.

use gpui::{ClipboardItem, Modifiers, TestAppContext, point, px};
use serde_json::{Value, json};
use trix_proto::share::{Channel, Part, Stage as Far};

use super::super::super::shell::Tab;
use super::super::super::tests::{Opened, open, open_after, what_is_told};
use crate::memory::Memory;
use crate::model::text::shared;
use crate::stand_in::{LINK, StandIn, sample_library};
use crate::video::Said;

type Deed = fn(&mut Opened<'_>);

/// A clip that Discord takes as it is, and one that is too large for it.
const SMALL: usize = 0;
const LARGE: usize = 1;

/// How the card of a clip on its way begins, and how it goes on.
const ON_ITS_WAY: &str = "Sending to Discord";
const GOES_ON: &str = "Goes on if you close the window.";

fn has_a_channel(recorder: &StandIn) {
    recorder.recorder().share.channel = Some(Channel { name: "Trix clips".to_string() });
}

/// A window with the page of this clip. Clips go to a channel.
fn on_page(cx: &mut TestAppContext, place: usize) -> Opened<'_> {
    let clips = sample_library();
    let mut window =
        open_after(cx, clips, Memory::default(), |recorder, _| has_a_channel(recorder));
    window.turn_to(place);
    window
}

/// A window with the page of a clip that is on Discord.
fn on_page_of_a_sent_one(cx: &mut TestAppContext) -> Opened<'_> {
    let mut clips = sample_library();
    clips[SMALL].shared = Some(shared());
    let mut window =
        open_after(cx, clips, Memory::default(), |recorder, _| has_a_channel(recorder));
    window.turn_to(SMALL);
    window
}

fn command(name: &str, args: Value) -> (String, Value) {
    (name.to_string(), args)
}

impl Opened<'_> {
    /// The heading of the card, or nothing.
    fn card(&mut self) -> &'static str {
        self.clips(|clips| clips.card.as_ref().map_or("", |card| card.title))
    }

    fn card_says(&mut self) -> String {
        self.clips(|clips| clips.card.as_ref().unwrap().text.text.clone())
    }

    /// Whether everything else waits for an answer.
    fn is_asked(&mut self) -> bool {
        self.clips(|clips| clips.asking.is_some())
    }

    /// Sends the clip whose page is open, and it is on its way.
    fn send(&mut self) -> String {
        let id = self.page().unwrap();
        self.click("share");
        self.keys("tab enter");
        assert_eq!(self.told().len(), 1);
        id
    }

    fn gets_to(&mut self, id: &str, far: Far) {
        self.recorder.gets_to(id, far);
        self.cx.run_until_parked();
    }

    fn arrives(&mut self, id: &str) {
        self.recorder.arrives(id);
        self.cx.run_until_parked();
    }
}

fn failed(why: &str) -> Far {
    Far::Failed { why: why.to_string() }
}

// The question.

#[gpui::test]
fn nothing_is_sent_before_somebody_has_said_so(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let id = window.id(SMALL);
    let answers: [(&str, Deed); 4] = [
        ("Enter", |window| window.keys("enter")),
        ("Esc", |window| window.keys("escape")),
        ("Cancel", |window| window.click("Cancel")),
        ("a press elsewhere", |window| window.click("title")),
    ];
    for (name, answer) in answers {
        window.click("share");
        assert_eq!((window.card(), window.is_asked()), ("Send to Discord?", true), "{name}");
        assert!(!window.is_there("share") && !window.is_there("delete"), "{name}");
        // The keys are only for the question.
        window.keys("right delete i ctrl-e");
        assert_eq!((window.page().as_ref(), window.is_asking()), (Some(&id), false), "{name}");
        answer(&mut window);
        assert_eq!((window.card(), window.is_asked()), ("", false), "{name}");
        assert!(window.is_there("share") && window.page_has_the_keyboard(), "{name}");
    }
    assert_eq!(window.told(), []);

    // Tab goes round between the answers, in both directions.
    window.click("share");
    window.keys("tab tab shift-tab enter");
    let sent = command("share.send", json!({ "clip_id": id, "shrink": false }));
    assert_eq!(window.told(), [sent]);
    assert_eq!((window.card(), window.is_asked()), (ON_ITS_WAY, false));
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn without_a_channel_the_way_leads_to_the_settings(cx: &mut TestAppContext) {
    let mut window = open(cx, sample_library());
    window.turn_to(SMALL);
    window.click("share");
    assert_eq!((window.card(), window.is_asked()), ("Send clips to Discord", true));
    window.click("Set it up");
    assert_eq!(window.shell.read_with(window.cx, |shell, _| shell.tab()), Tab::Settings);
    // It does not wait on the page until somebody comes back.
    window.click("Clips");
    window.turn_to(SMALL);
    assert_eq!((window.card(), window.is_asked()), ("", false));
    assert_eq!(window.told(), []);
}

#[gpui::test]
fn a_clip_that_is_too_large_can_be_shrunk(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    let id = window.id(LARGE);
    window.click("share");
    assert_eq!((window.card(), window.is_asked()), ("Too large for this server", true));
    assert!(window.is_there("Shrink to fit") && window.is_there("Trim it"));
    // From Cancel round both ways and back.
    window.keys("tab tab tab enter");
    assert_eq!((window.card(), window.told()), ("", vec![]));
    window.click("share");
    window.click("Shrink to fit");
    let sent = command("share.send", json!({ "clip_id": id, "shrink": true }));
    assert_eq!(window.told(), [sent]);
    window.gets_to(&id, Far::Shrinking { percent: 42 });
    assert_eq!(window.card(), ON_ITS_WAY);
    assert_eq!(window.card_says(), format!("Shrinking to fit, 42%. {GOES_ON}"));
}

/// Whoever goes to the next clip in fullscreen, or comes back later, is not asked about
/// the one before.
#[gpui::test]
fn the_question_ends_with_the_page(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    let leave: [(&str, Deed); 3] = [
        ("another tab", |window| {
            window.click("Shots");
            window.click("Clips");
        }),
        ("back to the list", |window| window.click("back")),
        ("the next clip", |window| window.keys("right")),
    ];
    for (name, leave) in leave {
        window.turn_to(LARGE);
        window.click("share");
        window.click("Trim it");
        assert_eq!(window.card(), "Choose the part to send", "{name}");
        leave(&mut window);
        assert_eq!(window.card(), "", "{name}");
        window.turn_to(LARGE);
        assert_eq!((window.card(), window.is_asked()), ("", false), "{name}");
        assert_eq!(window.trim(), (0, 14_300), "{name}");
    }
}

#[gpui::test]
fn the_menu_of_a_clip_asks_on_its_page(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    window.keys("escape");
    let id = window.id(3);
    let at = window.place(&id).center();
    window.right_click_at(at);
    window.click("Share");
    assert_eq!((window.page().as_ref(), window.is_asked()), (Some(&id), true));
    window.keys("escape");
    assert_eq!((window.page().as_ref(), window.is_asked()), (Some(&id), false));
    assert!(window.page_has_the_keyboard());

    // With the keys alone it is the first one of the menu.
    window.keys("escape menu enter tab enter");
    let sent = command("share.send", json!({ "clip_id": id, "shrink": false }));
    assert_eq!(window.told(), [sent]);
}

#[gpui::test]
fn a_recorder_without_the_program_for_it_offers_nothing(cx: &mut TestAppContext) {
    let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
        recorder.recorder().share.available = false;
    });
    window.keys("right menu");
    assert!(window.is_there("Favourite") && !window.is_there("Share"));
    window.keys("down enter");
    assert!(window.is_renaming(), "the others have moved up");
    window.turn_to(SMALL);
    assert!(window.is_there("favourite") && !window.is_there("share"));
}

// The part to send.

#[gpui::test]
fn a_part_of_it_can_be_sent(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    let id = window.id(LARGE);
    window.says(Said::At { at: 5_200, seek: 0 });
    window.keys("i");
    assert_eq!(window.trim(), (5_000, 14_300));

    window.click("share");
    window.click("Trim it");
    assert_eq!((window.card(), window.is_asked()), ("Choose the part to send", false));
    assert!(window.page_has_the_keyboard() && !window.is_there("export"));
    // The last part that fits, seen from where it begins.
    assert_eq!((window.trim(), window.playback().at()), ((3_000, 14_300), 3_000));
    assert_eq!(window.film().seeks.last().map(|(to, _)| *to), Some(3_000));
    // The key that saves a trim is not for this one.
    window.keys("ctrl-e");
    assert_eq!(window.told(), []);

    // It can be another one.
    window.says(Said::At { at: 1_500, seek: 1 });
    window.keys("i");
    window.click("send-part");
    assert_eq!((window.trim(), window.told()), ((1_000, 14_300), vec![]), "too large");
    window.says(Said::At { at: 9_000, seek: 1 });
    window.keys("o");
    window.click("send-part");
    let sent = json!({ "clip_id": id, "shrink": false, "start_ms": 1_000, "end_ms": 9_000 });
    assert_eq!(window.told(), [command("share.send", sent)]);
    assert_eq!(window.card(), ON_ITS_WAY);
    let part = window.recorder.recorder().share.jobs[0].part;
    assert_eq!(part, Some(Part { start_ms: 1_000, end_ms: 9_000 }));

    // Their own trim is as they have left it.
    assert_eq!(window.trim(), (5_000, 14_300));
    assert!(window.is_there("export") && !window.is_there("send-part"));
}

#[gpui::test]
fn whoever_does_not_want_to_send_a_part_stays_on_the_page(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    let id = window.id(LARGE);
    let ways: [Deed; 2] = [|window| window.click("keep-part"), |window| window.keys("escape")];
    for leave in ways {
        window.click("share");
        window.click("Trim it");
        assert!(window.is_there("send-part"));
        leave(&mut window);
        assert_eq!((window.card(), window.page().as_ref()), ("", Some(&id)));
        assert!(window.is_there("export") && window.page_has_the_keyboard());
        assert_eq!(window.trim(), (0, 14_300));
    }
    // The next one leads back to the list.
    window.keys("escape");
    assert_eq!((window.page(), window.told()), (None, vec![]));
}

/// Where a clip can be cut takes a moment to find out. Until then the part is a little
/// shorter than it could be.
#[gpui::test]
fn the_part_is_chosen_anew_once_it_is_known_where_to_cut(cx: &mut TestAppContext) {
    for is_moved in [false, true] {
        let mut window = open_after(cx, sample_library(), Memory::default(), |recorder, _| {
            has_a_channel(recorder);
            let mut recorder = recorder.recorder();
            recorder.stuck = Some("20261220_134300");
            assert_eq!(recorder.stuck, Some(recorder.clips[LARGE].id.as_str()));
        });
        window.turn_to(LARGE);
        window.click("share");
        window.click("Trim it");
        let (from, _) = window.trim();
        assert!((3_001..4_000).contains(&from), "{from}");
        if is_moved {
            window.says(Said::At { at: 9_500, seek: 1 });
            window.keys("i");
        }
        window.recorder.recorder().stuck = None;
        let cuts: Vec<_> = window.recorder.recorder().cuts(LARGE);
        let stage = window.clips(|clips| clips.stage.clone());
        stage.update(window.cx, |stage, cx| stage.learn(&cuts, false, cx));
        window.cx.run_until_parked();
        let from = if is_moved { 9_000 } else { 3_000 };
        assert_eq!(window.trim(), (from, 14_300));
        window.keys("escape");
        assert_eq!(window.trim(), (0, 14_300));
    }
}

// On its way.

#[gpui::test]
fn how_far_a_clip_is_stands_on_its_page(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let id = window.send();
    assert_eq!(window.card_says(), format!("It starts in a moment. {GOES_ON}"));
    assert!(!window.is_there("share") && !window.is_there("favourite"));
    window.gets_to(&id, Far::Sending { sent: 12_687_770, total: 20_237_517 });
    assert_eq!(window.card_says(), format!("12.1 of 19.3\u{a0}MB. {GOES_ON}"));

    window.arrives(&id);
    assert_eq!(window.card(), "On Discord");
    assert_eq!(window.card_says(), "Sent today at 13:40, 19.3\u{a0}MB.");
    // Whoever is looking at it does not have to be told.
    assert!(window.said().is_empty());
    assert!(window.is_there("share") && window.is_there("favourite"));
}

#[gpui::test]
fn a_clip_on_its_way_can_be_called_back(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let id = window.send();
    window.click("cancel-sharing");
    assert_eq!(window.told(), [command("share.cancel", json!({ "clip_id": id }))]);
    assert_eq!(window.card(), "");
    assert!(window.is_there("share") && window.page_has_the_keyboard());
}

#[gpui::test]
fn whoever_looks_elsewhere_hears_how_it_ended(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let first = window.send();
    window.keys("right right right");
    let second = window.send();
    assert_eq!(window.card_says(), format!("Waits for another clip. {GOES_ON}"));
    window.keys("left");
    assert_eq!((window.card(), window.said().is_empty()), ("", true));

    window.arrives(&first);
    assert_eq!(window.said(), ["“Clutch 1v3 on B site” is on Discord."]);
    window.gets_to(&second, failed("Discord took no more. Try again."));
    let title = &sample_library()[3].title;
    let says = format!("“{title}” was not sent to Discord. Discord took no more. Try again.");
    assert_eq!(window.said().last(), Some(&says));
}

#[gpui::test]
fn what_has_failed_waits_for_an_answer(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let id = window.send();
    window.gets_to(&id, failed("Discord can’t be reached from this connection."));
    assert_eq!((window.card(), window.is_asked()), ("Not sent", false));
    assert_eq!(
        window.card_says(),
        "Discord can’t be reached from this connection. Your clip is still here."
    );
    assert!(window.said().is_empty());

    window.click("again");
    let again = command("share.send", json!({ "clip_id": id, "shrink": false }));
    assert_eq!((window.told(), window.card()), (vec![again], ON_ITS_WAY));
    assert!(window.page_has_the_keyboard());

    window.gets_to(&id, failed("No."));
    window.click("close-failed");
    assert_eq!(window.told(), [command("share.cancel", json!({ "clip_id": id }))]);
    assert_eq!(window.card(), "");
    assert!(window.is_there("share") && window.page_has_the_keyboard());
}

#[gpui::test]
fn a_recorder_that_is_gone_sends_nothing(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    let id = window.send();
    window.recorder.disconnect();
    window.cx.run_until_parked();
    // It was on its way in there.
    assert_eq!(window.card(), "");
    window.recorder.recorder().share.jobs.clear();
    window.recorder.connect();
    window.cx.run_until_parked();
    assert_eq!(window.send(), id);
    assert_eq!(window.card(), ON_ITS_WAY);
}

// On Discord.

#[gpui::test]
fn the_link_of_a_sent_clip_can_be_copied(cx: &mut TestAppContext) {
    let mut window = on_page_of_a_sent_one(cx);
    let id = window.id(SMALL);
    assert_eq!(window.card(), "On Discord");
    window.cx.write_to_clipboard(ClipboardItem::new_string("before".to_string()));
    window.click("copy-link");
    assert_eq!(window.told(), [command("share.link", json!({ "clip_id": id }))]);
    let copied = window.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(LINK));
    assert_eq!(window.said(), ["Link copied. Anyone can open it until tomorrow at 13:52."]);
    assert!(window.page_has_the_keyboard());
}

#[gpui::test]
fn a_post_is_shown_in_discord(cx: &mut TestAppContext) {
    let mut window = on_page_of_a_sent_one(cx);
    window.click("open-post");
    assert_eq!(*window.desk.posts.lock().unwrap(), [shared()]);
    assert_eq!(window.told(), []);
}

#[gpui::test]
fn a_post_can_be_deleted_and_the_clip_stays(cx: &mut TestAppContext) {
    let mut window = on_page_of_a_sent_one(cx);
    let id = window.id(SMALL);
    window.click("delete-post");
    assert_eq!(window.told(), [command("share.delete", json!({ "clip_id": id }))]);
    assert_eq!((window.card(), window.page()), ("", Some(id)));
    assert_eq!(window.said(), ["Deleted from Discord. Your clip is still here."]);
}

/// The channel may have changed since.
#[gpui::test]
fn what_discord_refuses_is_said(cx: &mut TestAppContext) {
    let mut window = on_page_of_a_sent_one(cx);
    let why = "Only the webhook that posted this clip can do that, and Trix no longer has it.";
    window.recorder.recorder().refuses = Some(why);
    for button in ["copy-link", "delete-post"] {
        window.click(button);
        assert_eq!(window.said().last().map(String::as_str), Some(why), "{button}");
        assert_eq!(window.card_says(), "Sent today at 13:40, 19.3\u{a0}MB.", "{button}");
    }
}

#[gpui::test]
fn a_sent_clip_can_be_sent_once_more(cx: &mut TestAppContext) {
    let mut window = on_page_of_a_sent_one(cx);
    window.click("share");
    assert_eq!((window.card(), window.is_asked()), ("Send to Discord?", true));
    window.keys("escape");
    assert_eq!((window.card(), window.is_asked()), ("On Discord", false));
    window.send();
    assert_eq!(window.card(), ON_ITS_WAY);
}

/// The question whether to delete the clip has the same place, and comes first.
#[gpui::test]
fn a_clip_can_be_deleted_in_all_of_this(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    window.click("share");
    window.click("Trim it");
    window.keys("delete");
    assert!(window.is_asking() && !window.is_there("sharing"));
    window.keys("escape");
    assert_eq!((window.is_asking(), window.card()), (false, "Choose the part to send"));

    let (id, next) = (window.id(LARGE), window.id(LARGE + 1));
    window.keys("delete tab enter");
    assert_eq!(window.told(), [command("library.delete", json!({ "clip_id": id }))]);
    assert_eq!((window.page(), window.card()), (Some(next), ""));
    assert!(window.is_there("export"));
}

#[gpui::test]
fn a_click_on_the_card_is_none_beside_it(cx: &mut TestAppContext) {
    let mut window = on_page(cx, LARGE);
    window.click("share");
    let card = window.place("asking");
    window.click_at(card.origin + point(px(8.0), px(8.0)), Modifiers::none());
    assert!(window.is_asked());
}

/// Whoever deletes a clip so that nobody sees it has one more thing to do.
#[gpui::test]
fn deleting_a_sent_clip_says_that_its_post_stays(cx: &mut TestAppContext) {
    let says = |window: &mut Opened<'_>| {
        let nodes = what_is_told(window);
        let question = nodes.iter().find(|node| node["role"] == "AlertDialog").unwrap();
        question["description"].as_str().unwrap().to_string()
    };
    let mut window = on_page_of_a_sent_one(cx);
    window.cx.simulate_accessibility_activation();
    window.keys("delete");
    assert!(says(&mut window).ends_with("and cannot be undone. Its post on Discord stays."));
    window.keys("escape right delete");
    assert!(says(&mut window).ends_with("and cannot be undone."), "this one was never sent");

    window.keys("escape left escape delete");
    let text = says(&mut window);
    assert!(
        text.ends_with("thumbnail. Its post on Discord stays. This cannot be undone."),
        "{text}"
    );
    window.keys("escape space ctrl-a delete");
    let text = says(&mut window);
    let ends = "thumbnails. What was shared on Discord stays there. This cannot be undone.";
    assert!(text.ends_with(ends), "{text}");
}

/// What a screen reader is told of the card, from the question to the end.
#[gpui::test]
fn the_card_is_read_out(cx: &mut TestAppContext) {
    let mut window = on_page(cx, SMALL);
    window.cx.simulate_accessibility_activation();
    let find = |window: &mut Opened<'_>, role: &str| {
        let nodes = what_is_told(window).into_iter().filter(|node| node["role"] == role);
        nodes.collect::<Vec<_>>()
    };
    window.click("share");
    let question = &find(&mut window, "AlertDialog")[0];
    assert_eq!(question["label"], "Send to Discord?");
    let text = "17.5\u{a0}MB, as Trix clips. Everyone in the channel can see it.";
    assert_eq!(question["description"], text);

    window.keys("tab enter");
    let id = window.id(SMALL);
    window.gets_to(&id, Far::Sending { sent: 5_242_880, total: 20_971_520 });
    let words = find(&mut window, "Label");
    let far = format!("5.0 of 20.0\u{a0}MB. {GOES_ON}");
    assert!(words.iter().any(|node| node["value"] == far), "{words:?}");
    let bar = &find(&mut window, "ProgressIndicator")[0];
    assert_eq!((&bar["label"], &bar["numeric_value"]), (&json!("Sent so far"), &json!(25.0)));

    window.arrives(&id);
    let told = find(&mut window, "Status");
    let ended = "Sent today at 13:40, 19.3\u{a0}MB.";
    assert!(told.iter().any(|node| node["label"] == ended), "{told:?}");
}
