//! What the recorder keeps for sharing clips, `share.toml`, and the lines it
//! exchanges with the program that sends them.
//!
//! That is a program of its own, `Trix.exe --share`: it decodes with a graphics
//! driver and speaks to the internet, and neither may ever stop a recording. It
//! gets one [`Order`] as a line on its input, says how far it is with a [`Word`]
//! a line on its output, and is gone once it is done.
//!
//! Because it is the one that speaks to the internet, it also asks Steam what a
//! game is that Trix does not know.
//!
//! The order comes that way because a command line can be read by every other
//! program of this computer.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use trix_proto::share::{Part, Secret};

use crate::beside;
use crate::steam::App;

/// Where it is, given where the settings are.
pub fn path(config_path: &Path) -> PathBuf {
    beside::beside(config_path, "share.toml")
}

/// The file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Settings {
    /// The boost level of the server: 0, 2 or 3.
    #[serde(default)]
    pub boost_level: u8,
    /// `None` until the user has given an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord: Option<Webhook>,
}

/// The channel clips are posted to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Webhook {
    /// Its posts stand under this name.
    pub name: String,
    pub webhook_id: String,
    pub guild_id: String,
    pub channel_id: String,
    /// The channel is a forum, where each post wants a title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forum: bool,
    /// Its address, for the eyes of this account of Windows only. Only the
    /// program that sends has what it takes to read it.
    pub sealed: Secret,
}

/// What is in the file; the defaults if there is none.
pub fn load(path: &Path) -> Result<Settings> {
    let Some(text) = beside::read(path)? else { return Ok(Settings::default()) };
    // The text of that error shows the line it is about, and that may be the
    // one with the address.
    let settings: Settings =
        toml::from_str(&text).ok().with_context(|| format!("{} makes no sense", path.display()))?;
    let boost_level = match settings.boost_level {
        level @ (2 | 3) => level,
        _ => 0,
    };
    Ok(Settings { boost_level, ..settings })
}

pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    let text = toml::to_string_pretty(settings).context("writing down what is shared where")?;
    beside::write(path, &text)
}

/// What the program that sends is wanted for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "order", rename_all = "snake_case")]
pub enum Order {
    /// Is this the address of a webhook, and whose?
    Check {
        address: Secret,
    },
    Send(Box<Sending>),
    /// A link to the video of a post.
    Link {
        sealed: Secret,
        post: Post,
    },
    Delete {
        sealed: Secret,
        post: Post,
    },
    /// What has this number on Steam?
    AskSteam {
        number: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sending {
    pub sealed: Secret,
    pub forum: bool,
    pub clip: PathBuf,
    /// What the file is called on Discord.
    pub file_name: String,
    /// The name of the clip, if somebody gave it one.
    pub title: Option<String>,
    pub game: Option<String>,
    pub limit_bytes: u64,
    pub shrink: bool,
    pub part: Option<Part>,
    /// A folder for what is only needed until the clip is sent.
    pub work: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    pub message_id: String,
    /// Where it is, if that is a thread.
    pub thread_id: Option<String>,
}

/// What the program that sends has to say. The last one ends it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "word", rename_all = "snake_case")]
pub enum Word {
    Cutting,
    Shrinking {
        percent: u8,
    },
    Sending {
        sent: u64,
        total: u64,
    },
    /// The next one may take this long.
    Patience {
        seconds: u64,
    },
    Checked(Webhook),
    Sent(Sent),
    /// `until` is in seconds since 1970.
    Link {
        url: String,
        until: Option<u64>,
    },
    Deleted,
    /// What Steam says. `None` if its store does not have it.
    OnSteam {
        app: Option<App>,
    },
    Failed {
        /// For the user to read.
        why: String,
        /// For the log. It says nothing about the address.
        detail: String,
        /// The post is not there any more.
        gone: bool,
    },
}

impl Word {
    pub const fn is_last(&self) -> bool {
        !matches!(
            self,
            Self::Cutting | Self::Shrinking { .. } | Self::Sending { .. } | Self::Patience { .. }
        )
    }
}

/// A clip that is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub message_id: String,
    pub channel_id: String,
    pub in_thread: bool,
    /// The channel turned out to be a forum, or not to be one.
    pub forum: bool,
    pub bytes: u64,
}

/// One line, with its end.
pub fn line<T: Serialize>(of: &T) -> Result<String> {
    trix_proto::encode_line(of).context("writing down a line")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beside::tests::Scratch;
    use crate::steam::Kind;

    fn webhook() -> Webhook {
        Webhook {
            name: "Trix \"clips\" · çığ".to_string(),
            webhook_id: "1".to_string(),
            guild_id: "2".to_string(),
            channel_id: "3".to_string(),
            forum: false,
            sealed: Secret("01000000d08c9ddf".to_string()),
        }
    }

    #[test]
    fn what_is_written_is_what_is_read() {
        let scratch = Scratch::new("share");
        let file = path(&scratch.config());
        assert_eq!(file, scratch.0.join("share.toml"));
        assert_eq!(load(&file).unwrap(), Settings::default(), "no file is no channel");
        for settings in [
            Settings { boost_level: 2, discord: Some(webhook()) },
            Settings { boost_level: 3, discord: Some(Webhook { forum: true, ..webhook() }) },
            Settings::default(),
        ] {
            save(&file, &settings).unwrap();
            assert_eq!(load(&file).unwrap(), settings);
        }
    }

    #[test]
    fn a_level_that_does_not_exist_is_none() {
        let scratch = Scratch::new("share-level");
        let file = path(&scratch.config());
        for level in [1, 4, 255] {
            std::fs::write(&file, format!("boost_level = {level}\nfuture = true\n")).unwrap();
            assert_eq!(load(&file).unwrap(), Settings::default());
        }
    }

    /// The parser of the file quotes what it does not understand.
    #[test]
    fn a_file_that_makes_no_sense_is_not_quoted() {
        let scratch = Scratch::new("share-broken");
        let file = path(&scratch.config());
        std::fs::write(&file, "[discord]\nsealed = \"0100d08c\" 9ddf\n").unwrap();
        let error = format!("{:#}", load(&file).unwrap_err());
        assert!(error.contains("share.toml") && !error.contains("0100d08c"), "{error}");
    }

    /// Both ends are always the same version, so nothing here is a promise to
    /// anybody. It has to survive the way, in one line.
    #[test]
    fn lines_arrive_as_they_were_sent() {
        let post = Post { message_id: "9".to_string(), thread_id: None };
        let sealed = webhook().sealed;
        let send = Order::Send(Box::new(Sending {
            sealed: sealed.clone(),
            forum: true,
            clip: PathBuf::from(r"D:\Çığ klipler\20261222_211405.mp4"),
            file_name: "clip_20261222_211405.mp4".to_string(),
            title: Some("two\nlines".to_string()),
            game: None,
            limit_bytes: 20_971_520,
            shrink: true,
            part: Some(Part { start_ms: 1, end_ms: 2 }),
            work: PathBuf::from(r"C:\Temp\Trix-share"),
        }));
        for order in [
            Order::Check { address: Secret("https://…".to_string()) },
            send,
            Order::Link { sealed: sealed.clone(), post: post.clone() },
            Order::Delete { sealed, post },
            Order::AskSteam { number: 4_262_460 },
        ] {
            let text = line(&order).unwrap();
            assert_eq!(text.find('\n'), Some(text.len() - 1), "{text}");
            assert_eq!(serde_json::from_str::<Order>(&text).unwrap(), order);
        }

        let sent = Sent {
            message_id: "9".to_string(),
            channel_id: "3".to_string(),
            in_thread: false,
            forum: false,
            bytes: 7,
        };
        for (word, last) in [
            (Word::Cutting, false),
            (Word::Shrinking { percent: 42 }, false),
            (Word::Sending { sent: 1, total: 2 }, false),
            (Word::Patience { seconds: 90 }, false),
            (Word::Checked(webhook()), true),
            (Word::Sent(sent), true),
            (Word::Link { url: "https://…".to_string(), until: Some(1_798_000_000) }, true),
            (Word::Deleted, true),
            (Word::OnSteam { app: Some(App { number: 1, kind: Kind::Game, picture: None }) }, true),
            (Word::OnSteam { app: None }, true),
            (Word::Failed { why: "No.".to_string(), detail: String::new(), gone: true }, true),
        ] {
            assert_eq!(serde_json::from_str::<Word>(&line(&word).unwrap()).unwrap(), word);
            assert_eq!(word.is_last(), last, "{word:?}");
        }
    }

    #[test]
    fn neither_the_address_nor_its_sealed_form_shows_in_a_log() {
        let settings = Settings { boost_level: 0, discord: Some(webhook()) };
        let order = Order::Check { address: Secret("https://discord.com/…/token".to_string()) };
        let written = format!("{settings:?} {order:?} {:?}", Word::Checked(webhook()));
        assert!(!written.contains("0100") && !written.contains("token"), "{written}");
    }
}
