//! Sharing clips on Discord: what the page of a clip shows about it, every word of that,
//! and what the recorder is asked for.
//!
//! What is on its way and how far is the recorder's to say. What is known here besides
//! is what the user was asked and has not answered yet.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};
use trix_proto::share::{
    Job, Part, Picture, SOUND_BYTES_PER_SECOND, Secret, ShareState, Shared, Smaller, Stage, smaller,
};
use trix_proto::{ClipMeta, Event};

use super::library::{Answer, told};
use super::text::{self, Marked};
use super::time::{Hours, Made, Now};
use super::toasts::Toast;

const MB: u64 = 1024 * 1024;

/// What the user reads as long as a clip is on its way, whatever happens to it.
const GOES_ON: &str = "Goes on if you close the window.";

/// Something the recorder is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// How everything is.
    State,
    Connect(Secret),
    Disconnect,
    Level(u8),
    Send {
        id: String,
        shrink: bool,
        part: Option<Part>,
    },
    Cancel {
        id: String,
    },
    Link {
        id: String,
    },
    Delete {
        id: String,
    },
}

impl Ask {
    /// The command and its arguments.
    pub fn request(&self) -> (&'static str, Map<String, Value>) {
        let clip = |id: &String| ("clip_id", Value::from(id.as_str()));
        let (command, arguments) = match self {
            Self::State => ("share.get", vec![]),
            Self::Connect(Secret(address)) => {
                ("share.connect", vec![("address", Value::from(address.as_str()))])
            }
            Self::Disconnect => ("share.disconnect", vec![]),
            Self::Level(level) => ("share.set", vec![("boost_level", Value::from(*level))]),
            Self::Send { id, shrink, part } => {
                let ends = part.map(|part| {
                    [("start_ms", Value::from(part.start_ms)), ("end_ms", Value::from(part.end_ms))]
                });
                let what = [clip(id), ("shrink", Value::from(*shrink))];
                ("share.send", what.into_iter().chain(ends.into_iter().flatten()).collect())
            }
            Self::Cancel { id } => ("share.cancel", vec![clip(id)]),
            Self::Link { id } => ("share.link", vec![clip(id)]),
            Self::Delete { id } => ("share.delete", vec![clip(id)]),
        };
        (command, arguments.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Ask(Ask),
    Say(Toast),
    /// Into the clipboard with it.
    Copy(String),
}

/// What stands in the panel of a clip: in place of its buttons, or above them if the clip
/// is on Discord already.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub title: &'static str,
    pub text: Marked,
    pub what: What,
}

/// Which card it is, and with it what can be done there.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// The user has not said yet where clips go.
    NoChannel,
    /// It could be sent as it is.
    Fits,
    /// It could not. What can be done about that, each with what comes of it.
    TooLarge {
        shrink: Option<String>,
        trim: Option<String>,
    },
    /// The part to send is being chosen. The answers stand below the video.
    Trimming,
    /// How much of it is done, from 0 to 1.
    OnItsWay {
        done: f32,
    },
    Failed,
    /// `busy`: Discord is being asked something about the post.
    Posted {
        busy: bool,
    },
}

impl Card {
    /// It is a question, and everything else waits until it is answered.
    pub fn asks(&self) -> bool {
        matches!(self.what, What::NoChannel | What::Fits | What::TooLarge { .. })
    }
}

/// What Discord is being asked about a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum About {
    Link,
    Deletion,
}

/// The clip the user is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    id: String,
    /// They want to send a part of it, and choose which.
    trims: bool,
}

/// What became of a clip, for whoever does not have its page open.
#[derive(Debug, Clone, PartialEq, Eq)]
struct News {
    id: String,
    /// Why it was not sent.
    failed: Option<String>,
}

impl News {
    /// That this one has failed, if it has.
    fn of(job: &Job) -> Option<Self> {
        let Stage::Failed { why } = &job.stage else { return None };
        Some(Self { id: job.clip_id.clone(), failed: Some(why.clone()) })
    }
}

#[derive(Debug, Default)]
pub struct Sharing {
    connected: bool,
    /// `None` until the recorder has said it, and for good if it knows nothing about this.
    state: Option<ShareState>,
    /// It is from the recorder that is there now.
    current: bool,
    question: Option<Question>,
    /// The recorder was told to send these, and has not answered yet.
    starting: HashSet<String>,
    asking: HashMap<String, About>,
    connecting: bool,
    refusal: Option<String>,
    news: Vec<News>,
}

impl Sharing {
    // What there is to see.

    /// Whether a clip can be shared at all.
    pub fn is_offered(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.available)
    }

    /// Whether anything about it can be set right now.
    pub fn usable(&self) -> bool {
        self.connected && self.is_offered()
    }

    /// What the webhook is called that clips are posted with.
    pub fn channel(&self) -> Option<&str> {
        let channel = self.state.as_ref()?.channel.as_ref();
        channel.map(|channel| channel.name.as_str())
    }

    /// The boost level of the server.
    pub fn level(&self) -> u8 {
        self.state.as_ref().map_or(0, |state| state.boost_level)
    }

    /// Discord is being asked about an address.
    pub fn is_connecting(&self) -> bool {
        self.connecting
    }

    /// Why the last address was not taken.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// The largest file Discord takes, while the user chooses which part of this clip to
    /// send.
    pub fn trims(&self, clip: &ClipMeta) -> Option<u64> {
        let trims = self.question.as_ref().is_some_and(|it| it.id == clip.id && it.trims);
        let limit = Some(self.limit()).filter(|limit| trims && clip.bytes > *limit)?;
        self.channel().filter(|_| self.is_offered() && self.job(&clip.id).is_none())?;
        Some(limit)
    }

    pub fn limit(&self) -> u64 {
        self.state.as_ref().map_or(0, |state| state.limit_bytes)
    }

    /// The clip the user is asked about.
    pub fn asks_about(&self) -> Option<&str> {
        self.question.as_ref().map(|question| question.id.as_str())
    }

    fn job(&self, id: &str) -> Option<&Job> {
        self.state.as_ref()?.jobs.iter().find(|job| job.clip_id == id)
    }

    /// What the page of this clip shows. `last` is how long the last part of it is that
    /// Discord takes, if it can be trimmed at all.
    pub fn card(
        &self,
        clip: &ClipMeta,
        last: Option<u64>,
        (now, hours): (Now, Hours),
    ) -> Option<Card> {
        if !self.is_offered() {
            return None;
        }
        if let Some(card) = self.under_way(&clip.id) {
            return Some(card);
        }
        match &self.question {
            Some(question) if question.id == clip.id => {
                Some(self.question(clip, last, question.trims))
            }
            _ => clip.shared.as_ref().map(|shared| self.posted(&clip.id, shared, now, hours)),
        }
    }

    fn under_way(&self, id: &str) -> Option<Card> {
        let on_its_way = |what: String, done: f32| Card {
            title: "Sending to Discord",
            text: Marked::plain(format!("{what} {GOES_ON}")),
            what: What::OnItsWay { done: done.clamp(0.0, 1.0) },
        };
        let stage = self.job(id).map(|job| &job.stage);
        // Wanted once more, it has not failed any longer.
        let starts = self.starting.contains(id) && stage.is_none_or(has_failed);
        Some(match if starts { &Stage::Waiting } else { stage? } {
            Stage::Waiting => {
                let words = match self.before(id) {
                    0 => "It starts in a moment.".to_string(),
                    1 => "Waits for another clip.".to_string(),
                    more => format!("Waits for {more} other clips."),
                };
                on_its_way(words, 0.0)
            }
            Stage::Cutting => on_its_way("Cutting the part out.".to_string(), 0.0),
            Stage::Shrinking { percent } => {
                on_its_way(format!("Shrinking to fit, {percent}%."), f32::from(*percent) / 100.0)
            }
            Stage::Sending { sent, total } => {
                let (part, all) = (*sent as f64 / MB as f64, *total as f64 / MB as f64);
                on_its_way(format!("{part:.1} of {all:.1}\u{a0}MB."), *sent as f32 / *total as f32)
            }
            Stage::Failed { why } => {
                Card { title: "Not sent", text: Marked::plain(reassuring(why)), what: What::Failed }
            }
        })
    }

    /// How many others are sent before this one.
    fn before(&self, id: &str) -> usize {
        let jobs = self.state.iter().flat_map(|state| &state.jobs);
        jobs.filter(|job| !has_failed(&job.stage)).take_while(|job| job.clip_id != id).count()
    }

    fn question(&self, clip: &ClipMeta, last: Option<u64>, trims: bool) -> Card {
        // A tenth of a second more would be a promise.
        let last = last.map(|length| text::duration(length / 1000 * 1000));
        let Some(channel) = self.channel() else {
            return Card {
                title: "Send clips to Discord",
                text: Marked::plain(
                    "Tell Trix once which channel they go to. Settings shows how, and it takes a \
                     minute.",
                ),
                what: What::NoChannel,
            };
        };
        if clip.bytes <= self.limit() {
            return Card {
                title: "Send to Discord?",
                text: Marked::default()
                    .strong(&text::size(clip.bytes))
                    .and(", as ")
                    .strong(channel)
                    .and(". Everyone in the channel can see it."),
                what: What::Fits,
            };
        }
        if let Some(last) = last.as_ref().filter(|_| trims) {
            return Card {
                title: "Choose the part to send",
                text: Marked::plain(format!(
                    "The last {last} fits and is selected already. Move the blue ends to send \
                     another part. Nothing is saved, and your clip stays as it is."
                )),
                what: What::Trimming,
            };
        }
        let shrink = shrunk(clip, self.limit());
        let trim =
            last.map(|last| format!("Full quality. About {last} fits, and you choose which part."));
        let neither = shrink.is_none() && trim.is_none();
        let text = Marked::plain("This clip has ")
            .strong(&text::size(clip.bytes))
            .and(". Discord takes up to ")
            .strong(&format!("{}\u{a0}MB", self.limit() / MB))
            .and(" here.");
        Card {
            title: "Too large for this server",
            text: if neither { text.and(" Trix cannot make it fit.") } else { text },
            what: What::TooLarge { shrink, trim },
        }
    }

    fn posted(&self, id: &str, shared: &Shared, now: Now, hours: Hours) -> Card {
        let asking = self.asking.get(id);
        let text = match asking {
            Some(About::Link) => "Getting a link from Discord…".to_string(),
            Some(About::Deletion) => "Deleting the post…".to_string(),
            None => {
                let when = Made::written(&shared.sent);
                let when = when.map(|made| format!(" {}", made.at(now.day(), hours)));
                format!("Sent{}, {}.", when.unwrap_or_default(), text::size(shared.bytes))
            }
        };
        Card {
            title: "On Discord",
            text: Marked::plain(text),
            what: What::Posted { busy: asking.is_some() },
        }
    }

    /// What there is to say to whoever does not see it: `shown` is the clip whose page is
    /// open. Of a clip nobody knows, nothing is said as long as `complete` is not true.
    pub fn say<'a>(
        &mut self,
        shown: Option<&str>,
        title: impl Fn(&str) -> Option<&'a str>,
        complete: bool,
    ) -> Vec<Toast> {
        let mut toasts = Vec::new();
        self.news.retain(|News { id, failed }| {
            if shown == Some(id) {
                return false;
            }
            let Some(title) = title(id) else { return !complete };
            toasts.push(match failed {
                Some(why) => Toast::problem(format!("“{title}” was not sent to Discord. {why}")),
                None => Toast::info(format!("“{title}” is on Discord.")),
            });
            false
        });
        toasts
    }

    // What the recorder says.

    pub fn connected(&mut self) -> Vec<Order> {
        self.connected = true;
        vec![Order::Ask(Ask::State)]
    }

    /// Whatever was on its way has ended with the recorder.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.current = false;
        if let Some(state) = &mut self.state {
            state.jobs.clear();
        }
    }

    /// Says whether it was about sharing.
    pub fn event(&mut self, event: &Event) -> bool {
        match event.event.as_str() {
            "share_changed" => {
                if let Ok(state) = serde_json::from_value(event.data.clone()) {
                    self.learn(state);
                }
                true
            }
            // This comes before the job is taken off the list.
            "clip_changed" => {
                if let Ok(ClipMeta { id, shared: Some(_), .. }) =
                    serde_json::from_value(event.data.clone())
                    && self.job(&id).is_some()
                {
                    self.news.push(News { id, failed: None });
                }
                true
            }
            _ => false,
        }
    }

    /// Takes in how everything is, unless something later is known already.
    fn learn(&mut self, new: ShareState) {
        if let Some(known) = self.state.as_ref().filter(|_| self.current) {
            if known.revision > new.revision {
                return;
            }
            let has_changed = |job: &&Job| !known.jobs.iter().any(|old| old == *job);
            self.news.extend(new.jobs.iter().filter(has_changed).filter_map(News::of));
        }
        self.current = true;
        self.state = Some(new);
    }

    pub fn answered(&mut self, ask: Ask, answer: Answer, clock: (Now, Hours)) -> Vec<Order> {
        let answer = told(answer);
        match &ask {
            Ask::Link { id } => {
                self.asking.remove(id);
                return match answer {
                    Ok(link) => copied(&link, clock),
                    Err(why) => vec![Order::Say(Toast::problem(why))],
                };
            }
            Ask::Delete { id } => {
                self.asking.remove(id);
                return vec![Order::Say(match answer {
                    Ok(_) => Toast::info("Deleted from Discord. Your clip is still here."),
                    Err(why) => Toast::problem(why),
                })];
            }
            Ask::Connect(_) => self.connecting = false,
            Ask::Send { id, .. } => {
                self.starting.remove(id);
            }
            Ask::State | Ask::Disconnect | Ask::Level(_) | Ask::Cancel { .. } => {}
        }
        // All of these are answered with how everything is now.
        let read = |state| serde_json::from_value(state).map_err(|why| why.to_string());
        match answer.and_then(read) {
            Ok(state) => {
                let ShareState { jobs, .. } = &state;
                self.news.extend(jobs.iter().filter(|job| job.news).filter_map(News::of));
                self.learn(state);
                Vec::new()
            }
            Err(why) => match ask {
                // Then there is nothing to share with.
                Ask::State => Vec::new(),
                // This is read beside the address.
                Ask::Connect(_) => {
                    self.refusal = Some(why);
                    Vec::new()
                }
                // These are shown already as if they were done.
                Ask::Disconnect | Ask::Level(_) => {
                    vec![Order::Say(Toast::problem(why)), Order::Ask(Ask::State)]
                }
                _ => vec![Order::Say(Toast::problem(why))],
            },
        }
    }

    // What the user does on the page of a clip.

    /// Share was pressed. Nothing is sent before the user has said how. For a clip that is
    /// on its way there is nothing to ask.
    pub fn ask_about(&mut self, id: &str) {
        let asks = self.under_way(id).is_none();
        self.question = asks.then(|| Question { id: id.to_string(), trims: false });
    }

    /// They have thought better of it, or went elsewhere.
    pub fn leave(&mut self) {
        self.question = None;
    }

    /// They want to send a part of the clip, and choose it now.
    pub fn begin_trimming(&mut self) {
        if let Some(question) = &mut self.question {
            question.trims = true;
        }
    }

    /// They have chosen. This sends the clip they were asked about.
    pub fn send(&mut self, shrink: bool, part: Option<Part>) -> Vec<Order> {
        let Some(Question { id, .. }) = self.question.take() else { return Vec::new() };
        self.starts(id, shrink, part)
    }

    /// Once more, as it was meant the first time.
    pub fn try_again(&mut self, id: &str) -> Vec<Order> {
        match self.job(id).map(|job| (job.shrink, job.part)) {
            Some((shrink, part)) => self.starts(id.to_string(), shrink, part),
            None => Vec::new(),
        }
    }

    fn starts(&mut self, id: String, shrink: bool, part: Option<Part>) -> Vec<Order> {
        if !self.starting.insert(id.clone()) {
            return Vec::new();
        }
        vec![Order::Ask(Ask::Send { id, shrink, part })]
    }

    /// Stops sending a clip, or puts away that it has failed.
    pub fn cancel(&mut self, id: &str) -> Vec<Order> {
        vec![Order::Ask(Ask::Cancel { id: id.to_string() })]
    }

    pub fn copy_link(&mut self, id: &str) -> Vec<Order> {
        self.ask_discord(id, About::Link, |id| Ask::Link { id })
    }

    pub fn delete_post(&mut self, id: &str) -> Vec<Order> {
        self.ask_discord(id, About::Deletion, |id| Ask::Delete { id })
    }

    /// One thing at a time, however often somebody presses.
    fn ask_discord(&mut self, id: &str, about: About, ask: fn(String) -> Ask) -> Vec<Order> {
        if self.asking.contains_key(id) {
            return Vec::new();
        }
        self.asking.insert(id.to_string(), about);
        vec![Order::Ask(ask(id.to_string()))]
    }

    // What the user does in the settings.

    /// Has the recorder ask Discord about an address. The channel there is stays until
    /// Discord knows the new one.
    pub fn connect(&mut self, address: &str) -> Vec<Order> {
        let address = address.trim();
        if address.is_empty() || self.connecting || !self.usable() {
            return Vec::new();
        }
        self.connecting = true;
        self.refusal = None;
        vec![Order::Ask(Ask::Connect(Secret(address.to_string())))]
    }

    /// What was wrong with an address has been read.
    pub fn forget_refusal(&mut self) {
        self.refusal = None;
    }

    pub fn disconnect(&mut self) -> Vec<Order> {
        let Some(state) = &mut self.state else { return Vec::new() };
        state.channel = None;
        vec![Order::Ask(Ask::Disconnect)]
    }

    pub fn set_level(&mut self, level: u8) -> Vec<Order> {
        let Some(state) = self.state.as_mut().filter(|state| state.boost_level != level) else {
            return Vec::new();
        };
        state.boost_level = level;
        state.limit_bytes = trix_proto::share::limit_bytes(level);
        vec![Order::Ask(Ask::Level(level))]
    }
}

fn has_failed(stage: &Stage) -> bool {
    matches!(stage, Stage::Failed { .. })
}

/// What to do with the link of a video.
fn copied(link: &Value, (now, hours): (Now, Hours)) -> Vec<Order> {
    let read = |name| link.get(name).and_then(Value::as_str);
    let Some(url) = read("url") else { return Vec::new() };
    let until = read("until").and_then(Made::written).map(|made| made.at(now.day(), hours));
    // It lasts for a day, even if Discord should stop saying so.
    let until = until.unwrap_or_else(|| "tomorrow".to_string());
    let said = format!("Link copied. Anyone can open it until {until}.");
    vec![Order::Copy(url.to_string()), Order::Say(Toast::info(said))]
}

/// What becomes of a clip that is made to fit. `None` if it is too long for that.
fn shrunk(clip: &ClipMeta, limit: u64) -> Option<String> {
    const OWN: &str = "Your own copy stays as it is.";
    let &ClipMeta { width, height, fps, duration_ms, has_audio, .. } = clip;
    if duration_ms == 0 || [width, height, fps].contains(&0) {
        // The recorder only found it in the folder. Whoever makes it smaller will look.
        return Some(format!("A little softer, or a smaller picture. {OWN}"));
    }
    let picture = Picture { width, height, fps };
    let sound = if has_audio { duration_ms * SOUND_BYTES_PER_SECOND / 1000 } else { 0 };
    let Smaller { picture: new, .. } = smaller(limit, duration_ms, picture, sound)?;
    let size = format!("{}×{} at {}\u{a0}fps", new.width, new.height, new.fps);
    Some(if new == picture {
        format!("Stays {size}, a little softer. {OWN}")
    } else {
        format!("Becomes {size}. {OWN}")
    })
}

/// A reason that says what to do is enough. Any other one leaves the question whether
/// something was lost.
fn reassuring(why: &str) -> String {
    let advises = why.trim_end_matches('.').contains(". ");
    if advises { why.to_string() } else { format!("{why} Your clip is still here.") }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::text::{sample, shared};
    use super::*;
    use crate::stand_in::noon;

    const ID: &str = "20261220_135000";

    fn state(jobs: Vec<Job>) -> ShareState {
        serde_json::from_value(json!({
            "revision": 0,
            "available": true,
            "channel": { "name": "Trix clips" },
            "boost_level": 0,
            "limit_bytes": 20 * MB,
            "jobs": jobs,
        }))
        .unwrap()
    }

    fn job(id: &str, stage: Stage) -> Job {
        Job { clip_id: id.to_string(), shrink: false, part: None, stage, news: false }
    }

    fn numbered(revision: u64, jobs: Vec<Job>) -> ShareState {
        ShareState { revision, ..state(jobs) }
    }

    fn failed(why: &str) -> Stage {
        Stage::Failed { why: why.to_string() }
    }

    fn changed(state: &ShareState) -> Event {
        Event::new("share_changed", json!(state))
    }

    /// With a recorder that has said how everything is.
    fn known(state: &ShareState) -> Sharing {
        let mut sharing = Sharing::default();
        assert_eq!(sharing.connected(), [Order::Ask(Ask::State)]);
        assert_eq!(sharing.answered(Ask::State, Some(Ok(json!(state))), noon()()), []);
        sharing
    }

    /// 20.9 s, as large as this.
    fn clip(bytes: u64) -> ClipMeta {
        ClipMeta { bytes, duration_ms: 20_900, ..sample(ID) }
    }

    fn large() -> ClipMeta {
        clip(37_958_452)
    }

    fn card(sharing: &Sharing, clip: &ClipMeta) -> Card {
        sharing.card(clip, Some(11_500), noon()()).expect("there is a card")
    }

    fn words(sharing: &Sharing, clip: &ClipMeta) -> (String, Vec<String>) {
        let Card { text: Marked { text, strong }, .. } = card(sharing, clip);
        let strong = strong.into_iter().map(|part| text[part].to_string()).collect();
        (text, strong)
    }

    fn told_to_send(orders: Vec<Order>) -> Value {
        let [Order::Ask(ask)] = &orders[..] else { panic!("{orders:?}") };
        let (command, args) = ask.request();
        assert_eq!(command, "share.send");
        Value::from(args)
    }

    // The cards.

    #[test]
    fn nothing_is_shown_unless_there_is_something_to_say() {
        let sharing = known(&state(vec![]));
        assert_eq!(sharing.card(&large(), None, noon()()), None);
        assert!(sharing.is_offered());
        // A recorder that has nothing to send with, and one that never heard of it.
        let asked = |mut sharing: Sharing| {
            sharing.ask_about(ID);
            (sharing.is_offered(), sharing.card(&large(), None, noon()()))
        };
        assert_eq!(asked(known(&ShareState { available: false, ..state(vec![]) })), (false, None));
        let mut old = Sharing::default();
        old.connected();
        let unknown = Some(Err("unknown command: share.get".to_string()));
        assert_eq!(old.answered(Ask::State, unknown, noon()()), []);
        assert_eq!(asked(old), (false, None));
    }

    #[test]
    fn without_a_channel_the_way_to_the_settings_is_shown() {
        let mut sharing = known(&ShareState { channel: None, ..state(vec![]) });
        sharing.ask_about(ID);
        let card = card(&sharing, &large());
        assert_eq!((card.title, &card.what), ("Send clips to Discord", &What::NoChannel));
        assert_eq!(
            card.text.text,
            "Tell Trix once which channel they go to. Settings shows how, and it takes a minute."
        );
        assert!(card.asks());
    }

    #[test]
    fn a_clip_that_fits_is_asked_about_all_the_same() {
        let mut sharing = known(&state(vec![]));
        let small = clip(14_889_779);
        sharing.ask_about(ID);
        assert_eq!(card(&sharing, &small).what, What::Fits);
        assert_eq!(card(&sharing, &small).title, "Send to Discord?");
        let (text, strong) = words(&sharing, &small);
        assert_eq!(text, "14.2\u{a0}MB, as Trix clips. Everyone in the channel can see it.");
        assert_eq!(strong, ["14.2\u{a0}MB", "Trix clips"]);
        // Up to the last byte.
        assert_eq!(card(&sharing, &clip(20 * MB)).what, What::Fits);
        assert_ne!(card(&sharing, &clip(20 * MB + 1)).what, What::Fits);

        assert_eq!(
            told_to_send(sharing.send(false, None)),
            json!({"clip_id": ID, "shrink": false})
        );
        // It is on its way from the moment it was wanted.
        assert_eq!(card(&sharing, &small).what, What::OnItsWay { done: 0.0 });
        assert_eq!(sharing.send(false, None), [], "nobody asks any more");
    }

    #[test]
    fn a_clip_that_does_not_fit_can_be_shrunk_or_trimmed() {
        let mut sharing = known(&state(vec![]));
        sharing.ask_about(ID);
        let shown = card(&sharing, &large());
        assert_eq!(shown.title, "Too large for this server");
        let (text, strong) = words(&sharing, &large());
        assert_eq!(text, "This clip has 36.2\u{a0}MB. Discord takes up to 20\u{a0}MB here.");
        assert_eq!(strong, ["36.2\u{a0}MB", "20\u{a0}MB"]);
        let shrink =
            "Stays 1920×1200 at 60\u{a0}fps, a little softer. Your own copy stays as it is.";
        let trim = "Full quality. About 0:11 fits, and you choose which part.";
        let both =
            What::TooLarge { shrink: Some(shrink.to_string()), trim: Some(trim.to_string()) };
        assert_eq!(shown.what, both);

        assert_eq!(told_to_send(sharing.send(true, None)), json!({"clip_id": ID, "shrink": true}));
    }

    #[test]
    fn what_a_clip_would_become_is_said_beforehand() {
        let mut sharing = known(&state(vec![]));
        sharing.ask_about(ID);
        let shrink = |clip: &ClipMeta| match card(&sharing, clip).what {
            What::TooLarge { shrink, .. } => shrink,
            other => panic!("{other:?}"),
        };
        let minute = ClipMeta { duration_ms: 60_000, ..large() };
        let smaller = "Becomes 1152×720 at 60\u{a0}fps. Your own copy stays as it is.";
        assert_eq!(shrink(&minute).as_deref(), Some(smaller));
        // Too long to be anything but a blur.
        assert_eq!(shrink(&ClipMeta { duration_ms: 200_000, ..large() }), None);
        // The sound takes its share.
        let border = ClipMeta { duration_ms: 137_000, ..large() };
        assert_eq!(shrink(&border), None);
        assert!(shrink(&ClipMeta { has_audio: false, ..border }).is_some());
        // Only found in the folder: nobody has looked into it.
        for unknown in [
            ClipMeta { duration_ms: 0, ..large() },
            ClipMeta { height: 0, ..large() },
            ClipMeta { fps: 0, ..large() },
        ] {
            let words = "A little softer, or a smaller picture. Your own copy stays as it is.";
            assert_eq!(shrink(&unknown).as_deref(), Some(words));
        }
    }

    #[test]
    fn a_clip_nothing_helps_says_so() {
        let mut sharing = known(&state(vec![]));
        sharing.ask_about(ID);
        let endless = ClipMeta { duration_ms: 600_000, ..large() };
        let card = sharing.card(&endless, None, noon()()).unwrap();
        assert_eq!(card.what, What::TooLarge { shrink: None, trim: None });
        assert!(card.text.text.ends_with("20\u{a0}MB here. Trix cannot make it fit."));
        // One that cannot be played cannot be trimmed either.
        let card = sharing.card(&large(), None, noon()()).unwrap();
        assert!(matches!(card.what, What::TooLarge { shrink: Some(_), trim: None }));
        assert!(card.text.text.ends_with("20\u{a0}MB here."));
    }

    #[test]
    fn the_part_to_send_is_chosen_on_the_page() {
        let mut sharing = known(&state(vec![]));
        assert_eq!(sharing.trims(&large()), None);
        sharing.begin_trimming();
        assert_eq!(sharing.trims(&large()), None, "nobody was asked");
        sharing.ask_about(ID);
        sharing.begin_trimming();
        assert_eq!(sharing.trims(&large()), Some(20 * MB));
        assert_eq!(sharing.trims(&ClipMeta { id: "x".to_string(), ..large() }), None);
        assert_eq!(sharing.trims(&clip(20 * MB)), None, "all of it can be sent");
        let shown = card(&sharing, &large());
        assert_eq!((shown.title, &shown.what), ("Choose the part to send", &What::Trimming));
        assert!(!shown.asks(), "the rest of the page is needed for it");
        assert_eq!(
            shown.text.text,
            "The last 0:11 fits and is selected already. Move the blue ends to send another \
             part. Nothing is saved, and your clip stays as it is."
        );

        let part = Some(Part { start_ms: 9400, end_ms: 20_900 });
        assert_eq!(
            told_to_send(sharing.send(false, part)),
            json!({"clip_id": ID, "shrink": false, "start_ms": 9400, "end_ms": 20_900})
        );
        assert_eq!(sharing.trims(&large()), None);
    }

    #[test]
    fn whoever_thinks_better_of_it_is_not_asked_any_more() {
        let mut sharing = known(&state(vec![]));
        for trims in [false, true] {
            sharing.ask_about(ID);
            if trims {
                sharing.begin_trimming();
            }
            assert_eq!(sharing.asks_about(), Some(ID));
            sharing.leave();
            assert_eq!((sharing.asks_about(), sharing.trims(&large())), (None, None));
            assert_eq!(sharing.card(&large(), None, noon()()), None);
        }
    }

    #[test]
    fn on_its_way_it_says_how_far_it_is() {
        let shown = |jobs: Vec<Job>| {
            let card = card(&known(&state(jobs)), &large());
            assert_eq!(card.title, "Sending to Discord");
            let What::OnItsWay { done } = card.what else { panic!("{card:?}") };
            let text = card.text.text;
            let text = text.strip_suffix(" Goes on if you close the window.").unwrap();
            (text.to_string(), (done * 100.0).round() as u32)
        };
        let words = |text: &str, percent| (text.to_string(), percent);
        let sending = Stage::Sending { sent: 12_687_770, total: 20_237_517 };
        assert_eq!(shown(vec![job(ID, sending)]), words("12.1 of 19.3\u{a0}MB.", 63));
        let shrinking = Stage::Shrinking { percent: 42 };
        assert_eq!(shown(vec![job(ID, shrinking)]), words("Shrinking to fit, 42%.", 42));
        assert_eq!(shown(vec![job(ID, Stage::Cutting)]), words("Cutting the part out.", 0));
        let nothing = Stage::Sending { sent: 0, total: 0 };
        assert_eq!(shown(vec![job(ID, nothing)]), words("0.0 of 0.0\u{a0}MB.", 0));

        // For whom.
        let waits = || job(ID, Stage::Waiting);
        let gone = || job("x", failed("No."));
        assert_eq!(shown(vec![waits()]), words("It starts in a moment.", 0));
        assert_eq!(shown(vec![gone(), waits()]), words("It starts in a moment.", 0));
        let one = vec![gone(), job("a", Stage::Cutting), waits(), job("b", Stage::Waiting)];
        assert_eq!(shown(one), words("Waits for another clip.", 0));
        let two = vec![job("a", Stage::Cutting), job("b", Stage::Waiting), waits()];
        assert_eq!(shown(two), words("Waits for 2 other clips.", 0));
    }

    /// Until the recorder has answered, the usual buttons would flash up.
    #[test]
    fn it_is_on_its_way_from_the_press_on() {
        let start = |sharing: &mut Sharing| {
            sharing.ask_about(ID);
            match <[Order; 1]>::try_from(sharing.send(true, None)) {
                Ok([Order::Ask(ask)]) => ask,
                other => panic!("{other:?}"),
            }
        };
        let soon = |sharing: &Sharing| {
            let card = card(sharing, &large());
            assert_eq!(card.what, What::OnItsWay { done: 0.0 });
            card.text.text.split_once(". ").unwrap().0.to_string()
        };
        let other = || job("other", Stage::Shrinking { percent: 9 });

        let mut sharing = known(&state(vec![other()]));
        let send = start(&mut sharing);
        assert_eq!(soon(&sharing), "Waits for another clip");
        // Something else happens in between.
        sharing.event(&changed(&numbered(1, vec![other()])));
        assert_eq!(soon(&sharing), "Waits for another clip");
        let taken = numbered(2, vec![other(), job(ID, Stage::Waiting)]);
        assert_eq!(sharing.answered(send.clone(), Some(Ok(json!(taken))), noon()()), []);
        assert_eq!(soon(&sharing), "Waits for another clip");
        sharing.event(&changed(&numbered(3, vec![])));
        assert_eq!(sharing.card(&large(), None, noon()()), None);

        // Its answer comes when all is over.
        let mut sharing = known(&state(vec![]));
        let send = start(&mut sharing);
        sharing.event(&changed(&numbered(3, vec![])));
        assert_eq!(soon(&sharing), "It starts in a moment");
        let taken = numbered(1, vec![job(ID, Stage::Waiting)]);
        sharing.answered(send.clone(), Some(Ok(json!(taken))), noon()());
        assert_eq!(sharing.card(&large(), None, noon()()), None);

        // The recorder has refused it.
        start(&mut sharing);
        let said = sharing.answered(send, Some(Err("Too many clips.".to_string())), noon()());
        assert_eq!(said, [Order::Say(Toast::problem("Too many clips."))]);
        assert_eq!(sharing.card(&large(), None, noon()()), None);
    }

    #[test]
    fn what_has_failed_can_be_tried_again_or_put_away() {
        let part = Some(Part { start_ms: 1000, end_ms: 3000 });
        let why = "Discord can’t be reached from this connection.";
        let it = Job { shrink: true, part, ..job(ID, failed(why)) };
        let mut sharing = known(&state(vec![it]));
        let shown = card(&sharing, &large());
        assert_eq!((shown.title, &shown.what), ("Not sent", &What::Failed));
        assert_eq!(shown.text.text, format!("{why} Your clip is still here."));

        let again = json!({"clip_id": ID, "shrink": true, "start_ms": 1000, "end_ms": 3000});
        assert_eq!(told_to_send(sharing.try_again(ID)), again);
        assert_eq!(card(&sharing, &large()).what, What::OnItsWay { done: 0.0 });
        assert_eq!(sharing.try_again(ID), [], "pressed twice");
        let close = sharing.cancel(ID);
        assert_eq!(close, [Order::Ask(Ask::Cancel { id: ID.to_string() })]);
        assert_eq!(sharing.try_again("unknown"), []);
    }

    #[test]
    fn a_reason_with_advice_needs_no_comfort() {
        let advice = "Discord finds it too large. Check the boost level in Settings.";
        assert_eq!(reassuring(advice), advice);
        let v1 = "Discord refused it: Invalid Form Body.";
        assert_eq!(reassuring(v1), format!("{v1} Your clip is still here."));
    }

    #[test]
    fn a_clip_on_discord_says_when_and_how_large() {
        let sharing = known(&state(vec![]));
        let posted = ClipMeta { shared: Some(shared()), ..large() };
        let shown = card(&sharing, &posted);
        assert_eq!((shown.title, &shown.what), ("On Discord", &What::Posted { busy: false }));
        assert_eq!(shown.text.text, "Sent today at 13:40, 19.3\u{a0}MB.");
        assert!(!shown.asks());
        let sent = "2026-11-19T09:05:00+03:00".to_string();
        let earlier = ClipMeta { shared: Some(Shared { sent, ..shared() }), ..large() };
        let text = card(&sharing, &earlier).text.text;
        assert_eq!(text, "Sent on Thursday, 19 November at 09:05, 19.3\u{a0}MB.");
        let unread = Shared { sent: "?".to_string(), ..shared() };
        let unread = ClipMeta { shared: Some(unread), ..large() };
        assert_eq!(card(&sharing, &unread).text.text, "Sent, 19.3\u{a0}MB.");
    }

    /// From the list this can be wanted while the clip is on its way. Nobody asks then,
    /// not even once it is over.
    #[test]
    fn a_clip_on_its_way_is_not_asked_about() {
        for stage in [Stage::Waiting, failed("No.")] {
            let mut sharing = known(&state(vec![job(ID, stage)]));
            sharing.ask_about(ID);
            assert_eq!(sharing.asks_about(), None);
            sharing.event(&changed(&state(vec![])));
            assert_eq!(sharing.card(&large(), None, noon()()), None);
        }
    }

    /// Once more, or a part of it. What was there before is one post, and this another.
    #[test]
    fn a_clip_on_discord_can_be_shared_again() {
        let mut sharing = known(&state(vec![]));
        let posted = ClipMeta { shared: Some(shared()), ..large() };
        sharing.ask_about(ID);
        assert!(card(&sharing, &posted).asks());
        sharing.send(true, None);
        assert_eq!(card(&sharing, &posted).title, "Sending to Discord");
    }

    // The post.

    #[test]
    fn the_link_of_the_video_is_copied() {
        let mut sharing = known(&state(vec![]));
        let posted = ClipMeta { shared: Some(shared()), ..large() };
        let link = Ask::Link { id: ID.to_string() };
        assert_eq!(link.request().0, "share.link");
        assert_eq!(sharing.copy_link(ID), [Order::Ask(link.clone())]);
        assert_eq!(sharing.copy_link(ID), [], "pressed twice");
        assert_eq!(sharing.delete_post(ID), [], "nor two things at once");
        let shown = card(&sharing, &posted);
        assert_eq!(shown.what, What::Posted { busy: true });
        assert_eq!(shown.text.text, "Getting a link from Discord…");

        let url = "https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1&is=2&hm=3";
        let answer = json!({"clip_id": ID, "url": url, "until": "2026-12-21T13:52:00+03:00"});
        let said = "Link copied. Anyone can open it until tomorrow at 13:52.";
        assert_eq!(
            sharing.answered(link.clone(), Some(Ok(answer)), noon()()),
            [Order::Copy(url.to_string()), Order::Say(Toast::info(said))]
        );
        assert_eq!(card(&sharing, &posted).what, What::Posted { busy: false });

        // Discord may stop saying it one day.
        let answer = json!({"clip_id": ID, "url": url, "until": null});
        let said = "Link copied. Anyone can open it until tomorrow.";
        let orders = sharing.answered(link.clone(), Some(Ok(answer)), noon()());
        assert_eq!(orders[1], Order::Say(Toast::info(said)));

        sharing.copy_link(ID);
        let why = "This post is no longer on Discord. The clip can be shared again.";
        let said = sharing.answered(link, Some(Err(why.to_string())), noon()());
        assert_eq!(said, [Order::Say(Toast::problem(why))]);
        assert_eq!(card(&sharing, &posted).what, What::Posted { busy: false });
    }

    #[test]
    fn a_post_can_be_deleted() {
        let mut sharing = known(&state(vec![]));
        let posted = ClipMeta { shared: Some(shared()), ..large() };
        let delete = Ask::Delete { id: ID.to_string() };
        assert_eq!(sharing.delete_post(ID), [Order::Ask(delete.clone())]);
        assert_eq!(card(&sharing, &posted).text.text, "Deleting the post…");
        let said = sharing.answered(delete.clone(), Some(Ok(json!(large()))), noon()());
        let words = "Deleted from Discord. Your clip is still here.";
        assert_eq!(said, [Order::Say(Toast::info(words))]);
        assert!(matches!(&sharing.answered(delete, None, noon()())[..], [Order::Say(_)]));
    }

    // What is said to whoever does not see it.

    fn said(sharing: &mut Sharing, shown: Option<&str>) -> Vec<Toast> {
        sharing.say(shown, |id| (id == ID).then_some("Ace on Ascent"), true)
    }

    #[test]
    fn a_clip_that_was_sent_is_announced_unless_it_is_in_sight() {
        let sent = ClipMeta { shared: Some(shared()), ..large() };
        let announced = |shown| {
            let mut sharing = known(&state(vec![job(ID, Stage::Sending { sent: 1, total: 1 })]));
            sharing.event(&Event::new("clip_changed", json!(sent)));
            sharing.event(&changed(&state(vec![])));
            let first = said(&mut sharing, shown);
            assert_eq!(said(&mut sharing, None), [], "once");
            first
        };
        assert_eq!(announced(None), [Toast::info("“Ace on Ascent” is on Discord.")]);
        assert_eq!(announced(Some("other")).len(), 1);
        assert_eq!(announced(Some(ID)), []);

        // A post that was deleted changes the clip as well.
        let mut sharing = known(&state(vec![]));
        sharing.event(&Event::new("clip_changed", json!(large())));
        sharing.event(&Event::new("clip_changed", json!(sent)));
        assert_eq!(said(&mut sharing, None), []);
    }

    #[test]
    fn a_clip_that_was_not_sent_is_told_of_once() {
        let mut sharing = known(&state(vec![job(ID, Stage::Cutting)]));
        let state = state(vec![job(ID, failed("Try again."))]);
        sharing.event(&changed(&state));
        let words = "“Ace on Ascent” was not sent to Discord. Try again.";
        assert_eq!(said(&mut sharing, None), [Toast::problem(words)]);
        // Something else has changed.
        sharing.event(&changed(&ShareState { boost_level: 2, ..state.clone() }));
        assert_eq!(said(&mut sharing, None), []);

        // Whoever has its page open reads it there.
        sharing.event(&changed(&self::state(vec![job(ID, Stage::Waiting)])));
        sharing.event(&changed(&state));
        assert_eq!(said(&mut sharing, Some(ID)), []);
        assert_eq!(said(&mut sharing, None), []);
    }

    #[test]
    fn what_failed_without_a_window_is_told_to_the_next() {
        let news = Job { news: true, ..job(ID, failed("Try again.")) };
        let mut sharing = known(&state(vec![news, job("old", failed("No."))]));
        // The library is not read yet.
        assert_eq!(sharing.say(None, |_| None, false), []);
        assert_eq!(said(&mut sharing, None).len(), 1);
        // One that is not there any more.
        let gone = Job { news: true, ..job("gone", failed("No.")) };
        let mut sharing = known(&state(vec![gone]));
        assert_eq!(said(&mut sharing, None), []);
        assert_eq!(sharing.say(None, |_| Some("late"), true), []);
    }

    // The recorder comes and goes.

    #[test]
    fn what_arrives_last_need_not_be_the_latest() {
        let mut sharing = Sharing::default();
        sharing.connected();
        sharing.event(&changed(&numbered(8, vec![])));
        let old = numbered(7, vec![Job { news: true, ..job("x", failed("No.")) }]);
        sharing.answered(Ask::State, Some(Ok(json!(old))), noon()());
        assert_eq!(sharing.state.as_ref().unwrap().jobs, []);
        // But this is said to nobody else.
        assert_eq!(sharing.news.len(), 1);
        // A recorder that was started anew counts anew.
        sharing.disconnected();
        sharing.connected();
        let state = numbered(0, vec![job(ID, Stage::Waiting)]);
        sharing.answered(Ask::State, Some(Ok(json!(state))), noon()());
        assert_eq!(sharing.state, Some(state));
    }

    #[test]
    fn without_a_recorder_nothing_is_on_its_way() {
        let mut sharing = known(&state(vec![job(ID, Stage::Cutting)]));
        sharing.disconnected();
        assert_eq!(sharing.card(&large(), None, noon()()), None);
        assert!(sharing.is_offered() && !sharing.usable());
        assert_eq!(sharing.connected(), [Order::Ask(Ask::State)]);
        let state = state(vec![job(ID, Stage::Cutting)]);
        sharing.answered(Ask::State, Some(Ok(json!(state))), noon()());
        assert_eq!(card(&sharing, &large()).title, "Sending to Discord");
    }

    // The settings.

    #[test]
    fn a_channel_is_there_once_discord_knows_it() {
        let mut sharing = known(&ShareState { channel: None, ..state(vec![]) });
        assert_eq!(sharing.connect("   "), []);
        let address = Secret("https://discord.com/api/webhooks/1/x".to_string());
        let connect = Ask::Connect(address.clone());
        let orders = sharing.connect(" https://discord.com/api/webhooks/1/x\r\n");
        assert_eq!(orders, [Order::Ask(connect.clone())]);
        assert_eq!(connect.request().1["address"], address.0);
        assert!(!format!("{connect:?}").contains("webhooks"));
        assert!(sharing.is_connecting() && sharing.connect("again").is_empty());

        let why = "Discord doesn’t know this webhook. Copy its URL again.";
        let refused = Some(Err(why.to_string()));
        assert_eq!(sharing.answered(connect.clone(), refused, noon()()), []);
        assert_eq!((sharing.refusal(), sharing.channel()), (Some(why), None));
        sharing.connect("https://discord.com/api/webhooks/1/x");
        assert_eq!(sharing.refusal(), None);
        sharing.answered(connect.clone(), Some(Ok(json!(state(vec![])))), noon()());
        assert_eq!((sharing.channel(), sharing.is_connecting()), (Some("Trix clips"), false));

        // Another one is not taken. The old one stays.
        sharing.connect("x");
        assert_eq!(sharing.channel(), Some("Trix clips"));
        sharing.answered(connect, None, noon()());
        assert_eq!(sharing.channel(), Some("Trix clips"));
        assert!(sharing.refusal().is_some());
        sharing.forget_refusal();
        assert_eq!(sharing.refusal(), None);
    }

    #[test]
    fn the_settings_answer_at_once() {
        let mut sharing = known(&state(vec![]));
        assert_eq!(sharing.set_level(0), [], "it is that already");
        let level = Ask::Level(2);
        assert_eq!(
            level.request(),
            ("share.set", Map::from_iter([("boost_level".into(), 2.into())]))
        );
        assert_eq!(sharing.set_level(2), [Order::Ask(level.clone())]);
        assert_eq!((sharing.level(), sharing.limit()), (2, 50 * MB));
        // The recorder could not write it down. Then it is not shown either.
        let orders = sharing.answered(level, Some(Err("disk full".to_string())), noon()());
        assert_eq!(orders, [Order::Say(Toast::problem("disk full")), Order::Ask(Ask::State)]);
        sharing.answered(Ask::State, Some(Ok(json!(state(vec![])))), noon()());
        assert_eq!((sharing.level(), sharing.limit()), (0, 20 * MB));

        assert_eq!(sharing.disconnect(), [Order::Ask(Ask::Disconnect)]);
        assert_eq!(sharing.channel(), None);
    }
}
