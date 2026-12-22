//! Finding the daemon, connecting to it, launching it, and reconnecting when
//! it goes away.
//!
//! The app is useless without the daemon and must never look broken because of
//! it: spec §4.5 says a missing daemon is an offer to start one, not an error
//! dialog. So this module always has an answer — connected, or connecting, or
//! "not running" with a button — and never a stack trace.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use trix_proto::Event;

use crate::peer::Peer;
use crate::pipe::{CALL_TIMEOUT, Connection};

/// The daemon's published socket. Byte-mode, newline-framed, ACL'd to the
/// current user (spec §4.1). Opening it takes more than a plain `File`, though
/// — see [`trix_pipe`] for why that deadlocks the app on its first command.
const PIPE_PATH: &str = r"\\.\pipe\trix-control";

/// First reconnect delay. Short enough that the app is back before the user
/// has read the "not running" panel when the daemon merely restarted.
pub(crate) const FIRST_RETRY: Duration = Duration::from_millis(400);
/// Ceiling on the reconnect delay. A daemon the user has no intention of
/// starting must not cost a syscall every frame forever, and 5 s is still
/// quick enough that starting it from the tray feels instant here.
pub(crate) const MAX_RETRY: Duration = Duration::from_secs(5);

/// How long [`Supervisor::stop`] waits for the daemon to actually leave.
///
/// Disarming releases the capture stack, and that is not instant: the Intel
/// driver stack has been measured holding on for about ten seconds after a
/// disarm. Terminating inside that window would kill a daemon that was
/// shutting down correctly, mid-mux, and cost the user the clip they had just
/// saved. Fifteen seconds clears it with margin and still bounds a wedge.
pub(crate) const SHUTDOWN_WAIT: Duration = Duration::from_secs(15);

/// How often the pipe is probed while waiting. Fast enough that the common
/// case -- an idle daemon, gone in well under a second -- does not look slow.
pub(crate) const SHUTDOWN_POLL: Duration = Duration::from_millis(250);

/// How long a recorder's name outlives its connections.
///
/// Both go when its process does, but not in the same instant, and a window
/// hears of the connection first. A name that is still there after this belongs
/// to a recorder that is running.
const NAME_LINGERS: Duration = Duration::from_millis(300);

/// How long a recorder that was just started gets to claim its name.
///
/// It does that before anything else, so a machine that needs this long is
/// barely running at all. Until then the window says "Starting…".
const START_WAIT: Duration = Duration::from_secs(10);

/// How often [`Supervisor::ensure`] looks. Every one of these is time a person
/// waits for the window to come alive.
const START_POLL: Duration = Duration::from_millis(25);

/// How long a connection has to last before it counts as one that really
/// worked.
///
/// A daemon the user restarts holds a connection for minutes or hours. A
/// connection that opens and dies again in the same breath is not a restart, it
/// is a failure that happens to get past `CreateFile` — and every one of them
/// tells the window about a connection and its end, and makes the daemon-down
/// panel flicker. Two seconds is far below any real session and far above any
/// spin.
pub(crate) const HEALTHY_SESSION: Duration = Duration::from_secs(2);

pub(crate) fn next_retry(current: Duration) -> Duration {
    (current * 2).min(MAX_RETRY)
}

/// After a connection ends: how long to wait before trying again, and what the
/// delay after *that* should be.
///
/// A connect that failed is a connection that lasted no time at all, so one rule
/// covers both. Exists as a pure function so the floor below can be tested
/// without a daemon, a socket, or a two-second sleep in the suite.
///
/// A session that ended used to reset the delay and loop with no wait at all,
/// which is right for the case it was written for — the daemon restarted, and
/// the app should be back before the user has finished reading the panel — and
/// has no floor under it whatsoever. A connect that succeeds and drops
/// immediately, forever, spun [`Supervisor::run`] at full speed: one
/// `CreateFile` and one pair of notices per iteration, with nothing slowing it
/// down and nothing logged. Backing a short session off exactly as if the
/// connect had failed closes that, and leaves the restart case untouched
/// because a restart is on the other side of [`HEALTHY_SESSION`].
pub(crate) fn after_connection(delay: Duration, lasted: Duration) -> (Duration, Duration) {
    if lasted >= HEALTHY_SESSION {
        (Duration::ZERO, FIRST_RETRY)
    } else {
        (delay, next_retry(delay))
    }
}

/// Where `trix-daemon.exe` lives, given this executable's path.
///
/// Beside us, always: spec §8 ships all three binaries in one directory, and
/// cargo puts them in one profile directory too, so the installed and the
/// development layouts need the same single rule.
pub(crate) fn daemon_path_beside(ui_exe: &Path) -> Option<PathBuf> {
    // `Path::parent` returns `Some("")` for a single-component relative path
    // like `trix-ui.exe`, not `None` — an empty parent is exactly the "no
    // parent, no guess" case the bare-filename test below requires, so it is
    // treated the same as no parent at all.
    let parent = ui_exe.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join("trix-daemon.exe"))
}

/// Whether anything owns the control pipe, which is the same as whether a
/// recorder is running.
///
/// `WaitNamedPipe` rather than `CreateFile`: it asks whether the name exists
/// without opening an instance, so probing cannot itself take the slot a
/// reconnecting supervisor wants.
///
/// Only "there is no such name" counts as no. The call also fails when every
/// instance of the pipe is taken, which is the case for a moment after each
/// connection, and a recorder with a client is about the last one to call gone.
///
/// This, and not [`Supervisor::is_connected`], is the question "is a daemon
/// running". `is_connected` answers whether *this app* is holding a socket
/// right now, which goes false for seconds at a time whenever [`Supervisor::run`]
/// is between attempts — an ordinary transient state, not a stopped daemon.
/// The pipe is bound with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so while the name
/// resolves some daemon owns it, no matter who started it or who is talking
/// to it. The updater has to get this exactly right before it renames
/// `trix-daemon.exe`.
pub fn pipe_exists() -> bool {
    name_exists(PIPE_PATH)
}

fn name_exists(pipe: &str) -> bool {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GetLastError};
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::core::HSTRING;
    let pipe = HSTRING::from(pipe);
    // 1 ms, not zero: zero means "use the server's default timeout", which is
    // whatever the daemon chose and not what is wanted here.
    unsafe { WaitNamedPipeW(&pipe, 1).as_bool() || GetLastError() != ERROR_FILE_NOT_FOUND }
}

/// Pulls the PID out of a `shutdown` reply, if it said one.
///
/// A pure function of the reply -- present, absent, present but not a number,
/// or present but too large for a `u32` -- so every one of those shapes can be
/// tested without a call, a connection, or a daemon to answer one. The
/// too-large case is not academic: `u32::try_from` failing folds a PID the
/// daemon *did* tell us into the same `None` as a reply that never had one,
/// and [`Supervisor::stop`] reports a different error for the two ("did not
/// stop, even after being closed" vs. "did not say which process it is"), so
/// getting this silently wrong changes which message the user sees.
fn pid_from_reply(reply: &Value) -> Option<u32> {
    reply.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok())
}

/// Polls `gone` until it reports the thing waited for has gone, or `budget`
/// runs out; sleeps `poll` between checks. Returns whether it went away in
/// time.
///
/// The probe is checked *before* anything else, every time through the loop:
/// an already-gone daemon returns `true` on the first call and never sleeps
/// at all, which matters because the common case -- an idle daemon that was
/// already on its way out -- must not be made to look slow. The deadline is
/// only checked after that probe has come back negative, and the loop's last
/// probe happens right at the deadline rather than up to one `poll` short of
/// it: check, then check the clock, then sleep, in that order, never the
/// reverse. That ordering is not cosmetic -- [`Supervisor::stop`] calls this
/// with [`terminate`] on the other side of a `false`, and the one property
/// the whole waiting scheme exists to guarantee is that `TerminateProcess`
/// stays unreachable until the *full* budget has actually elapsed, not until
/// a poll interval's worth of slack has been given away.
///
/// Takes the probe as a closure rather than calling [`pipe_exists`] directly
/// so `stop`'s two waits -- the honest one before `terminate`, and the
/// shorter confirmation after it -- can share this one loop instead of each
/// hand-rolling it, and so a test can drive the loop from an in-process flag
/// instead of a real named pipe.
fn wait_until_gone(budget: Duration, poll: Duration, gone: &dyn Fn() -> bool) -> bool {
    let deadline = Instant::now() + budget;
    loop {
        if gone() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(poll);
    }
}

/// Last resort for a daemon that acknowledged `shutdown` and then wedged.
fn terminate(pid: u32) -> Result<(), String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| format!("could not open the recorder process: {e}"))?;
        let result = TerminateProcess(handle, 1)
            .map_err(|e| format!("could not stop the recorder process: {e}"));
        // Closed on every path, success or failure: an error here is not worth
        // surfacing over whatever `result` already carries, and leaking the
        // handle would outlive the process it named.
        let _ = CloseHandle(handle);
        result
    }
}

/// Starts `trix-daemon.exe`, whatever else is going on. For the updater, which
/// has just put a new one in place; everyone else goes through
/// [`Supervisor::launch`].
pub(crate) fn start_recorder() -> Result<(), String> {
    RecorderProgram::beside_this_one()?.start().map(drop)
}

/// The program that records, and what makes it do that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderProgram {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl RecorderProgram {
    /// `trix-daemon.exe` in the folder of the program this runs in, which is
    /// where every 1.x has it.
    fn beside_this_one() -> Result<Self, String> {
        let exe =
            std::env::current_exe().map_err(|e| format!("could not locate trix-ui.exe: {e}"))?;
        let program =
            daemon_path_beside(&exe).ok_or("could not work out where trix-daemon.exe is")?;
        if !program.exists() {
            return Err(format!("trix-daemon.exe is not beside the app at {}", program.display()));
        }
        Ok(Self { program, args: Vec::new() })
    }

    fn start(&self) -> Result<Child, String> {
        // CREATE_NO_WINDOW: the recorder is a console-subsystem binary in a
        // debug build, so spawning it from a windowed app flashes a console on
        // screen and then hands it a window nobody asked for.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        use std::os::windows::process::CommandExt as _;
        std::process::Command::new(&self.program)
            .args(&self.args)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("could not start the Trix recorder: {e}"))
    }
}

/// Waits until there is a recorder to talk to, after `recorder` was started.
///
/// Not necessarily that one. Two programs can start a recorder in the same
/// moment; the one that comes second finds the name taken and leaves again,
/// which is no failure.
fn until_it_answers(
    recorder: &mut Child,
    budget: Duration,
    exists: &dyn Fn() -> bool,
) -> Result<(), String> {
    let deadline = Instant::now() + budget;
    loop {
        // Asked before the name: a recorder that ended because of another one
        // left that one's name behind, so it is there by now.
        let ended = recorder.try_wait().ok().flatten();
        if exists() {
            return Ok(());
        }
        if let Some(status) = ended {
            return Err(format!("the recorder ended right after it was started ({status})"));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the recorder was started but did not answer within {} seconds",
                budget.as_secs()
            ));
        }
        std::thread::sleep(START_POLL);
    }
}

/// What a window is told about the recorder, in the order it happened.
///
/// For every connection: `Connected`, its events, `Disconnected`. A connection
/// that ended before it could be announced is told as `Disconnected` alone.
#[derive(Debug, Clone)]
pub enum Notice {
    /// `status` is the recorder's answer to that, or `Null` if it could not give
    /// one.
    Connected {
        status: Value,
        peer: Peer,
    },
    Disconnected,
    /// Anything the recorder said unasked.
    Event(Event),
}

/// Owns the current connection and the thread that keeps trying to make one.
pub struct Supervisor {
    current: Mutex<Option<Arc<Connection>>>,
    /// `None` is `trix-daemon.exe` beside this program, wherever that is at the
    /// moment somebody asks for it.
    recorder: Option<RecorderProgram>,
    /// Cuts the wait between two attempts short.
    hurry: Sender<()>,
}

impl Supervisor {
    /// One that looks for nothing yet, and what makes it hurry once it does.
    fn new(recorder: Option<RecorderProgram>) -> (Self, Receiver<()>) {
        let (hurry, hurried) = channel();
        (Self { current: Mutex::new(None), recorder, hurry }, hurried)
    }

    #[cfg(test)]
    pub(crate) fn unconnected() -> Self {
        Self::new(None).0
    }

    /// Starts looking for the recorder, and keeps looking for as long as the
    /// process lives.
    ///
    /// `notify` is only ever called from one thread, so what it is told comes in
    /// order and never twice at the same time. The next notice waits until it
    /// returns.
    pub fn start(notify: impl Fn(Notice) + Send + 'static) -> Arc<Self> {
        Self::spawn(None, notify)
    }

    /// The same, for a window whose recorder is `recorder`.
    pub fn start_with(
        recorder: RecorderProgram,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Arc<Self> {
        Self::spawn(Some(recorder), notify)
    }

    fn spawn(
        recorder: Option<RecorderProgram>,
        notify: impl Fn(Notice) + Send + 'static,
    ) -> Arc<Self> {
        let (supervisor, hurried) = Self::new(recorder);
        let supervisor = Arc::new(supervisor);
        let worker = Arc::clone(&supervisor);
        // If this thread cannot start there is nothing useful left to do, but
        // there is still a window: it stays on the "not running" panel, whose
        // Start button calls `launch` directly.
        let _ = std::thread::Builder::new()
            .name("trix-daemon-supervisor".into())
            .spawn(move || worker.run(&hurried, &notify));
        supervisor
    }

    fn run(&self, hurried: &Receiver<()>, notify: &dyn Fn(Notice)) {
        let mut delay = FIRST_RETRY;
        loop {
            let lasted = match trix_pipe::open(PIPE_PATH) {
                Ok((reader, writer)) => {
                    let peer = Peer::of(&writer);
                    self.session(BufReader::new(reader), writer, peer, notify)
                }
                Err(_) => Duration::ZERO,
            };
            let (wait, next) = after_connection(delay, lasted);
            delay = next;
            if hurried.recv_timeout(wait).is_ok() {
                // One that was asked for twice is one attempt.
                while hurried.try_recv().is_ok() {}
                delay = FIRST_RETRY;
            }
        }
    }

    /// One connection, from its first `status` to its end. Returns how long it
    /// lasted.
    ///
    /// The reader thread says nothing to the window itself, it only queues. It
    /// used to report events and the end on its own, while this thread was still
    /// waiting for `status` to report the start, so a recorder that went away
    /// right then was told as "gone, connected". The window believed the second
    /// half, and ignored the real "connected" a moment later because it thought
    /// it already was.
    fn session(
        &self,
        reader: impl BufRead + Send + 'static,
        writer: impl Write + Send + 'static,
        peer: Peer,
        notify: &dyn Fn(Notice),
    ) -> Duration {
        let opened = Instant::now();
        // `None` is the end of the connection.
        let (queue, queued) = channel();
        let end = queue.clone();
        let Ok(connection) = Connection::start(
            reader,
            writer,
            move |event| {
                let _ = queue.send(Some(event));
            },
            move || {
                let _ = end.send(None);
            },
        ) else {
            return Duration::ZERO;
        };
        self.set_current(Some(Arc::clone(&connection)));

        let status = connection.call("status", Map::new(), CALL_TIMEOUT);
        // A connection that is already over has nothing left to tell but that.
        if !connection.is_closed() {
            notify(Notice::Connected { status: status.unwrap_or(Value::Null), peer });
            while let Ok(Some(event)) = queued.recv() {
                notify(Notice::Event(event));
            }
        }

        // Before the last notice, so that a window that asks `is_connected` on
        // hearing it is not told the opposite. And told for every connection,
        // announced or not: that same question may have been asked while this
        // one was open.
        self.set_current(None);
        notify(Notice::Disconnected);
        opened.elapsed()
    }

    fn set_current(&self, connection: Option<Arc<Connection>>) {
        if let Ok(mut current) = self.current.lock() {
            *current = connection;
        }
    }

    fn connection(&self) -> Option<Arc<Connection>> {
        self.current.lock().ok().and_then(|c| c.clone())
    }

    pub fn is_connected(&self) -> bool {
        self.connection().is_some_and(|c| !c.is_closed())
    }

    pub fn call(&self, cmd: &str, args: Map<String, Value>) -> Result<Value, String> {
        let connection = self.connection().ok_or("not connected to the Trix daemon")?;
        connection.call(cmd, args, CALL_TIMEOUT)
    }

    /// Starts the recorder because a person asked for it. The supervisor's own
    /// retry loop picks the socket up; this does not wait for it.
    ///
    /// Refused for the length of an install, and refused here rather than by
    /// hiding a button. An update stops the daemon before it renames
    /// `trix-daemon.exe`, and the window is told so the moment it happens -- so
    /// for those few seconds it is showing spec §4.5's "not running" panel,
    /// whose entire content is an offer to start the thing the updater just
    /// stopped. Taking that offer launches the old daemon into the gap the
    /// updater's `pipe_exists` guard just cleared, and Windows lets a running
    /// executable be renamed: the swap would report success and leave the
    /// previous build executing out of `trix-daemon.exe.old`, where the next
    /// launch's cleanup cannot delete it either.
    ///
    /// The updater puts the recorder back itself when it was the thing that
    /// stopped it and the install left a `trix-daemon.exe` fit to run. It does
    /// not always manage both -- an update that fails because the recorder will
    /// not stop puts nothing back, and neither does one whose rollback strands
    /// the daemon binary. This refusal ends with a failed install however it
    /// failed, so the offer on that panel is live again by the time the user can
    /// act on it. After one that worked there is nothing left to offer: this
    /// process is about to exit.
    pub fn launch(&self) -> Result<(), String> {
        refuse_during_an_install()?;
        self.recorder()?.start().map(drop)
    }

    /// Makes sure that a recorder is running and can be talked to, and starts
    /// one if not. The connection follows on its own, at once.
    ///
    /// Blocks while the recorder comes up, so not for a thread that draws.
    pub fn ensure(&self) -> Result<(), String> {
        refuse_during_an_install()?;
        if wait_until_gone(NAME_LINGERS, START_POLL, &|| !pipe_exists()) {
            until_it_answers(&mut self.recorder()?.start()?, START_WAIT, &pipe_exists)?;
        }
        let _ = self.hurry.send(());
        Ok(())
    }

    fn recorder(&self) -> Result<RecorderProgram, String> {
        self.recorder.clone().map_or_else(RecorderProgram::beside_this_one, Ok)
    }

    /// Asks the daemon to exit and returns only once it actually has.
    ///
    /// The daemon's disappearance is observed on the pipe rather than on a
    /// process handle: `\\.\pipe\trix-control` is bound with
    /// `FILE_FLAG_FIRST_PIPE_INSTANCE`, so while the name resolves *some*
    /// daemon owns it, and when it stops resolving the process is gone. That
    /// works whether this app started the daemon or Windows did at login,
    /// which a `Child` handle does not -- with "Start with Windows" on, the
    /// supervisor never spawned it and holds nothing to wait on.
    ///
    /// The PID from the reply is the fallback for a daemon that answered and
    /// then wedged. It is only ever used after [`SHUTDOWN_WAIT`] has elapsed,
    /// so a slow-but-honest shutdown is never the thing that gets terminated.
    pub fn stop(&self) -> Result<(), String> {
        let reply = self.call("shutdown", Map::new())?;
        let pid = pid_from_reply(&reply);

        // `pipe_exists` reports whether the pipe is still there, i.e. the
        // opposite of "gone" -- inverted here rather than changing what
        // `pipe_exists` means everywhere else it's used.
        let gone = || !pipe_exists();
        if wait_until_gone(SHUTDOWN_WAIT, SHUTDOWN_POLL, &gone) {
            return Ok(());
        }

        match pid {
            Some(pid) => {
                terminate(pid)?;
                // One more poll round: TerminateProcess is asynchronous.
                if wait_until_gone(Duration::from_secs(2), SHUTDOWN_POLL, &gone) {
                    Ok(())
                } else {
                    Err("the Trix recorder did not stop, even after being closed".into())
                }
            }
            None => {
                Err("the Trix recorder did not stop, and did not say which process it is".into())
            }
        }
    }
}

fn refuse_during_an_install() -> Result<(), String> {
    if crate::update::install_in_progress() {
        return Err("Trix is installing an update, so the recorder cannot be started right now. \
                    Try again once the update has finished."
            .to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::JoinHandle;

    use super::*;
    use crate::pipe::fake;

    const FAST: Duration = Duration::from_secs(5);

    /// One session against a fake recorder, and everything the window was told.
    struct Session {
        recorder: fake::Recorder,
        told: Receiver<(String, bool)>,
        ends: JoinHandle<Duration>,
    }

    impl Session {
        fn start() -> Self {
            let supervisor = Arc::new(Supervisor::unconnected());
            let (reader, writer, recorder) = fake::pipe();
            let (tell, told) = channel();
            let witness = Arc::clone(&supervisor);
            let notify = move |notice: Notice| {
                let text = match notice {
                    Notice::Connected { status, .. } => format!("connected {status}"),
                    Notice::Disconnected => "disconnected".to_string(),
                    Notice::Event(event) => format!("event {}", event.event),
                };
                let _ = tell.send((text, witness.is_connected()));
            };
            let peer = Peer { pid: 0, exe: None };
            let ends =
                std::thread::spawn(move || supervisor.session(reader, writer, peer, &notify));
            Self { recorder, told, ends }
        }

        /// Waits for the `status` every session begins with and returns its id.
        fn status_request(&self) -> u64 {
            let line = self.recorder.sent.recv_timeout(FAST).expect("a session asks for status");
            let request: Value = serde_json::from_str(line.trim_end()).expect("valid JSON");
            assert_eq!(request["cmd"], "status");
            request["id"].as_u64().expect("a request carries an id")
        }

        fn say(&self, line: String) {
            self.recorder.to_client.send(format!("{line}\n").into_bytes()).expect("still open");
        }

        fn next(&self) -> (String, bool) {
            self.told.recv_timeout(FAST).expect("the window should be told something")
        }

        /// The recorder exits. Returns what the window is told from here on.
        fn recorder_exits(self) -> Vec<(String, bool)> {
            drop(self.recorder);
            self.ends.join().expect("the session should end");
            self.told.iter().collect()
        }
    }

    /// Told to a window in the wrong order, this one is expensive: after
    /// "disconnected, connected" it believes it is connected, so it ignores the
    /// real "connected" that follows and keeps showing an empty library.
    #[test]
    fn a_recorder_that_goes_away_before_it_answers_is_never_announced_as_connected() {
        let session = Session::start();
        session.status_request();
        // Nor is what it said meanwhile: there is no connection it belongs to,
        // and a window reads everything again on the next one.
        session.say(r#"{"event":"armed","data":{}}"#.to_string());
        assert_eq!(session.recorder_exits(), [("disconnected".to_string(), false)]);
    }

    /// `armed` means "read the status again" to a window, and the status it
    /// reads must not be older than the event.
    #[test]
    fn an_event_that_overtakes_the_status_is_told_after_it() {
        let session = Session::start();
        let id = session.status_request();
        session.say(r#"{"event":"armed","data":{}}"#.to_string());
        session.say(format!(r#"{{"id":{id},"ok":true,"data":{{"armed":false}}}}"#));
        assert_eq!(session.next().0, r#"connected {"armed":false}"#);
        assert_eq!(session.next().0, "event armed");
        assert_eq!(session.recorder_exits(), [("disconnected".to_string(), false)]);
    }

    /// A recorder that will not say how it is doing is still a recorder.
    #[test]
    fn a_refused_status_still_counts_as_connected() {
        let session = Session::start();
        let id = session.status_request();
        session.say(format!(r#"{{"id":{id},"ok":false,"error":"busy"}}"#));
        assert_eq!(session.next(), ("connected null".to_string(), true));
        assert_eq!(session.recorder_exits(), [("disconnected".to_string(), false)]);
    }

    #[test]
    fn the_daemon_is_looked_for_beside_this_exe() {
        let ui = Path::new(r"C:\Program Files\Trix\trix-ui.exe");
        assert_eq!(
            daemon_path_beside(ui),
            Some(PathBuf::from(r"C:\Program Files\Trix\trix-daemon.exe")),
            "installed layout: spec §8 puts all three binaries in one directory"
        );

        let dev = Path::new(r"C:\src\trix\target\debug\trix-ui.exe");
        assert_eq!(
            daemon_path_beside(dev),
            Some(PathBuf::from(r"C:\src\trix\target\debug\trix-daemon.exe")),
            "cargo puts both binaries in the same profile directory, so dev needs no special case"
        );

        assert_eq!(daemon_path_beside(Path::new("trix-ui.exe")), None, "no parent, no guess");
    }

    /// Backoff exists so a daemon the user never intends to start does not
    /// cost a reconnect attempt every frame, and so one that is restarting is
    /// picked up quickly rather than after a fixed long wait.
    #[test]
    fn backoff_grows_from_prompt_to_patient_and_stops_there() {
        let mut delay = FIRST_RETRY;
        let mut seen = vec![delay];
        for _ in 0..8 {
            delay = next_retry(delay);
            seen.push(delay);
        }
        assert_eq!(seen[0], Duration::from_millis(400), "the first retry is quick");
        assert!(seen[1] > seen[0] && seen[2] > seen[1], "it must actually back off");
        assert!(seen.iter().all(|d| *d <= MAX_RETRY), "and it must never exceed the cap: {seen:?}");
        assert_eq!(*seen.last().expect("non-empty"), MAX_RETRY, "it settles at the cap");
    }

    /// A daemon that was actually being used and then went away is the case the
    /// short first retry was written for: no wait at all before the next
    /// attempt, and the delay back down to its quickest.
    #[test]
    fn a_real_session_that_ends_is_retried_immediately() {
        let (wait, next) = after_connection(MAX_RETRY, HEALTHY_SESSION);
        assert_eq!(wait, Duration::ZERO, "a restart must not be made to wait");
        assert_eq!(next, FIRST_RETRY, "and the backoff earned before it is forgotten");
    }

    /// The floor. A socket that opens and dies again immediately is not a
    /// restart, and without this it cost a `CreateFile` plus a
    /// `trix-disconnected`/`trix-connected` pair per iteration for as long as
    /// it kept happening — a spinning core and a daemon-down panel strobing at
    /// whatever rate the loop managed.
    #[test]
    fn a_connection_that_dies_instantly_cannot_spin_the_loop() {
        let instant = Duration::from_millis(1);
        let mut delay = FIRST_RETRY;
        let mut total = Duration::ZERO;
        for _ in 0..20 {
            let (wait, next) = after_connection(delay, instant);
            assert!(wait > Duration::ZERO, "every failed-fast connection must cost a wait");
            total += wait;
            delay = next;
        }
        assert_eq!(delay, MAX_RETRY, "and it must back off to the cap like a failed connect");
        assert!(
            total > Duration::from_secs(20),
            "20 instant drops should take a minute or so, not a millisecond: {total:?}"
        );
    }

    /// The wait is bounded because a wedged daemon must not be able to hang the
    /// update forever, and generous because disarming releases the capture stack:
    /// the Intel driver stack has been measured taking about ten seconds to let
    /// go. A budget under that would terminate a daemon that was shutting down
    /// correctly, mid-mux, costing the user the clip they just saved.
    #[test]
    fn the_shutdown_budget_outlasts_a_slow_driver_release() {
        assert!(
            SHUTDOWN_WAIT >= Duration::from_secs(12),
            "the capture stack can take ~10 s to release; {SHUTDOWN_WAIT:?} would kill an honest shutdown"
        );
        assert!(
            SHUTDOWN_WAIT <= Duration::from_secs(30),
            "a user watching a progress bar will not wait {SHUTDOWN_WAIT:?} for a hung daemon"
        );
        assert!(
            SHUTDOWN_POLL < Duration::from_secs(1),
            "the poll decides how quickly a fast shutdown is noticed"
        );
    }

    /// Already gone before the first check: the common case, an idle daemon
    /// that had already let go of the pipe by the time `stop` got around to
    /// looking. Must come back on the very first probe and must not sleep at
    /// all — a real `SHUTDOWN_POLL` is 250 ms, and paying even one of those on
    /// a daemon that was never there to wait for is exactly the "does not
    /// look slow" property the module doc for `SHUTDOWN_POLL` promises.
    #[test]
    fn already_gone_returns_immediately_without_sleeping() {
        let calls = AtomicUsize::new(0);
        let probe = || {
            calls.fetch_add(1, Ordering::SeqCst);
            true
        };
        let started = Instant::now();
        let result = wait_until_gone(Duration::from_secs(10), Duration::from_millis(500), &probe);
        let elapsed = started.elapsed();
        assert!(result, "an already-gone probe must report gone");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "must return on the first probe, not loop");
        assert!(
            elapsed < Duration::from_millis(100),
            "must not have slept even once: {elapsed:?} elapsed against a 500 ms poll"
        );
    }

    /// Gone after a few polls: the probe starts negative and flips true partway
    /// through the budget. Must notice on the poll where it flips rather than
    /// riding out the whole budget regardless.
    #[test]
    fn gone_after_a_few_polls_returns_true_before_the_budget_elapses() {
        let calls = AtomicUsize::new(0);
        let probe = || calls.fetch_add(1, Ordering::SeqCst) + 1 >= 3;
        let budget = Duration::from_millis(500);
        let started = Instant::now();
        let result = wait_until_gone(budget, Duration::from_millis(10), &probe);
        let elapsed = started.elapsed();
        assert!(result, "a probe that eventually reports gone must return true");
        assert_eq!(calls.load(Ordering::SeqCst), 3, "must stop probing the moment it flips");
        assert!(
            elapsed < budget,
            "must return well before the full budget when the daemon left partway through: \
             {elapsed:?} against a {budget:?} budget"
        );
    }

    /// Never gone: the probe that models a wedged daemon. Must return `false`,
    /// and must not do so before the budget has actually elapsed — this is the
    /// property [`Supervisor::stop`] leans on to keep `terminate` unreachable
    /// until the honest wait has fully run out.
    #[test]
    fn never_gone_returns_false_only_after_the_budget_elapses() {
        let calls = AtomicUsize::new(0);
        let probe = || {
            calls.fetch_add(1, Ordering::SeqCst);
            false
        };
        let budget = Duration::from_millis(80);
        let started = Instant::now();
        let result = wait_until_gone(budget, Duration::from_millis(10), &probe);
        let elapsed = started.elapsed();
        assert!(!result, "a probe that never reports gone must return false");
        assert!(
            elapsed >= budget,
            "must not give up before the budget elapses: {elapsed:?} against a {budget:?} budget"
        );
        assert!(
            calls.load(Ordering::SeqCst) > 1,
            "must have actually polled more than once, not just checked once and slept out the clock"
        );
    }

    /// A process that ends at once, or stays for a while.
    fn program(line: &str) -> Child {
        let args = ["/c", line].map(String::from).to_vec();
        RecorderProgram { program: PathBuf::from("cmd.exe"), args }.start().expect("cmd.exe")
    }

    /// The reason is worth telling: without it a recorder that cannot start
    /// looks the same as one that is slow.
    #[test]
    fn a_recorder_that_ends_at_once_is_reported_with_its_exit_code() {
        let error = until_it_answers(&mut program("exit 3"), FAST, &|| false).unwrap_err();
        assert!(error.contains('3'), "{error}");
    }

    #[test]
    fn a_recorder_that_never_answers_is_given_up_on() {
        let mut silent = program("ping -n 30 127.0.0.1 >nul");
        let error = until_it_answers(&mut silent, Duration::ZERO, &|| false).unwrap_err();
        assert!(error.contains("did not answer"), "{error}");
        let _ = silent.kill();
    }

    #[test]
    fn a_recorder_is_waited_for_until_it_answers() {
        let mut recorder = program("ping -n 30 127.0.0.1 >nul");
        let looks = AtomicUsize::new(0);
        let exists = || looks.fetch_add(1, Ordering::SeqCst) == 2;
        assert_eq!(until_it_answers(&mut recorder, FAST, &exists), Ok(()));
        let _ = recorder.kill();
    }

    /// Two programs start a recorder at once, one of the two leaves because the
    /// name is taken, and neither program has anything to report.
    #[test]
    fn a_recorder_that_finds_another_one_is_no_failure() {
        let mut second = program("exit 1");
        second.wait().expect("it ends");
        assert_eq!(until_it_answers(&mut second, FAST, &|| true), Ok(()));
    }

    #[test]
    fn pid_from_reply_reads_a_well_formed_reply() {
        let reply = serde_json::json!({"pid": 4242});
        assert_eq!(pid_from_reply(&reply), Some(4242));
    }

    #[test]
    fn pid_from_reply_is_none_without_a_pid_key() {
        let reply = serde_json::json!({"status": "bye"});
        assert_eq!(pid_from_reply(&reply), None, "no pid key, no PID to fall back on");
    }

    #[test]
    fn pid_from_reply_is_none_when_pid_is_not_a_number() {
        let reply = serde_json::json!({"pid": "4242"});
        assert_eq!(pid_from_reply(&reply), None, "a string is not a PID, however numeric-looking");
    }

    /// A `pid` too large for `u32` must fold to `None`, the same as a reply
    /// that never had one -- silently losing this would leave `stop` treating
    /// "the daemon told us its PID" as "we can terminate it" when the value
    /// cannot actually be used with `OpenProcess`.
    #[test]
    fn pid_from_reply_is_none_when_pid_overflows_u32() {
        let reply = serde_json::json!({"pid": u64::from(u32::MAX) + 1});
        assert_eq!(pid_from_reply(&reply), None, "must not silently truncate an oversized PID");
    }
}
