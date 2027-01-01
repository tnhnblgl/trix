//! One order, from the line it comes in to the last word about it.

use std::io::{BufRead as _, Read as _, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use trix_core::capture::lower_gpu_priority;
use trix_core::export::{FastExport, export_fast};
use trix_core::share::{Order, Sending, Webhook, Word, line};
use trix_core::shrink::{TooLong, shrink};
use trix_proto::share::Secret;
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

use crate::address::Address;
use crate::discord::{Discord, Message, Trouble};
use crate::sealed;
use crate::steam::Steam;

/// The whole program: does what the line on the input says, tells how it goes on
/// the output, and ends. It also ends as soon as the input does, because then
/// whoever wanted something is gone.
pub fn run(discord: &Discord, steam: &Steam) -> ! {
    let mut first = String::new();
    let read = std::io::stdin().lock().read_line(&mut first);
    let Some(order) = read.ok().and_then(|_| serde_json::from_str(&first).ok()) else { end(2) };
    let watching = std::thread::Builder::new().name("trix-share-input".into()).spawn(|| {
        let mut rest = [0; 64];
        while std::io::stdin().lock().read(&mut rest).is_ok_and(|read| read > 0) {}
        end(1)
    });
    if watching.is_err() {
        end(2);
    }

    let mut words = Words { out: std::io::stdout().lock(), last: None };
    let last = work(discord, steam, order, &mut |word| words.say(&word));
    words.say(&last);
    end(0)
}

/// Ends this program at once. The usual way tells every library to say goodbye,
/// and a graphics driver may never come back from that.
fn end(code: u32) -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    std::process::abort()
}

/// How often it is told how far something is.
const EVERY: Duration = Duration::from_millis(200);

struct Words<W> {
    out: W,
    /// When it was told last how far something is.
    last: Option<Instant>,
}

impl<W: Write> Words<W> {
    fn say(&mut self, word: &Word) {
        let steps_left = match word {
            Word::Shrinking { percent } => Some(*percent < 100),
            Word::Sending { sent, total } => Some(sent < total),
            _ => None,
        };
        if steps_left == Some(true) && self.last.is_some_and(|last| last.elapsed() < EVERY) {
            return;
        }
        self.last = steps_left.map(|_| Instant::now());
        let said = line(word).is_ok_and(|line| {
            self.out.write_all(line.as_bytes()).and_then(|()| self.out.flush()).is_ok()
        });
        if !said {
            end(1);
        }
    }
}

/// Why it did not work: for the user, and for the recorder's log.
struct Failure {
    why: String,
    detail: String,
    gone: bool,
}

impl Failure {
    fn new(why: &str, detail: impl std::fmt::Display) -> Self {
        Self { why: why.to_string(), detail: format!("{detail:#}"), gone: false }
    }
}

impl From<Trouble> for Failure {
    fn from(trouble: Trouble) -> Self {
        let gone = trouble == Trouble::Gone;
        Self { why: trouble.words(), detail: format!("{trouble:?}"), gone }
    }
}

fn work(discord: &Discord, steam: &Steam, order: Order, say: &mut dyn FnMut(Word)) -> Word {
    let done = match order {
        Order::Check { address } => check(discord, &address),
        Order::Send(sending) => send(discord, &sending, say),
        Order::Link { sealed, post } => open(&sealed).and_then(|address| {
            let (url, until) = discord.link(&address, &post)?;
            Ok(Word::Link { url, until })
        }),
        Order::Delete { sealed, post } => open(&sealed).and_then(|address| {
            discord.delete(&address, &post)?;
            Ok(Word::Deleted)
        }),
        Order::AskSteam { number } => match steam.ask(number) {
            Ok(app) => Ok(Word::OnSteam { app }),
            // Nobody reads this but the log. The user did not ask for anything.
            Err(error) => Err(Failure::new("Steam did not answer.", error)),
        },
    };
    done.unwrap_or_else(|Failure { why, detail, gone }| Word::Failed { why, detail, gone })
}

fn check(discord: &Discord, address: &Secret) -> Result<Word, Failure> {
    let address = Address::parse(&address.0).ok_or_else(|| {
        Failure::new("That is no webhook URL. It starts with https://discord.com/api/webhooks/", "")
    })?;
    let known = discord.know(&address).map_err(|trouble| match trouble {
        // The user has just copied it, so there is no "no longer" about it.
        Trouble::NoWebhook => {
            Failure::new("Discord doesn’t know this webhook. Copy its URL again.", "unknown")
        }
        other => other.into(),
    })?;
    let sealed = sealed::seal(&address.to_text())
        .map_err(|error| Failure::new("Windows can’t keep this address safe.", error))?;
    let name = if known.name.is_empty() { "Discord".to_string() } else { known.name };
    Ok(Word::Checked(Webhook {
        name,
        webhook_id: address.id,
        guild_id: known.guild_id,
        channel_id: known.channel_id,
        forum: false,
        sealed,
    }))
}

fn open(sealed: &Secret) -> Result<Address, Failure> {
    let text = sealed::open(sealed).map_err(|error| Failure::new(CANNOT_OPEN, error))?;
    Address::parse(&text).ok_or_else(|| Failure::new(CANNOT_OPEN, "no address"))
}

/// Somebody has copied the settings to another computer, or to another account.
const CANNOT_OPEN: &str =
    "Trix can’t read this channel’s address any more. Set it again in Settings.";

fn send(discord: &Discord, sending: &Sending, say: &mut dyn FnMut(Word)) -> Result<Word, Failure> {
    let address = open(&sending.sealed)?;
    let file = make_it_fit(sending, say)?;
    // Two of them say something, one after the other.
    let say = std::cell::RefCell::new(say);
    let sent = discord.post(
        &address,
        &message(sending),
        sending.forum,
        &file,
        &mut |wait| (say.borrow_mut())(Word::Patience { seconds: wait.as_secs() + 1 }),
        &mut |sent, total| (say.borrow_mut())(Word::Sending { sent, total }),
    )?;
    Ok(Word::Sent(sent))
}

/// The file to send: the clip itself if nothing has to be done to it.
fn make_it_fit(sending: &Sending, say: &mut dyn FnMut(Word)) -> Result<PathBuf, Failure> {
    let mut file = sending.clip.clone();
    if !file.is_file() {
        let why = "This clip is not in its folder any more. It may have been moved or deleted.";
        return Err(Failure::new(why, ""));
    }
    if sending.part.is_some() || sending.shrink {
        std::fs::create_dir_all(&sending.work)
            .map_err(|error| Failure::new("There is no room to work on this clip.", error))?;
    }
    if let Some(part) = sending.part {
        say(Word::Cutting);
        let dest = sending.work.join("part.mp4");
        let cut =
            FastExport { source: &file, dest: &dest, start_ms: part.start_ms, end_ms: part.end_ms };
        export_fast(cut).map_err(|e| Failure::new("This part could not be cut out.", e))?;
        file = dest;
    }
    let bytes = std::fs::metadata(&file).map_or(0, |file| file.len());
    if bytes <= sending.limit_bytes {
        return Ok(file);
    }
    if !sending.shrink {
        let detail = format!("{bytes} of {} bytes", sending.limit_bytes);
        return Err(Failure::new(
            "This is larger than Discord takes. Choose a shorter part.",
            detail,
        ));
    }
    say(Word::Shrinking { percent: 0 });
    // Behind a game on the graphics card, like the recorder.
    lower_gpu_priority();
    let dest = sending.work.join("small.mp4");
    let mut report = |percent| say(Word::Shrinking { percent });
    match shrink(&file, &dest, sending.limit_bytes, &mut report) {
        Ok(_) => Ok(dest),
        Err(error) if error.is::<TooLong>() => {
            Err(Failure::new("This clip is too long to be made small enough. Trim it.", error))
        }
        Err(error) => Err(Failure::new("This clip could not be made smaller.", error)),
    }
}

/// What is posted with the clip: its name, and the game's if that is another.
fn message(sending: &Sending) -> Message {
    let one_line = |text: &Option<String>| -> Option<String> {
        let text = text.as_ref()?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then(|| text.chars().take(200).collect())
    };
    let (title, game) = (one_line(&sending.title), one_line(&sending.game));
    let text = match (&title, &game) {
        (Some(title), Some(game)) if title != game => {
            format!("{} · {}", as_it_is(title), as_it_is(game))
        }
        (Some(one), _) | (None, Some(one)) => as_it_is(one),
        (None, None) => String::new(),
    };
    let title = title.or(game).unwrap_or_else(|| "Clip".to_string());
    Message {
        text,
        // As long as Discord lets one be.
        title: title.chars().take(100).collect(),
        file_name: sending.file_name.clone(),
    }
}

/// So that Discord shows a name as it was typed, and makes nothing bold in it.
fn as_it_is(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let anywhere = matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '<' | '[');
        if anywhere || (at == 0 && matches!(c, '#' | '>' | '-' | '+')) {
            shown.push('\\');
        }
        shown.push(c);
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sending(title: Option<&str>, game: Option<&str>) -> Sending {
        Sending {
            sealed: Secret(String::new()),
            forum: false,
            clip: PathBuf::new(),
            file_name: "clip_1.mp4".to_string(),
            title: title.map(str::to_owned),
            game: game.map(str::to_owned),
            limit_bytes: 0,
            shrink: false,
            part: None,
            work: PathBuf::new(),
        }
    }

    #[test]
    fn what_stands_above_the_video() {
        let said = |title, game| {
            let message = message(&sending(title, game));
            (message.text, message.title)
        };
        let both = |text: &str, title: &str| (text.to_string(), title.to_string());
        assert_eq!(said(None, None), both("", "Clip"));
        assert_eq!(said(Some("Ace"), None), both("Ace", "Ace"));
        assert_eq!(said(None, Some("Valorant")), both("Valorant", "Valorant"));
        assert_eq!(said(Some("Ace"), Some("Valorant")), both("Ace · Valorant", "Ace"));
        // A clip of a game on the list is called like it until somebody renames it.
        assert_eq!(said(Some("Valorant"), Some("Valorant")), both("Valorant", "Valorant"));
        assert_eq!(said(Some(" two\r\nlines "), Some("  ")), both("two lines", "two lines"));

        let long = "ç".repeat(300);
        let (text, title) = said(Some(&long), None);
        assert_eq!((text.chars().count(), title.chars().count()), (200, 100));
    }

    #[test]
    fn a_name_is_shown_as_it_was_typed() {
        for (typed, sent) in [
            ("1v5 - çığ!", "1v5 - çığ!"),
            ("**wow** my_clip", r"\*\*wow\*\* my\_clip"),
            ("# 1", r"\# 1"),
            ("- a > b", r"\- a > b"),
            ("<@123> ~x~ `y` ||z||", r"\<@123> \~x\~ \`y\` \|\|z\|\|"),
            (r"\o/ [a](b)", r"\\o/ \[a](b)"),
        ] {
            assert_eq!(as_it_is(typed), sent);
        }
    }

    /// The bar moves five times a second. Every line is a notice to every window.
    #[test]
    fn steps_are_not_told_too_often_and_ends_always() {
        let mut words = Words { out: Vec::new(), last: None };
        for percent in 0..=100 {
            words.say(&Word::Shrinking { percent });
        }
        words.say(&Word::Patience { seconds: 91 });
        for sent in 0..=1000 {
            words.say(&Word::Sending { sent, total: 1000 });
        }
        words.say(&Word::Deleted);
        let said = String::from_utf8(words.out).unwrap();
        let said: Vec<Word> = said.lines().map(|it| serde_json::from_str(it).unwrap()).collect();
        assert_eq!(
            said,
            [
                Word::Shrinking { percent: 0 },
                Word::Shrinking { percent: 100 },
                Word::Patience { seconds: 91 },
                Word::Sending { sent: 0, total: 1000 },
                Word::Sending { sent: 1000, total: 1000 },
                Word::Deleted,
            ]
        );
    }
}
