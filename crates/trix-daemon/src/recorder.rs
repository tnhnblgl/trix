//! Whether Trix is recording, and what happens when it should be and is not.
//!
//! [`Recorder`] holds the state that clients, the tray and the statistics see.
//! It has no lock, no thread and no clock: `Daemon` keeps it under a mutex,
//! `watch.rs` looks in once a second, and whatever depends on time is told what
//! time it is, so a test can skip an hour.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use trix_core::{
    blocked,
    capture::audio::AudioGains,
    config::Config,
    control::{self, SingleInstance},
    engine::EngineHandle,
};
use trix_proto::{Problem, Reason, RecorderState, StateReport};

/// How long the screen may be gone before anyone hears of it. A game changing
/// the resolution takes capture down for two or three seconds, and a warning
/// for each of those would teach people to ignore the one that matters.
///
/// The same goes for a recording that cannot be started for a game: games
/// change the resolution right when they come to the front.
pub(crate) const GRACE: Duration = Duration::from_secs(5);

/// The wait before a failed recording is started again, doubled after every
/// failure because each attempt opens the microphone and wakes the graphics
/// driver.
pub(crate) const FIRST_RETRY: Duration = Duration::from_secs(10);

/// The wait while a failure is still nobody's business.
const QUIET_RETRY: Duration = Duration::from_secs(1);

/// The longest of those waits.
pub(crate) const LONGEST_RETRY: Duration = Duration::from_secs(60);

/// How long the settings must have been left alone before a recording is
/// started anew for them. Each start empties the buffer, so one has to do for
/// five clicks on the same button.
pub(crate) const SETTLE: Duration = Duration::from_secs(1);

/// The settings in which `now` asks for another recording than `then` did. All
/// the others are read afresh while a recording runs.
///
/// [`crate::state::REQUIRES_REARM`] names the same ones to clients; a test in
/// `state.rs` keeps the two in step.
pub(crate) fn outdated(then: &Config, now: &Config) -> Vec<&'static str> {
    let differing = [
        ("fps", then.fps != now.fps),
        ("bitrate_kbps", then.bitrate_kbps != now.bitrate_kbps),
        ("max_bitrate_kbps", then.max_bitrate_kbps != now.max_bitrate_kbps),
        ("rate_control", then.rate_control != now.rate_control),
        ("replay_seconds", then.replay_seconds != now.replay_seconds),
        ("monitor_index", then.monitor_index != now.monitor_index),
        ("gpu_priority", then.gpu_priority != now.gpu_priority),
        ("capture_method", then.capture_method != now.capture_method),
        ("mic_device", then.mic_device != now.mic_device),
        // Levels count at once, except zero: that is no quiet level but a
        // stream that is never opened.
        ("system_volume", (then.system_volume == 0) != (now.system_volume == 0)),
        ("mic_volume", (then.mic_volume == 0) != (now.mic_volume == 0)),
    ];
    differing.into_iter().filter_map(|(key, differs)| differs.then_some(key)).collect()
}

/// A running engine and the recording slot it holds, opened and closed as one.
pub(crate) struct Session {
    engine: EngineHandle,
    /// After `engine`, because fields are dropped in this order: the slot goes
    /// back only when the encoder is free. `None` in tests, which must not take
    /// the one real slot.
    slot: Option<SingleInstance>,
    /// The settings it was opened with, whatever has been saved since.
    config: Config,
}

impl Session {
    /// Starts a real recording.
    ///
    /// The slot first, then the engine: while another recorder holds it,
    /// "another trix capture session … is already running" is what the user can
    /// act on, and the engine alone would only say that the encoder is in use.
    /// On a failure the slot is given back before the error returns, so a
    /// failed start never locks the others out.
    pub(crate) fn open(config: Config, gains: Arc<AudioGains>) -> Result<Self> {
        let slot = control::acquire_single_instance()?;
        let opened_with = config.clone();
        // Returns only once the first capture session is live, so a hardware
        // failure arrives here verbatim instead of being lost on the engine
        // thread. Deliberately without a timeout: an honest start takes
        // seconds, and there is no safe way to interrupt one.
        let engine = EngineHandle::spawn(config, gains)?;
        Ok(Self { engine, slot: Some(slot), config: opened_with })
    }

    pub(crate) fn engine(&self) -> &EngineHandle {
        &self.engine
    }

    /// The settings `config` has changed that this recording cannot take up.
    pub(crate) fn outdated(&self, config: &Config) -> Vec<&'static str> {
        outdated(&self.config, config)
    }

    /// For recordings that a test has made up.
    #[cfg(test)]
    pub(crate) fn opened_with(self, config: Config) -> Self {
        Self { config, ..self }
    }

    /// Stops capture, waits for the encoder, then hands the slot back. Returns
    /// what the engine had to say at the end.
    fn close(self) -> Result<()> {
        let Self { engine, slot, .. } = self;
        let result = engine.stop();
        drop(slot);
        result
    }
}

enum Phase {
    /// Nobody has asked for a recording since Trix started.
    Idle,
    /// The user stopped it, so nothing else may start it.
    Paused,
    Running(Box<Session>),
    /// There should be a recording and there is none.
    Failed(Problem),
}

pub(crate) struct Recorder {
    phase: Phase,
    /// When to start a recording by itself: another attempt in
    /// [`Phase::Failed`], a fresh one instead of an outdated one in
    /// [`Phase::Running`]. `None` leaves things as they are.
    again_at: Option<Instant>,
    /// How long the next failure has to wait.
    delay: Duration,
    /// Whether the fresh recording `again_at` stands for is one that somebody
    /// asked for by changing a setting, and not only a game's doing.
    asked: bool,
    /// Until when a failure is nobody's business, because it is one of those a
    /// game brings with it when it comes to the front. See [`GRACE`].
    quiet_until: Option<Instant>,
    /// Whether any recording has worked since Trix started.
    worked: bool,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            again_at: None,
            delay: FIRST_RETRY,
            asked: false,
            quiet_until: None,
            worked: false,
        }
    }
}

impl Recorder {
    pub(crate) fn session(&self) -> Option<&Session> {
        match &self.phase {
            Phase::Running(session) => Some(session),
            Phase::Idle | Phase::Paused | Phase::Failed(_) => None,
        }
    }

    /// The state as everyone outside sees it.
    pub(crate) fn report(&self, now: Instant) -> StateReport {
        let problem = match &self.phase {
            Phase::Idle => return StateReport::of(RecorderState::Idle),
            Phase::Paused => return StateReport::of(RecorderState::Paused),
            Phase::Running(session) => match session.engine.status().interruption {
                Some(gap) if now.saturating_duration_since(gap.since) >= GRACE => gap.problem,
                _ => return StateReport::of(RecorderState::Ready),
            },
            Phase::Failed(_) if self.quiet(now) => return StateReport::of(RecorderState::Ready),
            Phase::Failed(problem) => problem.clone(),
        };
        StateReport { problem: Some(problem), ..StateReport::of(RecorderState::NotRecording) }
    }

    pub(crate) fn recording(&self, now: Instant) -> bool {
        self.report(now).state == RecorderState::Ready
    }

    fn quiet(&self, now: Instant) -> bool {
        self.quiet_until.is_some_and(|until| now < until)
    }

    /// Whether it is time to start a recording that nobody asks for.
    pub(crate) fn due(&self, now: Instant) -> bool {
        matches!(self.phase, Phase::Failed(_) | Phase::Running(_))
            && self.again_at.is_some_and(|at| at <= now)
    }

    /// Whether the recording that runs is about to be replaced, and whether
    /// somebody asked for that.
    pub(crate) fn replacing(&self, now: Instant) -> Option<bool> {
        (self.session().is_some() && self.due(now)).then_some(self.asked)
    }

    /// Why there is no footage to save. `idle` is the answer while nobody has
    /// asked for a recording.
    pub(crate) fn refusal(&self, idle: &str) -> String {
        match &self.phase {
            Phase::Failed(problem) => format!("not recording: {}", problem.message),
            Phase::Idle | Phase::Paused | Phase::Running(_) => idle.to_string(),
        }
    }

    /// Closes an engine that is still trying to get its screen back, or that
    /// records with outdated settings, to make room for a new one. The caller
    /// reports what became of that with [`Self::started`] or [`Self::failed`].
    pub(crate) fn release(&mut self) {
        self.leave_for(Phase::Idle);
    }

    /// A recording runs.
    pub(crate) fn started(&mut self, session: Session) {
        self.leave_for(Phase::Running(Box::new(session)));
        self.again_at = None;
        self.asked = false;
        self.quiet_until = None;
        self.delay = FIRST_RETRY;
        self.worked = true;
    }

    /// A recording could not be started, or ended by itself.
    pub(crate) fn failed(&mut self, problem: Problem, now: Instant) {
        // Waiting does not add hardware. A driver update, though, takes the
        // encoder away for a moment, and then this machine has shown it has one.
        let hopeless = problem.reason == Reason::Encoder && !self.worked;
        if self.quiet(now) {
            self.again_at = Some(now + QUIET_RETRY);
        } else {
            self.again_at = (!hopeless).then(|| now + self.delay);
            self.delay = (self.delay * 2).min(LONGEST_RETRY);
        }
        self.leave_for(Phase::Failed(problem));
    }

    /// Stops recording, and trying to, until somebody asks for it again. False
    /// if there was nothing to stop.
    pub(crate) fn pause(&mut self) -> bool {
        if matches!(self.phase, Phase::Idle | Phase::Paused) {
            return false;
        }
        self.leave_for(Phase::Paused);
        true
    }

    /// Notices an engine that has ended by itself.
    pub(crate) fn reap(&mut self, now: Instant) {
        if !self.session().is_some_and(|session| session.engine.is_finished()) {
            return;
        }
        // It ends without an error only when it was told to, which here means
        // that Trix is closing. That is nothing to report, let alone to repair.
        if let Err(e) = self.enter(Phase::Paused) {
            self.failed(blocked::problem(&e), now);
        }
    }

    /// Makes the next attempt due at once, because what stood in the way may
    /// just have been changed. Does nothing while a recording runs or nobody
    /// wants one.
    pub(crate) fn hurry(&mut self, now: Instant) {
        let Some(problem) = self.report(now).problem else { return };
        // An engine still looking for its screen does so with the settings it
        // was started with. It has to go for new ones to count.
        self.leave_for(Phase::Failed(problem));
        self.again_at = Some(now);
        self.delay = FIRST_RETRY;
    }

    /// The settings, now `config`, are to count for the recording that runs. If
    /// it cannot take them up it is started anew once they have been left alone
    /// for a moment. A setting that is put back in the meantime costs nobody
    /// their last seconds, and neither does a glance at another game.
    ///
    /// `asked` is whether somebody has changed a setting. Otherwise it is a
    /// game that came or went.
    pub(crate) fn settle(&mut self, config: &Config, now: Instant, asked: bool) {
        if let Phase::Running(session) = &self.phase {
            let outdated = !session.outdated(config).is_empty();
            self.again_at = outdated.then(|| now + SETTLE);
            self.asked = outdated && (self.asked || asked);
            self.quiet_until = (outdated && !self.asked).then(|| now + SETTLE + GRACE);
        }
    }

    /// [`Self::enter`] for when the engine's last words change nothing.
    ///
    /// They are logged, not returned: by the time they are known, recording
    /// *is* over, and calling that a failure would leave a client's switch
    /// disagreeing with reality.
    fn leave_for(&mut self, next: Phase) {
        if let Err(e) = self.enter(next) {
            tracing::warn!(error = %format!("{e:#}"), "the engine reported an error on the way out");
        }
    }

    /// Moves to `next`, closing the session that was running, if any.
    fn enter(&mut self, next: Phase) -> Result<()> {
        match std::mem::replace(&mut self.phase, next) {
            Phase::Running(session) => session.close(),
            Phase::Idle | Phase::Paused | Phase::Failed(_) => Ok(()),
        }
    }
}

/// Recordings without a screen, for the tests here and in `watch.rs`.
#[cfg(test)]
pub(crate) mod fake {
    use std::sync::Mutex;
    use std::sync::mpsc::Receiver;

    use trix_core::engine::{EngineCommand, EngineStatus, Interruption};

    use super::*;

    /// The end of a fake engine that the test holds.
    pub(crate) type Status = Arc<Mutex<EngineStatus>>;

    /// A session whose engine thread runs `body`.
    pub(crate) fn session(
        status: &Status,
        body: impl FnOnce(Receiver<EngineCommand>) -> Result<()> + Send + 'static,
    ) -> Session {
        let engine = EngineHandle::start_with(Arc::clone(status), body).expect("a thread");
        Session { engine, slot: None, config: Config::default() }
    }

    /// Runs until it is told to stop, as an engine with a screen does.
    pub(crate) fn healthy(commands: Receiver<EngineCommand>) -> Result<()> {
        while !matches!(commands.recv(), Ok(EngineCommand::Stop) | Err(_)) {}
        Ok(())
    }

    /// A session whose engine is already over, with this result.
    pub(crate) fn ended(result: Result<()>) -> Session {
        let session = session(&Status::default(), move |_commands| result);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !session.engine.is_finished() {
            assert!(Instant::now() < deadline, "the fake engine should end at once");
            std::thread::sleep(Duration::from_millis(1));
        }
        session
    }

    /// Reports the screen gone, as the engine's rebuild loop would.
    pub(crate) fn lose_screen(status: &Status, since: Instant) {
        let problem = Problem { reason: Reason::Monitor, message: "monitor 1 is gone".into() };
        status.lock().unwrap().interruption = Some(Interruption { since, problem });
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Status;
    use super::*;

    const A_DAY: Duration = Duration::from_secs(24 * 3600);

    fn problem(reason: Reason) -> Problem {
        Problem { reason, message: "why".to_string() }
    }

    fn running() -> (Recorder, Status) {
        let status = Status::default();
        let mut recorder = Recorder::default();
        recorder.started(fake::session(&status, fake::healthy));
        (recorder, status)
    }

    #[test]
    fn the_waits_double_up_to_a_minute_and_start_over_after_a_success() {
        let now = Instant::now();
        let mut recorder = Recorder::default();
        let wait = |recorder: &mut Recorder| {
            recorder.failed(problem(Reason::Monitor), now);
            recorder.again_at.expect("it is tried again").duration_since(now).as_secs()
        };
        let waits: Vec<u64> = (0..5).map(|_| wait(&mut recorder)).collect();
        assert_eq!(waits, [10, 20, 40, 60, 60]);

        recorder.started(fake::session(&Status::default(), fake::healthy));
        assert_eq!(wait(&mut recorder), 10);
    }

    #[test]
    fn a_missing_encoder_is_retried_only_where_one_has_worked() {
        let now = Instant::now();
        let mut recorder = Recorder::default();
        recorder.failed(problem(Reason::Encoder), now);
        assert!(!recorder.due(now + A_DAY), "waiting does not add hardware");
        recorder.hurry(now);
        assert!(recorder.due(now), "but another monitor can hang off another card");

        let (mut recorder, _status) = running();
        recorder.failed(problem(Reason::Encoder), now);
        assert!(recorder.due(now + FIRST_RETRY), "a driver update takes it away for a moment");
    }

    #[test]
    fn a_gap_shows_only_once_it_has_lasted() {
        let (recorder, status) = running();
        let lost = Instant::now();
        fake::lose_screen(&status, lost);
        assert!(recorder.recording(lost + GRACE - Duration::from_millis(1)));

        let report = recorder.report(lost + GRACE);
        assert_eq!(report.state, RecorderState::NotRecording);
        assert_eq!(report.problem.expect("a reason").reason, Reason::Monitor);

        status.lock().unwrap().interruption = None;
        assert!(recorder.recording(lost + GRACE), "the engine got its screen back");
    }

    #[test]
    fn an_engine_that_gave_up_is_a_problem_to_repair() {
        let now = Instant::now();
        let mut recorder = Recorder::default();
        recorder.started(fake::ended(Err(anyhow::anyhow!("the display went away"))));
        recorder.reap(now);
        let problem = recorder.report(now).problem.expect("a dead engine is not a recording");
        assert_eq!(problem.message, "the display went away");
        assert_eq!(recorder.refusal("not armed"), "not recording: the display went away");
        assert!(!recorder.due(now));
        assert!(recorder.due(now + FIRST_RETRY));
    }

    /// Closing Trix ends the engine through a process-wide flag, before anyone
    /// tells the daemon. Calling that a loss would show a warning on every exit.
    #[test]
    fn an_engine_that_was_told_to_end_is_not_a_loss() {
        let now = Instant::now();
        let mut recorder = Recorder::default();
        recorder.started(fake::ended(Ok(())));
        recorder.reap(now);
        assert_eq!(recorder.report(now), StateReport::of(RecorderState::Paused));
        assert!(!recorder.due(now + A_DAY));
    }

    #[test]
    fn a_pause_ends_the_attempts_until_someone_asks_again() {
        let now = Instant::now();
        let mut recorder = Recorder::default();
        assert!(!recorder.pause(), "nothing was asked for yet, so nothing stops");
        assert_eq!(recorder.report(now), StateReport::of(RecorderState::Idle));

        recorder.failed(problem(Reason::Busy), now);
        assert!(recorder.pause(), "the attempts were something to stop");
        recorder.hurry(now);
        assert!(!recorder.due(now + A_DAY), "a changed setting does not undo a pause");
        assert_eq!(recorder.refusal("not armed"), "not armed");
        assert!(!recorder.pause(), "pausing twice changes nothing");
    }

    /// An engine keeps the settings it was started with. One that looks for a
    /// monitor the user has just replaced would go on looking for the old one.
    #[test]
    fn a_changed_setting_replaces_an_engine_that_is_still_looking() {
        let (mut recorder, status) = running();
        let lost = Instant::now();
        recorder.hurry(lost);
        assert!(recorder.session().is_some(), "a working recording is left alone");

        fake::lose_screen(&status, lost);
        recorder.hurry(lost + GRACE);
        assert!(recorder.session().is_none());
        assert!(recorder.due(lost + GRACE));
        assert!(!recorder.recording(lost + GRACE), "still the same loss to everyone outside");
    }
}
