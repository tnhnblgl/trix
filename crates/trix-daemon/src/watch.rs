//! The thread that notices when a recording has stopped.
//!
//! An engine that loses its screen for good ends its own thread and tells
//! nobody. Until 2.0 nobody asked either: `status` and the tray went on saying
//! "armed" over a recording that was gone. So somebody looks, once a second,
//! and [`Daemon::watch`] does the rest.

use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{Context as _, Result};

use crate::state::Daemon;

/// Often enough that a loss shows within a second of the grace period ending,
/// and one short wake-up a second costs nothing a game could feel.
pub const WATCH_POLL: Duration = Duration::from_secs(1);

/// Runs for the life of the process, like the stats thread, and like it holds
/// only a `Weak`, so a test's thread ends with the test's daemon.
pub fn spawn_watch_thread(daemon: &Arc<Daemon>, poll: Duration) -> Result<()> {
    let daemon: Weak<Daemon> = Arc::downgrade(daemon);
    std::thread::Builder::new()
        .name("trix-watch".into())
        .spawn(move || {
            loop {
                std::thread::sleep(poll);
                let Some(daemon) = daemon.upgrade() else { return };
                daemon.watch();
            }
        })
        .context("failed to spawn the watch thread")?;
    Ok(())
}

/// How the daemon behaves when recordings fail and when games come and go, on
/// fake ones: a real recording needs a screen, an encoder and the only recording
/// slot there is.
#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, sync_channel};
    use std::time::Instant;

    use anyhow::{anyhow, bail};
    use serde_json::{Map, Value, json};
    use trix_core::{blocked::Blocked, config::Config, engine::EngineCommand};
    use trix_proto::{Event, Reason, RecorderState, Request, Response};

    use super::*;
    use crate::games::fake::{Program, game};
    use crate::pipe::{self, ClientHandler as _};
    use crate::recorder::{FIRST_RETRY, GRACE, SETTLE, Session, fake};

    const A_DAY: Duration = Duration::from_secs(24 * 3600);

    /// A daemon with a config file and a clips folder of its own, whose
    /// recordings come from a closure that is told how many came before. Each
    /// knows the settings it was opened with, as a real one does.
    struct Rig {
        daemon: Arc<Daemon>,
        opened: Arc<AtomicUsize>,
        /// The settings the newest recording was asked for with.
        with: Arc<Mutex<Config>>,
        front: Arc<Mutex<Option<Program>>>,
        /// How often anybody asked who is in front.
        looks: Arc<AtomicUsize>,
        events: Receiver<String>,
        dir: PathBuf,
    }

    impl Rig {
        fn new(
            name: &str,
            open: impl Fn(usize, &Config) -> Result<Session> + Send + Sync + 'static,
        ) -> Self {
            let dir =
                std::env::temp_dir().join(format!("trix-watch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch directory");
            let config = Config {
                clip_dir: dir.join("clips").to_string_lossy().into_owned(),
                ..Config::default()
            };
            let opened = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&opened);
            let with = Arc::new(Mutex::new(Config::default()));
            let newest = Arc::clone(&with);
            let front = Arc::new(Mutex::new(None::<Program>));
            let program = Arc::clone(&front);
            let looks = Arc::new(AtomicUsize::new(0));
            let look = Arc::clone(&looks);
            let daemon = Daemon::new_at(config, Some(dir.join("config.toml")))
                .with_open(move |config, _gains| {
                    *newest.lock().unwrap() = config.clone();
                    let session = open(count.fetch_add(1, Ordering::SeqCst), &config)?;
                    Ok(session.opened_with(config))
                })
                .with_front(move || {
                    look.fetch_add(1, Ordering::SeqCst);
                    program.lock().unwrap().as_ref().and_then(Program::in_front)
                });
            let (tx, events) = sync_channel(64);
            daemon.clients.register(tx);
            Self { daemon: Arc::new(daemon), opened, with, front, looks, events, dir }
        }

        fn opened(&self) -> usize {
            self.opened.load(Ordering::SeqCst)
        }

        fn state(&self) -> RecorderState {
            self.daemon.status().report.state
        }

        fn reason(&self) -> Option<Reason> {
            self.daemon.status().report.problem.map(|problem| problem.reason)
        }

        /// Changes one setting the way a client does, asking for it to count
        /// or not.
        fn set(&self, key: &str, value: impl Into<Value>, restart: bool) {
            let mut args = Map::new();
            args.insert(
                "values".to_string(),
                Value::Object(Map::from_iter([(key.to_string(), value.into())])),
            );
            args.insert("restart".to_string(), Value::Bool(restart));
            let request = Request { id: 1, cmd: "config.set".to_string(), args };
            let answer = self.daemon.dispatch(1, &request);
            assert!(answer.ok, "{key} was refused: {:?}", answer.error);
        }

        /// Puts a game on the list the way a client does.
        fn list(&self, exe: &str, name: &str, settings: Value) {
            let game = serde_json::to_value(game(exe, name, settings)).unwrap();
            let args = Map::from_iter([("game".to_string(), game)]);
            let request = Request { id: 1, cmd: "games.set".to_string(), args };
            let answer = self.daemon.dispatch(1, &request);
            assert!(answer.ok, "{name} was refused: {:?}", answer.error);
        }

        /// Brings `program` to the front, or the desktop.
        fn front<'a>(&self, program: impl Into<Option<&'a Program>>) {
            *self.front.lock().unwrap() = program.into().cloned();
        }

        /// Looks in at `now` and again when the settings have settled.
        fn settle(&self, now: Instant) {
            self.daemon.watch_at(now);
            self.daemon.watch_at(now + SETTLE);
        }

        fn with(&self) -> Config {
            self.with.lock().unwrap().clone()
        }

        fn playing(&self) -> Option<String> {
            self.daemon.status().report.game
        }

        /// The events since the last call, `state_changed` with its state and
        /// the game, if there is one.
        fn events(&self) -> Vec<String> {
            let name = |line: String| {
                let event: Event = serde_json::from_str(line.trim_end()).expect("an event");
                let told = |key| event.data.get(key).and_then(Value::as_str);
                match (told("state"), told("game")) {
                    (Some(state), None) if event.event == "state_changed" => format!("-> {state}"),
                    (Some(state), Some(game)) if event.event == "state_changed" => {
                        format!("-> {state} · {game}")
                    }
                    _ => event.event,
                }
            };
            self.events.try_iter().map(name).collect()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn healthy() -> Result<Session> {
        Ok(fake::session(&fake::Status::default(), fake::healthy))
    }

    /// Starting and stopping take seconds. What a window asks for meanwhile, on
    /// the one connection it has, must not wait for that: a window that has just
    /// opened would stay empty for so long.
    #[test]
    fn a_window_can_ask_for_other_things_while_a_recording_starts_or_stops() {
        const SOON: Duration = Duration::from_secs(2);
        // The recorder stands still in the middle of it until it may go on.
        let (arrived, busy) = sync_channel(8);
        let (go_on, gate) = sync_channel::<()>(0);
        let gate = Arc::new(Mutex::new(gate));
        let stand_still = move || {
            let _ = arrived.send(());
            let _ = gate.lock().unwrap().recv();
        };
        let rig = Rig::new("window", move |_, _| {
            stand_still();
            let stand_still = stand_still.clone();
            Ok(fake::session(&fake::Status::default(), move |commands| {
                fake::healthy(commands)?;
                stand_still();
                Ok(())
            }))
        });

        let name = format!(r"\\.\pipe\trix-watch-window-{}", std::process::id());
        let (at, served) = (name.clone(), Arc::clone(&rig.daemon));
        std::thread::spawn(move || pipe::serve_at(&at, served));
        let started = Instant::now();
        let (hears, mut asks) = loop {
            match trix_pipe::open(&name) {
                Ok(connected) => break connected,
                Err(error) => assert!(started.elapsed() < SOON, "nobody listens: {error}"),
            }
        };
        let (line, lines) = sync_channel(64);
        std::thread::spawn(move || {
            let heard = BufReader::new(hears).lines().map_while(Result::ok);
            heard.for_each(|text| drop(line.send(text)));
        });
        let mut ask = |id: u64, cmd: &str| {
            writeln!(asks, r#"{{"id":{id},"cmd":"{cmd}"}}"#).expect("still connected");
        };
        // The next answer and the state in it, if it has one. Events are skipped.
        let answer = || loop {
            let line = lines.recv_timeout(SOON).expect("an answer");
            if let Ok(answer) = serde_json::from_str::<Response>(&line) {
                let data = answer.data.unwrap_or_default();
                break (answer.id, data["state"].as_str().map(str::to_string));
            }
        };
        let said = |id: u64, state: &str| (id, Some(state.to_string()));

        ask(1, "arm");
        busy.recv_timeout(SOON).expect("it starts");
        ask(2, "status");
        ask(3, "library.list");
        ask(4, "audio.input_level");
        assert_eq!([answer(), answer(), answer()], [said(2, "idle"), (3, None), (4, None)]);
        go_on.send(()).expect("it waits");
        assert_eq!(answer(), said(1, "ready"));

        ask(5, "disarm");
        busy.recv_timeout(SOON).expect("it stops");
        ask(6, "status");
        assert_eq!(answer(), said(6, "ready"), "what everybody has been told so far");
        go_on.send(()).expect("it waits");
        assert_eq!(answer(), (5, None));
        ask(7, "status");
        assert_eq!(answer(), said(7, "paused"));

        // Two that take long are done in the order they were asked for.
        ask(8, "arm");
        ask(9, "disarm");
        for _ in 0..2 {
            busy.recv_timeout(SOON).expect("it starts, then it stops");
            go_on.send(()).expect("it waits");
        }
        assert_eq!([answer(), answer()], [said(8, "ready"), (9, None)]);
    }

    /// The bug this module exists for: the engine was dead, and everything went
    /// on saying "armed".
    #[test]
    fn a_dead_engine_is_noticed_and_replaced() {
        let rig = Rig::new("dead", |n, _| match n {
            0 => Ok(fake::ended(Err(anyhow!("the display went away")))),
            _ => healthy(),
        });
        rig.daemon.arm().expect("the engine started, so arming worked");
        assert_eq!(rig.events(), ["armed", "-> ready"]);

        let noticed = Instant::now();
        rig.daemon.watch_at(noticed);
        let status = rig.daemon.status();
        assert!(!status.armed(), "nothing is being recorded");
        assert_eq!(status.report.state, RecorderState::NotRecording);
        assert_eq!(rig.events(), ["disarmed", "-> not_recording"]);
        let clip = rig.daemon.clip().expect_err("there is no footage");
        assert_eq!(clip.to_string(), "not recording: the display went away");

        rig.daemon.watch_at(noticed + FIRST_RETRY - Duration::from_millis(1));
        assert_eq!(rig.opened(), 1, "not yet");
        rig.daemon.watch_at(noticed + FIRST_RETRY);
        assert!(rig.daemon.status().armed(), "recording again, and nobody had to ask");
        assert_eq!(rig.events(), ["armed", "-> ready"]);
    }

    /// A clip request can come in before the next look.
    #[test]
    fn a_clip_from_an_engine_that_just_died_is_told_why() {
        let rig = Rig::new("clip", |_, _| Ok(fake::ended(Err(anyhow!("the display went away")))));
        rig.daemon.arm().unwrap();
        for error in [rig.daemon.clip().unwrap_err(), rig.daemon.screenshot().unwrap_err()] {
            assert_eq!(error.to_string(), "not recording: the display went away");
        }
    }

    #[test]
    fn a_short_gap_stays_hidden_and_a_long_one_shows() {
        let status = fake::Status::default();
        let engine = Arc::clone(&status);
        let rig = Rig::new("gap", move |_, _| Ok(fake::session(&engine, fake::healthy)));
        rig.daemon.arm().unwrap();
        rig.events();

        let lost = Instant::now();
        fake::lose_screen(&status, lost);
        rig.daemon.watch_at(lost + GRACE - Duration::from_millis(1));
        assert!(rig.events().is_empty(), "a game changing the resolution is not news");

        rig.daemon.watch_at(lost + GRACE);
        assert_eq!(rig.events(), ["disarmed", "-> not_recording"]);
        status.lock().unwrap().interruption = None;
        rig.daemon.watch_at(lost + GRACE);
        assert_eq!(rig.events(), ["armed", "-> ready"], "the engine repaired it by itself");
        assert_eq!(rig.opened(), 1);
    }

    #[test]
    fn a_failed_start_explains_itself_and_is_tried_again() {
        let rig = Rig::new("busy", |n, _| match n {
            0 => Err(Blocked::Busy.into()),
            _ => healthy(),
        });
        let error = rig.daemon.arm().err().expect("somebody else is recording").to_string();
        assert!(error.contains("already running"), "{error}");
        assert_eq!(rig.reason(), Some(Reason::Busy));
        assert_eq!(rig.events(), ["-> not_recording"], "it was never armed, so never disarmed");

        rig.daemon.watch_at(Instant::now() + FIRST_RETRY);
        assert_eq!(rig.state(), RecorderState::Ready);
    }

    #[test]
    fn a_pause_is_final() {
        let rig = Rig::new("pause", |_, _| Err(Blocked::Busy.into()));
        rig.daemon.arm().err().expect("somebody else is recording");
        assert!(rig.daemon.disarm().unwrap(), "the attempts were something to stop");
        assert_eq!(rig.events(), ["-> not_recording", "-> paused"]);

        rig.daemon.watch_at(Instant::now() + A_DAY);
        assert_eq!(rig.state(), RecorderState::Paused);
        assert_eq!(rig.opened(), 1);
        assert!(rig.events().is_empty());
    }

    /// The user picks a monitor that exists. Waiting out a minute before
    /// believing it would look like the setting did nothing.
    #[test]
    fn a_changed_setting_is_tried_at_once() {
        let rig = Rig::new("setting", |_, config| match config.monitor_index {
            0 => healthy(),
            index => Err(Blocked::Monitor { index, detail: "not there".into() }.into()),
        });
        let set = |index: u32| {
            let mut values = Map::new();
            values.insert("monitor_index".to_string(), Value::from(index));
            rig.daemon.set_config(&values).expect("monitor_index is a setting");
        };
        set(7);
        rig.daemon.arm().err().expect("there is no such monitor");
        assert_eq!(rig.reason(), Some(Reason::Monitor));

        set(0);
        rig.daemon.watch_at(Instant::now());
        assert_eq!(rig.state(), RecorderState::Ready);
    }

    /// Five clicks on a button are one change, and the user hears of it once.
    #[test]
    fn a_running_recording_restarts_once_the_settings_are_left_alone() {
        let seen = Arc::new(AtomicUsize::new(0));
        let fps = Arc::clone(&seen);
        let rig = Rig::new("restart", move |_, config| {
            fps.store(config.fps as usize, Ordering::SeqCst);
            healthy()
        });
        rig.daemon.arm().unwrap();
        rig.events();

        let start = Instant::now();
        rig.set("fps", 90, true);
        rig.daemon.watch_at(start);
        rig.set("fps", 120, true);
        rig.daemon.watch_at(start + SETTLE);
        assert_eq!(rig.opened(), 1, "the user is still at it");
        assert_eq!(rig.events(), ["config_changed", "config_changed"]);

        rig.daemon.watch_at(start + SETTLE * 2);
        assert_eq!((rig.opened(), seen.load(Ordering::SeqCst)), (2, 120));
        assert_eq!(rig.events(), ["restarted"], "it was never paused, so nobody hears so");
        assert!(rig.daemon.status().armed());

        rig.daemon.watch_at(start + A_DAY);
        assert_eq!(rig.opened(), 2, "once is enough");
    }

    /// Each restart empties the buffer. None of these is worth that.
    #[test]
    fn a_change_that_makes_no_difference_restarts_nothing() {
        let rig = Rig::new("no-difference", |_, _| healthy());
        rig.daemon.arm().unwrap();
        let start = Instant::now();
        let after = |seconds: u32| {
            rig.daemon.watch_at(start + SETTLE * seconds);
            rig.daemon.watch_at(start + SETTLE * (seconds + 1));
        };

        rig.set("replay_seconds", 60, true);
        rig.daemon.watch_at(start);
        rig.set("replay_seconds", 15, true);
        after(1);
        assert_eq!(rig.opened(), 1, "it was put back in time");

        rig.set("system_volume", 40, true);
        rig.set("clip_sound", false, true);
        after(3);
        assert_eq!(rig.opened(), 1, "these apply at once");

        rig.set("fps", 30, false);
        after(5);
        assert_eq!(rig.opened(), 1, "nobody asked for it");
        rig.set("clip_sound", true, true);
        after(7);
        assert_eq!(rig.opened(), 1, "nor does the sound switch ask for the frame rate");

        rig.set("system_volume", 0, true);
        after(9);
        assert_eq!(rig.opened(), 2, "silence is a stream that is never opened");
    }

    /// The state is what the user made it. A setting is no reason to record.
    #[test]
    fn a_paused_or_idle_recorder_is_not_started_by_a_setting() {
        let rig = Rig::new("paused-setting", |_, _| healthy());
        rig.set("fps", 30, true);
        rig.daemon.watch_at(Instant::now() + A_DAY);
        assert_eq!((rig.state(), rig.opened()), (RecorderState::Idle, 0));

        rig.daemon.arm().unwrap();
        rig.set("fps", 60, true);
        rig.daemon.watch_at(Instant::now());
        rig.daemon.disarm().unwrap();
        rig.daemon.watch_at(Instant::now() + A_DAY);
        assert_eq!((rig.state(), rig.opened()), (RecorderState::Paused, 1));
        assert!(!rig.events().contains(&"restarted".to_string()));
    }

    /// The new settings may be ones the hardware cannot do.
    #[test]
    fn a_restart_that_fails_says_so_and_is_repaired() {
        let rig = Rig::new("bad-setting", |n, _| match n {
            1 => Err(anyhow!("the encoder refused 480 frames a second")),
            _ => healthy(),
        });
        rig.daemon.arm().unwrap();
        rig.events();
        rig.set("fps", 480, true);
        rig.events();

        let start = Instant::now();
        rig.daemon.watch_at(start);
        rig.daemon.watch_at(start + SETTLE);
        assert_eq!(rig.events(), ["disarmed", "-> not_recording"]);

        rig.set("fps", 60, true);
        rig.daemon.watch_at(start + SETTLE * 2);
        assert_eq!(rig.events(), ["config_changed", "armed", "-> ready"]);
    }

    /// Checked before anything is opened, because it is the one failure that
    /// would otherwise show only when the first clip is lost.
    #[test]
    fn an_unusable_clips_folder_is_named() {
        let rig = Rig::new("folder", |_, _| healthy());
        let clips = rig.dir.join("clips");
        let _ = std::fs::remove_dir_all(&clips);
        std::fs::write(&clips, b"a file where the folder should be").unwrap();

        let error = format!("{:#}", rig.daemon.arm().err().expect("clips cannot be saved"));
        assert!(error.starts_with("cannot arm: could not create clip directory"), "{error}");
        assert_eq!(rig.reason(), Some(Reason::ClipDir));
        assert_eq!(rig.opened(), 0);

        std::fs::remove_file(&clips).unwrap();
        rig.daemon.watch_at(Instant::now() + FIRST_RETRY);
        assert_eq!(rig.state(), RecorderState::Ready);
    }

    #[test]
    fn arming_twice_starts_one_recording_and_says_so_once() {
        let rig = Rig::new("twice", |_, _| healthy());
        assert!(rig.daemon.arm().unwrap().status.armed());
        assert!(rig.daemon.arm().unwrap().status.armed());
        assert_eq!(rig.opened(), 1);
        assert_eq!(rig.events(), ["armed", "-> ready"]);
    }

    /// What a list of games is for.
    #[test]
    fn a_game_is_recorded_with_its_own_settings_until_after_its_end() {
        let rig = Rig::new("game", |_, _| healthy());
        rig.set("fps", 60, false);
        rig.list("cs2.exe", "Counter-Strike 2", json!({"fps": 120, "replay_seconds": 20}));
        rig.daemon.arm().unwrap();
        rig.events();
        let start = Instant::now();
        let (cs, browser) = (Program::new("cs2.exe"), Program::new("browser.exe"));
        rig.front(&browser);
        rig.settle(start);
        assert_eq!((rig.opened(), rig.with().fps), (1, 60));

        rig.front(&cs);
        rig.daemon.watch_at(start);
        assert_eq!(rig.events(), ["-> ready · Counter-Strike 2"], "the window can say so at once");
        rig.daemon.watch_at(start + SETTLE);
        assert_eq!((rig.opened(), rig.with().fps, rig.with().replay_seconds), (2, 120, 20));
        assert_eq!(rig.daemon.status().ring_seconds_total, 0, "the engine says how much it holds");
        assert!(rig.events().is_empty(), "nobody changed a setting, so nobody is told of one");

        rig.front(&browser);
        rig.settle(start + A_DAY);
        rig.front(&cs);
        rig.settle(start + A_DAY);
        assert_eq!(rig.opened(), 2, "looking at something else in between changes nothing");

        // The buffer still holds the end of the game for 20 seconds.
        cs.end();
        rig.front(&browser);
        let end = start + A_DAY * 2;
        for passed in [0, 1, 19] {
            rig.daemon.watch_at(end + Duration::from_secs(passed));
        }
        assert_eq!((rig.opened(), rig.playing().as_deref()), (2, Some("Counter-Strike 2")));
        rig.settle(end + Duration::from_secs(20));
        assert_eq!((rig.opened(), rig.with().fps, rig.playing()), (3, 60, None));
        assert_eq!(rig.events(), ["-> ready"]);
    }

    /// The buffer is emptied for every new recording. A name is not worth that,
    /// and neither are values that are the usual ones.
    #[test]
    fn a_game_that_makes_no_difference_restarts_nothing() {
        let rig = Rig::new("name-only", |_, _| healthy());
        rig.set("fps", 60, false);
        rig.list("a.exe", "Only a name", json!({}));
        rig.list("b.exe", "The usual", json!({"fps": 60, "mic_volume": 40}));
        rig.daemon.arm().unwrap();
        // Another client has left this waiting. No game may bring it on.
        rig.set("replay_seconds", 60, false);
        let now = Instant::now();
        for (exe, name) in [("a.exe", "Only a name"), ("b.exe", "The usual")] {
            let program = Program::new(exe);
            rig.front(&program);
            rig.settle(now);
            assert_eq!(rig.playing().as_deref(), Some(name));
            program.end();
            rig.front(None);
            rig.settle(now);
            rig.settle(now + A_DAY);
            assert_eq!(rig.playing(), None);
        }
        assert_eq!(rig.opened(), 1);
    }

    #[test]
    fn the_levels_of_a_game_count_at_once_and_only_for_it() {
        let rig = Rig::new("levels", |_, _| healthy());
        rig.set("system_volume", 80, false);
        rig.set("mic_volume", 100, false);
        rig.list("a.exe", "Loud", json!({"mic_volume": 140}));
        rig.list("b.exe", "Silent", json!({"mic_volume": 0}));
        rig.daemon.arm().unwrap();
        let levels = || (rig.daemon.gains.system_percent(), rig.daemon.gains.mic_percent());
        let now = Instant::now();
        let (loud, silent) = (Program::new("a.exe"), Program::new("b.exe"));

        rig.front(&loud);
        rig.settle(now);
        assert_eq!((levels(), rig.opened()), ((80, 140), 1));
        // A usual level that is changed meanwhile must not reach the game.
        rig.set("mic_volume", 50, true);
        rig.set("system_volume", 70, true);
        rig.settle(now);
        assert_eq!((levels(), rig.opened()), ((70, 140), 1));

        // Silence is a microphone that is never opened.
        rig.front(&silent);
        rig.settle(now);
        assert_eq!((levels(), rig.opened(), rig.with().mic_volume), ((70, 0), 2, 0));

        silent.end();
        rig.front(None);
        rig.settle(now);
        rig.settle(now + A_DAY);
        assert_eq!((levels(), rig.opened()), ((70, 50), 3));
    }

    /// Somebody turns a knob on the game's page and wants it to count, and to
    /// know why their last seconds are gone.
    #[test]
    fn a_change_to_the_game_being_played_counts_like_any_setting() {
        let rig = Rig::new("knob", |_, _| healthy());
        rig.list("cs2.exe", "CS", json!({"fps": 120}));
        rig.list("hades2.exe", "Hades II", json!({}));
        rig.daemon.arm().unwrap();
        let now = Instant::now();
        rig.front(&Program::new("cs2.exe"));
        rig.settle(now);
        rig.events();

        rig.list("cs2.exe", "CS", json!({"fps": 90}));
        rig.settle(now);
        assert_eq!((rig.opened(), rig.with().fps), (3, 90));
        assert_eq!(rig.events(), ["games_changed", "restarted"]);

        rig.list("hades2.exe", "Hades II", json!({"fps": 30}));
        rig.list("cs2.exe", "Counter-Strike 2", json!({"fps": 90}));
        rig.settle(now);
        assert_eq!(rig.opened(), 3, "another game, and another name");
        assert_eq!(rig.events(), ["games_changed", "games_changed", "-> ready · Counter-Strike 2"]);

        // Off the list it is recorded like everything else, whatever is in front.
        let args = Map::from_iter([("exe".to_string(), json!("CS2.exe"))]);
        let remove = Request { id: 1, cmd: "games.remove".to_string(), args };
        assert!(rig.daemon.dispatch(1, &remove).ok);
        rig.settle(now);
        assert_eq!((rig.opened(), rig.with().fps), (4, Config::default().fps));
        assert_eq!(rig.events(), ["games_changed", "-> ready", "restarted"]);
    }

    #[test]
    fn a_usual_setting_the_game_has_its_own_of_waits_for_the_games_end() {
        let rig = Rig::new("overridden", |_, _| healthy());
        rig.list("cs2.exe", "CS", json!({"fps": 120}));
        rig.daemon.arm().unwrap();
        let now = Instant::now();
        let cs = Program::new("cs2.exe");
        rig.front(&cs);
        rig.settle(now);
        rig.set("fps", 30, true);
        rig.settle(now);
        assert_eq!((rig.opened(), rig.with().fps), (2, 120));

        cs.end();
        rig.front(None);
        rig.settle(now);
        rig.settle(now + A_DAY);
        assert_eq!((rig.opened(), rig.with().fps), (3, 30));
        assert!(!rig.events().contains(&"restarted".to_string()), "nobody has just asked for it");
    }

    #[test]
    fn a_glance_at_another_game_costs_nobody_their_last_seconds() {
        let rig = Rig::new("glance", |_, _| healthy());
        rig.list("a.exe", "A", json!({"fps": 120}));
        rig.list("b.exe", "B", json!({"fps": 30}));
        rig.daemon.arm().unwrap();
        let now = Instant::now();
        let (a, b) = (Program::new("a.exe"), Program::new("b.exe"));
        rig.front(&a);
        rig.settle(now);
        rig.front(&b);
        rig.daemon.watch_at(now);
        rig.front(&a);
        rig.settle(now + SETTLE);
        assert_eq!((rig.opened(), rig.playing().as_deref()), (2, Some("A")));

        rig.front(&b);
        rig.settle(now);
        assert_eq!((rig.opened(), rig.with().fps), (3, 30), "now it is the one being played");
    }

    /// It comes to the front and changes the resolution, and for a moment there
    /// is no screen to record. That is how most games start.
    #[test]
    fn a_recording_that_a_game_holds_up_for_a_moment_is_not_news() {
        let rig = Rig::new("resolution", |n, _| match n {
            1 | 2 => Err(anyhow!("the display is changing")),
            _ => healthy(),
        });
        rig.list("cs2.exe", "CS", json!({"fps": 120}));
        rig.daemon.arm().unwrap();
        rig.events();
        let start = Instant::now();
        rig.front(&Program::new("cs2.exe"));
        rig.settle(start);
        assert_eq!(rig.opened(), 2, "and that did not work");
        assert!(rig.daemon.status().armed());
        for second in 2..5 {
            rig.daemon.watch_at(start + SETTLE * second);
        }
        assert_eq!((rig.opened(), rig.with().fps), (4, 120), "tried every second until it did");
        assert_eq!(rig.events(), ["-> ready · CS"]);
    }

    #[test]
    fn a_recording_that_a_game_holds_up_for_good_is() {
        let rig = Rig::new("for-good", |n, _| match n {
            0 => healthy(),
            _ => Err(anyhow!("this game cannot be captured like that")),
        });
        rig.list("cs2.exe", "CS", json!({"fps": 120}));
        rig.daemon.arm().unwrap();
        let start = Instant::now();
        rig.front(&Program::new("cs2.exe"));
        rig.settle(start);
        rig.events();
        rig.daemon.watch_at(start + SETTLE + GRACE);
        assert_eq!(rig.events(), ["disarmed", "-> not_recording · CS"]);

        // Somebody who changes a setting wants to know at once.
        let rig = Rig::new("asked", |n, _| match n {
            0 => healthy(),
            _ => Err(anyhow!("the encoder refused")),
        });
        rig.list("cs2.exe", "CS", json!({}));
        rig.daemon.arm().unwrap();
        rig.front(&Program::new("cs2.exe"));
        rig.settle(start);
        rig.list("cs2.exe", "CS", json!({"fps": 480}));
        rig.events();
        rig.settle(start);
        assert_eq!(rig.events(), ["disarmed", "-> not_recording · CS"]);
    }

    /// Recording is what the user asks for, not what a game does.
    #[test]
    fn a_game_starts_no_recording_but_has_a_say_in_the_next_one() {
        let rig = Rig::new("no-start", |_, _| healthy());
        rig.list("cs2.exe", "CS", json!({"fps": 120}));
        rig.front(&Program::new("cs2.exe"));
        rig.settle(Instant::now() + A_DAY);
        assert_eq!((rig.state(), rig.opened()), (RecorderState::Idle, 0));
        rig.daemon.arm().unwrap();
        assert_eq!((rig.opened(), rig.with().fps), (1, 120));

        rig.daemon.disarm().unwrap();
        rig.front(None);
        rig.settle(Instant::now() + A_DAY * 2);
        assert_eq!((rig.state(), rig.opened()), (RecorderState::Paused, 1));
    }

    /// A game nobody can record the usual way is a reason to have a list.
    #[test]
    fn a_game_with_a_way_out_ends_the_waiting() {
        let rig = Rig::new("way-out", |_, config| match config.capture_method.as_str() {
            "dd" => healthy(),
            _ => Err(anyhow!("this game cannot be captured like that")),
        });
        rig.list("old.exe", "An old game", json!({"capture_method": "dd"}));
        rig.daemon.arm().err().expect("not like that");
        rig.front(&Program::new("old.exe"));
        rig.daemon.watch_at(Instant::now());
        assert_eq!((rig.state(), rig.opened()), (RecorderState::Ready, 2));
    }

    #[test]
    fn a_clip_is_told_which_game_it_is_of() {
        let named = Arc::new(Mutex::new(Vec::new()));
        let names = Arc::clone(&named);
        let rig = Rig::new("named", move |_, _| {
            let names = Arc::clone(&names);
            Ok(fake::session(&fake::Status::default(), move |commands| {
                while let Ok(command) = commands.recv() {
                    match command {
                        EngineCommand::Clip { game, reply } => {
                            names.lock().unwrap().push(game);
                            let _ = reply.send(Ok(None));
                        }
                        EngineCommand::Screenshot { .. } => {}
                        EngineCommand::Stop => break,
                    }
                }
                Ok(())
            }))
        });
        rig.list("cs2.exe", "Counter-Strike 2", json!({}));
        rig.daemon.arm().unwrap();
        rig.daemon.clip().unwrap();
        rig.front(&Program::new("cs2.exe"));
        rig.daemon.watch_at(Instant::now());
        rig.daemon.clip().unwrap();
        assert_eq!(*named.lock().unwrap(), [None, Some("Counter-Strike 2".to_string())]);
    }

    /// Most people have no such list, and theirs is a Trix that looks at nothing.
    #[test]
    fn without_a_list_nobody_asks_who_is_in_front() {
        let rig = Rig::new("no-list", |_, _| healthy());
        rig.daemon.arm().unwrap();
        rig.settle(Instant::now());
        assert_eq!(rig.looks.load(Ordering::SeqCst), 0);
        rig.list("cs2.exe", "CS", json!({}));
        rig.daemon.watch_at(Instant::now());
        assert_eq!(rig.looks.load(Ordering::SeqCst), 1);
    }

    /// The real thread, with nobody asking for anything.
    #[test]
    fn the_thread_finds_out_by_itself() {
        let rig = Rig::new("thread", |n, _| match n {
            0 => Ok(fake::ended(Err(anyhow!("the display went away")))),
            _ => bail!("still away"),
        });
        rig.daemon.arm().unwrap();
        spawn_watch_thread(&rig.daemon, Duration::from_millis(5)).unwrap();
        let mut heard = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !heard.iter().any(|event| event == "-> not_recording") {
            assert!(Instant::now() < deadline, "nobody was told: {heard:?}");
            heard.extend(rig.events());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
