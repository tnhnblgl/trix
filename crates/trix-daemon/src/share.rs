//! Sharing clips, as far as the recorder has to do with it: which channel they
//! go to, what is on its way, and what the clients hear of that.
//!
//! Everything else is up to a program of its own (`helper.rs`). It decodes with
//! a graphics driver and speaks to the internet, and neither may ever hold up a
//! recording. The recorder cannot even read the address of the channel: that
//! program makes something of it that only it can read, and gets that back with
//! every order.
//!
//! As long as nobody shares anything, all of this is one small struct. There is
//! a thread only while something is being sent.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Error, Result, bail};
use serde_json::{Map, Value};
use trix_core::share::{Order, Post, Sending, Sent, Settings, Webhook, Word};
use trix_core::{beside, export, library, share as file};
use trix_proto::share::{Channel, Job, Part, Secret, ShareState, Shared, Stage, limit_bytes};
use trix_proto::{ClipMeta, Event};

use crate::clients::Clients;
use crate::helper::{End, Helper, Process, Sender};
use crate::state::Daemon;
use crate::tray;

/// The program that sends says something every few moments, or that it will take
/// longer. After this much silence it hangs.
const SILENCE: Duration = Duration::from_secs(30);

/// How long everything that sends may take to be gone when Trix ends.
const TO_BE_GONE: Duration = Duration::from_millis(500);

/// More than anybody has patience for, and few enough for one line on the pipe.
const MOST_JOBS: usize = 100;

const NO_SENDER: &str = "This recorder has no program to send clips with.";
const NOT_STARTED: &str = "Windows did not start the part of Trix that sends clips.";
const TOO_LONG: &str = "This took too long, so Trix stopped it. Try again.";
const BROKE: &str = "Something went wrong on the way. Try again.";
/// Discord may or may not have made a post of it.
const MAYBE_THERE: &str = "This stopped when Discord already had all of the clip. Look in the \
                           channel first: it may be there.";
const OTHER_WEBHOOK: &str =
    "Only the webhook that posted this clip can do that, and Trix no longer has it.";

/// The channel, and everything that is on its way there.
pub(crate) struct Sharing {
    /// `None` if this recorder has no program to send with.
    sender: Option<Sender>,
    clients: Arc<Clients>,
    silence: Duration,
    /// For the thread that sends. Not there before [`begin`].
    daemon: OnceLock<Weak<Daemon>>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// `None` if there is nowhere to write, as for the settings.
    path: Option<PathBuf>,
    /// The file in that place could not be read. It must not be written over.
    unreadable: bool,
    settings: Settings,
    jobs: Vec<Queued>,
    /// How many there have been.
    count: u64,
    /// How often clients were told of a change.
    changes: u64,
    /// A thread is at them.
    working: bool,
    /// Every program that sends a clip or asks Discord something right now.
    running: Vec<Arc<Process>>,
    /// Trix is ending, and nothing is begun any more.
    over: bool,
}

/// One clip that is to be sent, with what no client needs to know about it.
#[derive(Clone)]
struct Queued {
    /// The same clip may be called off and wanted again at once. This tells the
    /// two apart.
    number: u64,
    job: Job,
    /// The channel that was asked about. If there is another one by now, this
    /// clip was not meant for that.
    to: Webhook,
    process: Option<Arc<Process>>,
}

impl Queued {
    /// Whether Discord has all of the clip and only its answer is missing.
    fn is_all_out(&self) -> bool {
        matches!(self.job.stage, Stage::Sending { sent, total } if sent >= total)
    }

    fn has_failed(&self) -> bool {
        matches!(self.job.stage, Stage::Failed { .. })
    }
}

/// From here on clips can be sent. What an earlier recorder may have left behind
/// is cleared away.
pub(crate) fn begin(daemon: &Arc<Daemon>) {
    let sharing = &daemon.sharing;
    let _ = sharing.daemon.set(Arc::downgrade(daemon));
    if let Some(sender) = &sharing.sender {
        clear(&sender.work);
    }
}

/// Takes a folder away, if it is there. That may need more than one try: a
/// virus scanner still reads what is in there, or somebody else is clearing it
/// away as well.
fn clear(folder: &Path) {
    let mut tries = 10;
    while let Err(e) = std::fs::remove_dir_all(folder)
        && folder.exists()
    {
        tries -= 1;
        if tries == 0 {
            tracing::warn!(folder = %folder.display(), error = %e, "this stays behind for now");
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Sharing {
    /// With the channel that is written down beside the settings in
    /// `config_path`.
    pub(crate) fn beside(config_path: Option<&Path>, clients: Arc<Clients>) -> Self {
        let path = config_path.map(file::path);
        let (settings, unreadable) = match path.as_deref().map(file::load) {
            Some(Ok(settings)) => (settings, false),
            Some(Err(e)) => {
                tracing::warn!(error = %format!("{e:#}"), "going on without a channel");
                (Settings::default(), true)
            }
            None => (Settings::default(), false),
        };
        Self {
            sender: None,
            clients,
            silence: SILENCE,
            daemon: OnceLock::new(),
            inner: Mutex::new(Inner { path, unreadable, settings, ..Inner::default() }),
        }
    }

    pub(crate) fn send_with(&mut self, sender: Sender) {
        self.sender = Some(sender);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn state(&self, inner: &Inner) -> ShareState {
        let level = inner.settings.boost_level;
        let channel = inner.settings.discord.as_ref();
        ShareState {
            revision: inner.changes,
            available: self.sender.is_some(),
            channel: channel.map(|webhook| Channel { name: webhook.name.clone() }),
            boost_level: level,
            limit_bytes: limit_bytes(level),
            jobs: inner.jobs.iter().map(|queued| queued.job.clone()).collect(),
        }
    }

    /// Tells everybody how things are. `inner` is still locked while it is sent,
    /// or of two changes at the same moment the older one could be the last that
    /// clients hear of.
    fn tell(&self, inner: &mut Inner) {
        inner.changes += 1;
        tray::set_sending(inner.jobs.iter().any(|queued| !queued.has_failed()));
        let mut state = self.state(inner);
        state.jobs.iter_mut().for_each(|job| job.news = false);
        match serde_json::to_value(state) {
            Ok(state) => self.clients.broadcast(&Event::new("share_changed", state)),
            Err(e) => tracing::error!(error = %e, "could not serialize what is being shared"),
        }
    }

    /// Writes down other settings, and tells everybody.
    fn change(&self, change: impl FnOnce(&mut Settings)) -> Result<ShareState> {
        let mut inner = self.lock();
        inner.write(change)?;
        self.tell(&mut inner);
        Ok(self.state(&inner))
    }

    /// Has the program that sends do something, and waits for its last word. An
    /// error says why there is none. `number` is the job that is for.
    fn ask(
        &self,
        order: &Order,
        number: Option<u64>,
        hear: impl FnMut(Word),
    ) -> Result<Word, &'static str> {
        let sender = self.sender.as_ref().ok_or(NO_SENDER)?;
        let helper = Helper::start(sender, order).map_err(|e| {
            tracing::warn!(error = %format!("{e:#}"), "nothing can be sent");
            NOT_STARTED
        })?;
        let process = helper.process();
        if !self.lock().may_run(number, &process) {
            process.end();
            return Err(BROKE);
        }
        let end = helper.listen(self.silence, hear);
        self.lock().running.retain(|running| !Arc::ptr_eq(running, &process));
        match end {
            End::Said(word) => Ok(word),
            End::Silent => Err(TOO_LONG),
            End::Broke => Err(BROKE),
        }
    }

    /// The next one that waits. If there is none, the thread that asks is done.
    fn next(&self) -> Option<(Queued, u64)> {
        let mut inner = self.lock();
        let next = inner.jobs.iter().find(|queued| queued.job.stage == Stage::Waiting).cloned();
        inner.working = next.is_some() && !inner.over;
        let limit = limit_bytes(inner.settings.boost_level);
        next.filter(|_| inner.working).map(|next| (next, limit))
    }

    /// Takes in what the program that sends has said about a job.
    fn goes_on(&self, number: u64, word: Word) {
        let stage = match word {
            Word::Cutting => Stage::Cutting,
            Word::Shrinking { percent } => Stage::Shrinking { percent },
            Word::Sending { sent, total } => Stage::Sending { sent, total },
            _ => return,
        };
        let mut inner = self.lock();
        if let Some(queued) = inner.named(number) {
            queued.job.stage = stage;
            self.tell(&mut inner);
        }
    }

    /// A job has come to nothing. It stays there to be read, unless it has been
    /// called off meanwhile.
    fn failed(&self, number: u64, why: impl FnOnce(&Queued) -> String) {
        let nobody = !self.clients.any();
        let mut inner = self.lock();
        if let Some(queued) = inner.named(number) {
            let why = why(queued);
            tracing::warn!(clip = %queued.job.clip_id, why, "a clip could not be sent");
            queued.job.stage = Stage::Failed { why };
            queued.job.news = nobody;
            queued.process = None;
            self.tell(&mut inner);
        }
    }

    /// Before a clip is deleted: whoever reads it lets go of it.
    pub(crate) fn let_go(&self, clip_id: &str) {
        let mut inner = self.lock();
        let of_it = |queued: &Queued| queued.job.clip_id == clip_id;
        let process = inner.jobs.iter().find(|queued| of_it(queued)).cloned();
        if inner.call_off(of_it) {
            inner.jobs.retain(|queued| !of_it(queued));
            self.tell(&mut inner);
        }
        drop(inner);
        if let Some(process) = process.and_then(|queued| queued.process) {
            process.gone_within(TO_BE_GONE);
        }
    }

    /// Trix is ending, and everything that sends with it.
    pub(crate) fn stop(&self) {
        let mut inner = self.lock();
        inner.over = true;
        let running = std::mem::take(&mut inner.running);
        drop(inner);
        let begun = Instant::now();
        running.iter().for_each(|process| process.end());
        for process in &running {
            process.gone_within(TO_BE_GONE.saturating_sub(begun.elapsed()));
        }
        if let Some(sender) = &self.sender {
            clear(&sender.work);
        }
    }
}

impl Inner {
    /// Disk first, then memory, as for the settings.
    fn write(&mut self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let mut settings = self.settings.clone();
        change(&mut settings);
        let path = self
            .path
            .as_deref()
            .context("there is nowhere to save the channel — APPDATA is not set")?;
        if self.unreadable {
            if let Some(aside) = beside::set_aside(path)? {
                tracing::warn!(file = %aside.display(), "the file nobody could read is here");
            }
            self.unreadable = false;
        }
        file::save(path, &settings).context("the channel could not be saved")?;
        self.settings = settings;
        Ok(())
    }

    /// A job that is still wanted.
    fn named(&mut self, number: u64) -> Option<&mut Queued> {
        self.jobs.iter_mut().find(|queued| queued.number == number && !queued.has_failed())
    }

    /// Whether this program is still wanted now that it runs. From here on it
    /// can be ended by whoever ends the job it is for, or Trix.
    fn may_run(&mut self, number: Option<u64>, process: &Arc<Process>) -> bool {
        if self.over {
            return false;
        }
        if let Some(number) = number {
            let Some(queued) = self.named(number) else { return false };
            queued.process = Some(Arc::clone(process));
        }
        self.running.push(Arc::clone(process));
        true
    }

    /// Stops these jobs and forgets them. Says whether there were any.
    ///
    /// One of which Discord has everything already stays there as failed. It
    /// may well be in the channel, and somebody has to be told.
    fn call_off(&mut self, which: impl Fn(&Queued) -> bool) -> bool {
        let mut any = false;
        self.jobs.retain_mut(|queued| {
            if !which(queued) {
                return true;
            }
            any = true;
            let all_out = queued.is_all_out();
            if let Some(process) = queued.process.take() {
                process.end();
            }
            if all_out {
                queued.job.stage = Stage::Failed { why: MAYBE_THERE.to_string() };
            }
            all_out
        });
        any
    }
}

/// What the commands do.
impl Daemon {
    /// `share.get`. What has failed while nobody was there is news to the first
    /// who asks.
    pub(crate) fn share_state(&self) -> ShareState {
        let mut inner = self.sharing.lock();
        let state = self.sharing.state(&inner);
        inner.jobs.iter_mut().for_each(|queued| queued.job.news = false);
        state
    }

    /// `share.connect`: asks Discord about the address of a webhook, and shares
    /// there from then on.
    pub(crate) fn share_connect(&self, address: Secret) -> Result<ShareState> {
        let order = Order::Check { address };
        match self.sharing.ask(&order, None, |_| ()).map_err(Error::msg)? {
            Word::Checked(webhook) => {
                self.sharing.change(|settings| settings.discord = Some(webhook))
            }
            other => Err(refused(other)),
        }
    }

    /// `share.disconnect`: forgets the channel. Nothing goes there any more, not
    /// even what is on its way.
    pub(crate) fn share_disconnect(&self) -> Result<ShareState> {
        let mut inner = self.sharing.lock();
        inner.write(|settings| settings.discord = None)?;
        inner.call_off(|_| true);
        self.sharing.tell(&mut inner);
        Ok(self.sharing.state(&inner))
    }

    pub(crate) fn share_set(&self, boost_level: u8) -> Result<ShareState> {
        self.sharing.change(|settings| settings.boost_level = boost_level)
    }

    /// `share.send`: puts a clip in the queue. One that has failed before gives
    /// way to this.
    pub(crate) fn share_send(
        &self,
        clip_id: &str,
        shrink: bool,
        part: Option<Part>,
    ) -> Result<ShareState> {
        let clip = self.known_clip(clip_id)?;
        let part = part
            .map(|part| export::clamp_range(clip.duration_ms, part.start_ms, part.end_ms))
            .transpose()
            .map_err(Error::msg)?
            .map(|(start_ms, end_ms)| Part { start_ms, end_ms });

        let sharing = &self.sharing;
        let mut inner = sharing.lock();
        if sharing.sender.is_none() || inner.over {
            bail!(NO_SENDER);
        }
        let Some(to) = inner.settings.discord.clone() else {
            bail!("There is no channel to send it to. Settings shows how to set one up.");
        };
        inner.jobs.retain(|queued| queued.job.clip_id != clip_id || !queued.has_failed());
        if inner.jobs.iter().any(|queued| queued.job.clip_id == clip_id) {
            bail!("This clip is on its way already.");
        }
        if inner.jobs.len() >= MOST_JOBS {
            bail!("Too many clips are waiting to be sent. Try again when there are fewer.");
        }
        if !inner.working {
            let daemon = sharing.daemon.get().and_then(Weak::upgrade).context(NO_SENDER)?;
            std::thread::Builder::new()
                .name("trix-share".into())
                .spawn(move || daemon.send_what_waits())
                .context("Windows has no room for sending a clip right now")?;
            inner.working = true;
        }
        inner.count += 1;
        let number = inner.count;
        let clip_id = clip_id.to_string();
        let job = Job { clip_id, shrink, part, stage: Stage::Waiting, news: false };
        inner.jobs.push(Queued { number, job, to, process: None });
        sharing.tell(&mut inner);
        Ok(sharing.state(&inner))
    }

    /// `share.cancel`: stops sending a clip, or forgets that it has failed. If
    /// neither is the case it has just arrived, and that is no error.
    pub(crate) fn share_cancel(&self, clip_id: &str) -> ShareState {
        let mut inner = self.sharing.lock();
        if inner.call_off(|queued| queued.job.clip_id == clip_id) {
            self.sharing.tell(&mut inner);
        }
        self.sharing.state(&inner)
    }

    /// `share.link`: where the video of a post can be watched, and until when.
    pub(crate) fn share_link(&self, clip_id: &str) -> Result<Value> {
        let (sealed, post) = self.post_of(clip_id)?;
        let order = Order::Link { sealed, post: post.clone() };
        match self.sharing.ask(&order, None, |_| ()).map_err(Error::msg)? {
            Word::Link { url, until } => {
                let until = until.and_then(library::rfc3339_local);
                Ok(Value::Object(Map::from_iter([
                    ("clip_id".to_string(), Value::from(clip_id)),
                    ("url".to_string(), Value::from(url)),
                    ("until".to_string(), until.map_or(Value::Null, Value::from)),
                ])))
            }
            other => {
                if matches!(other, Word::Failed { gone: true, .. }) {
                    self.post_is_gone(clip_id, &post)?;
                }
                Err(refused(other))
            }
        }
    }

    /// `share.delete`: deletes the post of a clip, and answers with the clip as
    /// it is then.
    pub(crate) fn share_delete(&self, clip_id: &str) -> Result<ClipMeta> {
        let (sealed, post) = self.post_of(clip_id)?;
        let order = Order::Delete { sealed, post: post.clone() };
        match self.sharing.ask(&order, None, |_| ()).map_err(Error::msg)? {
            Word::Deleted => self.post_is_gone(clip_id, &post),
            other => Err(refused(other)),
        }
    }

    /// The post of a clip, and what it takes to ask Discord about it.
    fn post_of(&self, clip_id: &str) -> Result<(Secret, Post)> {
        let shared = self.known_clip(clip_id)?.shared.context("This clip is not on Discord.")?;
        let inner = self.sharing.lock();
        let webhook = inner.settings.discord.as_ref();
        let webhook = webhook.filter(|it| it.webhook_id == shared.webhook_id);
        let sealed = webhook.context(OTHER_WEBHOOK)?.sealed.clone();
        let thread_id = shared.in_thread.then_some(shared.channel_id);
        Ok((sealed, Post { message_id: shared.message_id, thread_id }))
    }

    /// The clip has no post any more, unless it was sent again meanwhile.
    fn post_is_gone(&self, clip_id: &str, post: &Post) -> Result<ClipMeta> {
        self.note_down(clip_id, |shared| {
            shared.take_if(|shared| shared.message_id == post.message_id);
        })
    }

    /// Changes what a clip knows about its post, and tells everybody.
    fn note_down(
        &self,
        clip_id: &str,
        change: impl FnOnce(&mut Option<Shared>),
    ) -> Result<ClipMeta> {
        let clip = self.edit_meta(clip_id, |clip| change(&mut clip.shared))?;
        match serde_json::to_value(&clip) {
            Ok(data) => self.clients.broadcast(&Event::new("clip_changed", data)),
            Err(e) => tracing::error!(error = %e, "could not serialize a clip"),
        }
        Ok(clip)
    }

    /// Sends one after the other until nothing waits. This is all the thread
    /// does.
    fn send_what_waits(&self) {
        while let Some((next, limit)) = self.sharing.next() {
            self.send(&next, limit);
        }
    }

    fn send(&self, queued: &Queued, limit_bytes: u64) {
        let (sharing, number) = (&self.sharing, queued.number);
        let sending = match self.sending(queued, limit_bytes) {
            Ok(sending) => sending,
            Err(e) => return sharing.failed(number, |_| format!("{e:#}")),
        };
        let Job { clip_id, shrink, part, .. } = &queued.job;
        tracing::info!(clip = %clip_id, shrink, ?part, "sending a clip");
        let begun = Instant::now();
        let work = sending.work.clone();
        let order = Order::Send(Box::new(sending));
        let said = sharing.ask(&order, Some(number), |word| sharing.goes_on(number, word));
        clear(&work);
        match said {
            Ok(Word::Sent(sent)) => {
                let seconds = begun.elapsed().as_secs();
                tracing::info!(clip = %clip_id, bytes = sent.bytes, seconds, "a clip was sent");
                self.sent(queued, sent);
            }
            Ok(other) => sharing.failed(number, |_| refused(other).to_string()),
            Err(why) => sharing.failed(number, |queued| {
                if queued.is_all_out() { MAYBE_THERE } else { why }.to_string()
            }),
        }
    }

    /// Everything the program that sends has to know.
    fn sending(&self, queued: &Queued, limit_bytes: u64) -> Result<Sending> {
        let Job { clip_id, shrink, part, .. } = &queued.job;
        let clip = self.known_clip(clip_id)?;
        let work = &self.sharing.sender.as_ref().context(NO_SENDER)?.work;
        Ok(Sending {
            sealed: queued.to.sealed.clone(),
            forum: queued.to.forum,
            clip: self.clip_path(clip_id)?,
            file_name: format!("clip_{clip_id}.mp4"),
            title: given_name(&clip.title),
            game: clip.game,
            limit_bytes,
            shrink: *shrink,
            part: *part,
            work: work.join(queued.number.to_string()),
        })
    }

    /// A clip is there. That counts even if somebody has just called it off.
    fn sent(&self, queued: &Queued, sent: Sent) {
        let to = &queued.to;
        let shared = Shared {
            webhook_id: to.webhook_id.clone(),
            guild_id: to.guild_id.clone(),
            channel_id: sent.channel_id,
            message_id: sent.message_id,
            in_thread: sent.in_thread,
            sent: library::now_rfc3339_local(),
            bytes: sent.bytes,
        };
        if let Err(e) = self.note_down(&queued.job.clip_id, |known| *known = Some(shared)) {
            tracing::warn!(error = %format!("{e:#}"), "a clip was sent, and nothing knows of it");
        }

        let mut inner = self.sharing.lock();
        inner.jobs.retain(|other| other.number != queued.number);
        let known = inner.settings.discord.as_ref();
        if known.is_some_and(|it| it.webhook_id == to.webhook_id && it.forum != sent.forum) {
            let forum = |settings: &mut Settings| {
                settings.discord.iter_mut().for_each(|webhook| webhook.forum = sent.forum);
            };
            if let Err(e) = inner.write(forum) {
                tracing::warn!(error = %format!("{e:#}"), "that costs one request each time");
            }
        }
        self.sharing.tell(&mut inner);
    }
}

/// What the program that sends has said instead of what it was asked for.
fn refused(word: Word) -> Error {
    match word {
        Word::Failed { why, detail, .. } => {
            tracing::warn!(detail, "Discord, or the program that asks it, says no");
            Error::msg(why)
        }
        other => {
            tracing::warn!(?other, "the program that sends has misunderstood something");
            Error::msg(BROKE)
        }
    }
}

/// The name somebody gave a clip. What Trix calls one by itself says nothing to
/// anybody else, nor does what it adds to the name of a trimmed one.
fn given_name(title: &str) -> Option<String> {
    let title = title.trim_end_matches(" (trimmed)");
    let own = title.strip_prefix("clip_").is_some_and(library::is_valid_id);
    (!own).then(|| title.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, sync_channel};

    use serde_json::json;
    use trix_core::config::Config;

    use super::*;
    use crate::clients::{ClientId, OUTBOUND_QUEUE_DEPTH};
    use crate::helper::tests::Scripts;

    const ID: &str = "20261222_211405";
    const OTHER: &str = "20261222_220000";
    const CHECKED: &str = r#"{"word":"checked","name":"Trix clips","webhook_id":"11","guild_id":"22","channel_id":"33","sealed":"0a0b"}"#;
    const SENT: &str = r#"{"word":"sent","message_id":"99","channel_id":"33","in_thread":false,"forum":false,"bytes":5}"#;
    const ON_ITS_WAY: &str = r#"{"word":"sending","sent":1,"total":5}"#;
    const ALL_OUT: &str = r#"{"word":"sending","sent":5,"total":5}"#;

    /// A recorder with two clips, a folder of its own for everything, and a
    /// stand-in for the program that sends.
    struct Rig {
        daemon: Arc<Daemon>,
        scripts: Scripts,
        client: ClientId,
        events: Receiver<String>,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let scripts = Scripts::new(&format!("share-{name}"));
            std::fs::create_dir_all(scripts.0.join("clips")).unwrap();
            for id in [ID, OTHER] {
                std::fs::write(library::mp4_path(&scripts.0.join("clips"), id), "video").unwrap();
                let clip = ClipMeta {
                    id: id.to_string(),
                    title: format!("clip_{id}"),
                    created: "2026-12-22T21:14:05+03:00".to_string(),
                    duration_ms: 20_900,
                    bytes: 5,
                    width: 1920,
                    height: 1200,
                    fps: 60,
                    encoder: "test".to_string(),
                    has_audio: true,
                    favorite: false,
                    game: None,
                    shared: None,
                };
                library::write_sidecar(&scripts.0.join("clips"), &clip).unwrap();
            }
            Self::over(scripts)
        }

        /// The recorder after a restart.
        fn again(self) -> Self {
            let Self { daemon, scripts, .. } = self;
            drop(daemon);
            Self::over(scripts)
        }

        fn over(scripts: Scripts) -> Self {
            let mut daemon = Self::daemon(&scripts);
            daemon.sharing.send_with(scripts.sender());
            daemon.sharing.silence = Duration::from_millis(1500);
            let daemon = Arc::new(daemon);
            begin(&daemon);
            let (out, events) = sync_channel(OUTBOUND_QUEUE_DEPTH);
            let client = daemon.clients.register(out);
            Self { daemon, scripts, client, events }
        }

        /// A recorder that has nothing to send clips with.
        fn daemon(scripts: &Scripts) -> Daemon {
            let clips = scripts.0.join("clips").to_string_lossy().into_owned();
            let config = Config { clip_dir: clips, ..Config::default() };
            Daemon::new_at(config, Some(scripts.0.join("config.toml")))
        }

        /// One that has a channel.
        fn connected(name: &str) -> Self {
            let rig = Self::new(name);
            rig.scripts.on("check", &[CHECKED]);
            rig.daemon.share_connect(Secret("https://address".to_string())).unwrap();
            rig.told();
            rig
        }

        /// One with a clip that is on Discord.
        fn with_a_post(name: &str) -> Self {
            let rig = Self::connected(name);
            rig.scripts.on("send", &[SENT]);
            rig.daemon.share_send(ID, false, None).unwrap();
            rig.until(|jobs| jobs.is_empty());
            rig.told();
            rig
        }

        /// Every event so far, as `(what, data)`.
        fn told(&self) -> Vec<(String, Value)> {
            let event = |line: String| -> Event { serde_json::from_str(&line).unwrap() };
            self.events.try_iter().map(event).map(|event| (event.event, event.data)).collect()
        }

        fn jobs(&self) -> Vec<Job> {
            self.daemon.sharing.state(&self.daemon.sharing.lock()).jobs
        }

        fn until(&self, wanted: impl Fn(&[Job]) -> bool) -> Vec<Job> {
            let begun = Instant::now();
            loop {
                let jobs = self.jobs();
                if wanted(&jobs) {
                    return jobs;
                }
                assert!(begun.elapsed() < Duration::from_secs(20), "{jobs:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// Until that clip has failed, and why.
        fn failure(&self) -> String {
            let failed = |jobs: &[Job]| matches!(jobs, [Job { stage: Stage::Failed { .. }, .. }]);
            match self.until(failed).remove(0).stage {
                Stage::Failed { why } => why,
                other => panic!("{other:?}"),
            }
        }

        /// What was asked for that is about clips.
        fn sent(&self) -> Vec<Sending> {
            let sending = |order| match order {
                Order::Send(sending) => Some(*sending),
                _ => None,
            };
            self.scripts.asked().into_iter().filter_map(sending).collect()
        }

        fn clip(&self) -> ClipMeta {
            self.daemon.known_clip(ID).unwrap()
        }

        /// Whether anything is left of what was needed for a moment. The folder
        /// goes just after the job does.
        fn leaves_nothing(&self) -> bool {
            let begun = Instant::now();
            let work = self.scripts.0.join("work");
            let empty =
                || std::fs::read_dir(&work).map_or(true, |mut files| files.next().is_none());
            while !empty() && begun.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(5));
            }
            empty()
        }
    }

    #[test]
    fn without_a_channel_nothing_is_sent() {
        let rig = Rig::new("none");
        let state = ShareState {
            revision: 0,
            available: true,
            channel: None,
            boost_level: 0,
            limit_bytes: 20 * 1024 * 1024,
            jobs: Vec::new(),
        };
        assert_eq!(rig.daemon.share_state(), state);
        let refused = rig.daemon.share_send(ID, false, None).unwrap_err().to_string();
        assert!(refused.contains("no channel"), "{refused}");
        assert_eq!((rig.told(), rig.sent()), (vec![], vec![]));
    }

    /// An answer and an event may overtake each other on their way to a client.
    #[test]
    fn a_client_can_tell_which_state_is_the_latest() {
        let rig = Rig::connected("latest");
        rig.told();
        rig.scripts.on("send", &[ON_ITS_WAY, "hang"]);
        let before = rig.daemon.share_state().revision;
        let sent = rig.daemon.share_send(ID, false, None).unwrap().revision;
        assert_eq!(sent, before + 1);
        let sending = |jobs: &[Job]| matches!(jobs[0].stage, Stage::Sending { .. });
        rig.until(sending);
        let level = rig.daemon.share_set(2).unwrap().revision;
        assert_eq!(rig.daemon.share_state().revision, level, "nothing has changed since");
        let revision = |(name, state): (String, Value)| {
            assert_eq!(name, "share_changed");
            state["revision"].as_u64().unwrap()
        };
        let told: Vec<_> = rig.told().into_iter().map(revision).collect();
        assert_eq!(told, (sent..=level).collect::<Vec<_>>());
        assert_eq!(rig.daemon.share_cancel(ID).revision, level + 1);
        assert_eq!(rig.daemon.share_cancel(ID).revision, level + 1, "there was none left");
    }

    /// `trix-daemon.exe`, which some gates still use, has nothing to send with.
    #[test]
    fn a_recorder_without_the_program_says_so() {
        let rig = Rig::connected("no-program");
        let daemon = Rig::daemon(&rig.scripts);
        let state = daemon.share_state();
        assert!(!state.available && state.channel.is_some());
        assert_eq!(daemon.share_send(ID, false, None).unwrap_err().to_string(), NO_SENDER);
        let refused = daemon.share_connect(Secret(String::new())).unwrap_err();
        assert_eq!(refused.to_string(), NO_SENDER);
    }

    #[test]
    fn a_channel_is_kept_and_its_address_is_nowhere() {
        let rig = Rig::new("connect");
        rig.scripts.on("check", &[CHECKED]);
        let state = rig.daemon.share_connect(Secret("https://address".to_string())).unwrap();
        assert_eq!(state.channel, Some(Channel { name: "Trix clips".to_string() }));
        assert_eq!(rig.told(), [("share_changed".to_string(), json!(state))]);
        assert_eq!(
            rig.scripts.asked(),
            [Order::Check { address: Secret("https://address".into()) }]
        );
        let written = std::fs::read_to_string(rig.scripts.0.join("share.toml")).unwrap();
        assert!(written.contains("0a0b") && !written.contains("https"), "{written}");
        assert!(!json!(state).to_string().contains("0a0b"));

        let state = rig.daemon.share_set(3).unwrap();
        assert_eq!((state.boost_level, state.limit_bytes), (3, 100 * 1024 * 1024));

        let rig = rig.again();
        assert_eq!(rig.daemon.share_state(), ShareState { revision: 0, ..state });
        let state = rig.daemon.share_disconnect().unwrap();
        assert_eq!((state.channel, state.boost_level), (None, 3));
        assert_eq!(rig.again().daemon.share_state().channel, None);
    }

    #[test]
    fn an_address_that_does_not_work_changes_nothing() {
        let rig = Rig::connected("refused");
        for (steps, said) in [
            (&[r#"{"word":"failed","why":"No.","detail":"x","gone":false}"#][..], "No."),
            (&["break"], BROKE),
            (&["hang"], TOO_LONG),
            (&[SENT], BROKE),
        ] {
            rig.scripts.on("check", steps);
            let refused = rig.daemon.share_connect(Secret(String::new())).unwrap_err();
            assert_eq!(refused.to_string(), said);
        }
        assert_eq!(rig.daemon.share_state().channel.unwrap().name, "Trix clips");
        assert_eq!(rig.told(), []);
    }

    #[test]
    fn a_clip_is_sent_and_remembers_where() {
        let rig = Rig::connected("sent");
        rig.scripts.on("send", &["file", r#"{"word":"shrinking","percent":40}"#, ON_ITS_WAY, SENT]);
        let state = rig.daemon.share_send(ID, true, None).unwrap();
        let waiting = Job {
            clip_id: ID.to_string(),
            shrink: true,
            part: None,
            stage: Stage::Waiting,
            news: false,
        };
        assert_eq!(state.jobs, [waiting]);
        rig.until(|jobs| jobs.is_empty());

        let shared = rig.clip().shared.unwrap();
        assert_eq!(shared.webhook_id, "11");
        assert_eq!(
            (&*shared.guild_id, &*shared.channel_id, &*shared.message_id),
            ("22", "33", "99")
        );
        assert_eq!((shared.in_thread, shared.bytes, shared.sent.len()), (false, 5, 25));
        let told = rig.told();
        let steps: Vec<Value> = told
            .iter()
            .map(|(what, data)| match &**what {
                "share_changed" => data["jobs"][0]["stage"].clone(),
                _ => json!([what, data["shared"]["message_id"]]),
            })
            .collect();
        // First what the clip knows, then the end of the job: between the two
        // nobody should think that nothing had happened.
        let expected =
            json!(["waiting", "shrinking", "sending", ["clip_changed", "99"], Value::Null]);
        assert_eq!(json!(steps), expected);

        let sending = Sending {
            sealed: Secret("0a0b".to_string()),
            forum: false,
            clip: library::mp4_path(&rig.scripts.0.join("clips"), ID),
            file_name: format!("clip_{ID}.mp4"),
            title: None,
            game: None,
            limit_bytes: 20 * 1024 * 1024,
            shrink: true,
            part: None,
            work: rig.scripts.0.join("work").join("1"),
        };
        assert_eq!(rig.sent(), [sending]);
        assert!(rig.leaves_nothing());
        // Also after a restart, so it is in the clip's file.
        assert_eq!(rig.again().clip().shared, Some(shared));
    }

    #[test]
    fn a_name_somebody_gave_goes_along() {
        for (title, given) in [
            ("clip_20261222_211405", None),
            ("clip_20261222_211405_2", None),
            ("clip_20261222_211405 (trimmed) (trimmed)", None),
            ("clip_of_the_year", Some("clip_of_the_year")),
            ("Ace (trimmed)", Some("Ace")),
        ] {
            assert_eq!(given_name(title).as_deref(), given, "{title}");
        }
        let rig = Rig::connected("named");
        rig.daemon.rename(ID, "Ace on Ascent").unwrap();
        rig.daemon.edit_meta(ID, |clip| clip.game = Some("Valorant".to_string())).unwrap();
        rig.scripts.on("send", &[SENT]);
        // Longer than the clip is, and that is cut off here.
        let part = Some(Part { start_ms: 9400, end_ms: 60_000 });
        rig.daemon.share_send(ID, false, part).unwrap();
        rig.until(|jobs| jobs.is_empty());
        let sending = rig.sent().remove(0);
        assert_eq!(sending.title.as_deref(), Some("Ace on Ascent"));
        assert_eq!(sending.game.as_deref(), Some("Valorant"));
        assert_eq!(sending.part, Some(Part { start_ms: 9400, end_ms: 20_900 }));
    }

    #[test]
    fn a_request_that_makes_no_sense_is_refused_at_once() {
        let rig = Rig::connected("nonsense");
        let part = |start_ms, end_ms| Some(Part { start_ms, end_ms });
        for (id, part, said) in [
            ("..\\..\\boot", None, "not a valid clip id"),
            ("20200101_000000", None, "no clip"),
            (ID, part(5, 100), "at least"),
            (ID, part(30_000, 40_000), "at least"),
        ] {
            let refused = rig.daemon.share_send(id, false, part).unwrap_err().to_string();
            assert!(refused.contains(said), "{id}: {refused}");
        }
        assert_eq!((rig.jobs(), rig.sent()), (vec![], vec![]));
    }

    #[test]
    fn two_clips_go_one_after_the_other() {
        let rig = Rig::connected("two");
        rig.scripts.on("send", &[ON_ITS_WAY, "wait 300", SENT]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.daemon.share_send(OTHER, false, None).unwrap();
        let again = rig.daemon.share_send(ID, true, None).unwrap_err().to_string();
        assert!(again.contains("on its way already"), "{again}");

        let jobs = rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { .. }));
        assert_eq!(jobs[1].stage, Stage::Waiting);
        assert_eq!(rig.sent().len(), 1);
        rig.until(|jobs| jobs.len() == 1);
        rig.until(|jobs| jobs.is_empty());
        let clips: Vec<_> = rig.sent().into_iter().map(|it| it.file_name).collect();
        assert_eq!(clips, [ID, OTHER].map(|id| format!("clip_{id}.mp4")));

        // The thread is gone by now. The next clip gets one of its own.
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.until(|jobs| jobs.is_empty());
        assert_eq!(rig.sent().len(), 3);
    }

    #[test]
    fn a_clip_can_be_called_off_and_wanted_again() {
        let rig = Rig::connected("cancel");
        rig.scripts.on("send", &["file", ON_ITS_WAY, "hang"]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.daemon.share_send(OTHER, false, None).unwrap();
        // One that waits is just forgotten.
        assert_eq!(rig.daemon.share_cancel(OTHER).jobs.len(), 1);
        rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { .. }));

        rig.scripts.on("send", &["wait 100", SENT]);
        let begun = Instant::now();
        assert_eq!(rig.daemon.share_cancel(ID).jobs, []);
        assert_eq!(rig.daemon.share_send(ID, false, None).unwrap().jobs.len(), 1);
        rig.until(|jobs| jobs.is_empty());
        assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
        assert!(rig.clip().shared.is_some());
        assert_eq!(rig.sent().len(), 2, "the other one was never begun");
        assert!(rig.leaves_nothing());
        // It has arrived already. That is not worth an error.
        assert_eq!(rig.daemon.share_cancel(ID).jobs, []);
    }

    /// Discord has everything, and whether it has made a post of it is anybody's
    /// guess. Nobody should send it twice without knowing.
    #[test]
    fn what_stops_at_the_very_end_may_be_there() {
        let rig = Rig::connected("very-end");
        rig.scripts.on("send", &[ALL_OUT, "hang"]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { sent: 5, .. }));
        rig.daemon.share_cancel(ID);
        assert_eq!(rig.failure(), MAYBE_THERE);
        // Read, and closed.
        assert_eq!(rig.daemon.share_cancel(ID).jobs, []);

        for end in ["hang", "break"] {
            rig.scripts.on("send", &[ALL_OUT, end]);
            rig.daemon.share_send(ID, false, None).unwrap();
            assert_eq!(rig.failure(), MAYBE_THERE, "{end}");
        }
        // Discord has said no, so it is not there.
        let no = r#"{"word":"failed","why":"Too large.","detail":"413","gone":false}"#;
        rig.scripts.on("send", &[ALL_OUT, no]);
        rig.daemon.share_send(ID, false, None).unwrap();
        assert_eq!(rig.failure(), "Too large.");
    }

    #[test]
    fn a_failure_stays_until_somebody_has_seen_it() {
        let rig = Rig::connected("failure");
        rig.scripts.on("send", &["file", ON_ITS_WAY, "break"]);
        rig.daemon.share_send(ID, true, None).unwrap();
        assert_eq!(rig.failure(), BROKE);
        // Whoever is there has heard of it by the event.
        assert!(!rig.jobs()[0].news);
        assert!(rig.leaves_nothing());

        rig.daemon.clients.unregister(rig.client);
        rig.scripts.on("send", &[ON_ITS_WAY, "hang"]);
        rig.daemon.share_send(ID, true, None).unwrap();
        assert_eq!(rig.failure(), TOO_LONG);
        let news = || rig.daemon.share_state().jobs[0].news;
        assert_eq!([news(), news()], [true, false], "the first to ask, and nobody after that");

        // Again, and now it works.
        rig.scripts.on("send", &[SENT]);
        assert_eq!(rig.daemon.share_send(ID, true, None).unwrap().jobs.len(), 1);
        rig.until(|jobs| jobs.is_empty());
        assert!(rig.clip().shared.is_some());
    }

    #[test]
    fn a_clip_that_is_deleted_on_its_way_stops() {
        let rig = Rig::connected("deleted");
        rig.scripts.on("send", &["file", ON_ITS_WAY, "hang"]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { .. }));
        rig.daemon.delete(ID).unwrap();
        assert_eq!(rig.jobs(), []);
        assert!(rig.leaves_nothing());

        // One that waits for its turn, behind another one.
        rig.daemon.share_send(OTHER, false, None).unwrap();
        rig.daemon.delete(OTHER).unwrap();
        assert_eq!(rig.jobs(), []);
        assert!(!rig.scripts.0.join("clips").join(format!("{OTHER}.mp4")).exists());
    }

    #[test]
    fn without_its_channel_nothing_goes_on() {
        let rig = Rig::connected("disconnect");
        rig.scripts.on("send", &[ON_ITS_WAY, "hang"]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.daemon.share_send(OTHER, false, None).unwrap();
        rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { .. }));
        let state = rig.daemon.share_disconnect().unwrap();
        assert_eq!((state.channel, state.jobs), (None, vec![]));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!((rig.jobs(), rig.sent().len()), (vec![], 1));
    }

    /// The card has said where a clip goes. A channel that is set up while it
    /// waits is another matter.
    #[test]
    fn a_clip_goes_where_its_card_has_said() {
        let rig = Rig::connected("where");
        rig.scripts.on("send", &["wait 300", SENT]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.daemon.share_send(OTHER, false, None).unwrap();
        rig.scripts.on("check", &[&CHECKED.replace("0a0b", "0c0d").replace("11", "12")]);
        rig.daemon.share_connect(Secret(String::new())).unwrap();
        rig.until(|jobs| jobs.is_empty());
        let sealed = || rig.sent().into_iter().map(|it| it.sealed.0).collect::<Vec<_>>();
        assert_eq!(sealed(), ["0a0b", "0a0b"]);
        rig.daemon.share_send(ID, false, None).unwrap();
        rig.until(|jobs| jobs.is_empty());
        assert_eq!(sealed(), ["0a0b", "0a0b", "0c0d"]);
        assert_eq!(rig.clip().shared.unwrap().webhook_id, "12");
    }

    #[test]
    fn a_channel_that_turns_out_to_be_a_forum_is_remembered_as_one() {
        let rig = Rig::connected("forum");
        let post = SENT
            .replace(r#""forum":false"#, r#""forum":true"#)
            .replace(r#""in_thread":false"#, r#""in_thread":true"#);
        rig.scripts.on("send", &[&post]);
        rig.scripts.on("delete", &[r#"{"word":"deleted"}"#]);
        for forum in [false, true] {
            rig.daemon.share_send(ID, false, None).unwrap();
            rig.until(|jobs| jobs.is_empty());
            assert_eq!(rig.sent().pop().unwrap().forum, forum);
        }
        rig.daemon.share_delete(ID).unwrap();
        let post = Post { message_id: "99".to_string(), thread_id: Some("33".to_string()) };
        let last = rig.scripts.asked().pop();
        assert_eq!(last, Some(Order::Delete { sealed: Secret("0a0b".to_string()), post }));
        assert!(rig.again().daemon.sharing.lock().settings.discord.as_ref().unwrap().forum);
    }

    #[test]
    fn a_link_to_the_video_says_how_long_it_works() {
        let rig = Rig::with_a_post("link");
        rig.scripts.on("link", &[r#"{"word":"link","url":"https://cdn","until":1798136400}"#]);
        let link = rig.daemon.share_link(ID).unwrap();
        assert_eq!((&link["clip_id"], &link["url"]), (&json!(ID), &json!("https://cdn")));
        assert_eq!(link["until"].as_str().map(str::len), Some(25), "{link}");
        rig.scripts.on("link", &[r#"{"word":"link","url":"https://cdn","until":null}"#]);
        assert_eq!(rig.daemon.share_link(ID).unwrap()["until"], Value::Null);
        let refused = rig.daemon.share_link(OTHER).unwrap_err().to_string();
        assert!(refused.contains("not on Discord"), "{refused}");
        assert_eq!(rig.told(), []);

        let gone = r#"{"word":"failed","why":"No longer there.","detail":"10008","gone":true}"#;
        rig.scripts.on("link", &[gone]);
        assert_eq!(rig.daemon.share_link(ID).unwrap_err().to_string(), "No longer there.");
        assert_eq!(rig.clip().shared, None);
        assert_eq!(rig.told(), [("clip_changed".to_string(), json!(rig.clip()))]);
    }

    #[test]
    fn a_post_can_be_deleted_and_the_clip_stays() {
        let rig = Rig::with_a_post("delete");
        let no = r#"{"word":"failed","why":"Not now.","detail":"500","gone":false}"#;
        rig.scripts.on("delete", &[no]);
        assert_eq!(rig.daemon.share_delete(ID).unwrap_err().to_string(), "Not now.");
        assert!(rig.clip().shared.is_some());

        rig.scripts.on("delete", &[r#"{"word":"deleted"}"#]);
        assert_eq!(rig.daemon.share_delete(ID).unwrap().shared, None);
        assert_eq!(rig.told(), [("clip_changed".to_string(), json!(rig.clip()))]);
        assert!(rig.daemon.clip_path(ID).unwrap().is_file());
        assert_eq!(rig.again().clip().shared, None);
    }

    #[test]
    fn only_the_webhook_that_posted_a_clip_knows_it() {
        let rig = Rig::with_a_post("other-webhook");
        rig.scripts.on("check", &[&CHECKED.replace("11", "12")]);
        rig.daemon.share_connect(Secret(String::new())).unwrap();
        assert_eq!(rig.daemon.share_link(ID).unwrap_err().to_string(), OTHER_WEBHOOK);
        rig.daemon.share_disconnect().unwrap();
        assert_eq!(rig.daemon.share_delete(ID).unwrap_err().to_string(), OTHER_WEBHOOK);
        assert!(rig.clip().shared.is_some());
    }

    /// Quit, with a clip on its way and somebody waiting for a link.
    #[test]
    fn everything_ends_with_trix() {
        let rig = Rig::with_a_post("quit");
        rig.scripts.on("send", &["file", ON_ITS_WAY, "hang"]);
        rig.scripts.on("link", &["hang"]);
        rig.daemon.share_send(OTHER, false, None).unwrap();
        rig.until(|jobs| matches!(jobs[0].stage, Stage::Sending { .. }));
        let daemon = Arc::clone(&rig.daemon);
        let link = std::thread::spawn(move || daemon.share_link(ID).unwrap_err().to_string());
        while rig.daemon.sharing.lock().running.len() < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let running = rig.daemon.sharing.lock().running.clone();

        let begun = Instant::now();
        rig.daemon.sharing.stop();
        assert!(begun.elapsed() < TO_BE_GONE * 2, "{:?}", begun.elapsed());
        assert!(running.iter().all(|process| process.gone_within(Duration::ZERO)));
        assert!(!rig.scripts.0.join("work").exists());
        assert_eq!(link.join().unwrap(), BROKE);
        assert_eq!(rig.failure(), BROKE);
        assert_eq!(rig.daemon.share_link(ID).unwrap_err().to_string(), BROKE);
        assert!(rig.daemon.share_send(ID, false, None).is_err());
    }

    /// Ended by the task manager in the middle of something.
    #[test]
    fn what_an_earlier_recorder_left_is_cleared_away() {
        let rig = Rig::new("leftovers");
        std::fs::create_dir_all(rig.scripts.0.join("work").join("7")).unwrap();
        std::fs::write(rig.scripts.0.join("work").join("7").join("small.mp4"), "half").unwrap();
        let rig = rig.again();
        assert!(!rig.scripts.0.join("work").exists());
    }

    #[test]
    fn a_file_nobody_can_read_is_not_written_over() {
        let rig = Rig::new("unreadable");
        let file = rig.scripts.0.join("share.toml");
        std::fs::write(&file, "boost_level = many").unwrap();
        let rig = rig.again();
        assert_eq!(rig.daemon.share_state().boost_level, 0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "boost_level = many");
        rig.daemon.share_set(2).unwrap();
        let aside = std::fs::read_to_string(file.with_extension("toml.unreadable")).unwrap();
        assert_eq!(aside, "boost_level = many");
        assert_eq!(rig.again().daemon.share_state().boost_level, 2);
    }
}
