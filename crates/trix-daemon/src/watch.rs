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

/// How the daemon behaves when recordings fail, on fake ones: a real recording
/// needs a screen, an encoder and the only recording slot there is.
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, sync_channel};
    use std::time::Instant;

    use anyhow::{anyhow, bail};
    use serde_json::{Map, Value};
    use trix_core::{blocked::Blocked, config::Config};
    use trix_proto::{Event, Reason, RecorderState, Request};

    use super::*;
    use crate::pipe::ClientHandler as _;
    use crate::recorder::{FIRST_RETRY, GRACE, SETTLE, Session, fake};

    const A_DAY: Duration = Duration::from_secs(24 * 3600);

    /// A daemon with a config file and a clips folder of its own, whose
    /// recordings come from a closure that is told how many came before. Each
    /// knows the settings it was opened with, as a real one does.
    struct Rig {
        daemon: Arc<Daemon>,
        opened: Arc<AtomicUsize>,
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
            let daemon = Daemon::new_at(config, Some(dir.join("config.toml"))).with_open(
                move |config, _gains| {
                    let session = open(count.fetch_add(1, Ordering::SeqCst), &config)?;
                    Ok(session.opened_with(config))
                },
            );
            let (tx, events) = sync_channel(64);
            daemon.clients.register(tx);
            Self { daemon: Arc::new(daemon), opened, events, dir }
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

        /// The events since the last call, `state_changed` with its state.
        fn events(&self) -> Vec<String> {
            let name = |line: String| {
                let event: Event = serde_json::from_str(line.trim_end()).expect("an event");
                match event.data.get("state").and_then(Value::as_str) {
                    Some(state) if event.event == "state_changed" => format!("-> {state}"),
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
