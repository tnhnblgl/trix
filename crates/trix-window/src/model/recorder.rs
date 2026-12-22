//! What the window knows about the recorder, and what it does about it.
//!
//! The window exists to have a recorder running: it starts one if there is
//! none, has it record as soon as it answers, brings it back when it crashes,
//! and says in one word, on the pill, how things stand. [`Recorder`] holds those
//! rules. It is told what happened through [`Recorder::handle`] and answers with
//! the one thing to do now, whose result comes back as an [`Outcome`].

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;
use trix_client::peer::Peer;
use trix_proto::{Event, Problem, Reason, RecorderState, StateReport};

/// How long nothing may be recorded before the pill calls it a problem.
///
/// The recorder waits as long before it calls a lost screen one. Without this
/// the pill would flash orange every time Trix opens.
pub const GRACE: Duration = Duration::from_secs(5);

/// How long the window waits for a connection before it says that none is
/// coming.
pub const GIVE_UP: Duration = Duration::from_secs(15);

/// A recorder that ends twice within this long will end a third time.
pub const CRASH_WINDOW: Duration = Duration::from_secs(60);

/// How long the button says "Copied".
const COPIED: Duration = Duration::from_secs(2);

/// How often in a row somebody else's recorder is asked to go. Whoever keeps
/// starting it will not stop at the third time either.
const MAX_REPLACEMENTS: u8 = 2;

/// This program, to tell its own recorder from another one.
#[derive(Debug, Clone)]
pub struct Me {
    pub version: String,
    /// As `std::fs::canonicalize` spells it, like [`Peer::exe`].
    pub exe: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum Input {
    /// The window opened, with or without a recorder already there.
    Opened {
        recorder_running: bool,
    },
    Connected {
        status: Value,
        peer: Peer,
    },
    Disconnected,
    Event(Event),
    /// An [`Order`] came to its end.
    Done(Outcome),
    PillClicked,
    /// The button in the [`Bar`].
    FixClicked,
    /// The button on the [`Stopped`] screen.
    StartClicked,
    /// The first run is over: Trix knows which screen to record.
    SetUp,
    /// An update exchanges the programs, or has failed to.
    Replacing(bool),
    /// [`Recorder::next_look`] has come.
    TimePassed,
}

/// Something only the window can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Have a recorder running.
    Ensure,
    /// Ask the recorder at the other end to exit, then have ours running.
    Replace,
    Arm,
    Disarm,
    /// Ask for a clips folder and hand it to the recorder.
    ChooseFolder,
    /// Show the setting for the monitor.
    ChooseMonitor,
    CopyDiagnostics,
    Close,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    /// Of `Ensure`, and of `Replace` once the other recorder was gone.
    Running(Result<(), String>),
    /// Of `Replace`: the other recorder would not go.
    StillThere(String),
    /// With the recorder's status.
    Armed(Result<Value, String>),
    Disarmed(Result<(), String>),
    /// Also if the user changed their mind.
    FolderChosen(Result<(), String>),
    DiagnosticsCopied(Result<(), String>),
    /// The connection ended before the answer came. Whatever happens next
    /// follows from that, not from this.
    Unanswered,
}

/// Who is at the other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Nobody,
    /// A recorder from another folder or of another version.
    Stranger,
    Ours,
}

/// What the recorder was asked and has not answered yet. One at a time: a
/// second click while it is busy has nothing to add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Arm,
    Disarm,
    Folder,
    Diagnostics,
}

#[derive(Debug)]
pub struct Recorder {
    me: Me,
    link: Link,
    /// `Ensure` or `Replace` is under way.
    bringing_up: bool,
    /// What ours last said about itself.
    report: StateReport,
    request: Option<Request>,
    /// It has said how it is since it was asked.
    heard: bool,
    /// Since when a recording has been on its way.
    waiting: Instant,
    crashed: Option<Instant>,
    replaced: u8,
    stopped: Option<Stopped>,
    /// Why the last fix did not work, until something changes.
    failed_fix: Option<String>,
    copied: Option<Instant>,
    /// There was no `config.toml`: this is the first run. Nothing is recorded
    /// before the user has said which screen that would be.
    setting_up: bool,
    /// An update has taken the recorder away. It comes back with the new
    /// window, or when the update has failed.
    replacing: bool,
    closing: bool,
}

impl Recorder {
    pub fn new(me: Me, now: Instant) -> Self {
        Self {
            me,
            link: Link::Nobody,
            bringing_up: false,
            report: StateReport::of(RecorderState::Idle),
            request: None,
            heard: false,
            waiting: now,
            crashed: None,
            replaced: 0,
            stopped: None,
            failed_fix: None,
            copied: None,
            setting_up: false,
            replacing: false,
            closing: false,
        }
    }

    pub fn handle(&mut self, input: Input, now: Instant) -> Option<Order> {
        if self.closing {
            return None;
        }
        match input {
            Input::Opened { recorder_running: true } => None,
            Input::Opened { recorder_running: false } => self.ensure(),
            Input::Connected { status, peer } => self.connected(status, &peer, now),
            Input::Disconnected => self.disconnected(now),
            Input::Event(event) => self.event(event),
            Input::Done(outcome) => self.done(outcome, now),
            Input::PillClicked => self.pill_clicked(now),
            Input::FixClicked => self.fix_clicked(now),
            Input::StartClicked => self.start_clicked(now),
            Input::SetUp => {
                self.setting_up = false;
                self.begin(now)
            }
            Input::Replacing(is) => self.replacing(is, now),
            Input::TimePassed => {
                if self.gives_up_at().is_some_and(|at| now >= at) {
                    self.stopped = Some(Stopped::silent());
                }
                None
            }
        }
    }

    /// When to call [`Recorder::handle`] with [`Input::TimePassed`], if what is
    /// shown changes by time alone.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        let grace = self.starting().then(|| self.waiting + GRACE);
        let copied = self.copied.map(|at| at + COPIED);
        [grace, self.gives_up_at(), copied].into_iter().flatten().filter(|at| *at > now).min()
    }

    fn ensure(&mut self) -> Option<Order> {
        self.bringing_up = true;
        Some(Order::Ensure)
    }

    fn replace(&mut self) -> Option<Order> {
        if self.replaced >= MAX_REPLACEMENTS {
            self.stopped = Some(Stopped::in_the_way(None));
            return None;
        }
        self.replaced += 1;
        self.bringing_up = true;
        Some(Order::Replace)
    }

    fn ask(&mut self, request: Request, order: Order) -> Option<Order> {
        self.request = Some(request);
        self.heard = false;
        Some(order)
    }

    fn arm(&mut self, now: Instant) -> Option<Order> {
        self.waiting = now;
        self.ask(Request::Arm, Order::Arm)
    }

    fn connected(&mut self, status: Value, peer: &Peer, now: Instant) -> Option<Order> {
        self.request = None;
        self.failed_fix = None;
        if !self.is_ours(&status, peer) {
            self.link = Link::Stranger;
            // While `Replace` is under way this may be the one that is going. And
            // the one that an update starts is newer than this window.
            return if self.bringing_up || self.replacing { None } else { self.replace() };
        }
        self.link = Link::Ours;
        self.replaced = 0;
        self.stopped = None;
        // The first saved setting makes that file. The first run goes on until
        // it is said to be over, whoever connects meanwhile.
        self.setting_up |= status.get("config_file_exists") == Some(&Value::Bool(false));
        self.report = report(status).unwrap_or(StateReport::of(RecorderState::Idle));
        self.begin(now)
    }

    /// Has the recorder record, if it is there and does nothing yet. `paused` is
    /// the user's, and stays until they change their mind or the recorder starts
    /// anew.
    fn begin(&mut self, now: Instant) -> Option<Order> {
        let waits = self.link == Link::Ours && self.report.state == RecorderState::Idle;
        if waits && !self.setting_up && !self.replacing { self.arm(now) } else { None }
    }

    fn replacing(&mut self, is: bool, now: Instant) -> Option<Order> {
        if is == self.replacing {
            return None;
        }
        self.replacing = is;
        if is {
            return None;
        }
        // It did not work, and the old programs are still in place.
        self.waiting = now;
        match self.link {
            Link::Nobody if self.bringing_up || self.stopped.is_some() => None,
            Link::Nobody => self.ensure(),
            Link::Stranger => self.replace(),
            Link::Ours => self.begin(now),
        }
    }

    /// Same version, same program. What cannot be known does not count against
    /// a recorder, as long as the other half fits.
    fn is_ours(&self, status: &Value, peer: &Peer) -> bool {
        let same_version =
            status.get("version").and_then(Value::as_str).map(|theirs| theirs == self.me.version);
        let same_program = match (&self.me.exe, &peer.exe) {
            (Some(mine), Some(theirs)) => Some(mine == theirs),
            _ => None,
        };
        match (same_version, same_program) {
            (Some(version), Some(program)) => version && program,
            (known, other) => known.or(other).unwrap_or(false),
        }
    }

    fn disconnected(&mut self, now: Instant) -> Option<Order> {
        let was = std::mem::replace(&mut self.link, Link::Nobody);
        self.request = None;
        match was {
            // It was asked to go, and `Replace` sees to the rest.
            Link::Stranger => return None,
            // Nothing was lost: there was no connection to speak of.
            Link::Nobody if self.bringing_up || self.stopped.is_some() => return None,
            _ if self.replacing => return None,
            Link::Nobody | Link::Ours => {}
        }
        // Nobody asked it to exit, or it would have said `quitting`.
        self.waiting = now;
        let again =
            self.crashed.is_some_and(|last| now.saturating_duration_since(last) < CRASH_WINDOW);
        self.crashed = Some(now);
        if again {
            self.stopped = Some(Stopped::crashed());
            return None;
        }
        self.ensure()
    }

    fn event(&mut self, event: Event) -> Option<Order> {
        if self.link != Link::Ours {
            return None;
        }
        match event.event.as_str() {
            "state_changed" => {
                if let Some(report) = report(event.data) {
                    self.report = report;
                    self.heard = true;
                    self.failed_fix = None;
                }
                None
            }
            // Its programs are being exchanged. This window still has to finish
            // that.
            "quitting" if self.replacing => None,
            "quitting" => {
                self.closing = true;
                Some(Order::Close)
            }
            _ => None,
        }
    }

    fn done(&mut self, outcome: Outcome, now: Instant) -> Option<Order> {
        match outcome {
            Outcome::Running(result) => {
                self.bringing_up = false;
                match (self.link, result) {
                    (Link::Ours, _) => {}
                    (_, Err(why)) => self.stopped = Some(Stopped::did_not_start(why)),
                    (Link::Stranger, Ok(())) => return self.replace(),
                    // It has its name; the connection is a matter of moments.
                    (Link::Nobody, Ok(())) => self.waiting = now,
                }
            }
            Outcome::StillThere(why) => {
                self.bringing_up = false;
                if self.link != Link::Ours {
                    self.stopped = Some(Stopped::in_the_way(Some(why)));
                }
            }
            Outcome::Armed(answer) => {
                self.request = None;
                let state = match answer {
                    Ok(status) => report(status).unwrap_or(StateReport::of(RecorderState::Ready)),
                    // It could not before either. A new reason is told as one.
                    Err(_) if self.report.state == RecorderState::NotRecording => return None,
                    Err(message) => StateReport {
                        state: RecorderState::NotRecording,
                        problem: Some(Problem { reason: Reason::Capture, message }),
                        game: None,
                    },
                };
                self.answered(state);
            }
            Outcome::Disarmed(answer) => {
                self.request = None;
                if answer.is_ok() {
                    self.answered(StateReport::of(RecorderState::Paused));
                }
            }
            Outcome::FolderChosen(answer) => {
                self.request = None;
                self.failed_fix = answer.err();
            }
            Outcome::DiagnosticsCopied(answer) => {
                self.request = None;
                self.copied = answer.is_ok().then_some(now);
                self.failed_fix = answer.err();
            }
            Outcome::Unanswered => self.request = None,
        }
        None
    }

    /// What an answer says about the state fills the moment until the recorder
    /// says it itself, as `state_changed`, which it does on every change. The two
    /// reach the window by two ways and either can be first. Once it has spoken,
    /// the answer is old news, and the poorer of the two: it has no reason in it.
    fn answered(&mut self, state: StateReport) {
        if !self.heard {
            self.report = state;
        }
    }

    /// It is there to be asked something.
    fn listens(&self) -> bool {
        self.link == Link::Ours && self.request.is_none() && !self.replacing
    }

    fn pill_clicked(&mut self, now: Instant) -> Option<Order> {
        if !self.listens() {
            return None;
        }
        match self.report.state {
            RecorderState::Ready => self.ask(Request::Disarm, Order::Disarm),
            RecorderState::Idle | RecorderState::Paused | RecorderState::NotRecording => {
                self.arm(now)
            }
        }
    }

    fn fix_clicked(&mut self, now: Instant) -> Option<Order> {
        if !self.in_trouble() || !self.listens() {
            return None;
        }
        self.failed_fix = None;
        match self.reason() {
            Reason::ClipDir => self.ask(Request::Folder, Order::ChooseFolder),
            Reason::Monitor => Some(Order::ChooseMonitor),
            Reason::Encoder => self.ask(Request::Diagnostics, Order::CopyDiagnostics),
            Reason::Busy | Reason::Capture => self.arm(now),
        }
    }

    fn start_clicked(&mut self, now: Instant) -> Option<Order> {
        if self.replacing {
            return None;
        }
        self.stopped.take()?;
        self.waiting = now;
        self.replaced = 0;
        match self.link {
            Link::Nobody => self.ensure(),
            Link::Stranger => self.replace(),
            Link::Ours => None,
        }
    }

    /// Ours is there and says that it is not recording although it should.
    fn in_trouble(&self) -> bool {
        self.link == Link::Ours && self.report.state == RecorderState::NotRecording
    }

    fn reason(&self) -> Reason {
        self.report.problem.as_ref().map_or(Reason::Capture, |problem| problem.reason)
    }

    /// A recording is on its way, or should be.
    fn starting(&self) -> bool {
        self.stopped.is_none()
            && !self.replacing
            && (self.link != Link::Ours
                || self.request == Some(Request::Arm)
                || self.report.state == RecorderState::Idle && !self.setting_up)
    }

    fn gives_up_at(&self) -> Option<Instant> {
        let waits = self.link == Link::Nobody && !self.bringing_up && !self.replacing;
        (waits && self.stopped.is_none()).then(|| self.waiting + GIVE_UP)
    }

    /// Ours is there, and has something to save when the hotkey is pressed.
    pub fn is_recording(&self) -> bool {
        self.link == Link::Ours && self.report.state == RecorderState::Ready
    }

    /// The first run is on: there is something to be asked before Trix can be of
    /// any use.
    pub fn is_setting_up(&self) -> bool {
        self.setting_up
    }

    pub fn pill(&self, now: Instant) -> Pill {
        if self.replacing {
            return Pill::quiet("Updating…");
        }
        if self.starting() && now < self.waiting + GRACE {
            return Pill::quiet("Starting…");
        }
        if self.request == Some(Request::Disarm) {
            return Pill::quiet("Pausing…");
        }
        let state = if self.starting() || self.stopped.is_some() {
            RecorderState::NotRecording
        } else {
            self.report.state
        };
        let (label, tone, click) = match state {
            RecorderState::Ready => ("Ready", Tone::Live, "Pause recording"),
            RecorderState::Paused => ("Paused", Tone::Quiet, "Resume recording"),
            RecorderState::Idle | RecorderState::NotRecording => {
                ("Not recording", Tone::Warning, "Try again")
            }
        };
        let label = match &self.report.game {
            Some(game) if state == RecorderState::Ready => format!("{label} · {game}"),
            _ => label.to_string(),
        };
        let clickable = self.link == Link::Ours && self.request.is_none();
        Pill { label, tone, click: clickable.then_some(click) }
    }

    /// What is wrong, while there is something to say about it.
    pub fn bar(&self, now: Instant) -> Option<Bar> {
        if self.replacing {
            return None;
        }
        if self.in_trouble() {
            let copied = self.copied.is_some_and(|at| now < at + COPIED);
            let message = self.report.problem.as_ref().map(|problem| problem.message.clone());
            let label = match self.reason() {
                Reason::ClipDir => "Choose folder",
                Reason::Monitor => "Choose monitor",
                Reason::Encoder if copied => "Copied",
                Reason::Encoder => "Copy diagnostic info",
                Reason::Busy | Reason::Capture => "Try again",
            };
            return Some(Bar {
                sentence: self.reason().sentence(),
                detail: self.failed_fix.clone().or(message).and_then(|text| sentence(&text)),
                button: Some(Button { label, enabled: self.request.is_none() }),
            });
        }
        let late = self.stopped.is_none() && now >= self.waiting + GRACE;
        let sentence = match self.link {
            Link::Nobody if self.replaced == 0 => "The recorder isn't answering yet.",
            Link::Nobody | Link::Stranger => "Waiting for another Trix recorder to finish.",
            Link::Ours => return None,
        };
        late.then_some(Bar { sentence, detail: None, button: None })
    }

    /// Set once the window has stopped trying by itself. Not while an update is
    /// at work: a recorder started now would hold on to the program that is
    /// being exchanged.
    pub fn stopped(&self) -> Option<&Stopped> {
        self.stopped.as_ref().filter(|_| !self.replacing)
    }
}

/// Errors are written to stand behind a colon. Here they stand alone.
fn sentence(text: &str) -> Option<String> {
    let mut letters = text.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// `state` and `problem`, from a status or an event.
fn report(fields: Value) -> Option<StateReport> {
    serde_json::from_value(fields).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Recording. Nothing else in Trix has this colour.
    Live,
    Quiet,
    Warning,
}

/// The state in the title bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pill {
    /// With the name of the game that is being recorded with settings of its own.
    pub label: String,
    pub tone: Tone,
    /// What a click does, if it does anything now.
    pub click: Option<&'static str>,
}

impl Pill {
    /// Something is under way, and there is nothing to click.
    fn quiet(label: &str) -> Self {
        Self { label: label.to_string(), tone: Tone::Quiet, click: None }
    }
}

/// The line under the title bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub sentence: &'static str,
    /// The recorder's own words, or why the last fix did not work.
    pub detail: Option<String>,
    pub button: Option<Button>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub enabled: bool,
}

/// Why the window has stopped trying by itself. Fills the screen, with a Start
/// button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub title: &'static str,
    pub text: &'static str,
    pub detail: Option<String>,
}

impl Stopped {
    fn crashed() -> Self {
        Self {
            title: "The recorder stopped",
            text: "It ended twice within a minute, so Trix isn't starting it again by itself.",
            detail: None,
        }
    }

    fn did_not_start(why: String) -> Self {
        Self {
            title: "The recorder didn't start",
            text: "Nothing is being recorded until it runs.",
            detail: sentence(&why),
        }
    }

    fn silent() -> Self {
        Self {
            title: "The recorder isn't answering",
            text: "It seems to be running, but Trix can't reach it.",
            detail: None,
        }
    }

    fn in_the_way(why: Option<String>) -> Self {
        Self {
            title: "Another Trix recorder is running",
            text: "Quit it from its tray icon, then press Start.",
            detail: why.and_then(|why| sentence(&why)),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MINE: &str = r"\\?\C:\Trix\Trix.exe";
    const ELSEWHERE: &str = r"\\?\D:\Elsewhere\Trix.exe";
    const SECOND: Duration = Duration::from_secs(1);

    /// A window with its recorder, and a clock that only moves when told to.
    struct Window {
        recorder: Recorder,
        now: Instant,
    }

    impl Window {
        fn new() -> Self {
            let now = Instant::now();
            let me = Me { version: "2.0.0".to_string(), exe: Some(PathBuf::from(MINE)) };
            Self { recorder: Recorder::new(me, now), now }
        }

        /// One whose recorder was there already, in `state`.
        fn with(state: &str) -> Self {
            let mut window = Self::new();
            assert_eq!(window.on(Input::Opened { recorder_running: true }), None);
            window.connect(state);
            window
        }

        /// One that is recording.
        fn ready() -> Self {
            let window = Self::with("ready");
            assert_eq!(window.label(), "Ready");
            window
        }

        /// One whose recorder cannot record because of `reason`.
        fn troubled(reason: &str) -> Self {
            let mut window = Self::ready();
            window.report("not_recording", json!({ "reason": reason, "message": "why" }));
            window
        }

        fn on(&mut self, input: Input) -> Option<Order> {
            self.recorder.handle(input, self.now)
        }

        fn done(&mut self, outcome: Outcome) -> Option<Order> {
            self.on(Input::Done(outcome))
        }

        fn connect(&mut self, state: &str) -> Option<Order> {
            self.connect_to("2.0.0", Some(MINE), state)
        }

        fn connect_to(&mut self, version: &str, exe: Option<&str>, state: &str) -> Option<Order> {
            let status = json!({ "version": version, "state": state, "problem": null });
            let peer = Peer { pid: 7, exe: exe.map(PathBuf::from) };
            self.on(Input::Connected { status, peer })
        }

        fn report(&mut self, state: &str, problem: Value) {
            let data = json!({ "state": state, "problem": problem });
            assert_eq!(self.on(Input::Event(Event::new("state_changed", data))), None);
        }

        /// Lets time pass the way the window does: looking whenever it was told
        /// to, and at no other moment.
        fn wait(&mut self, long: Duration) {
            let end = self.now + long;
            while let Some(at) = self.recorder.next_look(self.now).filter(|at| *at <= end) {
                self.now = at;
                assert_eq!(self.on(Input::TimePassed), None);
            }
            self.now = end;
        }

        fn pill(&self) -> Pill {
            self.recorder.pill(self.now)
        }

        fn label(&self) -> String {
            self.pill().label
        }

        fn bar(&self) -> Option<Bar> {
            self.recorder.bar(self.now)
        }

        fn button(&self) -> Option<Button> {
            self.bar().and_then(|bar| bar.button)
        }

        fn stopped(&self) -> Option<&'static str> {
            self.recorder.stopped().map(|stopped| stopped.title)
        }
    }

    #[test]
    fn opening_trix_starts_a_recorder_and_has_it_record() {
        let mut window = Window::new();
        assert_eq!(window.on(Input::Opened { recorder_running: false }), Some(Order::Ensure));
        assert_eq!(window.label(), "Starting…");
        assert_eq!(window.done(Outcome::Running(Ok(()))), None);
        assert_eq!(window.connect("idle"), Some(Order::Arm));
        assert_eq!(window.label(), "Starting…");
        assert_eq!(window.done(Outcome::Armed(Ok(json!({ "state": "ready" })))), None);
        assert_eq!(
            window.pill(),
            Pill { label: "Ready".into(), tone: Tone::Live, click: Some("Pause recording") }
        );
        assert_eq!(window.bar(), None);
        assert_eq!(window.stopped(), None);
    }

    /// The connection and the end of `Ensure` come from two threads.
    #[test]
    fn a_recorder_that_connects_before_its_start_is_reported_is_the_same() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: false });
        assert_eq!(window.connect("idle"), Some(Order::Arm));
        assert_eq!(window.done(Outcome::Running(Ok(()))), None);
        window.done(Outcome::Armed(Ok(json!({ "state": "ready" }))));
        assert_eq!(window.label(), "Ready");
    }

    #[test]
    fn a_running_recorder_is_not_started_again() {
        let mut window = Window::new();
        assert_eq!(window.on(Input::Opened { recorder_running: true }), None);
        assert_eq!(window.connect("ready"), None, "it records already");
        assert_eq!(window.label(), "Ready");
    }

    /// Closing and opening the window must not undo a pause.
    #[test]
    fn a_pause_outlives_the_window() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        assert_eq!(window.connect("paused"), None);
        assert_eq!(
            window.pill(),
            Pill { label: "Paused".into(), tone: Tone::Quiet, click: Some("Resume recording") }
        );
    }

    /// Whoever comes here from a game sees that its own settings are in force.
    #[test]
    fn the_pill_names_the_game_that_is_recorded() {
        let mut window = Window::ready();
        let mut played = |state: &str, game: Value| {
            let data = json!({ "state": state, "problem": null, "game": game });
            window.on(Input::Event(Event::new("state_changed", data)));
            window.label()
        };
        assert_eq!(played("ready", json!("Counter-Strike 2")), "Ready · Counter-Strike 2");
        assert_eq!(played("paused", json!("Counter-Strike 2")), "Paused");
        assert_eq!(played("not_recording", json!("Counter-Strike 2")), "Not recording");
        assert_eq!(played("ready", json!(null)), "Ready");
        let status = json!({ "state": "ready", "problem": null, "game": "Rust" });
        window.connect_to("2.0.0", Some(MINE), "paused");
        window.on(Input::PillClicked);
        window.done(Outcome::Armed(Ok(status)));
        assert_eq!(window.label(), "Ready · Rust", "the answer says it as well");
    }

    #[test]
    fn the_pill_pauses_and_resumes_and_takes_one_click_at_a_time() {
        let mut window = Window::ready();
        assert_eq!(window.on(Input::PillClicked), Some(Order::Disarm));
        assert_eq!(
            window.pill(),
            Pill { label: "Pausing…".into(), tone: Tone::Quiet, click: None }
        );
        assert_eq!(window.on(Input::PillClicked), None, "it is being done already");
        window.done(Outcome::Disarmed(Ok(())));
        assert_eq!(window.label(), "Paused");

        assert_eq!(window.on(Input::PillClicked), Some(Order::Arm));
        assert_eq!(
            window.pill(),
            Pill { label: "Starting…".into(), tone: Tone::Quiet, click: None }
        );
        window.done(Outcome::Armed(Ok(json!({ "state": "ready" }))));
        assert_eq!(window.label(), "Ready");
    }

    /// The tray menu, the command line and other clients pause as well.
    #[test]
    fn the_pill_follows_the_recorder_whoever_changed_it() {
        let mut window = Window::ready();
        window.report("paused", Value::Null);
        assert_eq!(window.label(), "Paused");
        window.report("ready", Value::Null);
        assert_eq!(window.label(), "Ready");
    }

    /// A pause that did not work leaves a recorder that records.
    #[test]
    fn a_refused_pause_changes_nothing() {
        let mut window = Window::ready();
        window.on(Input::PillClicked);
        window.done(Outcome::Disarmed(Err("no".to_string())));
        assert_eq!(window.label(), "Ready");
    }

    #[test]
    fn a_start_that_takes_long_is_not_called_starting_forever() {
        let mut window = Window::with("idle");
        window.wait(GRACE - SECOND);
        assert_eq!(window.label(), "Starting…");
        window.wait(SECOND);
        assert_eq!(
            window.pill(),
            Pill { label: "Not recording".into(), tone: Tone::Warning, click: None },
            "nothing to click: it is still being tried"
        );
        window.done(Outcome::Armed(Ok(json!({ "state": "ready" }))));
        assert_eq!(window.label(), "Ready");
    }

    #[test]
    fn a_recorder_that_cannot_record_says_why_and_offers_the_fix() {
        let mut window = Window::with("idle");
        window.done(Outcome::Armed(Err("the folder is read-only".to_string())));
        assert_eq!(window.label(), "Not recording", "at once: this is an answer, not a delay");
        window.report("not_recording", json!({ "reason": "clip_dir", "message": "read-only" }));
        assert_eq!(
            window.bar(),
            Some(Bar {
                sentence: "The clips folder can't be used.",
                detail: Some("Read-only".to_string()),
                button: Some(Button { label: "Choose folder", enabled: true }),
            })
        );
    }

    /// The same again with the two the other way round, which is how they came
    /// five times out of six when it was measured. The answer knows no reason,
    /// and once took the right button away.
    #[test]
    fn a_reason_that_is_told_before_the_answer_stays() {
        let mut window = Window::with("idle");
        window.report("not_recording", json!({ "reason": "clip_dir", "message": "read-only" }));
        window.done(Outcome::Armed(Err("the folder is read-only".to_string())));
        assert_eq!(window.button().map(|button| button.label), Some("Choose folder"));

        // Tried again in vain: nothing has changed, so nothing is told.
        assert_eq!(window.on(Input::PillClicked), Some(Order::Arm));
        window.done(Outcome::Armed(Err("the folder is read-only".to_string())));
        assert_eq!(window.button().map(|button| button.label), Some("Choose folder"));
    }

    /// Lost in the same breath as it began. Saying Ready then would be the one
    /// lie the pill must never tell.
    #[test]
    fn a_loss_that_is_told_before_the_answer_stays() {
        let mut window = Window::with("idle");
        window.report("ready", Value::Null);
        window.report("not_recording", json!({ "reason": "capture", "message": "gone" }));
        window.done(Outcome::Armed(Ok(json!({ "state": "ready" }))));
        assert_eq!(window.label(), "Not recording");

        let mut window = Window::ready();
        window.on(Input::PillClicked);
        window.report("paused", Value::Null);
        window.report("ready", Value::Null);
        window.done(Outcome::Disarmed(Ok(())));
        assert_eq!(window.label(), "Ready", "somebody resumed it right away");
    }

    #[test]
    fn every_reason_has_its_own_way_out() {
        for (reason, label, order) in [
            ("clip_dir", "Choose folder", Order::ChooseFolder),
            ("monitor", "Choose monitor", Order::ChooseMonitor),
            ("encoder", "Copy diagnostic info", Order::CopyDiagnostics),
            ("busy", "Try again", Order::Arm),
            ("capture", "Try again", Order::Arm),
        ] {
            let mut window = Window::troubled(reason);
            assert_eq!(window.button(), Some(Button { label, enabled: true }), "{reason}");
            assert_eq!(window.on(Input::FixClicked), Some(order), "{reason}");
        }
    }

    /// The bar must not vanish and come back while it is being tried.
    #[test]
    fn trying_again_keeps_the_bar_and_rests_the_button() {
        let mut window = Window::troubled("capture");
        assert_eq!(window.on(Input::FixClicked), Some(Order::Arm));
        assert_eq!(window.label(), "Starting…");
        assert_eq!(window.button(), Some(Button { label: "Try again", enabled: false }));
        assert_eq!(window.on(Input::FixClicked), None);
        window.done(Outcome::Armed(Ok(json!({ "state": "ready" }))));
        assert_eq!((window.label().as_str(), window.bar()), ("Ready", None));
    }

    /// The tray menu offers the same in that state.
    #[test]
    fn the_pill_tries_again_when_nothing_is_recorded() {
        let mut window = Window::troubled("capture");
        assert_eq!(window.pill().click, Some("Try again"));
        assert_eq!(window.on(Input::PillClicked), Some(Order::Arm));
    }

    #[test]
    fn a_folder_that_is_refused_says_why_until_something_changes() {
        let mut window = Window::troubled("clip_dir");
        window.on(Input::FixClicked);
        window.done(Outcome::FolderChosen(Err("it is full".to_string())));
        assert_eq!(window.bar().and_then(|bar| bar.detail).as_deref(), Some("It is full"));
        assert_eq!(window.button().map(|button| button.enabled), Some(true));
        window.report("not_recording", json!({ "reason": "clip_dir", "message": "still" }));
        assert_eq!(window.bar().and_then(|bar| bar.detail).as_deref(), Some("Still"));
    }

    #[test]
    fn copied_is_said_for_a_moment() {
        let mut window = Window::troubled("encoder");
        window.on(Input::FixClicked);
        window.done(Outcome::DiagnosticsCopied(Ok(())));
        assert_eq!(window.button().map(|button| button.label), Some("Copied"));
        window.wait(COPIED);
        assert_eq!(window.button().map(|button| button.label), Some("Copy diagnostic info"));
        assert_eq!(window.recorder.next_look(window.now), None, "and then nothing is due");
    }

    /// No timer may run while nothing changes: the window is measured by what it
    /// costs when nobody looks at it.
    #[test]
    fn a_window_at_rest_has_nothing_to_look_at() {
        let troubled = Window::troubled("encoder");
        for window in [Window::with("ready"), Window::with("paused"), troubled] {
            assert_eq!(window.recorder.next_look(window.now), None, "{}", window.label());
        }
    }

    #[test]
    fn a_crashed_recorder_is_brought_back_and_records_again() {
        let mut window = Window::ready();
        assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));
        assert_eq!(window.label(), "Starting…");
        window.done(Outcome::Running(Ok(())));
        assert_eq!(window.connect("idle"), Some(Order::Arm));
    }

    #[test]
    fn a_second_crash_soon_after_ends_the_trying() {
        let mut window = Window::ready();
        window.on(Input::Disconnected);
        window.done(Outcome::Running(Ok(())));
        window.connect("ready");
        window.wait(CRASH_WINDOW - SECOND);
        assert_eq!(window.on(Input::Disconnected), None);
        assert_eq!(window.stopped(), Some("The recorder stopped"));
        assert_eq!(window.pill().click, None);
        assert_eq!(window.bar(), None, "the screen says it");

        assert_eq!(window.on(Input::StartClicked), Some(Order::Ensure));
        assert_eq!((window.stopped(), window.label().as_str()), (None, "Starting…"));
    }

    #[test]
    fn a_crash_now_and_then_is_repaired_every_time() {
        let mut window = Window::ready();
        for _ in 0..3 {
            assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));
            window.done(Outcome::Running(Ok(())));
            window.connect("ready");
            window.wait(CRASH_WINDOW);
        }
    }

    /// Told as `Disconnected` alone: it was gone before it could say anything.
    /// Repairing that without counting would be a loop without a pause in it.
    #[test]
    fn a_recorder_that_dies_before_it_answers_counts_as_a_crash() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));
        window.done(Outcome::Running(Ok(())));
        assert_eq!(window.on(Input::Disconnected), None);
        assert_eq!(window.stopped(), Some("The recorder stopped"));
    }

    /// Quit in the tray menu means all of Trix, and a window that starts the
    /// recorder again right then would make it impossible to quit.
    #[test]
    fn quitting_closes_the_window_and_starts_nothing() {
        let mut window = Window::ready();
        let quitting = Event::new("quitting", json!({}));
        assert_eq!(window.on(Input::Event(quitting)), Some(Order::Close));
        assert_eq!(window.on(Input::Disconnected), None);
        assert_eq!(window.on(Input::PillClicked), None);
    }

    #[test]
    fn a_recorder_that_will_not_start_says_why() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: false });
        window.done(Outcome::Running(Err("exit code 3".to_string())));
        assert_eq!(window.stopped(), Some("The recorder didn't start"));
        let detail = window.recorder.stopped().and_then(|stopped| stopped.detail.clone());
        assert_eq!(detail.as_deref(), Some("Exit code 3"));
        assert_eq!(window.on(Input::StartClicked), Some(Order::Ensure));
    }

    #[test]
    fn a_recorder_that_never_connects_is_given_up_on_and_taken_back() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        window.wait(GRACE);
        assert_eq!(window.label(), "Not recording");
        assert_eq!(window.bar().map(|bar| bar.sentence), Some("The recorder isn't answering yet."));
        window.wait(GIVE_UP - GRACE);
        assert_eq!(window.stopped(), Some("The recorder isn't answering"));
        // It was only slow.
        assert_eq!(window.connect("ready"), None);
        assert_eq!((window.stopped(), window.label().as_str()), (None, "Ready"));
    }

    #[test]
    fn a_recorder_of_another_trix_is_replaced() {
        for (version, exe) in
            [("1.6.1", r"\\?\C:\Trix\trix-daemon.exe"), ("1.6.1", MINE), ("2.0.0", ELSEWHERE)]
        {
            let mut window = Window::new();
            window.on(Input::Opened { recorder_running: true });
            let order = window.connect_to(version, Some(exe), "ready");
            assert_eq!(order, Some(Order::Replace), "{version} {exe}");
            assert_eq!(window.label(), "Starting…", "somebody else's Ready is not ours");

            // It says goodbye like any other, and that must not close this window.
            assert_eq!(window.on(Input::Event(Event::new("quitting", json!({})))), None);
            assert_eq!(window.on(Input::Disconnected), None, "expected, so no crash");
            assert_eq!(window.done(Outcome::Running(Ok(()))), None);
            assert_eq!(window.connect("idle"), Some(Order::Arm));
        }
    }

    /// Windows cannot always say where a program is, and neither can a recorder
    /// that refuses to give its status.
    #[test]
    fn what_cannot_be_known_does_not_count_against_our_own() {
        let ours = |version: Value, exe: Option<&str>| {
            let peer = Peer { pid: 7, exe: exe.map(PathBuf::from) };
            Window::new().recorder.is_ours(&json!({ "version": version }), &peer)
        };
        assert!(ours(json!("2.0.0"), None));
        assert!(ours(Value::Null, Some(MINE)));
        assert!(!ours(json!("1.6.1"), None));
        assert!(!ours(Value::Null, Some(ELSEWHERE)));
        assert!(!ours(Value::Null, None), "nothing fits");
    }

    /// Something keeps starting it. Taking turns with it forever helps nobody.
    #[test]
    fn a_recorder_that_keeps_coming_back_is_left_to_the_user() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        let stranger = |window: &mut Window| window.connect_to("1.6.1", None, "ready");
        assert_eq!(stranger(&mut window), Some(Order::Replace));
        window.on(Input::Disconnected);
        assert_eq!(stranger(&mut window), None, "the first try is still under way");
        assert_eq!(window.done(Outcome::Running(Ok(()))), Some(Order::Replace));
        window.on(Input::Disconnected);
        stranger(&mut window);
        assert_eq!(window.done(Outcome::Running(Ok(()))), None);
        assert_eq!(window.stopped(), Some("Another Trix recorder is running"));
    }

    #[test]
    fn a_recorder_that_will_not_go_is_left_to_the_user() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        window.connect_to("1.2.0", None, "ready");
        window.wait(GRACE);
        assert_eq!(
            window.bar().map(|bar| bar.sentence),
            Some("Waiting for another Trix recorder to finish.")
        );
        window.done(Outcome::StillThere("unknown command".to_string()));
        assert_eq!(window.stopped(), Some("Another Trix recorder is running"));
        // Quit by hand, as the screen asks for.
        assert_eq!(window.on(Input::Disconnected), None);
        assert_eq!(window.on(Input::StartClicked), Some(Order::Ensure));
    }

    /// The answer to a request that the recorder took with it is not news.
    #[test]
    fn a_request_that_went_unanswered_shows_no_problem_of_its_own() {
        let mut window = Window::ready();
        window.on(Input::PillClicked);
        window.done(Outcome::Unanswered);
        assert_eq!(window.label(), "Ready", "until the end of the connection is told");
        assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));
        assert_eq!((window.label().as_str(), window.bar()), ("Starting…", None));
    }

    fn never_set_up() -> Input {
        let status = json!({
            "version": "2.0.0", "state": "idle", "problem": null, "config_file_exists": false,
        });
        Input::Connected { status, peer: Peer { pid: 7, exe: Some(PathBuf::from(MINE)) } }
    }

    /// On two screens it would be the wrong one half of the time.
    #[test]
    fn nothing_is_recorded_before_the_first_run_is_over() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        assert_eq!(window.on(never_set_up()), None);
        assert!(window.recorder.is_setting_up());
        window.wait(GRACE * 2);
        assert_eq!((window.bar(), window.stopped()), (None, None));

        // A hotkey was chosen. That was saved, and the recorder crashed over it.
        assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));
        window.done(Outcome::Running(Ok(())));
        assert_eq!(window.connect("idle"), None);
        assert!(window.recorder.is_setting_up());

        assert_eq!(window.on(Input::SetUp), Some(Order::Arm));
        assert!(!window.recorder.is_setting_up());
        assert_eq!(window.label(), "Starting…");
    }

    #[test]
    fn a_first_run_that_ends_without_a_recorder_waits_for_one() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: true });
        window.on(never_set_up());
        window.on(Input::Disconnected);
        assert_eq!(window.on(Input::SetUp), None);
        window.done(Outcome::Running(Ok(())));
        assert_eq!(window.connect("idle"), Some(Order::Arm));
    }

    /// The recorder says goodbye and is gone, and none of that is trouble.
    #[test]
    fn an_update_may_take_the_recorder_away() {
        let mut window = Window::ready();
        assert_eq!(window.on(Input::Replacing(true)), None);
        assert_eq!(
            window.pill(),
            Pill { label: "Updating…".into(), tone: Tone::Quiet, click: None }
        );
        assert_eq!(window.on(Input::PillClicked), None);
        assert_eq!(window.on(Input::Event(Event::new("quitting", json!({})))), None);
        assert_eq!(window.on(Input::Disconnected), None);
        window.wait(GIVE_UP * 2);
        assert_eq!((window.bar(), window.stopped()), (None, None));
        // The new one can be there before this window is gone.
        assert_eq!(window.connect_to("2.1.0", Some(MINE), "idle"), None);
        assert_eq!(window.label(), "Updating…");
    }

    #[test]
    fn a_failed_update_leaves_everything_as_it_was() {
        let mut window = Window::ready();
        window.on(Input::Replacing(true));
        window.on(Input::Disconnected);
        assert_eq!(window.on(Input::Replacing(false)), Some(Order::Ensure));
        assert_eq!(window.on(Input::Replacing(false)), None, "nothing new");
        assert_eq!(window.label(), "Starting…");
        window.done(Outcome::Running(Ok(())));
        assert_eq!(window.connect("idle"), Some(Order::Arm));
        // That it went away was no crash. This is the first one.
        assert_eq!(window.on(Input::Disconnected), Some(Order::Ensure));

        // The update has started it again itself.
        let mut window = Window::ready();
        window.on(Input::Replacing(true));
        window.on(Input::Disconnected);
        assert_eq!(window.connect("idle"), None);
        assert_eq!(window.on(Input::Replacing(false)), Some(Order::Arm));

        // It had not touched it yet.
        let mut window = Window::ready();
        window.on(Input::Replacing(true));
        assert_eq!(window.on(Input::Replacing(false)), None);
        assert_eq!(window.label(), "Ready");
        assert_eq!(
            window.on(Input::Event(Event::new("quitting", json!({})))),
            Some(Order::Close),
            "quitting means it again"
        );
    }

    /// Its Start button would map the program that is being exchanged.
    #[test]
    fn a_stopped_recorder_cannot_be_started_during_an_update() {
        let mut window = Window::new();
        window.on(Input::Opened { recorder_running: false });
        window.done(Outcome::Running(Err("no such file".to_string())));
        assert_eq!(window.stopped(), Some("The recorder didn't start"));
        window.on(Input::Replacing(true));
        assert_eq!((window.stopped(), window.on(Input::StartClicked)), (None, None));
        assert_eq!(window.on(Input::Replacing(false)), None);
        assert_eq!(window.stopped(), Some("The recorder didn't start"));
        assert_eq!(window.on(Input::StartClicked), Some(Order::Ensure));
    }

    /// Newer recorders will say more than this window knows.
    #[test]
    fn unknown_events_and_states_change_nothing() {
        let mut window = Window::ready();
        assert_eq!(window.on(Input::Event(Event::new("something_new", json!({})))), None);
        window.report("dreaming", Value::Null);
        assert_eq!(window.label(), "Ready");
    }
}
