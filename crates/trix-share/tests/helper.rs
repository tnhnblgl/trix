//! The program that sends, from the outside: what goes into it, what comes out,
//! and that it is gone when it should be.

mod our_discord;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::windows::io::AsRawHandle as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use our_discord::{Answer, LINK, OurDiscord, TOKEN, address, error, posted};
use trix_core::share::{Order, Post, Sending, Sent, Word, line};
use trix_core::steam::{App, Kind};
use trix_proto::share::{Part, Secret};
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_SCHEDULINGPRIORITYCLASS, D3DKMT_SCHEDULINGPRIORITYCLASS_BELOW_NORMAL,
    D3DKMTGetProcessSchedulingPriorityClass,
};
use windows::Win32::Foundation::HANDLE;

/// Cargo builds it with the tests.
fn program() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    here.ancestors()
        .map(|folder| folder.join("examples").join("helper.exe"))
        .find(|program| program.is_file())
        .expect("the example `helper` is built by `cargo test -p trix-share`")
}

struct Helper(Child);

impl Helper {
    fn start(to: &OurDiscord) -> Self {
        let child = Command::new(program())
            .env("TRIX_OUR_DISCORD", &to.base)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self(child)
    }

    fn ask(&mut self, order: &Order) {
        self.write(&line(order).unwrap());
    }

    fn write(&mut self, text: &str) {
        self.0.stdin.as_mut().unwrap().write_all(text.as_bytes()).unwrap();
    }

    /// Everything it says until it ends.
    fn words(&mut self) -> Vec<Word> {
        let out = BufReader::new(self.0.stdout.take().unwrap());
        out.lines().map(|it| serde_json::from_str(&it.unwrap()).unwrap()).collect()
    }

    /// How it ended, or `None` if it has not by then.
    fn ended(&mut self, within: Duration) -> Option<i32> {
        let began = Instant::now();
        while began.elapsed() < within {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Asks for one thing and gives the last word.
fn asked(to: &OurDiscord, order: &Order) -> Word {
    let mut helper = Helper::start(to);
    helper.ask(order);
    let last = helper.words().pop().unwrap();
    assert!(last.is_last());
    assert_eq!(helper.ended(Duration::from_secs(5)), Some(0));
    last
}

/// A folder for a clip and what is made of it, gone after the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("trix-helper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn sending(&self, clip: PathBuf) -> Sending {
        Sending {
            sealed: trix_share::seal(&address()).unwrap(),
            forum: false,
            clip,
            file_name: "clip_1.mp4".to_string(),
            title: Some("Ace".to_string()),
            game: None,
            limit_bytes: 20 * 1024 * 1024,
            shrink: false,
            part: None,
            work: self.0.join("work"),
        }
    }

    fn clip(&self, bytes: usize) -> PathBuf {
        let clip = self.0.join("clip.mp4");
        std::fs::write(&clip, vec![7; bytes]).unwrap();
        clip
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const WEBHOOK: &str =
    r#"{"id":"1184561234567890123","name":"Trix clips","channel_id":"33","guild_id":"22"}"#;

/// The address goes in and does not come out again: only something nobody can
/// read, which is what the next order has in its place.
#[test]
fn an_address_is_checked_and_sealed() {
    let ours = OurDiscord::always(200, WEBHOOK);
    let Word::Checked(webhook) = asked(&ours, &Order::Check { address: Secret(address()) }) else {
        panic!("it is a good one")
    };
    assert_eq!(webhook.name, "Trix clips");
    assert_eq!((webhook.guild_id.as_str(), webhook.channel_id.as_str()), ("22", "33"));
    assert!(!line(&webhook).unwrap().contains(TOKEN));

    let ours = OurDiscord::always(200, &posted("99", "33"));
    let post = Post { message_id: "99".to_string(), thread_id: None };
    let word = asked(&ours, &Order::Link { sealed: webhook.sealed.clone(), post: post.clone() });
    assert_eq!(word, Word::Link { url: LINK.to_string(), until: Some(0x6b2c_4d50) });
    assert!(ours.only().path.contains(TOKEN));

    let ours = OurDiscord::always(204, "");
    assert_eq!(asked(&ours, &Order::Delete { sealed: webhook.sealed, post }), Word::Deleted);
}

#[test]
fn an_address_that_is_none_does_not_leave_this_computer() {
    let ours = OurDiscord::always(200, WEBHOOK);
    let word = asked(&ours, &Order::Check { address: Secret("https://discord.gg/abc".into()) });
    let Word::Failed { why, gone: false, .. } = word else { panic!("{word:?}") };
    assert!(why.contains("no webhook URL"), "{why}");
    assert_eq!(ours.asked().len(), 0);

    let ours = OurDiscord::always(404, &error(10_015, "Unknown Webhook"));
    let word = asked(&ours, &Order::Check { address: Secret(address()) });
    let Word::Failed { why, .. } = word else { panic!("{word:?}") };
    assert!(why.contains("Copy its URL again"), "{why}");
}

#[test]
fn a_clip_is_sent_and_it_says_how_far_it_is() {
    let folder = Folder::new("sent");
    // Slow enough for more than one step to be told.
    let ours =
        OurDiscord::new(|_, _| Answer::Slowly(Duration::from_millis(20), 200, posted("99", "33")));
    let mut helper = Helper::start(&ours);
    helper.ask(&Order::Send(Box::new(folder.sending(folder.clip(5_000_000)))));
    let words = helper.words();

    let steps: Vec<(u64, u64)> = words
        .iter()
        .filter_map(|word| match word {
            Word::Sending { sent, total } => Some((*sent, *total)),
            _ => None,
        })
        .collect();
    assert!(steps.len() >= 3 && steps.is_sorted(), "{words:?}");
    assert!(steps.last().is_some_and(|(sent, total)| sent == total), "{words:?}");
    // Before the connection is there, and again before the answer, nothing is heard
    // for longer than the recorder waits for any other word.
    let silences = [0, words.len() - 2];
    for before in silences {
        assert!(matches!(words[before], Word::Patience { seconds: 91 }), "{words:?}");
    }
    let sent = Sent {
        message_id: "99".to_string(),
        channel_id: "33".to_string(),
        in_thread: false,
        forum: false,
        bytes: 5_000_000,
    };
    assert_eq!(words.last(), Some(&Word::Sent(sent)));
    assert!(!folder.0.join("work").exists(), "nothing had to be made of this clip");
}

#[test]
fn what_cannot_be_sent_does_not_get_as_far_as_discord() {
    let folder = Folder::new("not-sent");
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let whole = folder.sending(folder.clip(5_000_000));
    let gone = Sending { clip: folder.0.join("gone.mp4"), ..whole.clone() };
    let too_large = Sending { limit_bytes: 4_999_999, ..whole.clone() };
    let other_account = Sending { sealed: Secret("0011".to_string()), ..whole.clone() };
    let part = Some(Part { start_ms: 0, end_ms: 1000 });
    let no_video = Sending { part, ..whole.clone() };
    let not_smaller = Sending { shrink: true, ..too_large.clone() };
    for (sending, said) in [
        (gone, "not in its folder any more"),
        (too_large, "larger than Discord takes"),
        (other_account, "Set it again in Settings"),
        (no_video, "could not be cut out"),
        (not_smaller, "could not be made smaller"),
    ] {
        let word = asked(&ours, &Order::Send(Box::new(sending)));
        let Word::Failed { why, gone: false, .. } = &word else { panic!("{word:?}") };
        assert!(why.contains(said), "{word:?}");
    }
    assert_eq!(ours.asked().len(), 0);
}

/// Whoever wanted it is gone, by whatever way.
#[test]
fn steam_is_asked_what_a_game_is() {
    let order = Order::AskSteam { number: 7 };
    let steam = |item: &str| {
        OurDiscord::always(200, &format!(r#"{{"response":{{"store_items":[{item}]}}}}"#))
    };
    let app = App { number: 7, kind: Kind::Game, picture: None };
    let known = steam(r#"{"success":1,"appid":7,"type":0}"#);
    assert_eq!(asked(&known, &order), Word::OnSteam { app: Some(app) });
    let secret = steam(r#"{"success":15,"id":7}"#);
    assert_eq!(asked(&secret, &order), Word::OnSteam { app: None });
    let broken = asked(&OurDiscord::always(500, ""), &order);
    assert!(matches!(&broken, Word::Failed { detail, .. } if detail.contains("500")), "{broken:?}");
}

#[test]
fn it_ends_with_its_input() {
    let folder = Folder::new("input");
    let ours = OurDiscord::new(|_, _| Answer::Silence(Duration::from_secs(60)));
    let mut helper = Helper::start(&ours);
    helper.ask(&Order::Send(Box::new(folder.sending(folder.clip(10)))));
    assert_eq!(helper.ended(Duration::from_millis(500)), None, "it waits for an answer");
    drop(helper.0.stdin.take());
    assert_eq!(helper.ended(Duration::from_secs(2)), Some(1));

    // Before it has been asked for anything.
    let mut helper = Helper::start(&ours);
    drop(helper.0.stdin.take());
    assert_eq!(helper.ended(Duration::from_secs(2)), Some(2));
}

#[test]
fn what_makes_no_sense_ends_it_without_a_word() {
    let ours = OurDiscord::always(200, WEBHOOK);
    for nonsense in ["hello\n", "{}\n", "{\"order\":\"fly\"}\n"] {
        let mut helper = Helper::start(&ours);
        helper.write(nonsense);
        assert_eq!(helper.words(), []);
        assert_eq!(helper.ended(Duration::from_secs(2)), Some(2));
    }
}

/// With a real clip: a part of it, made smaller, and Discord has a video that
/// plays. `TRIX_TEST_CLIP` is one of at least five seconds and 6 MB.
/// Somebody may be playing on the same graphics card.
#[test]
#[ignore = "needs a real clip; set TRIX_TEST_CLIP"]
fn a_game_goes_first_on_the_graphics_card() {
    let folder = Folder::new("card");
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let clip = PathBuf::from(std::env::var_os("TRIX_TEST_CLIP").unwrap());
    let limit_bytes = std::fs::metadata(&clip).unwrap().len() / 2;
    let mut helper = Helper::start(&ours);
    helper.ask(&Order::Send(Box::new(Sending {
        shrink: true,
        limit_bytes,
        ..folder.sending(clip)
    })));
    let out = BufReader::new(helper.0.stdout.take().unwrap());
    let at_work = out
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .any(|word| matches!(word, Word::Shrinking { percent: 1.. }));
    assert!(at_work);
    let mut class = D3DKMT_SCHEDULINGPRIORITYCLASS::default();
    let asked = unsafe {
        D3DKMTGetProcessSchedulingPriorityClass(HANDLE(helper.0.as_raw_handle()), &mut class)
    };
    assert!(asked.is_ok(), "{asked:?}");
    assert_eq!(class, D3DKMT_SCHEDULINGPRIORITYCLASS_BELOW_NORMAL);
}

#[test]
#[ignore = "needs a real clip; set TRIX_TEST_CLIP"]
fn a_part_of_a_real_clip_is_made_to_fit_and_sent() {
    let folder = Folder::new("real");
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let clip = PathBuf::from(std::env::var_os("TRIX_TEST_CLIP").unwrap());
    let sending = Sending {
        part: Some(Part { start_ms: 1000, end_ms: 4500 }),
        shrink: true,
        limit_bytes: 2_000_000,
        ..folder.sending(clip)
    };
    let mut helper = Helper::start(&ours);
    helper.ask(&Order::Send(Box::new(sending)));
    let words = helper.words();
    assert_eq!(words[0], Word::Cutting);
    assert!(words.contains(&Word::Shrinking { percent: 100 }), "{words:?}");
    let Some(Word::Sent(sent)) = words.last() else { panic!("{words:?}") };
    let (_, video) = ours.only().file();
    assert_eq!(video.len() as u64, sent.bytes);
    assert!(sent.bytes <= 2_000_000 && sent.bytes > 1_000_000, "{}", sent.bytes);

    let arrived = folder.0.join("arrived.mp4");
    std::fs::write(&arrived, video).unwrap();
    let keyframes = trix_core::export::keyframes(&arrived).unwrap();
    println!("{} bytes, keyframes: {keyframes:?}", sent.bytes);
    assert!(keyframes.len() >= 2 || keyframes[0].at_ms == 0);
}
