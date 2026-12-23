//! What Trix says to Discord. All of it is about posts of the user's own
//! webhook: is there one, make one, where is its video, delete it.

use std::io::Read as _;
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};
use trix_core::share::{Post, Sent};
use ureq::http::Response;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body as Answer, SendBody};

use crate::address::{Address, is_number};
use crate::body::Body;

/// The only place Trix sends anything to.
const DISCORD: &str = "https://discord.com/api/v10";

/// Discord wants every program to name itself, and where it comes from. This is
/// where its updates come from, too.
const WHO: &str =
    concat!("DiscordBot (https://github.com/tnhnblgl/trix, ", env!("CARGO_PKG_VERSION"), ")");

/// What went wrong, as far as the user is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// There was no answer.
    Unreachable,
    /// The connection broke after all of the clip had gone out.
    Unknown,
    /// Discord does not know the webhook, or not any more.
    NoWebhook,
    TooLarge,
    /// The server takes no files at the moment.
    NoFiles,
    /// The post is not there any more.
    Gone,
    /// Too many requests, and this many seconds until there may be another.
    Pause(u64),
    /// Discord has trouble of its own.
    OutOfOrder,
    /// Anything else, in Discord's words.
    Refused(String),
}

impl Trouble {
    pub fn words(&self) -> String {
        let words = match self {
            Self::Unreachable => "Discord can’t be reached from this connection.",
            Self::Unknown => {
                "The connection broke at the very end. Look in the channel first: the clip may \
                 be there already."
            }
            Self::NoWebhook => {
                "This channel’s address no longer works. Make a new one in Discord, then set it \
                 in Settings."
            }
            Self::TooLarge => "Discord finds it too large. Check the boost level in Settings.",
            Self::NoFiles => "This server does not take files right now. Try again later.",
            Self::Gone => "This post is no longer on Discord. The clip can be shared again.",
            Self::Pause(seconds) => {
                let minutes = seconds.div_ceil(60);
                let s = if minutes == 1 { "" } else { "s" };
                return format!("Discord wants a pause of {minutes} minute{s}. Try again then.");
            }
            Self::OutOfOrder => "Discord has trouble of its own right now. Try again later.",
            Self::Refused(words) if words.is_empty() => "Discord refused it.",
            Self::Refused(words) => return format!("Discord refused it: {words}"),
        };
        words.to_string()
    }
}

/// What Discord knows about a webhook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    pub guild_id: String,
    pub channel_id: String,
}

/// What is posted with a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Above the video. Empty if there is nothing to say.
    pub text: String,
    /// For a forum, where nothing can be posted without one.
    pub title: String,
    /// What the file is called there. Letters, digits, `.` and `_` only.
    pub file_name: String,
}

pub struct Discord {
    agent: Agent,
    base: String,
    pace: Pace,
}

/// How long to wait before asking again.
struct Pace {
    after_trouble: [Duration; 2],
    longest_pause: Duration,
}

/// Small questions get an answer within this, or none.
const ANSWER: Duration = Duration::from_secs(20);

/// Discord works on a large file before it answers.
const ANSWER_TO_A_CLIP: Duration = Duration::from_secs(90);

/// The largest answer that is read. Real ones have a few kilobytes.
const LONGEST_ANSWER: u64 = 1024 * 1024;

/// More pauses in a row than this are no accident.
const PAUSES: u32 = 5;

impl Default for Discord {
    fn default() -> Self {
        Self::new()
    }
}

impl Discord {
    pub fn new() -> Self {
        Self::at(DISCORD)
    }

    /// For the tests, whose Discord is on this computer. What ships has no way
    /// to get here.
    pub fn at(base: &str) -> Self {
        let agent = Agent::config_builder()
            // ureq asks for `Rustls` unless told otherwise, and for a list of
            // certificates of its own. Neither is built in, and asking for them
            // ends the program.
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .https_only(base.starts_with("https:"))
            // The address is in every request. It goes where it was sent to.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(WHO)
            .timeout_resolve(Some(ANSWER))
            .timeout_connect(Some(ANSWER))
            .build()
            .into();
        let pace = Pace {
            after_trouble: [Duration::from_secs(1), Duration::from_secs(4)],
            longest_pause: Duration::from_secs(120),
        };
        Self { agent, base: base.to_string(), pace }
    }

    /// The same without waiting, for tests.
    pub fn in_a_hurry(mut self) -> Self {
        self.pace.after_trouble = [Duration::from_millis(5); 2];
        self
    }

    /// Whose address this is.
    pub fn know(&self, address: &Address) -> Result<Known, Trouble> {
        let url = self.url(address, "", &[]);
        let answer = self.ask(&mut |_| (), || {
            self.agent.get(&url).config().timeout_global(Some(ANSWER)).build().call()
        })?;
        let text = |key: &str| answer.get(key).and_then(Value::as_str).unwrap_or_default();
        let known = Known {
            name: text("name").trim().to_string(),
            guild_id: text("guild_id").to_string(),
            channel_id: text("channel_id").to_string(),
        };
        // Both go into the link that opens a post.
        if !is_number(&known.guild_id) || !is_number(&known.channel_id) {
            return Err(Trouble::Refused(String::new()));
        }
        Ok(known)
    }

    /// Posts `file`. `waits` hears for how long nothing will be heard, `report`
    /// how many bytes have gone out, of how many.
    ///
    /// `forum` is what is known about the channel. The answer says it again,
    /// because that can turn out to be wrong.
    pub fn post(
        &self,
        address: &Address,
        message: &Message,
        forum: bool,
        file: &Path,
        waits: &mut dyn FnMut(Duration),
        report: &mut dyn FnMut(u64, u64),
    ) -> Result<Sent, Trouble> {
        match self.post_as(address, message, forum, file, waits, report) {
            // Discord has not made a post of it, so there will not be two.
            Err(Refusal { trouble: _, code: NEEDS_A_TITLE }) if !forum => {
                self.post_as(address, message, true, file, waits, report)
            }
            Err(Refusal { trouble: _, code: IS_NO_FORUM }) if forum => {
                self.post_as(address, message, false, file, waits, report)
            }
            other => other,
        }
        .map_err(|refusal| refusal.trouble)
    }

    fn post_as(
        &self,
        address: &Address,
        message: &Message,
        forum: bool,
        file: &Path,
        waits: &mut dyn FnMut(Duration),
        report: &mut dyn FnMut(u64, u64),
    ) -> Result<Sent, Refusal> {
        // A thread has its title already, also one in a forum.
        let title = forum && address.thread_id.is_none();
        let mentions = Map::from_iter([("parse".to_string(), Value::Array(Vec::new()))]);
        let mut json = Map::from_iter([("allowed_mentions".to_string(), Value::Object(mentions))]);
        if !message.text.is_empty() {
            json.insert("content".to_string(), Value::from(message.text.as_str()));
        }
        if title {
            json.insert("thread_name".to_string(), Value::from(message.title.as_str()));
        }
        let json = Value::Object(json);
        let url = self.url(address, "", &["wait=true".to_string()]);
        let bytes = std::fs::metadata(file).map_or(0, |file| file.len());

        let answer = self.ask_with(waits, |waits| {
            // Until there is a connection, and again from the last byte to the answer.
            waits(ANSWER_TO_A_CLIP);
            let mut going = |sent, total| {
                report(sent, total);
                if sent >= total {
                    waits(ANSWER_TO_A_CLIP);
                }
            };
            let mut body = Body::new(&json, file, &message.file_name, &mut going)
                .map_err(|_| Trouble::Refused("the clip could not be read".to_string()))?;
            let answer = self
                .agent
                .post(&url)
                .content_type(body.content_type())
                .header("Content-Length", body.total().to_string())
                .config()
                .timeout_recv_response(Some(ANSWER_TO_A_CLIP))
                .timeout_recv_body(Some(ANSWER))
                .build()
                .send(SendBody::from_reader(&mut body));
            match answer {
                // The gate has given up on what is behind it, which may still
                // have made a post.
                Ok(answer) if answer.status() == 504 => Err(Trouble::Unknown),
                Ok(answer) => Ok(answer),
                Err(_) if body.is_out() => Err(Trouble::Unknown),
                Err(_) => Err(Trouble::Unreachable),
            }
        })?;

        let id = |key: &str| {
            answer.get(key).and_then(Value::as_str).filter(|id| is_number(id)).map(str::to_owned)
        };
        match (id("id"), id("channel_id")) {
            (Some(message_id), Some(channel_id)) => Ok(Sent {
                message_id,
                channel_id,
                in_thread: title || address.thread_id.is_some(),
                forum,
                bytes,
            }),
            // It says that it is there, and not where.
            _ => Err(Trouble::Unknown.into()),
        }
    }

    /// A link to the video of a post, and until when it works, in seconds since
    /// 1970.
    pub fn link(&self, address: &Address, post: &Post) -> Result<(String, Option<u64>), Trouble> {
        let url = self.message(address, post);
        let answer = self.ask(&mut |_| (), || {
            self.agent.get(&url).config().timeout_global(Some(ANSWER)).build().call()
        })?;
        let link = answer
            .get("attachments")
            .and_then(|all| all.get(0)?.get("url")?.as_str())
            .filter(|link| link.starts_with("https://") && !link.contains(char::is_whitespace));
        // Somebody may have taken the video out of the post.
        let link = link.ok_or(Trouble::Gone)?;
        Ok((link.to_string(), ends(link)))
    }

    /// Deletes a post. One that is not there any more counts as deleted.
    pub fn delete(&self, address: &Address, post: &Post) -> Result<(), Trouble> {
        let url = self.message(address, post);
        let answer = self.ask(&mut |_| (), || {
            self.agent.delete(&url).config().timeout_global(Some(ANSWER)).build().call()
        });
        match answer {
            Ok(_) | Err(Trouble::Gone) => Ok(()),
            Err(trouble) => Err(trouble),
        }
    }

    fn message(&self, address: &Address, post: &Post) -> String {
        let address = address.in_thread(post.thread_id.clone().filter(|id| is_number(id)));
        let id = post.message_id.chars().filter(char::is_ascii_digit).collect::<String>();
        self.url(&address, &format!("/messages/{id}"), &[])
    }

    fn url(&self, address: &Address, what: &str, query: &[String]) -> String {
        let thread = address.thread_id.as_ref().map(|id| format!("thread_id={id}"));
        let query: Vec<_> = query.iter().cloned().chain(thread).collect();
        let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
        format!("{}/{}{what}{query}", self.base, address.path())
    }

    /// Asks something small, which can be asked twice without harm.
    fn ask(
        &self,
        waits: &mut dyn FnMut(Duration),
        mut call: impl FnMut() -> Result<Response<Answer>, ureq::Error>,
    ) -> Result<Value, Trouble> {
        self.ask_with(waits, |_| call().map_err(|_| Trouble::Unreachable))
            .map_err(|refusal| refusal.trouble)
    }

    /// Asks until there is an answer that counts: after a pause if Discord wants
    /// one, and twice more if it has trouble of its own.
    fn ask_with(
        &self,
        waits: &mut dyn FnMut(Duration),
        mut call: impl FnMut(&mut dyn FnMut(Duration)) -> Result<Response<Answer>, Trouble>,
    ) -> Result<Value, Refusal> {
        let (mut pauses, mut troubles) = (0, self.pace.after_trouble.iter());
        loop {
            let mut answer = call(waits)?;
            let status = answer.status().as_u16();
            let from_header =
                seconds(answer.headers().get("retry-after").and_then(|v| v.to_str().ok()));
            let mut text = Vec::new();
            let _ = answer.body_mut().as_reader().take(LONGEST_ANSWER).read_to_end(&mut text);
            let json: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
            let wait = match status {
                200..=299 => return Ok(json),
                429 => {
                    pauses += 1;
                    // From the gate in front of Discord there is no JSON.
                    let from_json = json.get("retry_after").and_then(Value::as_f64);
                    let wait = Duration::from_secs_f64(
                        from_json.or(from_header).unwrap_or(5.0).clamp(0.0, 1e6),
                    );
                    if pauses > PAUSES || wait > self.pace.longest_pause {
                        return Err(Trouble::Pause(wait.as_secs().max(1)).into());
                    }
                    // Not a moment too early, or it starts again from the beginning.
                    wait + Duration::from_millis(50)
                }
                500..=599 => *troubles.next().ok_or(Trouble::OutOfOrder)?,
                _ => return Err(Refusal::from(status, &json)),
            };
            waits(wait);
            std::thread::sleep(wait);
        }
    }
}

fn seconds(text: Option<&str>) -> Option<f64> {
    text?.trim().parse::<f64>().ok().filter(|seconds| seconds.is_finite())
}

/// `ex` in the link of a file is when it ends, in hexadecimal.
fn ends(link: &str) -> Option<u64> {
    let (_, query) = link.split_once('?')?;
    let ex = query.split('&').find_map(|pair| pair.strip_prefix("ex="))?;
    u64::from_str_radix(ex, 16).ok()
}

/// "Webhooks posted to forum channels must have a thread_name or thread_id."
const NEEDS_A_TITLE: u64 = 220_001;
/// "Webhooks can only create threads in forum channels."
const IS_NO_FORUM: u64 = 220_003;

/// A [`Trouble`] and the number Discord has for it, 0 if none.
struct Refusal {
    trouble: Trouble,
    code: u64,
}

impl From<Trouble> for Refusal {
    fn from(trouble: Trouble) -> Self {
        Self { trouble, code: 0 }
    }
}

impl Refusal {
    fn from(status: u16, json: &Value) -> Self {
        let code = json.get("code").and_then(Value::as_u64).unwrap_or(0);
        let trouble = match (status, code) {
            (_, 10_008) => Trouble::Gone,
            (_, 10_015 | 50_027) | (401 | 404, _) => Trouble::NoWebhook,
            (_, 40_005 | 50_045) | (413, _) => Trouble::TooLarge,
            (_, 400_001) => Trouble::NoFiles,
            _ => {
                let words = json.get("message").and_then(Value::as_str).unwrap_or_default();
                // For a card, and from somewhere else.
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                let words: String = words.chars().take(120).collect();
                Trouble::Refused(if words.is_empty() { format!("error {status}") } else { words })
            }
        };
        Self { trouble, code }
    }
}
