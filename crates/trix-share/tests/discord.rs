//! What Trix asks Discord, and what it makes of every answer.

mod our_discord;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use our_discord::{Answer, Asked, ID, LINK, OurDiscord, TOKEN, address, error, posted};
use serde_json::json;
use trix_core::share::{Post, Sent};
use trix_share::{Address, Discord, Message, Trouble};

fn webhook() -> Address {
    Address::parse(&address()).unwrap()
}

fn discord(at: &OurDiscord) -> Discord {
    Discord::at(&at.base).in_a_hurry()
}

/// A file to send, gone after the test.
struct Clip(PathBuf, Vec<u8>);

impl Clip {
    fn new(name: &str, size: usize) -> Self {
        let path = std::env::temp_dir().join(format!("trix-{name}-{}.mp4", std::process::id()));
        let bytes: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        Self(path, bytes)
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn message() -> Message {
    Message {
        text: "Ace · çığ".to_string(),
        title: "Ace".to_string(),
        file_name: "clip_1.mp4".to_string(),
    }
}

/// What came of a clip, how far it had got each time, and for how long nothing would be
/// heard.
type Posted = (Result<Sent, Trouble>, Vec<(u64, u64)>, Vec<Duration>);

fn post(to: &OurDiscord, clip: &Clip, forum: bool) -> Posted {
    let (mut heard, mut waits) = (Vec::new(), Vec::new());
    let sent = discord(to).post(
        &webhook(),
        &message(),
        forum,
        &clip.0,
        &mut |wait| waits.push(wait),
        &mut |sent, total| heard.push((sent, total)),
    );
    (sent, heard, waits)
}

const WEBHOOK: &str = r#"{"type":1,"id":"1184561234567890123","name":" Trix clips ","channel_id":"33","guild_id":"22","application_id":null}"#;

#[test]
fn an_address_is_asked_about() {
    let ours = OurDiscord::always(200, WEBHOOK);
    let known = discord(&ours).know(&webhook()).unwrap();
    assert_eq!(
        (known.name.as_str(), known.guild_id.as_str(), known.channel_id.as_str()),
        ("Trix clips", "22", "33")
    );
    let asked = ours.only();
    assert_eq!((asked.method.as_str(), asked.path), ("GET", format!("/webhooks/{ID}/{TOKEN}")));
}

/// Discord wants this form and turns others away. Nothing about the user is in
/// it.
#[test]
fn trix_says_who_it_is_and_nothing_more() {
    let ours = OurDiscord::always(200, WEBHOOK);
    discord(&ours).know(&webhook()).unwrap();
    let asked = ours.only();
    let who = asked.header("user-agent").unwrap();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(who, format!("DiscordBot (https://github.com/tnhnblgl/trix, {version})"));
    let names: Vec<&str> = asked.headers.iter().map(|(name, _)| name.as_str()).collect();
    for name in names {
        assert!(["host", "user-agent", "accept", "accept-encoding"].contains(&name), "{name}");
    }
}

#[test]
fn a_clip_arrives_as_it_was() {
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let clip = Clip::new("arrives", 700_000);
    let (sent, heard, _) = post(&ours, &clip, false);
    let expected = Sent {
        message_id: "99".to_string(),
        channel_id: "33".to_string(),
        in_thread: false,
        forum: false,
        bytes: 700_000,
    };
    assert_eq!(sent, Ok(expected));

    let asked = ours.only();
    assert_eq!(asked.method, "POST");
    assert_eq!(asked.path, format!("/webhooks/{ID}/{TOKEN}?wait=true"));
    let length: usize = asked.header("content-length").unwrap().parse().unwrap();
    assert_eq!(length, asked.body.len());
    assert_eq!(asked.header("transfer-encoding"), None);
    assert_eq!(asked.file(), ("clip_1.mp4".to_string(), clip.1.clone()));
    let expected = json!({"content": "Ace · çığ", "allowed_mentions": {"parse": []}});
    assert_eq!(asked.message(), expected);

    // Piece by piece, up to all of it.
    assert!(heard.len() > 5 && heard.is_sorted());
    assert_eq!(heard.last(), Some(&(length as u64, length as u64)));
}

#[test]
fn a_clip_without_a_name_says_nothing() {
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let clip = Clip::new("nameless", 10);
    let nameless = Message { text: String::new(), ..message() };
    let sent =
        discord(&ours).post(&webhook(), &nameless, false, &clip.0, &mut |_| (), &mut |_, _| ());
    assert!(sent.is_ok());
    assert_eq!(ours.only().message(), json!({"allowed_mentions": {"parse": []}}));
}

#[test]
fn an_address_with_a_thread_posts_there() {
    let ours = OurDiscord::always(200, &posted("99", "77"));
    let clip = Clip::new("thread", 10);
    let address = Address::parse(&format!("{}?thread_id=77", address())).unwrap();
    // Even one in a forum: it has a title already.
    let sent = discord(&ours)
        .post(&address, &message(), true, &clip.0, &mut |_| (), &mut |_, _| ())
        .unwrap();
    assert!(sent.in_thread);
    let asked = ours.only();
    assert_eq!(asked.path, format!("/webhooks/{ID}/{TOKEN}?wait=true&thread_id=77"));
    assert_eq!(asked.message().get("thread_name"), None);
}

/// Discord only says so once it is asked. Then every post gets a title, until
/// the channel is none any more.
#[test]
fn a_forum_gets_a_title() {
    let ours = OurDiscord::new(|_, before| match before {
        0 => Answer::Say(400, error(220_001, "Webhooks posted to forum channels must have …")),
        1 | 2 => Answer::Say(200, posted("99", "88")),
        3 => Answer::Say(400, error(220_003, "Webhooks can only create threads in …")),
        _ => Answer::Say(200, posted("100", "33")),
    });
    let clip = Clip::new("forum", 10);
    let titles = |asked: Vec<Asked>| -> Vec<Option<String>> {
        let title = |it: &Asked| Some(it.message().get("thread_name")?.as_str()?.to_string());
        asked.iter().map(title).collect()
    };
    let (sent, ..) = post(&ours, &clip, false);
    let sent = sent.unwrap();
    assert!(sent.forum && sent.in_thread && sent.channel_id == "88");
    assert_eq!(titles(ours.asked()), [None, Some("Ace".to_string())]);

    // The next one goes there at once.
    assert!(post(&ours, &clip, true).0.unwrap().forum);
    assert_eq!(ours.asked().len(), 3);

    let sent = post(&ours, &clip, true).0.unwrap();
    assert!(!sent.forum && !sent.in_thread && sent.channel_id == "33");
    assert_eq!(titles(ours.asked()).last(), Some(&None));
}

/// The two tables in §7 of the design.
#[test]
fn every_answer_has_its_words() {
    let clip = Clip::new("words", 10);
    for (status, text, expected, said) in [
        (404, error(10_015, "Unknown Webhook"), Trouble::NoWebhook, "address no longer works"),
        (401, error(50_027, "Invalid Webhook Token"), Trouble::NoWebhook, "no longer works"),
        (401, String::new(), Trouble::NoWebhook, "no longer works"),
        (404, "<html>".to_string(), Trouble::NoWebhook, "no longer works"),
        (413, error(40_005, "Request entity too large"), Trouble::TooLarge, "too large"),
        (400, error(50_045, "File exceeds maximum size"), Trouble::TooLarge, "boost level"),
        (413, "<html>".to_string(), Trouble::TooLarge, "too large"),
        (400, error(400_001, "Uploads …"), Trouble::NoFiles, "does not take files"),
        (
            403,
            error(50_013, "Missing  Permissions"),
            Trouble::Refused("Missing Permissions".to_string()),
            "Discord refused it: Missing Permissions",
        ),
        (302, String::new(), Trouble::Refused("error 302".to_string()), "error 302"),
        (418, "[]".to_string(), Trouble::Refused("error 418".to_string()), "error 418"),
    ] {
        let ours = OurDiscord::always(status, &text);
        let (sent, ..) = post(&ours, &clip, false);
        assert_eq!(sent, Err(expected.clone()), "{status} {text}");
        assert!(expected.words().contains(said), "{}", expected.words());
        assert_eq!(ours.asked().len(), 1, "{status} is no reason to ask again");
    }
}

/// The address would go along to wherever that is.
#[test]
fn it_goes_nowhere_else() {
    let other = OurDiscord::always(200, WEBHOOK);
    let to = format!("Location: {}/webhooks/{ID}/{TOKEN}", other.base);
    let ours = OurDiscord::new(move |_, _| Answer::SayWith(302, to.clone(), String::new()));
    assert!(matches!(discord(&ours).know(&webhook()), Err(Trouble::Refused(_))));
    assert_eq!(other.asked().len(), 0);
}

#[test]
fn it_waits_as_long_as_discord_wants() {
    let ours = OurDiscord::new(|_, before| match before {
        0 => Answer::Say(429, r#"{"message":"…","retry_after":0.2,"global":false}"#.to_string()),
        1 => Answer::SayWith(429, "Retry-After: 0.3".to_string(), "error code: 1015".to_string()),
        _ => Answer::Say(200, posted("99", "33")),
    });
    let clip = Clip::new("pause", 10);
    let began = Instant::now();
    let (sent, _, waits) = post(&ours, &clip, false);
    assert!(sent.is_ok());
    assert!(began.elapsed() >= Duration::from_millis(500), "{:?}", began.elapsed());
    assert_eq!(ours.asked().len(), 3);
    // It says so before it goes quiet: whoever listens would take it for dead.
    assert!(waits.contains(&Duration::from_millis(250)), "{waits:?}");
}

#[test]
fn a_long_pause_is_up_to_the_user() {
    let ours = OurDiscord::always(429, r#"{"message":"…","retry_after":1799.5}"#);
    let trouble = discord(&ours).know(&webhook()).unwrap_err();
    assert_eq!(trouble, Trouble::Pause(1799));
    assert_eq!(trouble.words(), "Discord wants a pause of 30 minutes. Try again then.");
    assert_eq!(Trouble::Pause(7).words(), "Discord wants a pause of 1 minute. Try again then.");
    assert_eq!(ours.asked().len(), 1);
}

#[test]
fn trouble_of_its_own_is_asked_again_twice() {
    let ours = OurDiscord::new(|_, before| match before {
        0 | 1 => Answer::Say(502, "<html>".to_string()),
        _ => Answer::Say(200, posted("99", "33")),
    });
    let clip = Clip::new("trouble", 10);
    assert!(post(&ours, &clip, false).0.is_ok());

    let ours = OurDiscord::always(503, "");
    assert_eq!(post(&ours, &clip, false).0, Err(Trouble::OutOfOrder));
    assert_eq!(ours.asked().len(), 3);
}

/// Sent again by itself, it might be there twice.
#[test]
fn after_the_whole_clip_has_gone_out_it_is_not_sent_again() {
    let clip = Clip::new("unknown", 300_000);
    let gate = Answer::Say(504, "<html>".to_string());
    for answer in [Answer::CutAtTheEnd, gate, Answer::Say(200, "{}".to_string())] {
        let ours = OurDiscord::new(move |_, _| answer.clone());
        let (sent, ..) = post(&ours, &clip, false);
        assert_eq!(sent, Err(Trouble::Unknown));
        assert!(Trouble::Unknown.words().contains("Look in the channel first"));
        assert_eq!(ours.asked().len(), 1);
    }
}

#[test]
fn a_connection_that_breaks_before_that_has_brought_nothing() {
    // More than the sockets of this computer hold on their own.
    let clip = Clip::new("broken", 30_000_000);
    let ours = OurDiscord::new(|_, _| Answer::CutAfter(1_000_000));
    assert_eq!(post(&ours, &clip, false).0, Err(Trouble::Unreachable));
    assert_eq!(ours.asked().len(), 1);
}

#[test]
fn nobody_there() {
    // A port that was just free.
    let base = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/api/v10", listener.local_addr().unwrap())
    };
    let trouble = Discord::at(&base).know(&webhook()).unwrap_err();
    assert_eq!(trouble.words(), "Discord can’t be reached from this connection.");
}

#[test]
fn a_clip_that_is_gone_is_not_sent() {
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let clip = Clip::new("gone", 10);
    std::fs::remove_file(&clip.0).unwrap();
    assert!(matches!(post(&ours, &clip, false).0, Err(Trouble::Refused(_))));
    assert_eq!(ours.asked().len(), 0);
}

fn a_post(thread: Option<&str>) -> Post {
    Post { message_id: "99".to_string(), thread_id: thread.map(str::to_owned) }
}

#[test]
fn a_link_to_the_video_and_how_long_it_works() {
    let ours = OurDiscord::always(200, &posted("99", "33"));
    let link = discord(&ours).link(&webhook(), &a_post(None)).unwrap();
    assert_eq!(link, (LINK.to_string(), Some(0x6b2c_4d50)));
    let asked = ours.only();
    let path = format!("/webhooks/{ID}/{TOKEN}/messages/99");
    assert_eq!((asked.method.as_str(), &asked.path), ("GET", &path));

    let ours = OurDiscord::always(200, &posted("99", "88"));
    discord(&ours).link(&webhook(), &a_post(Some("88"))).unwrap();
    assert_eq!(ours.only().path, format!("{path}?thread_id=88"));
}

#[test]
fn a_post_that_is_gone_has_no_link() {
    for (status, text) in [
        (404, error(10_008, "Unknown Message")),
        // Somebody has taken the video out of it.
        (200, r#"{"id":"99","attachments":[]}"#.to_string()),
        (200, r#"{"id":"99","attachments":[{"url":"javascript:alert(1)"}]}"#.to_string()),
    ] {
        let ours = OurDiscord::always(status, &text);
        let trouble = discord(&ours).link(&webhook(), &a_post(None)).unwrap_err();
        assert_eq!(trouble, Trouble::Gone, "{text}");
    }
    assert!(Trouble::Gone.words().contains("no longer on Discord"));
}

#[test]
fn a_post_is_deleted_and_one_that_is_gone_counts_as_deleted() {
    let ours = OurDiscord::always(204, "");
    assert_eq!(discord(&ours).delete(&webhook(), &a_post(None)), Ok(()));
    let asked = ours.only();
    let path = format!("/webhooks/{ID}/{TOKEN}/messages/99");
    assert_eq!((asked.method.as_str(), asked.path), ("DELETE", path));

    let ours = OurDiscord::always(404, &error(10_008, "Unknown Message"));
    assert_eq!(discord(&ours).delete(&webhook(), &a_post(None)), Ok(()));
    // This one does not say anything about the post.
    let ours = OurDiscord::always(404, &error(10_015, "Unknown Webhook"));
    assert_eq!(discord(&ours).delete(&webhook(), &a_post(None)), Err(Trouble::NoWebhook));
}

/// All the others speak to a Discord without encryption. This one makes sure
/// that there is any: without it the program would end at the first question to
/// the real one.
#[test]
fn an_encrypted_connection_is_tried() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hello = std::thread::spawn(move || {
        let mut first = [0u8; 1];
        let (mut stream, _) = listener.accept().unwrap();
        std::io::Read::read_exact(&mut stream, &mut first).unwrap();
        first[0]
    });
    let discord = Discord::at(&format!("https://127.0.0.1:{port}"));
    let address = Address::parse(&address()).unwrap();
    assert_eq!(discord.know(&address), Err(Trouble::Unreachable));
    // 0x16 is how every encrypted connection begins.
    assert_eq!(hello.join().unwrap(), 0x16);
}
