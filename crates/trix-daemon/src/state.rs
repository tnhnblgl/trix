//! Everything the daemon owns, and the rules for changing it.
//!
//! Mostly transport-free: nothing here knows about pipes or requests, and for
//! most methods [`crate::dispatch`] turns the return value into a response and
//! decides what to broadcast. `record_saved_clip`, `record_saved_shot` and
//! `publish_state` are the exceptions, and deliberately so: what they announce
//! also happens on paths that never pass through `dispatch` at all. A hotkey
//! clip or screenshot calls straight into `Daemon::clip` / `Daemon::screenshot`,
//! the tray menu straight into `Daemon::arm` / `Daemon::disarm`, and the watch
//! thread finds out by itself that a recording has ended. So `clip_saved`,
//! `shot_saved`, `armed`, `disarmed` and `state_changed` have to be broadcast
//! from the one function every path actually goes through. See
//! `record_saved_clip`'s comment for the bug that made that structural rather
//! than a convention to remember. All of it happens after the `recorder` lock
//! is released, which keeps the lock ordering below true regardless of which
//! module is doing the broadcasting.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Map, Value};
use trix_core::{
    blocked,
    capture::audio::{AudioGains, MAX_VOLUME_PERCENT},
    config::Config,
    engine::EngineHandle,
    engine::EngineStatus,
    export, library, shot, stats,
};
use trix_proto::{ClipMeta, Event, Game, Problem, Reason, RecorderState, ShotMeta, StateReport};

use crate::clients::Clients;
use crate::games::{Front, Games};
use crate::helper::Sender;
use crate::known::{self, Known};
use crate::presence::Named;
use crate::programs::{Programs, SHARE_ARG};
use crate::recorder::{Recorder, Session, outdated};
use crate::share::Sharing;
use crate::steam::Steam;

/// What `status` answers with, and the payload of the `armed` event.
///
/// A struct rather than a bare `serde_json::Value` so this module's tests can
/// assert on fields, but [`Self::to_json`] is the only thing that reaches the
/// wire and its key set is frozen by spec §4.2: `armed`, `encoder`,
/// `monitor_index`, `ring_seconds_used`, `ring_seconds_total`, `version`,
/// `clip_dir`. A UI binds to those names, so they do not get to drift — see
/// `the_status_wire_shape_is_the_published_one` below.
pub struct DaemonStatus {
    /// Whether it is recording, and if it should be and is not, why. `armed` on
    /// the wire is the short form for clients that know nothing else; see
    /// [`Self::armed`].
    pub report: StateReport,
    /// `None` when disarmed — and also, for up to one 250 ms engine tick right
    /// after `arm` returns, when armed. [`EngineHandle::spawn`] returns as soon
    /// as the first capture session is live, but `EngineStatus.encoder` is only
    /// published on the engine's control tick, so a `status` (or an `armed`
    /// event) issued immediately after arming can legitimately carry `null`
    /// here. The next `status` has the real name. Closing that window wants a
    /// liveness field on the engine itself, which is Task 7's job — guessing a
    /// name here would be worse than reporting "not known yet".
    pub encoder: Option<String>,
    pub monitor_index: u32,
    pub ring_seconds_used: f64,
    pub ring_seconds_total: u32,
    pub clip_dir: String,
    /// Whether the clip combination is actually listening — `None` until the
    /// pump has tried, which is a real answer and not a defaulted one.
    ///
    /// Added after the fact, and the key set above is described as frozen, so
    /// to be exact about what that means: *renaming or dropping* a published
    /// key breaks a client, adding one cannot. A client that has never heard
    /// of this field ignores it and behaves as it always did.
    ///
    /// It is here because the alternative was nothing. A hotkey Windows
    /// refuses — another program owning Alt+F10, which NVIDIA's overlay does
    /// on a great many machines — produced one `tracing::warn!` into a log
    /// with no file behind it, and the user's whole experience was a key that
    /// did nothing, forever, with no way to find out why.
    pub clip_hotkey_bound: Option<bool>,
    /// The same answer for the screenshot combination. Separate rather than
    /// one "hotkeys are fine" flag: they are bound independently and either
    /// can lose to a different program, so a single flag could only ever say
    /// which is *worse*, and the settings page has to mark one row.
    pub screenshot_hotkey_bound: Option<bool>,
    /// False until the first setting is saved, which is what "first run" means.
    /// `config.get` says so too, but a window has to know before it asks for a
    /// recording: during its first run it must not.
    pub config_file_exists: bool,
}

impl DaemonStatus {
    /// Whether a clip would be saved right now.
    pub fn armed(&self) -> bool {
        self.report.state == RecorderState::Ready
    }

    /// The wire object, built with explicit `Value::from` conversions rather
    /// than `serde_json::json!` or a `Serialize` derive: every arm of that
    /// macro other than its `true`/`false`/`null`/array/object literals expands
    /// to `serde_json::to_value(&x).unwrap()`, and this runs on a path a socket
    /// message reaches directly in a `panic = "abort"` build. The `From` impls
    /// used here (integers, `f64`, `&str`) cannot fail, so there is nothing to
    /// unwrap.
    pub fn to_json(&self) -> serde_json::Value {
        let mut fields = self.report.to_fields();
        fields.insert("armed".to_string(), Value::Bool(self.armed()));
        fields.insert(
            "encoder".to_string(),
            match &self.encoder {
                Some(name) => Value::from(name.as_str()),
                None => Value::Null,
            },
        );
        fields.insert("monitor_index".to_string(), Value::from(self.monitor_index));
        fields.insert("ring_seconds_used".to_string(), Value::from(self.ring_seconds_used));
        fields.insert("ring_seconds_total".to_string(), Value::from(self.ring_seconds_total));
        fields.insert("version".to_string(), Value::from(env!("CARGO_PKG_VERSION")));
        fields.insert("clip_dir".to_string(), Value::from(self.clip_dir.as_str()));
        fields.insert("config_file_exists".to_string(), Value::Bool(self.config_file_exists));
        // `null` for "not tried yet", the same three-way shape `encoder` above
        // already uses, and for the same reason: a client must be able to tell
        // "no" from "not known", because only one of them is worth telling the
        // user about.
        for (key, bound) in [
            ("clip_hotkey_bound", self.clip_hotkey_bound),
            ("screenshot_hotkey_bound", self.screenshot_hotkey_bound),
        ] {
            fields.insert(
                key.to_string(),
                match bound {
                    Some(bound) => Value::Bool(bound),
                    None => Value::Null,
                },
            );
        }
        Value::Object(fields)
    }
}

/// One page of screenshots, newest first, plus what a UI needs to render "3 of
/// 47".
///
/// Shares its shape with [`LibraryPage`] rather than its doc comment: read
/// that struct's comment for why `total` and `offset` are carried at all.
pub struct ShotPage {
    pub shots: Vec<ShotMeta>,
    pub total: usize,
    pub offset: usize,
}

/// One page of the clip library, plus what a UI needs to render "3 of 47".
///
/// `total` is the *unpaged* count, not `clips.len()`: without it a client that
/// asked for 50 and got 50 cannot tell a full library from a full page, and
/// cannot size a scrollbar or a page count. `offset` is echoed back because
/// responses are matched by request id, not by argument — a client that has
/// several pages in flight would otherwise have to remember which id asked for
/// which page.
pub struct LibraryPage {
    pub clips: Vec<ClipMeta>,
    pub total: usize,
    pub offset: usize,
    pub total_bytes: u64,
    /// Opaque identity of the cached metadata, shared by all pages of one scan.
    pub snapshot: String,
}

/// A sealed home for [`ClipPaths`], so the guarantee below is enforced by the
/// compiler against *this whole file*, not just against callers outside it.
///
/// A plain `struct ClipPaths { .. }` sitting directly in `state.rs` would not
/// be enough: private fields are visible to every function in the module that
/// declares them, so a fifth `impl Daemon` method added later — in this same
/// file — could still write a `ClipPaths { mp4: .., .. }` struct literal by
/// hand and skip validation entirely, and the compiler would not object. Only
/// a *child* module's private items are hidden from its parent, so nesting
/// the struct one level down and keeping its fields private to that nested
/// module is what actually closes the loophole: `state.rs` can call
/// [`ClipPaths::for_id`] and read the accessors, but it cannot see the fields
/// to construct one itself.
mod clip_paths {
    use std::path::{Path, PathBuf};

    use anyhow::{Result, bail};
    use trix_core::library;

    /// Already-built, already-validated paths for one clip id.
    ///
    /// The only way anywhere in this crate to end up holding one of these is
    /// [`ClipPaths::for_id`], which calls `library::is_valid_id` before it
    /// builds a single path. So holding a `ClipPaths` *is* the proof that the
    /// id it came from passed validation — a method that wants a clip's
    /// `.mp4`, sidecar, or thumbnail path has to call `for_id` and use the
    /// accessors below, and cannot get there by calling `library::mp4_path`
    /// (or its siblings) directly, because there is no other route to a path
    /// this type will hand out. Those `library` functions are still `pub` and
    /// still validate nothing on their own — that has not changed, and could
    /// not without touching `trix-core`, which is out of scope here — but a
    /// caller now has to go out of its way to reach them instead of through
    /// this door.
    pub struct ClipPaths {
        dir: PathBuf,
        mp4: PathBuf,
        sidecar: PathBuf,
        thumb: PathBuf,
    }

    impl ClipPaths {
        /// The one and only constructor. Validates `id` first; builds nothing
        /// if it is not a valid clip id, so a rejected id has caused no I/O
        /// and produced no path at all.
        pub(super) fn for_id(dir: PathBuf, id: &str) -> Result<Self> {
            if !library::is_valid_id(id) {
                bail!("{id:?} is not a valid clip id");
            }
            Ok(Self {
                mp4: library::mp4_path(&dir, id),
                sidecar: library::sidecar_path(&dir, id),
                thumb: library::thumb_path(&dir, id),
                dir,
            })
        }

        /// The clip directory itself — needed by `edit_meta`, which hands it
        /// to `library::write_sidecar` (that function derives the sidecar
        /// path internally, so it wants the directory, not a pre-built path).
        pub(super) fn dir(&self) -> &Path {
            &self.dir
        }

        pub(super) fn mp4(&self) -> &Path {
            &self.mp4
        }

        pub(super) fn sidecar(&self) -> &Path {
            &self.sidecar
        }

        pub(super) fn thumb(&self) -> &Path {
            &self.thumb
        }
    }
}
use clip_paths::ClipPaths;

/// What [`Daemon::arm`] did.
///
/// No `newly_armed` flag: it existed so the dispatcher could broadcast `armed`
/// only on a real transition, and `publish_state` now sends nothing but
/// transitions. A UI that reconnects and re-arms to sync its own toggle still
/// makes no other client redraw.
pub struct ArmOutcome {
    pub status: DaemonStatus,
}

/// The config keys that only take effect at the next `arm`.
///
/// Every one is baked into `RecorderSettings` or the capture session when
/// `EngineHandle::spawn` builds it, so setting one while armed changes the file
/// and nothing else. `config.set` *reports* them rather than acting on them:
/// silently re-arming would tear the live replay ring down — and with it the
/// last fifteen seconds the user may be about to clip — because someone nudged
/// a bitrate slider. A client that wants them to count asks for it with
/// `restart`, see [`Daemon::restart_soon`].
///
/// [`crate::recorder::outdated`] compares the same settings of two configs.
///
/// The config keys deliberately absent take effect immediately: `clip_dir` is
/// read per clip, `stats_seconds` per stats tick, and `clip_hotkey` and
/// `screenshot_hotkey` are re-registered live by `window::rebind_hotkey`
/// rather than requiring a re-arm. `screenshot_sound` is read fresh by
/// `record_saved_shot` on every screenshot, the same way `clip_sound` already
/// is for clips.
pub(crate) const REQUIRES_REARM: [&str; 9] = [
    "fps",
    "bitrate_kbps",
    "max_bitrate_kbps",
    "rate_control",
    "replay_seconds",
    "monitor_index",
    "gpu_priority",
    // How frames come off the screen is decided when the session opens: the
    // sink's converter and encoder are built on the backend's own device.
    "capture_method",
    "mic_device",
];

/// The two capture levels, which follow a different re-arm rule from every
/// other key.
const VOLUME_KEYS: [&str; 2] = ["system_volume", "mic_volume"];

/// True when a level moved onto or off zero.
///
/// Levels apply live: the capture session reads them from a shared cell every
/// pump, so `40 → 70` is audible in the next clip with no re-arm. The
/// exception is zero, which is not a quiet level but a closed capture stream —
/// and streams only open at arm time. Reporting those two transitions, and
/// only those, is what lets the settings page prompt exactly when a prompt
/// changes the outcome.
///
/// A non-numeric value on either side is not a crossing: it is a type error,
/// and `set_config`'s per-key retry produces a far better message for it.
fn crosses_zero(key: &str, before: Option<&Value>, after: Option<&Value>) -> bool {
    if !VOLUME_KEYS.contains(&key) {
        return false;
    }
    let (Some(before), Some(after)) =
        (before.and_then(Value::as_u64), after.and_then(Value::as_u64))
    else {
        return false;
    };
    (before == 0) != (after == 0)
}

/// The accepted range of every numeric config key, as `(key, min, max)`.
///
/// Sanity bounds, not a product policy. Their job is to reject the absurd —
/// the values that turn one socket line into a machine-wide failure — and to
/// leave every value a person might plausibly want alone. Serde's
/// `from_value` is airtight about *type* and says nothing about *magnitude*,
/// and `replay_seconds` proves why that gap matters: `{"replay_seconds":
/// 4294967295}` deserializes cleanly, persists, and at the next `arm` becomes a
/// 136-year retention window, so `replay.rs`'s eviction never evicts and the
/// ring grows until the process is OOM-killed. `bitrate_kbps` blows the same
/// RAM bound from the other side, since the ring's size is seconds × bitrate.
/// The precedent is `MAX_LIST_LIMIT` in `trix-proto`, which clamps
/// `library.list` for the same reason: a number off the wire that nothing else
/// bounds.
///
/// Why each number:
/// - `fps` 1..=480 — 0 persists a config nothing can arm from (`replay.rs` and
///   `capture/mod.rs` both `.max(1)`, so it survives, but only by ignoring
///   what the user asked for); 480 clears the fastest display anyone captures.
/// - `bitrate_kbps` 1..=200_000 — 200 Mbit/s is far above any real capture,
///   and 0 would ask the encoder for no bits at all.
/// - `max_bitrate_kbps` 0..=200_000 — 0 stays legal because it is the
///   documented "auto" (1.5× target), and is the default.
/// - `replay_seconds` 1..=600 — the ring is RAM, so ten minutes is the outer
///   bound; 0 would be a ring with nothing in it to clip.
/// - `monitor_index` 0..=63 — more attached displays than any consumer GPU
///   drives, and an out-of-range index only fails at `arm` anyway.
/// - `stats_seconds` 0..=86_400 — 0 stays legal because it is the documented
///   "no periodic log line", and is the default; a day is the outer bound.
/// - `max_library_gb` 0..=10_000 — 0 stays legal because it is the documented
///   "no ceiling", and is the default; 10 TB is past any drive this is likely
///   to run on, and the ceiling only ever *deletes*, so an absurdly large
///   value is inert while an absurdly small one is already handled (favorites
///   are never pruned).
/// - `system_volume` 0..=200 — a percentage, where 100 is unity: the audio as
///   the system mixed it. Above unity Trix amplifies, which can clip, and the
///   ceiling is [`trix_core::capture::audio::MAX_VOLUME_PERCENT`] rather than a
///   number written here, so the bound and the gain curve cannot drift apart.
///   0 stays legal and means the loopback stream is never opened.
/// - `mic_volume` 0..=200 — the same taper, and 0 carries more weight here than
///   anywhere else in this table: it is the *only* way to turn the microphone
///   off, because there is no separate toggle. Windows shows a microphone
///   indicator whenever a process holds an input stream, so 0 must leave the
///   stream unopened rather than open it and scale to silence.
///
/// The keys deliberately absent are the non-numeric ones. `rate_control` and
/// `gpu_priority` both document falling back on an unknown value
/// (`Config::rate_control`, `Config::gpu_priority_low`) and that behaviour is
/// not this constant's to change; `clip_hotkey` has a parser of its own;
/// `clip_dir` is any path the user likes. What the table *must* not
/// do is fall silently behind `Config`, so
/// `every_numeric_config_key_is_range_checked` fails the build the day a
/// numeric key is added without a bound here.
const NUMERIC_BOUNDS: [(&str, u64, u64); 9] = [
    ("fps", 1, 480),
    ("bitrate_kbps", 1, 200_000),
    ("max_bitrate_kbps", 0, 200_000),
    ("replay_seconds", 1, 600),
    ("monitor_index", 0, 63),
    ("stats_seconds", 0, 86_400),
    ("max_library_gb", 0, 10_000),
    ("system_volume", 0, MAX_VOLUME_PERCENT as u64),
    ("mic_volume", 0, MAX_VOLUME_PERCENT as u64),
];

/// Refuses the whole request if any bounded key is out of range. `command` is
/// the one the message is about.
///
/// Runs before anything is merged, deserialized, or written, so a rejection has
/// touched neither the daemon's in-memory config nor the file — `config.set` is
/// all-or-nothing across the whole `values` map, and a settings page that sent
/// five keys and got an error must not have to guess which two landed.
///
/// Only values that are already non-negative whole numbers are checked here.
/// A `-1`, a `1.5`, or a `"sixty"` is not a range problem but a *type* problem,
/// and [`Daemon::set_config`]'s existing per-key retry produces a far better
/// message for it ("does not accept …") than a range would. Skipping those here
/// lets each error say the true thing.
pub(crate) fn check_ranges(command: &str, values: &Map<String, Value>) -> Result<()> {
    for (key, value) in values {
        let Some(&(_, min, max)) = NUMERIC_BOUNDS.iter().find(|(name, _, _)| name == key) else {
            continue;
        };
        let Some(number) = value.as_u64() else { continue };
        if number < min || number > max {
            bail!("{command}: {key:?} accepts {min} to {max}, not {number}");
        }
    }
    Ok(())
}

/// What `stats_seconds = 0` means to the control socket: one event a second.
///
/// 0 disables the periodic *log line* of the engine and that
/// stays true — but a client that sent `stats.subscribe {enabled:true}` has
/// asked to be told, and "off" is not an answer to that. 1 Hz is the rate spec
/// §4.4 describes and the one [`crate::clients::OUTBOUND_QUEUE_DEPTH`] is sized
/// against: fast enough for a live meter, slow enough to cost nothing
/// measurable next to a 60 fps hardware encode.
const DEFAULT_STATS_SECONDS: u32 = 1;

/// What `config.set` did (spec §4.3: "accepted values + which keys require a
/// re-arm to take effect").
///
/// `Debug`-derived so the brief's tests can call `expect_err` on a
/// `Result<ConfigUpdate>` — `expect_err` needs the `Ok` side printable for the
/// panic message it never actually reaches on a passing test.
#[derive(Debug)]
pub(crate) struct ConfigUpdate {
    /// The keys that were applied, with the values as they now stand — read
    /// back out of the saved config rather than echoed from the request, so a
    /// UI repaints from what the daemon holds and not from what it asked for.
    pub accepted: Map<String, Value>,
    /// Which of those keys need an `arm` before they change what is captured.
    pub requires_rearm: Vec<String>,
    /// `clip_dir` resolved the same way `config_json`'s `clip_dir_resolved`
    /// is. Carried out here, rather than left for `dispatch.rs` to ask
    /// `Daemon` for separately, because this module is deliberately
    /// transport-free (see the module doc) — `dispatch.rs` uses this to
    /// broadcast `config_changed` without a second round trip into `Daemon`.
    pub clip_dir_resolved: String,
}

/// Whether [`Daemon::record_saved_clip`] should play the configured clip
/// sound, which is the one behaviour a hotkey clip and a trim export do not
/// share.
///
/// A named enum rather than a `bool` because it is read at the call site, not
/// at the definition: `record_saved_clip(&meta, false)` says nothing about
/// what is being switched off, and this is exactly the parameter someone will
/// later add a third caller against.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PlaySound {
    /// A clip taken off the live ring, by hotkey, tray, or the `clip` command.
    /// The user may be mid-game with no Trix window in front of them, and the
    /// chime is the only feedback there is.
    Yes,
    /// An export the user asked for in the window and is watching finish. The
    /// UI's own toast says so; the capture chime here would mean "the replay
    /// hotkey fired", which is not what happened.
    No,
}

/// What everyone was last told about the recording, so only changes are sent.
struct Published {
    report: StateReport,
    /// Whether the user has heard about the loss that is going on, from the
    /// window or from a notification. One loss is told once, however many
    /// attempts it takes to repair.
    announced: bool,
}

impl Published {
    /// Takes in the current state. True if it takes a notification to tell the
    /// user, because it is news and no window is open to show it.
    fn update(&mut self, report: &StateReport, window_open: bool) -> bool {
        self.report = report.clone();
        if report.state != RecorderState::NotRecording {
            self.announced = false;
            return false;
        }
        let news = !std::mem::replace(&mut self.announced, true);
        news && !window_open
    }
}

/// How a recording is opened. A field of [`Daemon`] so that tests can bring
/// recordings that need no screen.
type OpenSession = Box<dyn Fn(Config, Arc<AudioGains>) -> Result<Session> + Send + Sync>;

/// How the program in front is found, for the same reason.
type FindFront = Box<dyn Fn() -> Option<Front> + Send + Sync>;

pub struct Daemon {
    pub config: Mutex<Config>,
    /// Where `config.set` persists. `None` means there is nowhere to save —
    /// `%APPDATA%` unset — which is an error on that command and irrelevant to
    /// every other one, so it is not a startup failure.
    config_path: Option<PathBuf>,
    /// What "Open Trix" starts and what autostart writes down.
    programs: Programs,
    /// `Arc`, not a bare `Clients`, so `window::spawn` can hand a clone to the
    /// pump thread — see `window.rs`'s `CLIENTS` thread-local and its doc for
    /// why: `hotkey_pressed` has to reach `Clients::broadcast` from `wnd_proc`
    /// itself, unconditionally, or a press the daemon received while the
    /// action queue was full never gets reported at all.
    pub clients: Arc<Clients>,
    recorder: Mutex<Recorder>,
    published: Mutex<Published>,
    /// The report in `published` once more, for [`Self::status`]: whoever holds
    /// that one may be waiting for the recorder.
    told: Mutex<StateReport>,
    /// Set by every accepted `config.set` and taken by [`Self::watch`]: the
    /// change may be what gets a stuck recording going again.
    settings_changed: AtomicBool,
    /// Set by [`Self::restart_soon`] and taken by [`Self::watch`].
    restart_asked: AtomicBool,
    open: OpenSession,
    /// The games with settings of their own, and which one is being played.
    games: Mutex<Games>,
    front: FindFront,
    /// The channel clips are shared to, and what is on its way there.
    pub(crate) sharing: Sharing,
    /// The games of Steam, for the card on Discord.
    steam: Steam,
    /// The library, scanned once at startup and updated incrementally.
    /// `library.list` never touches the disk after that (spec §5.2).
    pub library: Mutex<Vec<ClipMeta>>,
    /// The capture levels, owned for the daemon's whole lifetime and cloned
    /// into each armed session.
    ///
    /// One instance, not one per arm: `config.set` has to be able to apply a
    /// level whether or not anything is armed, and building a fresh one per
    /// arm would mean it had to find whichever instance the live session
    /// happened to hold — the arrangement where a level change silently lands
    /// on an object nobody is reading.
    pub(crate) gains: Arc<AudioGains>,
}

// Lock ordering: `published`, then `recorder`, then `config` or `library`,
// never the other way around. `games` comes last: whoever holds it takes no
// other lock. What is inside `sharing` or `steam` stands on its own. `clients` is taken
// alone or under one of `published` and `sharing`, and never under `recorder`: a
// broadcast must not have to wait for an engine to start, however many clients
// are connected.
//
// `recorder` is deliberately held across the slow operations:
// `EngineHandle::spawn` can take seconds, `EngineHandle::clip` blocks until the
// mux completes, and `disarm` holds it until `EngineHandle::stop` has joined
// *and* the single-instance slot has been released. A concurrent `status` waits
// that out, which is the right trade — the alternative is two threads racing to
// spawn two engines, a `disarm` tearing the ring down in the middle of a clip's
// write, or a daemon that answers `armed: false` while it is still holding the
// slot that makes the next `arm` fail. The exception is the check of the clips
// folder, which can hang for half a minute on a network drive: see `attempt`.

/// [`library::scan`] with the measurement around it.
///
/// The count and the elapsed time are logged at `info` deliberately rather than
/// `debug`: plan 3 owes a number for how a 5,000-clip library behaves, and this
/// is the instrument that produces it — from a real user's directory, on the
/// path that actually runs, without a benchmark harness that would measure
/// something else. `elapsed_ms` is an integer field rather than a formatted
/// `Duration` so the answer can be grepped straight out of the daemon log.
fn scan_and_log(dir: &Path) -> Result<Vec<ClipMeta>> {
    let started = std::time::Instant::now();
    let clips = library::scan(dir)?;
    tracing::info!(
        clips = clips.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        dir = %dir.display(),
        "scanned the clip library"
    );
    Ok(clips)
}

/// A config as a JSON object.
///
/// Every field, straight off the `Serialize` derive, so a config key added
/// later reaches `config.get` and becomes settable through `config.set` without
/// anyone remembering to touch this file. The `Result` is honoured rather than
/// unwrapped even though a struct of `u32`s and `String`s cannot fail to
/// serialize: this runs on a path a socket message reaches directly, in a
/// `panic = "abort"` build.
fn config_object(config: &Config) -> Result<Map<String, Value>> {
    match serde_json::to_value(config) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(other) => bail!("the config did not serialize as an object: {other}"),
        Err(e) => Err(e).context("serializing the config"),
    }
}

impl Daemon {
    /// The daemon over the real `%APPDATA%\trix\config.toml`, belonging to
    /// `programs`. Production callers want this one.
    pub fn new(config: Config, programs: Programs) -> Self {
        let mut daemon = Self::new_at(config, Config::path());
        daemon.front = Box::new(crate::foreground::finder());
        if let Some(program) = programs.sender() {
            let sender = Sender {
                program: program.to_path_buf(),
                args: vec![SHARE_ARG.to_string()],
                work: std::env::temp_dir().join("Trix-share"),
            };
            daemon.steam.ask_with(sender.clone());
            daemon.sharing.send_with(sender);
        }
        daemon.programs = programs;
        daemon
    }

    /// The daemon with `config.set` persisting to `config_path` — the same seam
    /// as the pipe name of [`crate::pipe::Listener::bind`], and for the same
    /// reason: without it, a test that exercises `config.set` at all would
    /// rewrite the settings of whoever ran `cargo test`. It has the games, the
    /// channel and what Steam has said beside that file, nothing to send clips or
    /// ask Steam with, and to it nobody is ever in front.
    pub(crate) fn new_at(config: Config, config_path: Option<PathBuf>) -> Self {
        let clip_dir = config.clip_dir_path();
        // Best-effort, deliberately not fatal. On a fresh install
        // `%USERPROFILE%\Videos\Trix` does not exist yet, and creating it here
        // is what stops the tray's "Open clips folder" launching Explorer at a
        // path that is not there. On a machine whose clips live on an external
        // drive the directory may be genuinely absent right now and back in a
        // minute — refusing to start over that would be absurd. [`Self::arm`]
        // is where an unusable clip directory becomes an error, because that is
        // where the user is present and can act on it.
        if let Err(e) = library::ensure_writable(&clip_dir) {
            tracing::warn!(
                dir = %clip_dir.display(),
                error = %format!("{e:#}"),
                "the clip directory is not usable yet; arming will refuse until it is"
            );
        }
        // One scan, at startup. A failure here is not fatal: an unreadable clip
        // directory must not stop the daemon from arming and capturing.
        let library = match scan_and_log(&clip_dir) {
            Ok(clips) => clips,
            Err(e) => {
                tracing::warn!(
                    error = %format!("{e:#}"),
                    "could not scan the clip library at startup; starting empty"
                );
                Vec::new()
            }
        };
        let gains = AudioGains::new(config.system_volume, config.mic_volume);
        let clients = Arc::new(Clients::default());
        Self {
            config: Mutex::new(config),
            games: Mutex::new(Games::beside(config_path.as_deref())),
            front: Box::new(|| None),
            sharing: Sharing::beside(config_path.as_deref(), Arc::clone(&clients)),
            steam: Steam::beside(config_path.as_deref()),
            config_path,
            programs: std::env::current_exe().map(|exe| Programs::of(&exe)).unwrap_or_default(),
            clients,
            recorder: Mutex::new(Recorder::default()),
            published: Mutex::new(Published {
                report: StateReport::of(RecorderState::Idle),
                announced: false,
            }),
            told: Mutex::new(StateReport::of(RecorderState::Idle)),
            settings_changed: AtomicBool::new(false),
            restart_asked: AtomicBool::new(false),
            open: Box::new(Session::open),
            library: Mutex::new(library),
            gains,
        }
    }

    /// The programs this daemon belongs to.
    pub(crate) fn programs(&self) -> &Programs {
        &self.programs
    }

    /// A daemon whose recordings come from `open` instead of the screen.
    #[cfg(test)]
    pub(crate) fn with_open(
        mut self,
        open: impl Fn(Config, Arc<AudioGains>) -> Result<Session> + Send + Sync + 'static,
    ) -> Self {
        self.open = Box::new(open);
        self
    }

    /// A daemon that is told by `front` who is in front.
    #[cfg(test)]
    pub(crate) fn with_front(
        mut self,
        front: impl Fn() -> Option<Front> + Send + Sync + 'static,
    ) -> Self {
        self.front = Box::new(front);
        self
    }

    /// Starts recording. Idempotent: a daemon that is already recording reports
    /// its state rather than an error, because a UI reconnecting after its own
    /// restart has no way to know which of the two it has just found.
    ///
    /// An error answers this call and is not the end of it. The state becomes
    /// `not_recording` with the reason, and [`Self::watch`] goes on trying
    /// until it works or somebody pauses.
    pub fn arm(&self) -> Result<ArmOutcome> {
        let now = Instant::now();
        let outcome = self.attempt(|recorder| !recorder.recording(now));
        self.publish_state(Instant::now());
        outcome.map(|status| ArmOutcome { status })
    }

    /// [`Self::arm`] for somebody who clicked in the tray menu and has no
    /// window to read an answer in. A failure is shown again even if the same
    /// loss has been told before; otherwise "Try again" would do nothing that
    /// anyone can see.
    pub fn arm_from_tray(&self) -> Result<ArmOutcome> {
        self.lock_published().announced = false;
        self.arm()
    }

    /// Stops recording, and trying to, and releases the single-instance slot.
    /// `Ok(false)` means there was nothing to stop — a no-op rather than an
    /// error, so a UI syncing its toggle after a reconnect never sees a
    /// spurious failure.
    ///
    /// The lock is held until the engine has joined and the slot is back. A
    /// concurrent caller waits that out and then gets a true answer, instead of
    /// `armed: false` about a daemon whose next `arm` would fail on its own
    /// slot, "already running", pointing at a recorder that is not running.
    pub fn disarm(&self) -> Result<bool> {
        let stopped = self.lock_recorder().pause();
        if stopped {
            self.publish_state(Instant::now());
        }
        Ok(stopped)
    }

    /// Makes the settings in force count for the recording that runs, by starting
    /// it anew a second after the last such request. Does nothing if none runs
    /// or if it makes no difference to it.
    ///
    /// Here and not in the client that asks, which would have to send `disarm`
    /// and `arm`: it may be closed within that second, and everyone else would
    /// see the recording paused.
    pub(crate) fn restart_soon(&self) {
        self.restart_asked.store(true, Ordering::Release);
    }

    /// One look at the recording: notice an engine that has ended, start one
    /// when it is time, and tell everyone what changed. Called every second by
    /// `watch.rs`.
    pub fn watch(&self) {
        self.watch_at(Instant::now());
    }

    pub(crate) fn watch_at(&self, now: Instant) {
        let game_counts = self.look_for_a_game(now);
        let restart = {
            let mut recorder = self.lock_recorder();
            recorder.reap(now);
            if self.settings_changed.swap(false, Ordering::AcqRel) || game_counts {
                recorder.hurry(now);
            }
            let asked = self.restart_asked.swap(false, Ordering::AcqRel);
            if asked || game_counts {
                recorder.settle(&self.settings_in_force(), now, asked);
            }
            recorder.replacing(now)
        };
        match (self.attempt(|recorder| recorder.due(now)), restart) {
            (Ok(status), Some(asked)) if status.armed() => {
                tracing::info!(asked, "recording started anew with other settings");
                // Only for a change that somebody made. A game that comes to the
                // front does this too, and then nobody is looking at a window.
                if asked {
                    self.clients.broadcast(&Event::new("restarted", Value::Object(Map::new())));
                }
            }
            (Ok(_), _) => {}
            (Err(e), _) => tracing::warn!(error = %format!("{e:#}"), "still not recording"),
        }
        self.publish_state(now);
    }

    /// Finds out whether a game with settings of its own has come to the front or
    /// is over. True if a recording needs other settings for that; levels count
    /// at once.
    fn look_for_a_game(&self, now: Instant) -> bool {
        // With nothing to look for, Windows is not asked anything.
        if self.lock_games().list().is_empty() {
            return false;
        }
        let front = (self.front)();
        self.change_games(|games, config| games.look(front, config, now)).1
    }

    /// Lets `change` do something to the games and sees to what follows from it.
    /// Answers with what `change` did, and whether a recording needs other
    /// settings now.
    fn change_games<T>(&self, change: impl FnOnce(&mut Games, &Config) -> T) -> (T, bool) {
        let config = self.lock_config();
        let mut games = self.lock_games();
        let before = games.in_force(&config);
        let done = change(&mut games, &config);
        let after = games.in_force(&config);
        self.gains.set(after.system_volume, after.mic_volume);
        (done, !outdated(&before, &after).is_empty())
    }

    /// What a recording has to be made with right now: the saved settings, with
    /// those of the game being played laid over them.
    fn settings_in_force(&self) -> Config {
        let config = self.lock_config();
        self.lock_games().in_force(&config)
    }

    /// One try at recording, if `wanted` says so. Answers with the state right
    /// after it, from under the same lock, so the answer cannot describe what
    /// somebody else did next.
    ///
    /// `wanted` is asked twice, because the clips folder is checked in between
    /// and without the lock: a network drive that is gone answers after half a
    /// minute, and `status`, the clip hotkey and "Pause" must not hang with it.
    /// Whatever was decided meanwhile is seen by the second question.
    fn attempt(&self, wanted: impl Fn(&Recorder) -> bool) -> Result<DaemonStatus> {
        {
            let mut recorder = self.lock_recorder();
            recorder.reap(Instant::now());
            if !wanted(&recorder) {
                return Ok(self.status_of(Some(&recorder), Instant::now()));
            }
        }

        // Before the slot and before the engine. An unusable clips folder is
        // the one failure a user fixes in ten seconds — plug the drive back in,
        // or pick another folder. The alternative is a green light over a
        // replay whose clips can never be saved, discovered an hour later at
        // the exact moment they wanted one. The folder is read per clip rather
        // than baked into the engine, so this is the last check before the ring
        // starts filling.
        let folder = library::ensure_writable(&self.clip_dir());

        let mut recorder = self.lock_recorder();
        if !wanted(&recorder) {
            return Ok(self.status_of(Some(&recorder), Instant::now()));
        }
        // An engine that is still rebuilding, or that records with outdated
        // settings, holds the slot and the encoder.
        recorder.release();
        let config = self.settings_in_force();
        let opened = match folder {
            Ok(()) => {
                (self.open)(config, Arc::clone(&self.gains)).map_err(|e| (blocked::problem(&e), e))
            }
            // Bare "cannot arm", not a second sentence naming the directory:
            // `ensure_writable` already names it and gives the OS's reason.
            Err(e) => Err((
                Problem { reason: Reason::ClipDir, message: format!("{e:#}") },
                e.context("cannot arm"),
            )),
        };
        match opened {
            Ok(session) => recorder.started(session),
            Err((problem, error)) => {
                recorder.failed(problem, Instant::now());
                return Err(error);
            }
        }
        Ok(self.status_of(Some(&recorder), Instant::now()))
    }

    /// Tells clients and the tray what has changed since they were last told.
    ///
    /// Here rather than at each place that changes something, for the reason
    /// `record_saved_clip` gives: the tray menu and the watch thread never pass
    /// through `dispatch`, and a UI that is not told goes on showing the old
    /// state indefinitely, because it does not poll.
    ///
    /// Reads the state itself instead of being handed one. When two threads
    /// publish at once they take turns, and the second one sends what is true
    /// by then.
    fn publish_state(&self, now: Instant) {
        let mut published = self.lock_published();
        let status = self.status_of(Some(&self.lock_recorder()), now);
        let report = &status.report;
        *self.lock_told() = report.clone();
        let changed = *report != published.report;
        let was_armed = published.report.state == RecorderState::Ready;
        let notify = published.update(report, self.clients.any());
        if !changed && !notify {
            return;
        }
        if changed {
            match &report.problem {
                Some(problem) => {
                    tracing::warn!(
                        reason = problem.reason.as_str(),
                        error = %problem.message,
                        "not recording"
                    );
                }
                None => tracing::info!(
                    state = report.state.as_str(),
                    game = report.game.as_deref(),
                    "recorder state changed"
                ),
            }
            // For clients that know nothing but these two.
            if status.armed() && !was_armed {
                self.clients.broadcast(&Event::new("armed", status.to_json()));
            } else if was_armed && !status.armed() {
                self.clients.broadcast(&Event::new("disarmed", Value::Object(Map::new())));
            }
            self.clients.broadcast(&Event::new("state_changed", Value::Object(report.to_fields())));
        }
        // A no-op when there is no window, as in unit tests.
        crate::window::publish_state(report, notify);
    }

    /// Saves a clip from the live ring. `Ok(None)` means there is no footage
    /// buffered yet.
    ///
    /// Broadcasts `clip_saved` here rather than at the call sites, because
    /// there are two of them and only one ever did it. `dispatch::clip` (the
    /// socket command) broadcast; `window::handle_action`'s `Action::Clip`
    /// (the hotkey and the tray) did not, so a clip taken with the hotkey was
    /// written to disk and no client was ever told. The desktop app's grid
    /// only learned about it on a reload — which is precisely the failure
    /// spec §10's stage-4 gate opens by forbidding: "clip appears in the grid
    /// within a second of the hotkey".
    ///
    /// `dispatch::clip`'s comment had predicted the hotkey path would need
    /// this and asked for it to live in one place. It stayed at that one call
    /// site instead, and the second caller arrived a plan later without it.
    /// Emitting from inside the function every caller must go through is what
    /// makes that structural rather than a rule to remember.
    pub fn clip(&self) -> Result<Option<ClipMeta>> {
        let game = self.lock_games().playing().map(|game| game.name.clone());
        let saved = self.ask_engine("not armed — send arm first", |engine| engine.clip(game))?;
        if let Some(meta) = &saved {
            // The one path the chime belongs to: something was captured off
            // the live ring, and the user may well be mid-game with no window
            // in front of them.
            self.record_saved_clip(meta, PlaySound::Yes);
        }
        Ok(saved)
    }

    /// Writes a screenshot from the live capture session.
    ///
    /// Armed-only, and it says so. A screenshot comes off the session that is
    /// already running, which is what makes it nearly free and what makes it
    /// correct inside fullscreen games. Unlike [`Self::clip`]'s, this refusal is
    /// read by people: the hotkey raises it in the window, where nothing is
    /// called "armed".
    pub fn screenshot(&self) -> Result<ShotMeta> {
        let meta = self.ask_engine(
            "Trix is not recording, so there is no picture to save",
            EngineHandle::screenshot,
        )?;
        // After the `recorder` lock is released, mirroring `record_saved_clip`
        // below: Task 7's hotkey path calls this function directly, the same
        // way `window::handle_action` calls `Daemon::clip` directly, so the
        // broadcast has to live here rather than in the dispatcher or it goes
        // missing for exactly the path that matters most. See
        // `record_saved_clip`'s comment for the clip-side version of this
        // mistake.
        self.record_saved_shot(&meta);
        Ok(meta)
    }

    /// Asks the live engine for something, or says why there is none. `idle` is
    /// the answer while nobody has asked for a recording.
    fn ask_engine<T>(&self, idle: &str, ask: impl FnOnce(&EngineHandle) -> Result<T>) -> Result<T> {
        let mut recorder = self.lock_recorder();
        // An engine that died within the last second has not been noticed yet.
        // It would answer "engine thread is gone", which helps nobody.
        recorder.reap(Instant::now());
        match recorder.session() {
            Some(session) => ask(session.engine()),
            None => bail!(recorder.refusal(idle)),
        }
    }

    /// One page of screenshots, newest first.
    ///
    /// Unlike the clip library, screenshots are **not** cached in memory: they
    /// are scanned from disk on demand. A screenshot has no sidecar to read, so
    /// a scan is a directory listing plus a 4 KB header read per file, and a
    /// cache would buy nothing while adding a second thing to keep in sync.
    pub fn shots_list(&self, offset: usize, limit: usize) -> ShotPage {
        let dir = shot::shots_dir(&self.clip_dir());
        let all = shot::scan(&dir).unwrap_or_else(|e| {
            // An unreadable folder is an empty tab, not a broken app: taking
            // screenshots still works, only browsing them is affected.
            tracing::warn!(dir = %dir.display(), error = %format!("{e:#}"), "could not scan screenshots");
            Vec::new()
        });
        ShotPage {
            total: all.len(),
            shots: all.into_iter().skip(offset).take(limit).collect(),
            offset,
        }
    }

    pub fn shots_delete(&self, id: &str) -> Result<()> {
        shot::delete(&shot::shots_dir(&self.clip_dir()), id)
    }

    pub fn shots_reveal(&self, id: &str) -> Result<()> {
        let path = self.shot_image_path(id)?;
        if !path.exists() {
            bail!("no screenshot {id}");
        }
        crate::reveal::in_explorer(&path)
            .with_context(|| format!("could not show screenshot {id} in Explorer"))
    }

    /// Puts an already-saved screenshot back on the clipboard.
    pub fn shots_copy(&self, id: &str) -> Result<()> {
        let path = self.shot_image_path(id)?;
        // `shots.copy` is reached from a dispatcher client thread, not the
        // capture thread every other WIC/MF caller runs on — see
        // `reveal.rs`'s `select` for the same distinction made for the shell.
        // This thread's COM apartment state is not something this code
        // controls, and it should not lean on `ensure_mf_started`'s
        // `MFStartup` call to have supplied one: that call only runs on
        // whichever thread reaches the `OnceLock` first, and every later
        // thread — including one that never calls `CoInitializeEx` itself —
        // gets the implicit-MTA behaviour once the process has an apartment at
        // all (see `thumb.rs`'s `encode_jpeg_sized` comment for that side of
        // it). Entering an apartment here defensively is cheap and correct
        // under all three `CoInitializeEx` outcomes regardless of which of
        // those states this thread is already in, so there is no reason to
        // depend on the process-wide side effect instead. Held across the
        // whole decode, not just the `CoCreateInstance` call, because the
        // guard's `CoUninitialize` on drop must not run while WIC objects
        // created under it are still alive.
        let _apartment = crate::com::Apartment::enter()?;
        let (bgra, width, height, stride) = trix_core::thumb::decode_jpeg_bgra(&path)
            .with_context(|| format!("could not read screenshot {id}"))?;
        trix_core::clipboard::copy_bgra(&bgra, width, height, stride)
    }

    /// The single place an id from the socket becomes a screenshot path.
    ///
    /// `shot::delete` validates its own id, but `reveal` and `copy` build a path
    /// before touching the file, so the whitelist has to run here too. Never
    /// reach a screenshot file any other way — the same seal `paths_for` gives
    /// the clip library.
    fn shot_image_path(&self, id: &str) -> Result<PathBuf> {
        if !library::is_valid_id(id) {
            bail!("{id:?} is not a screenshot id");
        }
        Ok(shot::image_path(&shot::shots_dir(&self.clip_dir()), id))
    }

    /// The configured screenshot combination, for the message pump to register.
    pub fn screenshot_hotkey(&self) -> String {
        self.lock_config().screenshot_hotkey.clone()
    }

    /// Takes a clip that has just been written to disk into the live library
    /// and tells every connected client about it.
    ///
    /// Split out of [`Self::clip`] so it can be tested. `clip` itself needs an
    /// armed engine with a real capture ring, so nothing in the suite can
    /// reach the lines below through it -- which is exactly how a saved clip
    /// went three plans without an event for the hotkey path. This half needs
    /// only a `ClipMeta`, so the guarantee that a recorded clip is an
    /// announced clip is now something a test can hold.
    ///
    /// `sound` is the one thing the two callers disagree about, and it is why
    /// this takes a parameter rather than always chiming. Everything else here
    /// -- the cache insert, the ceiling, the `clip_saved` broadcast -- has to
    /// happen for an export exactly as it does for a hotkey clip, which is why
    /// `export_clip` routes through this function instead of doing those three
    /// things by hand. The chime does not: it is the sound that has meant one
    /// thing since the feature shipped, "the replay hotkey fired", and hearing
    /// it because a window in front of you finished a trim you asked for is
    /// both redundant and, mid-game, actively confusing.
    fn record_saved_clip(&self, meta: &ClipMeta, sound: PlaySound) {
        // Read before the library lock is taken, not after. `config` is only
        // ever held alone or under `recorder` (see the lock ordering above), and
        // taking it after `library` here would introduce the first place in
        // the daemon where those two are held the other way round.
        //
        // Held once across both the toggle and the path lookup, rather than
        // two separate `lock_config` calls: `set_config` holds this same
        // lock across a merge, a Media Foundation decode, and a disk write,
        // and is reachable concurrently from a client dispatch thread and
        // the detached sound-dialog thread. Two reads here could straddle a
        // `config.set` between them and pair `clip_sound` from one config
        // generation with a path resolved from the next. `resolve_sound`
        // takes no lock of its own -- it only reads the guard already held
        // -- so this cannot deadlock the way calling `custom_sound_source`
        // while holding the guard would.
        let sound = match sound {
            PlaySound::No => None,
            PlaySound::Yes => {
                let config = self.lock_config();
                // `None` here means "do not play"; `Some(None)` means the
                // built-in chime, which is what `resolve_sound` returns for a
                // sound that is unset or has nowhere cached. `play` takes
                // `None` to mean the built-in chime either way.
                config.clip_sound.then(|| resolve_sound(&config, self.config_path.as_deref()))
            }
        };

        // Prepended, matching `library::scan`'s newest-first order. This is
        // the incremental update that keeps `library.list` off the disk
        // after startup (spec §5.2).
        self.lock_library().insert(0, meta.clone());
        let removed = self.enforce_library_ceiling();
        // After the insert, so a client that answers the event by calling
        // `library.list` cannot race ahead of the clip it was told about.
        match serde_json::to_value(meta) {
            Ok(mut data) => {
                if let Some(fields) = data.as_object_mut() {
                    let summary = self.list(0, 0);
                    fields.insert("library_total".into(), Value::from(summary.total));
                    fields.insert("library_bytes".into(), Value::from(summary.total_bytes));
                    fields.insert(
                        "removed_ids".into(),
                        Value::Array(removed.into_iter().map(Value::String).collect()),
                    );
                }
                self.clients.broadcast(&Event::new("clip_saved", data));
            }
            // `ClipMeta` is strings, integers and bools, so this cannot
            // actually happen -- but `panic = "abort"` leaves no room for
            // an `unwrap` on a path the hotkey reaches, and a clip that
            // saved is still saved even if nobody can be told.
            Err(e) => {
                tracing::error!(error = %e, "could not serialize a saved clip for clip_saved");
            }
        }

        // Last, after the clip is on disk and every client has been told. The
        // sound is feedback about a completed clip, so it goes behind
        // everything that makes the clip real.
        if let Some(custom) = sound {
            crate::sound::play(custom.as_deref());
        }
    }

    /// Tells every connected client that a screenshot has just been written,
    /// and plays the chime if configured to.
    ///
    /// Split out of [`Self::screenshot`] for the same reason
    /// [`Self::record_saved_clip`] is split out of [`Self::clip`]: the only
    /// thing this needs is a `ShotMeta`, so every caller — socket command
    /// today, hotkey in Task 7 — goes through the one place that announces a
    /// saved screenshot, rather than each caller having to remember to do it.
    /// Unlike clips, there is no in-memory cache to update and no ceiling to
    /// enforce here, because [`Self::shots_list`] scans the folder on demand.
    fn record_saved_shot(&self, meta: &ShotMeta) {
        // `config` is read fresh here rather than threaded down from
        // `screenshot`, which already reads it after the `recorder` lock is
        // released — see the lock ordering note at the top of this file.
        let play_sound = self.lock_config().screenshot_sound;

        // Broadcast before the sound, matching `record_saved_clip`: the event
        // is what makes the screenshot real to a client, and the chime is
        // feedback about that, not the other way round.
        match serde_json::to_value(meta) {
            Ok(data) => self.clients.broadcast(&Event::new("shot_saved", data)),
            // `ShotMeta` is strings, integers and bools, so this cannot
            // actually happen -- but `panic = "abort"` leaves no room for an
            // `unwrap` on a path the hotkey reaches, and a screenshot that
            // saved is still saved even if nobody can be told.
            Err(e) => {
                tracing::error!(error = %e, "could not serialize a saved screenshot for shot_saved");
            }
        }

        if play_sound {
            crate::sound::play_shot();
        }
    }

    /// How things stand.
    ///
    /// Never waits for the recorder, which is busy for seconds while it starts,
    /// stops or saves a clip: this is what a window asks before it shows
    /// anything. The answer then is what everyone was told last, and what comes
    /// of it is told as an event.
    pub fn status(&self) -> DaemonStatus {
        self.status_of(self.recorder_unless_busy().as_deref(), Instant::now())
    }

    pub(crate) fn input_level(&self) -> Value {
        let recorder = self.recorder_unless_busy();
        let session = recorder.as_deref().and_then(Recorder::session);
        let recording = recorder.is_none() || session.is_some();
        // Only what concerns the microphone: this is the answer to "why does
        // the meter not move", not to "is the recording up to date".
        let mut pending =
            session.map(|session| session.outdated(&self.settings_in_force())).unwrap_or_default();
        pending.retain(|key| ["mic_device", "mic_volume"].contains(key));
        let level = self.gains.input_level();
        let mut fields = Map::new();
        fields.insert("active".into(), Value::Bool(recording && level.active));
        fields.insert("peak".into(), Value::from(level.peak));
        fields.insert(
            "requires_rearm".into(),
            Value::Array(pending.into_iter().map(Value::from).collect()),
        );
        Value::Object(fields)
    }

    /// Takes the recorder as an argument rather than locking it, so `arm` can
    /// build the outcome's status without dropping and retaking the lock —
    /// which would leave a window where the answer describes a different state
    /// than the one just entered. `None` is one that is busy.
    fn status_of(&self, recorder: Option<&Recorder>, now: Instant) -> DaemonStatus {
        let (config, game) = {
            let config = self.lock_config();
            let games = self.lock_games();
            (games.in_force(&config), games.playing().map(|game| game.name.clone()))
        };
        let report = match recorder {
            Some(recorder) => recorder.report(now),
            None => self.lock_told().clone(),
        };
        let report = StateReport { game, ..report };
        let clip_dir = config.clip_dir_path().to_string_lossy().into_owned();
        // Read from the pump rather than carried on `Daemon`: the pump is what
        // binds them and the only thing that knows the outcome, and it is
        // forbidden from calling into `Daemon` to push it here (see
        // `window.rs`'s module comment). Both are `None` in a unit test, which
        // starts no pump — the honest answer for a process that never tried.
        let clip_hotkey_bound = crate::window::hotkey_bound(crate::window::HotkeyKind::Clip);
        let screenshot_hotkey_bound =
            crate::window::hotkey_bound(crate::window::HotkeyKind::Screenshot);
        let config_file_exists = self.config_file_exists();
        match recorder.and_then(Recorder::session) {
            // Armed: every field comes from the engine, so a `monitor_index`
            // changed in config since arming still reports what is *actually*
            // being captured.
            Some(session) => {
                let engine = session.engine().status();
                DaemonStatus {
                    report,
                    encoder: match engine.encoder.is_empty() {
                        true => None,
                        false => Some(engine.encoder),
                    },
                    monitor_index: engine.monitor_index,
                    ring_seconds_used: engine.ring_seconds_used,
                    ring_seconds_total: engine.ring_seconds_total,
                    clip_dir,
                    clip_hotkey_bound,
                    screenshot_hotkey_bound,
                    config_file_exists,
                }
            }
            // Idle or busy: the settings are the only truth there is.
            //
            // Except the hotkeys, which are bound whether or not anything is
            // armed — clipping is what arming is *for*, so a dead hotkey is
            // worth reporting to a user who has not armed yet most of all.
            None => DaemonStatus {
                report,
                encoder: None,
                monitor_index: config.monitor_index,
                ring_seconds_used: 0.0,
                ring_seconds_total: config.replay_seconds,
                clip_dir,
                clip_hotkey_bound,
                screenshot_hotkey_bound,
                config_file_exists,
            },
        }
    }

    // --- Games --------------------------------------------------------------

    /// The games with settings of their own, in the order they were added.
    pub fn games(&self) -> Vec<Game> {
        self.lock_games().list().to_vec()
    }

    /// `games.set`: puts `game` on the list, in place of the one with the same
    /// program, and answers with it as it now stands there.
    pub(crate) fn set_game(&self, game: Game) -> Result<Game> {
        let (set, counts) = self.change_games(|games, _| games.set(game));
        let game = set?;
        self.games_changed(counts);
        Ok(game)
    }

    /// `games.remove`: takes the game with this program off the list.
    pub(crate) fn remove_game(&self, exe: &str) -> Result<()> {
        let (removed, counts) = self.change_games(|games, _| games.remove(exe));
        removed?;
        self.games_changed(counts);
        Ok(())
    }

    /// Tells every client the new list. `counts` is whether the change is one to
    /// the game being played and a recording needs other settings for it.
    fn games_changed(&self, counts: bool) {
        if counts {
            self.settings_changed.store(true, Ordering::Release);
            self.restart_soon();
        }
        // Held while the list is read and sent, or of two changes at the same
        // moment the older list could be the last that clients hear of.
        let _in_turn = self.lock_published();
        match serde_json::to_value(self.games()) {
            Ok(games) => {
                let data = Map::from_iter([("games".to_string(), games)]);
                self.clients.broadcast(&Event::new("games_changed", Value::Object(data)));
            }
            Err(e) => tracing::error!(error = %e, "could not serialize the games"),
        }
    }

    // --- Configuration ------------------------------------------------------

    /// `config.get`: the effective config as a JSON object, plus
    /// `clip_dir_resolved`.
    ///
    /// The config's own keys come from its `Serialize` derive rather than a
    /// hand-written list, so a key added to `Config` later appears here without
    /// this file changing — which is what the key-set test in `dispatch.rs`
    /// pins down.
    ///
    /// `clip_dir_resolved` is not a config key and is not settable: `clip_dir`
    /// is empty by default and means "wherever the default is", and a settings
    /// page cannot show a user where their clips actually land without the
    /// daemon resolving it for them.
    /// Where clips are written, resolved. For the tray's "Open clips folder".
    pub fn clip_dir(&self) -> std::path::PathBuf {
        self.lock_config().clip_dir_path()
    }

    /// The configured clip hotkey, for `window::spawn`.
    ///
    /// Deliberately this one key rather than a whole-`Config` snapshot: a
    /// snapshot invites callers to read the other keys long after they have
    /// gone stale, and `config.set` can change any of them at any time. A
    /// changed hotkey is rebound live by `set_config` calling
    /// `window::rebind_hotkey` — but only when a pump is running and posting
    /// to it succeeds. `rebind_hotkey`'s own doc comment is the honest
    /// version of this: with no pump (unit tests, and the tail of shutdown)
    /// or a failed `PostMessageW`, the rebind is skipped entirely and the
    /// running registration — like this copy — stays stale until the next
    /// restart, exactly the behavior this feature exists to remove in the
    /// case where it does reach a live pump.
    pub fn clip_hotkey(&self) -> String {
        self.lock_config().clip_hotkey.clone()
    }

    /// Which mechanism the hotkeys should be listened for through.
    ///
    /// Read at startup to tell `window::spawn` how to bind, and again on every
    /// `config.set` that touches it. Parsed rather than handed over as the raw
    /// string, so an unreadable value falls back to standard in one place
    /// (`Config::hotkey_mode`) instead of at each call site.
    pub fn hotkey_mode(&self) -> trix_core::config::HotkeyMode {
        self.lock_config().hotkey_mode()
    }

    /// Whether the daemon should arm itself on startup without being asked.
    ///
    /// Read once, by `main`. Unlike `discord_presence` there is no loop to
    /// re-read it: turning it on mid-session must not arm anything, because a
    /// setting that armed on the spot would take the encoder from a user who
    /// was only saying what they want *next* time.
    pub fn auto_arm(&self) -> bool {
        self.lock_config().auto_arm
    }

    /// Whether Discord presence should be up right now.
    ///
    /// Read live on every poll rather than captured once at startup, which is
    /// the whole reason `presence.rs` is a loop: this is how a `config.set`
    /// toggle reaches the presence thread, and there is no other wiring
    /// between them.
    pub fn discord_presence_enabled(&self) -> bool {
        self.lock_config().discord_presence
    }

    /// The program in front, for the card on Discord.
    pub(crate) fn in_front(&self) -> Option<Front> {
        (self.front)()
    }

    /// The game that `front` is, as the card on Discord names it. `None` if it is
    /// no game that anybody knows, or while Steam is being asked what it is.
    ///
    /// Where Steam has installed it says more than what its program is called, and
    /// Steam itself is asked only if neither is on Trix's lists. What is on the
    /// user's own list is a game and has the name they gave it, as on its clips.
    pub(crate) fn named(&self, front: &Front) -> Option<Named> {
        let app = self.steam.at(&front.path);
        let known = app
            .as_ref()
            .and_then(known::on_steam)
            .or_else(|| known::find(&front.path, &front.title))
            .or_else(|| self.steam.says(app.as_ref()?));
        let own = self.lock_games().called(&front.exe).map(str::to_string);
        match known {
            Some(Known::Game(game)) => Some(Named { name: own.unwrap_or(game.name), ..game }),
            Some(Known::NoGame) | None => Some(Named { name: own?, logo: None }),
            Some(Known::NotYet) => None,
        }
    }

    /// The converted sound cache to play, if there is one.
    ///
    /// `None` covers two different situations a caller does not need to tell
    /// apart: `clip_sound_path` is empty, meaning the user is on the built-in
    /// chime, and `clip_sound_path` names a file but there is nowhere a
    /// converted copy could have been cached (`config_path` is `None` —
    /// `%APPDATA%` unset). Either way [`crate::sound::play`] is told the same
    /// thing, `None`, and plays the built-in chime.
    ///
    /// Locks `config` internally and hands back an owned path rather than the
    /// guard, following [`Self::clip_dir`] and [`Self::clip_hotkey`] above:
    /// `config` is only ever taken alone or under `recorder` (see the lock
    /// ordering note near the top of this file), and a method that handed the
    /// guard itself out to callers crate-wide would let a future one hold it
    /// across a call that also wants `recorder` or `clients`.
    pub(crate) fn custom_sound_source(&self) -> Option<PathBuf> {
        let config = self.lock_config();
        resolve_sound(&config, self.config_path.as_deref())
    }

    pub fn config_json(&self) -> Result<Value> {
        let config = self.lock_config();
        let mut object = config_object(&config)?;
        object.insert(
            "clip_dir_resolved".to_string(),
            Value::from(config.clip_dir_path().to_string_lossy().as_ref()),
        );
        object.insert("config_file_exists".to_string(), Value::Bool(self.config_file_exists()));
        // Overridden, not read from the file: the registry is the source of
        // truth for autostart (spec §7.3). A user who removed the Run entry in
        // regedit or a startup manager has disabled autostart, and a settings
        // page still showing the toggle on would be telling them otherwise.
        // The key exists in `Config` so it round-trips through `config.set`
        // and survives in the file; what it holds is advisory.
        let at_login = self.programs.at_login().is_some_and(crate::autostart::is_enabled);
        object.insert("autostart".to_string(), Value::Bool(at_login));
        Ok(Value::Object(object))
    }

    /// Spec §7.4's first run is "no config file", and `Config::load` never
    /// writes one, so this is an observation rather than a flag somebody has to
    /// remember to clear.
    ///
    /// Read from this daemon's own `config_path` rather than from
    /// `Config::path()`. They are the same thing in production, and very much
    /// not in a test: a static lookup would consult the developer's real
    /// `%APPDATA%\trix\config.toml` and answer `true` no matter what this
    /// daemon was pointed at.
    fn config_file_exists(&self) -> bool {
        self.config_path.as_ref().is_some_and(|path| path.is_file())
    }

    /// `config.set`: applies known keys, refuses unknown ones by name, writes
    /// the file, and reports which of the keys need a re-arm.
    ///
    /// Nothing is applied and nothing is written unless *every* key is
    /// acceptable — a settings page that sent five keys and got an error must
    /// not have to guess which two landed. "Acceptable" is three separate
    /// gates: the key is one `Config` has, its value is in range
    /// ([`NUMERIC_BOUNDS`]), and it deserializes at the right type. All three
    /// run before the file is opened.
    pub(crate) fn set_config(&self, values: &Map<String, Value>) -> Result<ConfigUpdate> {
        // The known-key set is read off a serialized `Config::default()`, not
        // listed here, for the same reason `config_json` serializes: a config
        // key added later is settable without anyone remembering this function
        // exists.
        let defaults = config_object(&Config::default())?;
        for key in values.keys() {
            if !defaults.contains_key(key) {
                let known: Vec<&str> = defaults.keys().map(String::as_str).collect();
                bail!("config.set: unknown key {key:?} (known keys: {})", known.join(", "));
            }
        }
        // Before the lock, before the merge, before the file: an out-of-range
        // value has cost nothing but the check by the time it is refused.
        check_ranges("config.set", values)?;

        // Held across the write, deliberately. `config.set` is a
        // read-modify-write of the whole file: two clients setting different
        // keys at once would otherwise each save a file built from what they
        // read, and the loser's key would silently revert. The cost is that a
        // concurrent `status` waits out a small write to local disk; the
        // alternative is a settings page that sometimes does not stick. This
        // does not touch the lock ordering documented above — `config` is only
        // ever taken alone or under `recorder`, never the other way around, and
        // nothing here locks `recorder` or `clients`.
        let mut config = self.lock_config();
        let base = config_object(&config)?;
        let mut merged = base.clone();
        for (key, value) in values {
            merged.insert(key.clone(), value.clone());
        }

        let updated: Config = match serde_json::from_value(Value::Object(merged)) {
            Ok(updated) => updated,
            // `from_value`'s message says what was wrong ("invalid type:
            // string, expected u32") but not *which* key, and a settings page
            // has to be able to point at the offending field. Re-applying one
            // key at a time finds it. This costs an extra deserialize per key
            // on a path that has already failed, and nothing at all otherwise.
            Err(e) => {
                for (key, value) in values {
                    let mut one = base.clone();
                    one.insert(key.clone(), value.clone());
                    if serde_json::from_value::<Config>(Value::Object(one)).is_err() {
                        bail!("config.set: {key:?} does not accept {value}: {e}");
                    }
                }
                bail!("config.set: {e}");
            }
        };

        // The last gate, and the only one that touches the filesystem. A
        // `clip_dir` naming somewhere that cannot take clips is refused here,
        // before the registry and before the file, so the all-or-nothing
        // contract holds: the caller is told no, the old directory is still in
        // force, and nothing was written. A settings page or the tray's folder
        // picker therefore cannot leave the user pointed at a folder that
        // silently swallows every clip.
        //
        // Guarded on the key being present, not run every time: this writes a
        // probe file, and five unrelated keys should not wake a possibly-absent
        // drive to save a bitrate. `updated` rather than the raw value, so an
        // empty string is checked as the default it resolves to.
        //
        // Not wrapped in a `config.set:` context like the errors above.
        // `ensure_writable` already names the directory and the OS's reason,
        // and this message is shown verbatim in the tray's folder-picker
        // message box, where "config.set" is jargon about a protocol the user
        // has never heard of.
        //
        // The comparison against the *old* config, taken while its guard is
        // still held, is what tells a real move from a `clip_dir` set to what
        // it already was. Both sides go through `clip_dir_path`, so clearing
        // the key back to "" counts as a move only when the default resolves
        // somewhere else. The rescan at the end of this function reads it.
        let mut clip_dir_moved = false;
        if values.contains_key("clip_dir") {
            library::ensure_writable(&updated.clip_dir_path())?;
            clip_dir_moved = updated.clip_dir_path() != config.clip_dir_path();
        }

        // Decoded here, before anything is written, for the same all-or-nothing
        // reason as the gate above: a file that is not audio must leave the
        // user with the sound they already had. The bytes are held rather than
        // written because the config file has not been saved yet -- a new cache
        // beside an unchanged config is exactly the mismatch this ordering
        // exists to prevent.
        //
        // Guarded on the key being present, so five unrelated keys do not start
        // Media Foundation to save a bitrate.
        let converted = if values.contains_key("clip_sound_path") {
            let chosen = updated.clip_sound_path.trim();
            if chosen.is_empty() {
                // Reset: nothing to convert, and the cache must go.
                Some(None)
            } else {
                Some(Some(
                    trix_core::sound::decode::to_wav(std::path::Path::new(chosen))
                        .context("that file cannot be used as a sound")?,
                ))
            }
        } else {
            None
        };

        // Disk first, then memory — the same order the clip library uses. A
        // failed write leaves the daemon agreeing with the file rather than
        // capturing at a setting no restart would reproduce.
        let path = self
            .config_path
            .as_deref()
            .context("there is nowhere to save the config — APPDATA is not set")?;

        // Before the file, not after. `autostart` lives in the registry
        // (spec §7.3), so this is the one key whose real write is not
        // `save_to`, and it can fail on its own. Doing it first keeps this
        // function's all-or-nothing contract: a registry failure here means
        // nothing was written and nothing was applied, exactly like a value
        // that failed validation. Writing the file first would instead leave
        // every *other* key in this call persisted to disk while the caller
        // was told the call failed — and live after the next restart.
        //
        // The residue if the file write below fails is the registry entry
        // alone, which is harmless: the registry is the source of truth, so
        // `config.get` reports what actually happened rather than a stale
        // file value.
        if values.contains_key("autostart") {
            let command = self.programs.at_login().context("could not find this program's path")?;
            crate::autostart::set_enabled(command, updated.autostart)
                .with_context(|| format!("could not set autostart to {}", updated.autostart))?;
        }

        updated.save_to(path).context("config.set could not save the config")?;

        // After the config is on disk, not before. A failed write here
        // (the rename in `write_sound_cache` is atomic, so it can only
        // leave the *previous* sound's cache standing, never a
        // half-written one) would once have been trusted forever:
        // `repair_sound_cache`'s old guard was only "does a cache file
        // exist," with no record of which sound produced it. The sidecar
        // written beside a fresh cache -- and removed beside a deleted one,
        // below -- is what fixed that: `needs_sound_cache_rebuild` now
        // rebuilds whenever the cache is missing, its sidecar is missing, or
        // the sidecar names something other than the configured sound, so a
        // stale pair left here is still caught at the very next startup even
        // if nothing below ran at all. Deleting the stale cache and its
        // sidecar here is not what keeps that invariant true -- the sidecar
        // is -- it only means the daemon stops playing the old sound now,
        // rather than waiting for a restart to find out.
        match converted {
            Some(Some(wav)) => {
                if let Err(e) = write_sound_cache(path, &wav, updated.clip_sound_path.trim()) {
                    tracing::warn!(error = %format!("{e:#}"), "could not save the converted sound");
                    // Checked and logged, not silent: this has a *correlated*
                    // trigger, not just an independent one. `PlaySoundW`
                    // holding `clip-sound.wav` open for a Test click or a
                    // clip saving while a new sound is being picked is
                    // exactly what makes the rename above fail with a
                    // sharing violation -- and this delete, targeting the
                    // same open file, then fails for the same reason. Left
                    // unchecked, that leaves config naming the new sound,
                    // the cache still holding the old one, and nothing in
                    // the log to explain why -- until the next startup's
                    // `repair_sound_cache` catches it via the sidecar below.
                    if let Err(e) = std::fs::remove_file(Config::sound_cache_path(path)) {
                        tracing::warn!(
                            error = %format!("{e:#}"),
                            "could not remove the stale sound cache; the previous sound will \
                             keep playing until the daemon restarts"
                        );
                    }
                    // Paired with the cache above, unconditionally: its job
                    // was to vouch for a cache this attempt just failed to
                    // produce, so it has nothing left to vouch for. Harmless
                    // either way the delete above went -- if it also failed,
                    // the previous cache and this sidecar still name the
                    // same (old) sound and agree with each other, but
                    // `clip_sound_path` in the config just saved above
                    // already names the *new* one, so the mismatch that
                    // sends the next startup's `repair_sound_cache` down the
                    // rebuild path is already there regardless of whether
                    // this file survives.
                    let _ = std::fs::remove_file(Config::sound_src_path(path));
                }
            }
            Some(None) => {
                // Best-effort: there is usually no cache to remove, because the
                // user was on the built-in sound already. Paired with the
                // sidecar so the two never disagree about a sound that was
                // just reset away.
                let _ = std::fs::remove_file(Config::sound_cache_path(path));
                let _ = std::fs::remove_file(Config::sound_src_path(path));
            }
            None => {}
        }

        let after = config_object(&updated)?;
        let mut accepted = Map::new();
        let mut requires_rearm = Vec::new();
        for key in values.keys() {
            if let Some(value) = after.get(key) {
                accepted.insert(key.clone(), value.clone());
            }
            if REQUIRES_REARM.contains(&key.as_str())
                || crosses_zero(key, base.get(key), after.get(key))
            {
                requires_rearm.push(key.clone());
            }
        }
        *config = updated;

        // After the write, like the hotkey rebind below and for the same
        // reason: a live session capturing at a level the user was told had
        // failed to save is exactly what this ordering prevents.
        let in_force = self.lock_games().in_force(&config);
        self.gains.set(in_force.system_volume, in_force.mic_volume);

        // After the write, not before: a rebind that beat a failed write would
        // leave the running hotkey and the saved hotkey disagreeing, and
        // `config.set` is all-or-nothing everywhere else.
        //
        // The mode is checked first and takes the whole branch, because
        // switching it re-binds *both* combinations by itself — running the
        // per-key rebinds underneath it would repeat work that was just done,
        // for the same specs, with the only difference being how many times
        // the pump is woken to do it.
        if values.contains_key("hotkey_mode") {
            crate::window::set_hotkey_mode(
                config.hotkey_mode(),
                &config.clip_hotkey,
                &config.screenshot_hotkey,
            );
        } else {
            if values.contains_key("clip_hotkey") {
                crate::window::rebind_hotkey(crate::window::HotkeyKind::Clip, &config.clip_hotkey);
            }
            // Same reasoning, same ordering, for the screenshot key: this is
            // what makes the `requires_rearm: []` computed above for
            // `screenshot_hotkey` an honest answer instead of one that is only
            // true after a restart.
            if values.contains_key("screenshot_hotkey") {
                crate::window::rebind_hotkey(
                    crate::window::HotkeyKind::Screenshot,
                    &config.screenshot_hotkey,
                );
            }
        }

        // Read under the same lock the write above just landed into, the same
        // way `config_json` computes it fresh rather than trusting a value
        // carried in from before the merge — `dispatch.rs` broadcasts this in
        // `config_changed` unconditionally, not only when `clip_dir` was one
        // of `values`, so a client always learns where clips land now.
        let clip_dir_resolved = config.clip_dir_path().to_string_lossy().into_owned();

        // The library cache was scanned against the *old* directory, and every
        // mutation since has kept it current for that one. A move invalidates
        // all of it at once: without this, `library.list` keeps answering with
        // clips that are no longer under the configured folder, a UI keeps
        // building `asset:` URLs that now resolve nowhere, and
        // `enforce_library_limit` prunes against ids whose files it can no
        // longer find.
        //
        // The guard is dropped first because `rescan_library` locks `config`
        // itself and this is a non-reentrant `Mutex`. Nothing below reads
        // `config` again -- `clip_dir_resolved` was taken from it on the line
        // above precisely so this drop is safe.
        //
        // A failed scan is a warning, not an error. The setting is written and
        // applied by now; answering `config.set` with a failure would tell the
        // user their folder change did not take when it did.
        if clip_dir_moved {
            drop(config);
            if let Err(e) = self.rescan_library() {
                tracing::warn!(
                    error = %format!("{e:#}"),
                    dir = %clip_dir_resolved,
                    "the new clips folder could not be scanned; the library list is stale"
                );
            }
        }

        self.settings_changed.store(true, Ordering::Release);
        Ok(ConfigUpdate { accepted, requires_rearm, clip_dir_resolved })
    }

    /// Rebuilds the converted sound if it does not match the configured one.
    ///
    /// Three things reach this state and none of them self-heal on their own:
    /// a `config.toml` edited by hand to name a different sound than the one
    /// the cache was built from, a cache (or its sidecar) someone deleted
    /// while tidying `%APPDATA%`, and a process that died between saving the
    /// config and writing the cache. [`needs_sound_cache_rebuild`] is the
    /// guard that catches all three -- see its own doc comment.
    ///
    /// Called at startup rather than from the constructor so no test builds a
    /// `Daemon` that starts Media Foundation.
    pub fn repair_sound_cache(&self) {
        let Some(config_path) = self.config_path.as_deref() else {
            return;
        };
        let chosen = self.lock_config().clip_sound_path.trim().to_string();
        let cache_exists = Config::sound_cache_path(config_path).exists();
        // A missing sidecar reads the same as one that disagrees -- both are
        // "cannot vouch for this cache" -- so a read failure (not there, not
        // valid UTF-8, whatever) collapses to `None` rather than being
        // threaded through as its own case.
        let sidecar = std::fs::read_to_string(Config::sound_src_path(config_path)).ok();
        if !needs_sound_cache_rebuild(&chosen, cache_exists, sidecar.as_deref()) {
            return;
        }

        match trix_core::sound::decode::to_wav(std::path::Path::new(&chosen)) {
            Ok(wav) => {
                if let Err(e) = write_sound_cache(config_path, &wav, &chosen) {
                    tracing::warn!(error = %format!("{e:#}"), "could not rebuild the clip sound");
                }
            }
            // The setting is deliberately left alone. Putting the file back and
            // restarting is then all it takes; clearing it here would quietly
            // discard a choice the user still wants.
            Err(e) => tracing::warn!(
                error = %format!("{e:#}"),
                sound = %chosen,
                "the chosen clip sound could not be read; using the built-in one"
            ),
        }
    }

    // --- Statistics ---------------------------------------------------------

    /// The live engine's counters, or `None` when nothing is being recorded.
    ///
    /// Private: [`Self::stats_json`] two methods below is the only caller, and
    /// a second one would be a second place that has to know `EngineStatus`
    /// only exists while armed.
    fn engine_status(&self) -> Option<EngineStatus> {
        let recorder = self.lock_recorder();
        if !recorder.recording(Instant::now()) {
            return None;
        }
        recorder.session().map(|session| session.engine().status())
    }

    /// How long the stats thread waits between `stats` events.
    pub fn stats_interval(&self) -> Duration {
        let seconds = self.lock_config().stats_seconds.max(DEFAULT_STATS_SECONDS);
        Duration::from_secs(u64::from(seconds))
    }

    /// The `stats` event's payload (spec §4.4), or `None` when nothing is
    /// armed — every counter in it comes from the live engine, and there is no
    /// honest value for "frames captured" without one.
    ///
    /// Built key by key with `Value::from` for the same reason
    /// [`DaemonStatus::to_json`] is: `serde_json::json!` hides an `unwrap` and
    /// this reaches the socket in a `panic = "abort"` build.
    ///
    /// No GPU memory numbers, deliberately. `StatsReporter` reads those off the
    /// capture session's D3D device; the daemon has no device even while armed,
    /// because the reporter lives *inside* the session. Standing a second DXGI
    /// device up in the daemon purely so it could report on itself would cost
    /// the memory this project exists to save. `trix_core::stats::working_set`
    /// needs no device and is what ships.
    pub fn stats_json(&self) -> Option<Value> {
        let engine = self.engine_status()?;
        let mut fields = Map::new();
        fields.insert(
            "encoder".to_string(),
            match engine.encoder.is_empty() {
                true => Value::Null,
                false => Value::from(engine.encoder.as_str()),
            },
        );
        fields.insert("monitor_index".to_string(), Value::from(engine.monitor_index));
        fields.insert("width".to_string(), Value::from(engine.width));
        fields.insert("height".to_string(), Value::from(engine.height));
        fields.insert("fps".to_string(), Value::from(engine.fps));
        fields.insert("ring_seconds_used".to_string(), Value::from(engine.ring_seconds_used));
        fields.insert("ring_seconds_total".to_string(), Value::from(engine.ring_seconds_total));
        fields.insert("frames".to_string(), Value::from(engine.frames));
        fields.insert("dropped".to_string(), Value::from(engine.dropped));
        fields.insert("paced".to_string(), Value::from(engine.paced));
        fields.insert("working_set".to_string(), Value::from(stats::working_set()));
        Some(Value::Object(fields))
    }

    // --- The clip library ---------------------------------------------------
    //
    // The cache in `self.library` *is* the library as far as the socket is
    // concerned (spec §5.2): `list` never touches the disk, and every mutation
    // writes the disk first and then updates the cache, so a failed write never
    // leaves a client believing something happened that did not.

    /// Deletes the oldest non-favorite clips until the library fits under
    /// `max_library_gb`, and evicts whatever went from the cache (spec §5.4).
    ///
    /// Runs *after* a save, never before: the clip the user just asked for is
    /// never the one deleted to make room for itself. That means the library
    /// can sit one clip over the ceiling until the next save, which is the
    /// right trade — a ceiling is a housekeeping convenience, and losing the
    /// clip you just pressed the hotkey for is the product failing at its job.
    ///
    /// A failed prune never fails the clip that triggered it. The clip is on
    /// disk and in the cache by the time this runs; reporting an error now
    /// would tell the user their clip did not save when it did.
    ///
    /// The cache eviction is not optional bookkeeping. `library.list` reads the
    /// cache and never the disk, so a pruned clip left in it would be a row
    /// whose file cannot be opened, that `total` still counts, and that
    /// `rename` would happily write an orphan sidecar for — the same ghost-row
    /// failure [`Daemon::delete`] evicts to prevent.
    fn enforce_library_ceiling(&self) -> Vec<String> {
        let (dir, max_gb) = {
            let config = self.lock_config();
            (config.clip_dir_path(), config.max_library_gb)
        };
        match library::prune_to_ceiling(&dir, max_gb) {
            Ok(removed) if removed.is_empty() => removed,
            Ok(removed) => {
                self.lock_library().retain(|clip| !removed.contains(&clip.id));
                tracing::info!(count = removed.len(), "the clip library ceiling pruned old clips");
                removed
            }
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "the clip library ceiling failed");
                Vec::new()
            }
        }
    }

    /// Re-reads the clip directory and replaces the cache.
    ///
    /// Still wired to no command: [`Daemon::new`] scans at startup and every
    /// mutation below keeps the cache current, which is the whole point of
    /// caching it. Three things need the seam anyway — [`Daemon::set_config`],
    /// where a `clip_dir` move invalidates the whole cache at once and there is
    /// nothing incremental to do about it; a test that wants a known library
    /// without depending on what the startup scan happened to see; and the
    /// `library.refresh` a later plan will want for "I deleted clips in
    /// Explorer behind your back", which is then a one-line dispatch arm rather
    /// than a new code path.
    pub fn rescan_library(&self) -> Result<()> {
        let dir = self.lock_config().clip_dir_path();
        let clips = scan_and_log(&dir)?;
        *self.lock_library() = clips;
        Ok(())
    }

    /// One page of the library, newest first — straight out of the cache, no
    /// disk access (spec §5.2).
    ///
    /// `limit` is already clamped to `MAX_LIST_LIMIT` by `Command::parse`, so
    /// it is not re-clamped here. `offset` is not, and does not need to be:
    /// `skip` past the end yields an empty iterator rather than the panic a
    /// slice range would give. An offset past the end is a short page, not an
    /// error — a UI paging a library that shrank under it should see the end of
    /// the list, not a failure.
    pub fn list(&self, offset: usize, limit: usize) -> LibraryPage {
        let library = self.lock_library();
        // Compute the summary under the same lock as the page. A client can
        // display the full size immediately and restart paging if a save,
        // prune, delete, or metadata edit moved the rows between requests.
        // Hashing cached metadata does not open any video or thumbnail files.
        let mut snapshot = DefaultHasher::new();
        let mut total_bytes = 0_u64;
        for clip in library.iter() {
            clip.id.hash(&mut snapshot);
            clip.bytes.hash(&mut snapshot);
            clip.title.hash(&mut snapshot);
            clip.favorite.hash(&mut snapshot);
            total_bytes = total_bytes.saturating_add(clip.bytes);
        }
        LibraryPage {
            total: library.len(),
            clips: library.iter().skip(offset).take(limit).cloned().collect(),
            offset,
            total_bytes,
            snapshot: format!("{:016x}", snapshot.finish()),
        }
    }

    /// Removes a clip's `.mp4`, `.json`, and `.jpg`, then drops it from the
    /// cache.
    ///
    /// The `.mp4` is the clip: if it is not there, there is nothing to delete
    /// and that is an error. The sidecar and the thumbnail are derived files —
    /// nothing writes a `.jpg` yet, and a sidecar can legitimately be missing
    /// on an adopted clip — so their absence is not.
    ///
    /// If it is just being sent, that stops first: the file is in use for as
    /// long.
    pub fn delete(&self, id: &str) -> Result<()> {
        let paths = self.paths_for(id)?;
        self.sharing.let_go(id);

        // A missing `.mp4` is still an error, but it is not a reason to stop:
        // the companion cleanup and the cache eviction below both have to run
        // either way. See the two comments on those steps.
        let mp4_was_missing = match std::fs::remove_file(paths.mp4()) {
            Ok(()) => false,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(e).with_context(|| format!("could not delete clip {id}")),
        };

        // The clip is gone whatever happens next, so a stuck sidecar or
        // thumbnail is logged rather than propagated: reporting a failed delete
        // for a clip that no longer exists would leave a UI showing a row whose
        // file it cannot open.
        //
        // This runs on the missing-`.mp4` path too, and that is the point. Once
        // the eviction below drops the row, no client can ever name this id
        // again — `library.list` reads the cache, and `library::scan` skips a
        // `.json` with no `.mp4` forever — so anything left here would be
        // unreachable litter the daemon could never be asked to remove. The
        // user deleting the `.mp4` in Explorer is exactly how that arises.
        for path in [paths.sidecar(), paths.thumb()] {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "the clip was deleted but one of its companion files was not"
                ),
            }
        }

        // The cache can be stale — the user may have deleted this clip in
        // Explorer while the daemon kept running. `library.list` still shows it
        // (cache-only reads are by design, spec §5.2), so without evicting here
        // the row would be stuck forever: there is no `library.refresh` in this
        // build, `total` would stay wrong until the daemon restarts, and a
        // `rename` on the ghost row would happily write an orphan `.json` next
        // to an `.mp4` that no longer exists. The brief only requires that a
        // missing `.mp4` be an error, not that the cache entry survive it, so
        // evicting does not contradict the plan — and
        // `an_unknown_but_wellformed_id_is_a_clean_error` still holds: that id
        // was never in the cache, so this is a no-op for it.
        self.lock_library().retain(|clip| clip.id != id);

        if mp4_was_missing {
            bail!("no clip {id} in the library")
        }
        Ok(())
    }

    /// Retitles a clip. The file never moves — the id is the filename stem and
    /// the title is metadata, so renaming cannot collide, cannot break a handle
    /// an open player is holding, and cannot invalidate the id a client is
    /// still using in other requests.
    pub fn rename(&self, id: &str, title: &str) -> Result<ClipMeta> {
        let title = title.trim();
        if title.is_empty() {
            bail!("a clip title cannot be blank");
        }
        self.edit_meta(id, |meta| meta.title = title.to_string())
    }

    /// The same write path as [`Daemon::rename`], with the star instead of the
    /// title.
    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<ClipMeta> {
        self.edit_meta(id, |meta| meta.favorite = favorite)
    }

    /// Shows the clip in Explorer, reusing a window that is already open on
    /// the clip folder instead of adding another one beside it.
    ///
    /// A missing `.mp4` is an error here and, unlike [`Daemon::delete`], does
    /// *not* evict the stale cache row. The asymmetry is deliberate: `delete`
    /// is a mutation the user asked for and its whole job is to make the row go
    /// away, so discovering the file was already gone is just an earlier route
    /// to the same outcome. `reveal` is read-shaped — a UI sends it on a click,
    /// sometimes on hover — and a read that silently deletes the row the user
    /// was pointing at would surprise far more than the stale row does. The
    /// stale row still has a route out: the `delete` the user reaches for next,
    /// or the `library.refresh` a later plan owns.
    ///
    /// The Explorer work is [`crate::reveal::in_explorer`]. What stays here is
    /// the part that must not move: the id goes through [`Self::paths_for`], so
    /// no path handed to the shell can have come from an unvalidated id.
    pub fn reveal(&self, id: &str) -> Result<()> {
        let paths = self.paths_for(id)?;
        if !paths.mp4().exists() {
            bail!("no clip {id} in the library");
        }
        crate::reveal::in_explorer(paths.mp4())
            .with_context(|| format!("could not show clip {id} in Explorer"))
    }

    /// Every keyframe position in a clip, for the trim bar's ticks, and how much
    /// of the file comes before each, for how large a part of it would be.
    ///
    /// [`Self::paths_for`] is the sealed choke point: it runs
    /// `library::is_valid_id` before it builds a single path, so a hostile id
    /// is refused here with no I/O. Never reach a clip file any other way —
    /// see the `mod clip_paths` doc comment for why that seal exists.
    ///
    /// Answers with the whole index rather than a page of it. A replay-buffer
    /// clip pinned to one keyframe per second yields tens of numbers, so
    /// paging would cost a protocol and buy nothing.
    pub(crate) fn keyframes(&self, clip_id: &str) -> Result<Value> {
        let paths = self.paths_for(clip_id)?;
        if !paths.mp4().is_file() {
            bail!("no clip {clip_id}");
        }
        let keys = export::keyframes(paths.mp4())
            .with_context(|| format!("could not index the keyframes of clip {clip_id}"))?;
        let mut out = Map::new();
        out.insert("clip_id".to_string(), Value::from(clip_id));
        let list = |of: fn(&export::Keyframe) -> u64| keys.iter().map(of).collect::<Vec<_>>();
        out.insert("keyframes".to_string(), Value::from(list(|key| key.at_ms)));
        out.insert("bytes".to_string(), Value::from(list(|key| key.bytes_before)));
        Ok(Value::Object(out))
    }

    /// Exports a range of a clip as a new clip in the library.
    ///
    /// Synchronous, like [`Self::clip`]: a fast-mode export is a stream copy of
    /// a few seconds and finishes well inside a socket round trip, so there is
    /// no worker thread and no progress event to subscribe to.
    ///
    /// The source is only ever read. Everything written goes to an id this
    /// function allocates — there is no caller-supplied destination, so no
    /// request can aim an export at a path of its own choosing, and
    /// `export_fast` refuses a destination that names the source anyway.
    pub(crate) fn export_clip(
        &self,
        clip_id: &str,
        start_ms: u64,
        end_ms: u64,
        mode: &str,
    ) -> Result<ClipMeta> {
        // Named rather than "invalid mode": `precise` is already on the wire
        // (see `Command::LibraryExport`) so it can arrive without a protocol
        // change, and a client that reads its own mode back learns the daemon
        // does not do that one yet instead of hunting a typo.
        if mode != "fast" {
            bail!("export mode \"{mode}\" is not supported yet; only \"fast\" is implemented");
        }
        let paths = self.paths_for(clip_id)?;
        if !paths.mp4().is_file() {
            bail!("no clip {clip_id}");
        }
        // The source's own sidecar carries the width/height/fps/encoder the
        // export inherits verbatim — a stream copy changes none of them — and
        // the duration the requested range is clamped against.
        let source_meta = library::read_sidecar(paths.sidecar())
            .with_context(|| format!("{clip_id} has no readable metadata"))?;
        let (start_ms, end_ms) = export::clamp_range(source_meta.duration_ms, start_ms, end_ms)
            .map_err(anyhow::Error::msg)?;

        let dir = paths.dir();
        let new_id = library::allocate_clip_id(dir)?;
        // The destination goes through the same sealed constructor as the
        // source, over the *same* directory. `allocate_clip_id` returns an id
        // `is_valid_id` accepts, so this cannot fail in practice — but routing
        // it through `ClipPaths` anyway keeps that type the only thing in this
        // crate that ever turns an id into a clip path, which is the whole
        // point of the seal. Reusing `dir` rather than re-reading the config
        // also means a `config.set` landing mid-export cannot allocate an id
        // against one folder and write the file into another.
        let new_paths = ClipPaths::for_id(dir.to_path_buf(), &new_id)?;

        // `allocate_clip_id` reserved `new_id` by creating the .mp4 empty, so
        // that a clip taken with the hotkey mid-export cannot be handed the
        // same wall-clock id and have its footage truncated out from under it.
        // The reservation is ours, so cleaning it up is ours too.
        //
        // This does *not* violate `export.rs`'s `BeforeCreating` rule, and the
        // distinction is the crux of why it is safe. That rule says: when an
        // attempt fails before `MFCreateSinkWriterFromURL`, whatever sits at
        // `dest` belongs to whoever put it there, so `export.rs` must not
        // delete it. Here the daemon *is* whoever put it there — it created
        // that file itself, one statement ago, for this export. So the two
        // halves stay honest: `export.rs` never touches a `dest` it did not
        // create, and `state.rs` cleans up the file it did.
        let outcome = match export::export_fast(export::FastExport {
            source: paths.mp4(),
            dest: new_paths.mp4(),
            start_ms,
            end_ms,
        }) {
            Ok(outcome) => outcome,
            Err(e) => {
                // `NotFound` is the ordinary case, not a problem: an attempt
                // that got as far as creating `dest` deletes it on the way out
                // (`with_video_only_retry`), so there is usually nothing left.
                match std::fs::remove_file(new_paths.mp4()) {
                    Ok(()) => {}
                    Err(remove) if remove.kind() == std::io::ErrorKind::NotFound => {}
                    // Worth a line rather than a silent `let _`: a reservation
                    // that will not delete is a zero-byte .mp4 in the clips
                    // folder, and while `library::scan` skips those so it can
                    // never become a broken grid card, it does hold the id
                    // against a clip saved in that same second.
                    Err(remove) => tracing::warn!(
                        clip = %new_id,
                        error = %remove,
                        "could not remove the reservation left by a failed export"
                    ),
                }
                return Err(e);
            }
        };

        // The source's thumbnail, copied. It is the source's first frame rather
        // than the trim's, which is wrong in the strict sense — but a grid card
        // with no image at all reads as a broken clip, and this export has no
        // decoder to pull the real frame from. Best-effort: a clip without a
        // preview is still a clip.
        let _ = std::fs::copy(paths.thumb(), new_paths.thumb());

        let meta = ClipMeta {
            id: new_id.clone(),
            title: format!("{} (trimmed)", source_meta.title),
            created: library::now_rfc3339_local(),
            // From the samples that were written, not from the range that was
            // asked for: the in-point snapped back to a keyframe.
            duration_ms: outcome.duration_ms,
            bytes: std::fs::metadata(new_paths.mp4()).map(|m| m.len()).unwrap_or(0),
            width: source_meta.width,
            height: source_meta.height,
            fps: source_meta.fps,
            encoder: source_meta.encoder.clone(),
            has_audio: outcome.has_audio,
            favorite: false,
            game: source_meta.game.clone(),
            shared: None,
        };
        // A sidecar that will not write is not a failed export: the `.mp4` is
        // on disk and `library::scan` synthesizes metadata for a bare clip, so
        // the user keeps their trim and loses only its title.
        if let Err(e) = library::write_sidecar(dir, &meta) {
            tracing::warn!(clip = %new_id, error = %format!("{e:#}"), "export saved without a sidecar");
        }

        // The same call `Daemon::clip` makes, which is what puts the export
        // into the live library cache and broadcasts `clip_saved`. Broadcasting
        // by hand here would announce a clip that `library.list` — cache-only
        // by design, spec §5.2 — could not then show, and would skip the
        // library-ceiling check that the bytes this export just added are
        // exactly what it exists to notice.
        //
        // Without the chime, though. It is the sound that has meant "the
        // replay hotkey fired" since the feature shipped, and an export is a
        // thing the user just asked for in a window they are looking at --
        // hearing the capture sound while armed and in-game reads as a clip
        // they did not take.
        self.record_saved_clip(&meta, PlaySound::No);
        Ok(meta)
    }

    /// The choke point every id-taking command goes through, and — because
    /// [`ClipPaths`] is sealed in its own submodule and [`ClipPaths::for_id`]
    /// is the only function anywhere that can build one — genuinely the only
    /// way to get a clip's paths from an id.
    ///
    /// Ids arrive from the socket and are concatenated into filesystem paths,
    /// so `for_id` validates *before* building any of them: a caller cannot
    /// get a `ClipPaths` without having passed the check, and a command added
    /// later cannot forget it without also having nowhere to get one from.
    /// That is a real, compiler-checked guarantee now, not just a hopeful
    /// comment — see the `mod clip_paths` doc comment above for why the
    /// struct had to move into its own module to make it one. It is also not
    /// a claim that the only way to *touch a clip file* changed:
    /// `Config::clip_dir_path` and `library::{mp4_path, sidecar_path,
    /// thumb_path}` are all still `pub` and still validate nothing on their
    /// own — `status_of`, `new`, and `rescan_library` call `clip_dir_path`
    /// directly, deliberately, because none of them take an id to validate in
    /// the first place. What changed is narrower, and stating it precisely
    /// matters more than stating it strongly: **no path a `ClipPaths` hands
    /// out can have come from an unvalidated id**, and no code in this crate
    /// currently reaches a clip file by any other route. Someone determined
    /// could still write `library::mp4_path(&self.lock_config().clip_dir_path(),
    /// id)` in two lines and it would compile — the seal makes the safe road
    /// the obvious one and the unsafe road a visible detour, which is what a
    /// compiler can buy here. It does not make the unsafe road impossible. The
    /// check itself is `trix_core::library::is_valid_id` — a whitelist of
    /// digits and underscores, which cannot express `..`, a separator, a
    /// drive letter, or a UNC prefix — and nothing here touches the disk, so
    /// a rejected id has caused no I/O at all.
    fn paths_for(&self, id: &str) -> Result<ClipPaths> {
        let dir = self.lock_config().clip_dir_path();
        ClipPaths::for_id(dir, id)
    }

    /// The video of a clip, whether or not it is there.
    pub(crate) fn clip_path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.paths_for(id)?.mp4().to_path_buf())
    }

    /// A clip as the library has it.
    pub(crate) fn known_clip(&self, id: &str) -> Result<ClipMeta> {
        self.paths_for(id)?;
        let library = self.lock_library();
        let known = library.iter().find(|clip| clip.id == id);
        known.cloned().with_context(|| format!("no clip {id} in the library"))
    }

    /// Disk first, then cache. Shared by `rename` and `set_favorite` so the two
    /// cannot drift on validation, on ordering, or on what a failed write
    /// leaves behind.
    ///
    /// The lock is taken twice — once to copy the entry out, once to put the
    /// edited one back — rather than held across `write_sidecar`, so a slow or
    /// hung disk cannot block every other client's `list`. The window that
    /// opens is a concurrent edit of the *same clip*, whose loser is simply the
    /// earlier write; there is one desktop user behind this socket, and the
    /// alternative costs every reader.
    ///
    /// The same window has a second shape: `edit_meta` racing `delete` on the
    /// same id. If `delete` wins first, this function's cache lookup above
    /// already fails it cleanly. If `edit_meta` wins the read and `delete`
    /// removes the `.mp4` before `write_sidecar` below runs, this call still
    /// returns `Ok` — it writes a fresh orphan `.json` for a clip whose `.mp4`
    /// is already gone, and the final `iter_mut().find` silently no-ops
    /// because `delete` has already evicted the cache entry. No behaviour
    /// change here either — one desktop user, acceptable — but worth knowing
    /// if `delete` is ever made to hold this lock across its own write.
    pub(crate) fn edit_meta(&self, id: &str, edit: impl FnOnce(&mut ClipMeta)) -> Result<ClipMeta> {
        let paths = self.paths_for(id)?;
        let mut meta = self.known_clip(id)?;
        edit(&mut meta);

        // The sidecar is rewritten before the cache is touched: if this fails,
        // the client gets an error and the cache still matches the disk. The
        // other order would answer "renamed" about a title that vanishes at the
        // next scan.
        library::write_sidecar(paths.dir(), &meta)
            .with_context(|| format!("could not update clip {id}"))?;

        if let Some(entry) = self.lock_library().iter_mut().find(|clip| clip.id == id) {
            *entry = meta.clone();
        }
        Ok(meta)
    }

    // Poisoning is recovered from rather than unwrapped: `lock().unwrap()` is a
    // panicking call on a path reachable straight from a socket message, and
    // the Global Constraints forbid those outright. See the same note in
    // `clients.rs`.
    fn lock_recorder(&self) -> MutexGuard<'_, Recorder> {
        self.recorder.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `None` if the recorder is busy with something that takes longer than a
    /// moment. Everyone who only looks at it is done with it in no time.
    fn recorder_unless_busy(&self) -> Option<MutexGuard<'_, Recorder>> {
        const MOMENT: Duration = Duration::from_millis(30);
        let asked = Instant::now();
        loop {
            match self.recorder.try_lock() {
                Ok(recorder) => return Some(recorder),
                Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) if asked.elapsed() >= MOMENT => return None,
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    fn lock_told(&self) -> MutexGuard<'_, StateReport> {
        self.told.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_published(&self) -> MutexGuard<'_, Published> {
        self.published.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_config(&self) -> MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_games(&self) -> MutexGuard<'_, Games> {
        self.games.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_library(&self) -> MutexGuard<'_, Vec<ClipMeta>> {
        self.library.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The converted sound cache to play, if there is one, given an already-held
/// `Config` and the daemon's `config_path`.
///
/// Pure and lock-free by design: [`Daemon::custom_sound_source`] takes the
/// `config` lock itself and delegates here, while [`Daemon::record_saved_clip`]
/// reads `clip_sound` and resolves the path under one guard it already holds.
/// Neither caller may lock `config` a second time from in here without
/// deadlocking a non-reentrant `Mutex`, so this function must never do so.
///
/// `None` covers two different situations a caller does not need to tell
/// apart: `clip_sound_path` is empty, meaning the user is on the built-in
/// chime, and `clip_sound_path` names a file but there is nowhere a converted
/// copy could have been cached (`config_path` is `None` — `%APPDATA%` unset).
/// Either way [`crate::sound::play`] is told the same thing, `None`, and
/// plays the built-in chime.
fn resolve_sound(config: &Config, config_path: Option<&Path>) -> Option<PathBuf> {
    if config.clip_sound_path.trim().is_empty() {
        None
    } else {
        config_path.map(Config::sound_cache_path)
    }
}

/// The decision [`Daemon::repair_sound_cache`] acts on: does the cache on
/// disk need rebuilding before it can be trusted to match `chosen`?
///
/// Pulled out as a pure function, with no filesystem access of its own, so it
/// can be tested without Media Foundation -- everything about *deciding*
/// whether to rebuild is ordinary string and boolean logic; only the rebuild
/// itself needs MF. `sidecar` is `None` for "missing, unreadable, or never
/// written" -- callers are not expected to distinguish those, because none of
/// them earn a different answer here.
///
/// A cache file existing on its own says nothing about which sound produced
/// it. Three ordinary situations reach this guard with a cache present that
/// does not match `chosen`, and none of them self-heal without it: a
/// `config.toml` edited by hand to name a different file than the one last
/// converted, a process that died between saving the config and writing the
/// cache, and a cache write that failed after the sidecar from the *previous*
/// sound had already been cleaned up (or vice versa). The sidecar is what
/// turns "a cache exists" into "a cache exists *for this sound*": a rebuild
/// is needed exactly when there is a configured sound and the cache cannot be
/// shown to match it, i.e. is missing, or its sidecar is missing, or its
/// sidecar names something other than `chosen`.
fn needs_sound_cache_rebuild(chosen: &str, cache_exists: bool, sidecar: Option<&str>) -> bool {
    if chosen.is_empty() {
        // Nothing configured, so there is nothing to rebuild -- `resolve_sound`
        // never looks at the cache when `clip_sound_path` is empty, and
        // `config.set`'s reset path is what deletes it.
        return false;
    }
    if !cache_exists {
        return true;
    }
    sidecar != Some(chosen)
}

/// Writes the converted sound beside the config file, through a temporary
/// name, then records `source` in the sidecar beside it.
///
/// Temp-then-rename rather than a direct write: a half-written cache is a valid
/// path with an invalid file at it, and `PlaySound` answers that with silence.
/// A rename on the same volume is atomic, so the cache is either the old sound
/// or the new one and never a prefix of either.
///
/// An `Err` from this function means exactly one thing: the cache file is not
/// in place, because the temp write or the rename that publishes it failed.
/// That is the only case a caller needs to reason about -- `set_config`'s
/// caller deletes whatever is at the final path on `Err` precisely because an
/// `Err` here guarantees that file, if it exists at all, is stale (built for
/// some earlier sound, or never built).
///
/// The sidecar is written only after that rename lands, so it is never in
/// place ahead of the cache it describes -- and its write is best-effort. A
/// cache that landed correctly must never be thrown away over a bookkeeping
/// file failing to write beside it, so a failed sidecar write is logged and
/// swallowed rather than returned: a missing sidecar is already one of
/// [`needs_sound_cache_rebuild`]'s own rebuild conditions, so the next
/// startup's `repair_sound_cache` heals it without anyone having to notice in
/// between.
fn write_sound_cache(config_path: &std::path::Path, wav: &[u8], source: &str) -> Result<()> {
    let final_path = Config::sound_cache_path(config_path);
    let temp_path = final_path.with_extension("wav.tmp");
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    std::fs::write(&temp_path, wav)
        .with_context(|| format!("could not write {}", temp_path.display()))?;
    if let Err(e) = std::fs::rename(&temp_path, &final_path) {
        // Best-effort: a failed rename must not also leave the temp file
        // behind. Nothing else ever revisits `clip-sound.wav.tmp`, so
        // without this an error return here would litter it permanently.
        let _ = std::fs::remove_file(&temp_path);
        return Err(e).with_context(|| format!("could not replace {}", final_path.display()));
    }
    let sidecar_path = Config::sound_src_path(config_path);
    if let Err(e) = std::fs::write(&sidecar_path, source) {
        // Not `?`: the cache above is already on disk and correct, and
        // failing this call over the sidecar would make its caller delete
        // that good cache believing it was never written at all. A missing
        // sidecar reads as "needs rebuild" on its own, so this heals itself
        // at the next startup instead.
        tracing::warn!(
            error = %format!("{e:#}"),
            path = %sidecar_path.display(),
            "the sound cache landed but its sidecar could not be written; the next startup \
             will rebuild it"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::games::fake::{Program, game};
    use crate::helper::tests::Scripts;
    use crate::steam;
    use crate::steam::tests::Library;

    fn meta(id: &str) -> ClipMeta {
        ClipMeta {
            id: id.to_string(),
            title: format!("clip_{id}"),
            created: "2026-07-26T10:00:00+03:00".into(),
            duration_ms: 15_000,
            bytes: 5,
            width: 1920,
            height: 1080,
            fps: 60,
            encoder: "test".into(),
            has_audio: true,
            favorite: false,
            game: None,
            shared: None,
        }
    }

    fn fixture(name: &str) -> (Daemon, PathBuf) {
        let dir = std::env::temp_dir().join(format!("trix-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for id in ["20260726_100000", "20260726_110000", "20260726_120000"] {
            std::fs::write(trix_core::library::mp4_path(&dir, id), b"video").unwrap();
            trix_core::library::write_sidecar(&dir, &meta(id)).unwrap();
        }
        let config = Config { clip_dir: dir.to_string_lossy().into_owned(), ..Config::default() };
        let daemon = Daemon::new_at(config, None);
        daemon.rescan_library().unwrap();
        (daemon, dir)
    }

    /// A daemon that touches neither of the developer's real files, for the
    /// tests that need no clips at all.
    ///
    /// These were written as `Daemon::new(Config::default())`, which is the
    /// production constructor: it resolves `config_path` from `Config::path()`
    /// — the live `%APPDATA%\trix\config.toml` — and runs the startup library
    /// scan over the real `Videos\Trix`. So `disarm_when_idle_is_not_an_error`
    /// and its neighbours walked the user's actual footage on every
    /// `cargo test --workspace`, and the `config.set` tests were aimed at their
    /// actual settings. Nothing was ever written, because those tests reject
    /// before the write — but that is a property of the assertions, not of the
    /// fixture, and this crate already had the seam (`Daemon::new_at`) in three
    /// other places with a doc comment explaining exactly why it matters.
    ///
    /// `config_path` is `None`, so a `config.set` has nowhere to go. `clip_dir`
    /// is a scratch path that is deliberately never created — `library::scan`
    /// reports a missing directory as an empty library — so this does no
    /// filesystem I/O and leaves nothing to clean up.
    fn idle(name: &str, config: Config) -> Daemon {
        let dir = std::env::temp_dir().join(format!("trix-idle-{name}-{}", std::process::id()));
        Daemon::new_at(Config { clip_dir: dir.to_string_lossy().into_owned(), ..config }, None)
    }

    /// A daemon whose `config.set` really writes, to a scratch file the test
    /// owns.
    ///
    /// Both halves of the isolation are required, and a scratch `%APPDATA%`
    /// would supply neither: `Daemon::new_at` takes the config path directly,
    /// and `clip_dir` is a key *inside* that config whose empty default
    /// resolves to the developer's real `%USERPROFILE%\Videos\Trix` no matter
    /// what `%APPDATA%` says. A test that writes a config must own both or it
    /// is editing the settings of whoever ran `cargo test`.
    fn writable(name: &str) -> (Daemon, PathBuf) {
        let dir = std::env::temp_dir().join(format!("trix-vol-{name}-{}", std::process::id()));
        // The name is only unique per process id, and a test that fails an
        // assertion never reaches its `cleanup`. Without this, a reused pid
        // inherits the previous run's `config.toml` and clips.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch directory");
        let config = Config {
            clip_dir: dir.join("clips").to_string_lossy().into_owned(),
            ..Config::default()
        };
        (Daemon::new_at(config, Some(dir.join("config.toml"))), dir)
    }

    /// The card on Discord has the name the user gave a game, as its clips do, and for
    /// all others the one that Discord has.
    #[test]
    fn a_game_has_the_same_name_on_the_card_as_on_its_clips() {
        let (daemon, dir) = writable("named");
        let named = |folder, exe| {
            let front = Program::within(folder, exe).in_front().unwrap();
            daemon.named(&front).map(|game| (game.name, game.logo.is_some()))
        };
        let cs2 = || named(r"D:\cs\game\bin\win64", "cs2.exe");
        assert_eq!(cs2(), Some(("Counter-Strike 2".to_string(), true)));
        assert_eq!(named(r"C:\Games", "huniepop.exe"), Some(("HuniePop".to_string(), true)));
        assert_eq!(named(r"C:\Work", "own.exe"), None);

        for (exe, name) in [("cs2.exe", "CS"), ("own.exe", "My game")] {
            daemon.set_game(game(exe, name, Value::Null)).unwrap();
        }
        assert_eq!(cs2(), Some(("CS".to_string(), true)));
        assert_eq!(named(r"C:\Work", "own.exe"), Some(("My game".to_string(), false)));
        cleanup(&dir);
    }

    /// Where Steam has installed it says more than what its program is called, and Steam
    /// knows a game on the day it comes out.
    #[test]
    fn a_game_on_steam_is_named_whatever_its_program_is_called() {
        let (mut daemon, dir) = writable("named-steam");
        let (library, scripts) = (Library::new("card"), Scripts::new("steam-card"));
        let answer = r#"{"word":"on_steam","app":{"number":4000000001,"kind":"game"}}"#;
        scripts.on("ask_steam", &[answer]);
        daemon.steam.ask_with(scripts.sender());
        for (number, name, folder) in [
            (4_262_460, "ROB RUN", "Rob Run"),
            (339_800, "HuniePop", "HuniePop"),
            (4_000_000_001, "Brand New™", "New"),
            (70, "Half-Life", "Half-Life"),
            (10, "Counter-Strike", "Half-Life"),
            (1_938_090, "Call of Duty®", "Call of Duty HQ"),
            (431_730, "Aseprite", "Aseprite"),
        ] {
            library.has(number, name, folder);
        }
        let named = |daemon: &Daemon, program: &str| {
            let path = library.path(program);
            let exe = program.rsplit('\\').next().unwrap().to_string();
            let front = Front { exe, path, title: String::new(), runs: Arc::new(|| true) };
            daemon.named(&front).map(|game| (game.name, game.logo.is_some()))
        };
        let called = |name: &str, logo| Some((name.to_string(), logo));
        assert_eq!(named(&daemon, r"Rob Run\ROB RUN.exe"), called("ROB RUN", true));
        // On the list this program is another game wherever it lies.
        assert_eq!(named(&daemon, r"Rob Run\cs2.exe"), called("ROB RUN", true));
        assert_eq!(named(&daemon, r"HuniePop\any.exe"), called("HuniePop", true));
        assert_eq!(named(&daemon, r"Aseprite\draw.exe"), None, "nobody plays that");
        // Here the program says more.
        assert_eq!(named(&daemon, r"Half-Life\hl.exe"), called("Half-Life", true));
        let black_ops = named(&daemon, r"Call of Duty HQ\cod25\cod25-cod.exe");
        assert_eq!(black_ops, called("Call of Duty: Black Ops 7", true));
        assert_eq!(scripts.asked(), [], "Trix knows all of these");

        assert_eq!(named(&daemon, r"New\new.exe"), None, "Steam has not said yet what it is");
        steam::tests::said(|| named(&daemon, r"New\new.exe").is_some());
        assert_eq!(named(&daemon, r"New\new.exe"), called("Brand New", false));
        assert_eq!(scripts.asked().len(), 1);

        for (exe, name) in [("new.exe", "Mine"), ("any.exe", "Hm"), ("draw.exe", "Drawing")] {
            daemon.set_game(game(exe, name, Value::Null)).unwrap();
        }
        assert_eq!(named(&daemon, r"New\new.exe"), called("Mine", false));
        assert_eq!(named(&daemon, r"HuniePop\any.exe"), called("Hm", true));
        assert_eq!(named(&daemon, r"Aseprite\draw.exe"), called("Drawing", false));
        cleanup(&dir);
    }

    /// Removes a `writable` scratch directory. Best-effort: a leaked temp
    /// directory is not worth failing a passing test over.
    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A daemon whose `config.set` writes to a scratch file rather than the
    /// developer's real `%APPDATA%\trix\config.toml`, returning both halves of
    /// the isolation the sound tests below need: the scratch config path
    /// (`Config::sound_cache_path` derives the cache from it) and the scratch
    /// `clip_dir`.
    ///
    /// `dispatch.rs` has a helper of the same name and shape, but it is
    /// private to that module's own test module and out of scope here, so
    /// this is state.rs's own copy rather than a shared import.
    fn with_scratch_config(name: &str) -> (Daemon, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("trix-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let config = Config { clip_dir: dir.to_string_lossy().into_owned(), ..Config::default() };
        (Daemon::new_at(config, Some(path.clone())), path, dir)
    }

    /// `config.get` must report the registry, not the file (spec §7.3).
    ///
    /// Loads the daemon with the *opposite* of whatever the registry actually
    /// says, so the two disagree and only one answer can be right. Asserting
    /// against `is_enabled()` alone would re-implement the override in its own
    /// assertion and pass no matter what `config_json` did; this fails the
    /// moment the override line is dropped, on a machine in either state.
    ///
    /// Read-only — it never writes a Run entry.
    #[test]
    fn config_get_reports_the_registry_and_not_the_config_file() {
        let daemon = |autostart| idle("autostart", Config { autostart, ..Config::default() });
        let truth = daemon(false).programs().at_login().is_some_and(crate::autostart::is_enabled);
        let daemon = daemon(!truth);

        let json = daemon.config_json().unwrap();
        assert_eq!(
            json.get("autostart"),
            Some(&Value::Bool(truth)),
            "the Run entry decides, whatever the config file holds"
        );
    }

    #[test]
    fn list_pages_newest_first_and_clamps_past_the_end() {
        let (daemon, dir) = fixture("list");

        let page = daemon.list(0, 2);
        assert_eq!(page.total, 3, "total is the unpaged count — the UI needs it for \"3 of 47\"");
        let ids: Vec<&str> = page.clips.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["20260726_120000", "20260726_110000"]);

        let page = daemon.list(2, 50);
        assert_eq!(page.clips.len(), 1, "a short final page, not an error");

        let page = daemon.list(99, 50);
        assert!(page.clips.is_empty(), "an offset past the end is empty, not a panic");
        assert_eq!(page.total, 3);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn large_library_pages_share_the_full_size_and_detect_changes() {
        let daemon = idle("large-library", Config::default());
        *daemon.lock_library() = (0..1205)
            .map(|index| ClipMeta { bytes: 5_000_000, ..meta(&format!("clip-{index}")) })
            .collect();

        let first = daemon.list(0, 200);
        let last = daemon.list(1200, 200);
        assert_eq!(first.total, 1205);
        assert_eq!(first.clips.len(), 200);
        assert_eq!(last.clips.len(), 5);
        assert_eq!(first.total_bytes, 6_025_000_000);
        assert_eq!(last.total_bytes, first.total_bytes);
        assert_eq!(last.snapshot, first.snapshot);

        daemon.lock_library()[0].favorite = true;
        let edited = daemon.list(0, 200);
        assert_ne!(edited.snapshot, first.snapshot);
        assert_eq!(edited.total_bytes, first.total_bytes);
        daemon.lock_library().pop();
        let shortened = daemon.list(0, 200);
        assert_ne!(shortened.snapshot, edited.snapshot);
        assert_eq!(shortened.total, 1204);
        assert_eq!(shortened.total_bytes, 6_020_000_000);
    }

    /// The security boundary. Every id-taking command runs through the same
    /// check; if one forgets, this catches it.
    ///
    /// `delete` and `reveal` are proven by the `canary` id, which really would
    /// hit `canary.mp4` if validation were skipped — that is the load-bearing
    /// case. `rename` and `favorite` cannot be proven the same way: both go
    /// through `edit_meta`, whose cache lookup fails on all five of these ids
    /// regardless of whether `is_valid_id` ran (none of them name a clip
    /// `library::scan` would ever have adopted, since `scan` itself filters
    /// through `is_valid_id`). So for those two, `is_err()` alone would pass
    /// even with the check ripped out — what has to be asserted is the error
    /// *text*, which distinguishes "refused at the boundary" from "fell
    /// through to a `NotFound` lookup".
    #[test]
    fn every_id_command_rejects_a_traversal_attempt() {
        let (daemon, dir) = fixture("traversal");
        let canary = dir.join("canary.mp4");
        std::fs::write(&canary, b"must survive").unwrap();

        for evil in [
            "../../../Windows/System32/config/SAM",
            r"..\..\secrets",
            "x/../y",
            "canary",
            r"C:\Windows\System32\drivers\etc\hosts",
        ] {
            assert!(daemon.delete(evil).is_err(), "delete accepted {evil:?}");

            let rename_err = daemon.rename(evil, "x").unwrap_err().to_string();
            assert!(
                rename_err.contains("is not a valid clip id"),
                "rename on {evil:?} must be refused at validation, not fall through to a lookup: {rename_err}"
            );

            let favorite_err = daemon.set_favorite(evil, true).unwrap_err().to_string();
            assert!(
                favorite_err.contains("is not a valid clip id"),
                "favorite on {evil:?} must be refused at validation, not fall through to a lookup: {favorite_err}"
            );

            assert!(daemon.reveal(evil).is_err(), "reveal accepted {evil:?}");
        }
        assert!(canary.exists(), "a rejected id must not have touched the filesystem");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rename_edits_the_title_and_never_moves_the_file() {
        let (daemon, dir) = fixture("rename");
        let id = "20260726_110000";

        daemon.rename(id, "Ace on Ascent").unwrap();

        let on_disk =
            trix_core::library::read_sidecar(&trix_core::library::sidecar_path(&dir, id)).unwrap();
        assert_eq!(on_disk.title, "Ace on Ascent");
        assert_eq!(on_disk.id, id, "the id is the file stem and never changes");
        assert!(
            trix_core::library::mp4_path(&dir, id).exists(),
            "renaming edits metadata only — no collision logic, no broken handles"
        );

        let cached = daemon.list(0, 50);
        let entry = cached.clips.iter().find(|c| c.id == id).unwrap();
        assert_eq!(entry.title, "Ace on Ascent", "the cache must not go stale");

        assert!(daemon.rename(id, "   ").is_err(), "a blank title is not a rename");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn delete_removes_all_three_sidecar_files_and_the_cache_entry() {
        let (daemon, dir) = fixture("delete");
        let id = "20260726_100000";
        // Nothing writes thumbnails yet; deletion must already handle one.
        std::fs::write(trix_core::library::thumb_path(&dir, id), b"jpeg").unwrap();

        daemon.delete(id).unwrap();

        assert!(!trix_core::library::mp4_path(&dir, id).exists());
        assert!(!trix_core::library::sidecar_path(&dir, id).exists());
        assert!(!trix_core::library::thumb_path(&dir, id).exists());
        assert_eq!(daemon.list(0, 50).total, 2);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An id that is valid syntax but names no clip is a clean error, not a
    /// panic and not a silent success.
    #[test]
    fn an_unknown_but_wellformed_id_is_a_clean_error() {
        let (daemon, dir) = fixture("unknown");

        let err = daemon.delete("20991231_235959").unwrap_err().to_string();
        assert!(err.contains("20991231_235959"), "the error should name the clip: {err}");
        assert!(daemon.rename("20991231_235959", "x").is_err());
        assert_eq!(daemon.list(0, 50).total, 3, "a failed delete changed nothing");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clip deleted in Explorer while the daemon keeps running: `library.list`
    /// still shows it, because cache-only reads are by design (spec §5.2). But
    /// there is no `library.refresh` in this build, so a `delete` that fails
    /// with `NotFound` has to evict the cache entry itself — otherwise the row
    /// is stuck forever and `total` stays wrong until the daemon restarts, and
    /// a `rename` on the ghost would write an orphan `.json` for an `.mp4` that
    /// no longer exists.
    #[test]
    fn a_clip_missing_behind_the_daemons_back_is_evicted_by_a_failed_delete() {
        let (daemon, dir) = fixture("ghost");
        let id = "20260726_100000";
        std::fs::write(trix_core::library::thumb_path(&dir, id), b"jpeg").unwrap();
        std::fs::remove_file(trix_core::library::mp4_path(&dir, id)).unwrap();

        assert_eq!(daemon.list(0, 50).total, 3, "the cache does not know yet — by design");

        let err = daemon.delete(id).unwrap_err().to_string();
        assert!(err.contains(id), "the error should name the clip: {err}");
        assert_eq!(
            daemon.list(0, 50).total,
            2,
            "a failed delete must still evict the ghost row from the cache"
        );

        // The companions must go with it. Once the row is evicted no client can
        // name this id again — `list` reads the cache and `scan` skips a
        // sidecar with no `.mp4` — so anything left here is litter the daemon
        // could never be asked to clean up.
        assert!(
            !trix_core::library::sidecar_path(&dir, id).exists(),
            "the orphaned sidecar must not be left behind unreachable"
        );
        assert!(
            !trix_core::library::thumb_path(&dir, id).exists(),
            "the orphaned thumbnail must not be left behind unreachable"
        );

        // A second delete of the same id is still a clean error, not a panic
        // and not a different message because the entry is now gone from the
        // cache too.
        let err_again = daemon.delete(id).unwrap_err().to_string();
        assert!(err_again.contains(id), "a repeat delete is still a clean error: {err_again}");
        assert_eq!(daemon.list(0, 50).total, 2, "nothing further changes");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Favoriting is the same write path as renaming, so what it needs its own
    /// coverage for is that it edits *only* the flag — a shared helper that
    /// clobbered the title would otherwise pass every test above.
    #[test]
    fn favoriting_sets_the_flag_on_disk_without_disturbing_the_title() {
        let (daemon, dir) = fixture("favorite");
        let id = "20260726_120000";

        daemon.rename(id, "Clutch").unwrap();
        daemon.set_favorite(id, true).unwrap();

        let on_disk =
            trix_core::library::read_sidecar(&trix_core::library::sidecar_path(&dir, id)).unwrap();
        assert!(on_disk.favorite);
        assert_eq!(on_disk.title, "Clutch", "favoriting must not undo a rename");

        daemon.set_favorite(id, false).unwrap();
        let page = daemon.list(0, 50);
        let entry = page.clips.iter().find(|c| c.id == id).unwrap();
        assert!(!entry.favorite, "un-favoriting is the same path in reverse");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Disarming a daemon that was never armed is a no-op, not an error — a
    /// UI that reconnects and syncs its toggle must not see a spurious failure.
    #[test]
    fn disarm_when_idle_is_not_an_error() {
        let daemon = idle("disarm", Config::default());
        assert!(daemon.disarm().is_ok());
        assert!(!daemon.status().armed());
    }

    /// Somebody pauses, or starts a recording, while a retry is still waiting
    /// for a slow clips folder. The retry has to find that out.
    #[test]
    fn an_attempt_that_is_no_longer_wanted_opens_nothing() {
        let (daemon, dir) = writable("second-thoughts");
        let daemon = daemon.with_open(|_, _| panic!("nobody wants this any more"));
        let asked = std::cell::Cell::new(0);
        let first_time_only = |_: &Recorder| asked.replace(asked.get() + 1) == 0;
        assert!(daemon.attempt(first_time_only).is_ok());
        assert_eq!(asked.get(), 2, "before the folder check and after it");
        cleanup(&dir);
    }

    #[test]
    fn one_loss_is_told_once_and_not_over_an_open_window() {
        let lost = |message: &str| StateReport {
            problem: Some(Problem { reason: Reason::Capture, message: message.to_string() }),
            ..StateReport::of(RecorderState::NotRecording)
        };
        let ready = StateReport::of(RecorderState::Ready);
        let mut published = Published { report: ready.clone(), announced: false };

        assert!(published.update(&lost("gone"), false), "nobody is looking at a window");
        assert!(!published.update(&lost("still gone"), false), "one loss, not one per retry");
        assert!(!published.update(&ready, false));
        assert!(published.update(&lost("gone"), false), "the next loss is news again");

        published.update(&ready, true);
        assert!(!published.update(&lost("gone"), true), "the window shows it");
        assert!(!published.update(&lost("gone"), false), "and it was read there before closing");
    }

    /// `disarm` broadcasts from inside `Daemon` rather than from `dispatch`,
    /// so the tray menu's disarm reaches an open UI. This pins the half of
    /// that which needs no capture hardware: the already-idle path must stay
    /// silent. A `disarmed` event for a daemon that was already idle would
    /// tell every client to re-read a state that never changed.
    #[test]
    fn disarm_when_idle_broadcasts_nothing() {
        let daemon = idle("disarm-silent", Config::default());
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        daemon.clients.register(tx);

        assert!(!daemon.disarm().unwrap(), "a daemon that was never armed reports no transition");

        assert!(
            rx.try_recv().is_err(),
            "an already-idle disarm must not broadcast; a client saw an event"
        );
    }

    /// The status shape the UI binds to. Arming needs real hardware, so this
    /// covers only the disarmed branch — the armed branch is covered by the
    /// end-to-end gate in Task 8.
    #[test]
    fn idle_status_reports_config_not_engine_state() {
        let config = Config { replay_seconds: 30, monitor_index: 1, ..Config::default() };
        let daemon = idle("status", config);
        let status = daemon.status();
        assert!(!status.armed());
        assert_eq!(status.report, StateReport::of(RecorderState::Idle));
        assert_eq!(status.ring_seconds_total, 30);
        assert_eq!(status.monitor_index, 1);
        assert_eq!(status.ring_seconds_used, 0.0);
        assert!(status.encoder.is_none(), "a disarmed daemon has not chosen an encoder yet");
    }

    /// The exact key set from spec §4.2 — a UI is being built against it. This
    /// is the guard that a refactor of `DaemonStatus` cannot silently rename or
    /// drop one of them, and that `encoder` stays JSON `null` rather than
    /// becoming `""` when nothing is armed.
    #[test]
    fn the_status_wire_shape_is_the_published_one() {
        // Not routed through `idle`: this test asserts on `clip_dir` reaching the
        // wire verbatim, so it has to choose the literal itself. `new_at(.., None)`
        // still keeps it off the real config file, and `D:\Clips` is nobody's real
        // clip directory -- a missing one scans as an empty library.
        let daemon =
            Daemon::new_at(Config { clip_dir: r"D:\Clips".into(), ..Config::default() }, None);
        let json = daemon.status().to_json();
        let object = json.as_object().expect("status must serialize as a JSON object");

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "armed",
                "clip_dir",
                "clip_hotkey_bound",
                "config_file_exists",
                "encoder",
                "game",
                "monitor_index",
                "problem",
                "ring_seconds_total",
                "ring_seconds_used",
                "screenshot_hotkey_bound",
                "state",
                "version",
            ],
            "the status key set is published; a UI binds to exactly these"
        );

        assert_eq!(object.get("armed"), Some(&serde_json::Value::Bool(false)));
        assert_eq!(object.get("state").and_then(|v| v.as_str()), Some("idle"));
        assert_eq!(object.get("problem"), Some(&serde_json::Value::Null));
        assert_eq!(object.get("game"), Some(&serde_json::Value::Null));
        assert_eq!(object.get("encoder"), Some(&serde_json::Value::Null));
        assert_eq!(object.get("config_file_exists"), Some(&serde_json::Value::Bool(false)));
        // The two hotkey fields are asserted for presence above and for their
        // *values* in `the_hotkey_tri_state_survives_the_wire` below, not
        // here. `status_of` reads them from process-global statics that
        // `window.rs`'s pump tests write from other threads of this same test
        // binary, so a value assertion on a live `Daemon` would pass or fail
        // on test scheduling order.
        assert_eq!(object.get("clip_dir").and_then(|v| v.as_str()), Some(r"D:\Clips"));
        assert_eq!(object.get("version").and_then(|v| v.as_str()), Some(env!("CARGO_PKG_VERSION")));
    }

    /// The three answers "is this hotkey listening?" can have, as they reach a
    /// client. Built from a `DaemonStatus` literal rather than from a live
    /// `Daemon`, deliberately: `status_of` reads process-global statics that
    /// `window.rs`'s pump tests write from other threads of this binary, so
    /// only a hand-built struct can pin these values without racing them.
    ///
    /// `null` is the one that matters. It is what every client sees between
    /// the socket answering and the pump binding, and what any process
    /// without a window reports forever -- and a UI that read it as `false`
    /// would tell users their hotkey was taken at every single launch.
    #[test]
    fn the_hotkey_tri_state_survives_the_wire() {
        let status = |clip: Option<bool>, shot: Option<bool>| DaemonStatus {
            report: StateReport::of(RecorderState::Idle),
            encoder: None,
            monitor_index: 0,
            ring_seconds_used: 0.0,
            ring_seconds_total: 15,
            clip_dir: String::new(),
            clip_hotkey_bound: clip,
            screenshot_hotkey_bound: shot,
            config_file_exists: true,
        };
        let at = |clip, shot, key: &str| status(clip, shot).to_json()[key].clone();
        let null = serde_json::Value::Null;

        assert_eq!(at(None, None, "clip_hotkey_bound"), null, "untried is null, never false");
        assert_eq!(at(None, None, "screenshot_hotkey_bound"), null);
        assert_eq!(at(Some(true), None, "clip_hotkey_bound"), serde_json::Value::Bool(true));
        assert_eq!(at(Some(false), None, "clip_hotkey_bound"), serde_json::Value::Bool(false));
        assert_eq!(
            at(Some(false), None, "screenshot_hotkey_bound"),
            null,
            "the two keys are answered independently"
        );
    }

    /// Nothing is armed, so there are no counters to report and the stats
    /// thread has nothing to broadcast. `None` rather than a payload of zeroes:
    /// a live meter reading "0 frames, 0 dropped" about a daemon that is not
    /// capturing is a lie a UI would render as a stalled encoder.
    #[test]
    fn an_idle_daemon_has_no_stats_payload() {
        assert!(idle("stats-idle", Config::default()).stats_json().is_none());
    }

    /// `stats_seconds = 0` disables the periodic log line, not a subscriber's
    /// events — a client that asked to be told is told once a second.
    #[test]
    fn a_zero_stats_interval_still_ticks_for_a_subscriber() {
        let daemon = idle("stats-zero", Config { stats_seconds: 0, ..Config::default() });
        assert_eq!(daemon.stats_interval(), Duration::from_secs(1));

        let daemon = idle("stats-five", Config { stats_seconds: 5, ..Config::default() });
        assert_eq!(daemon.stats_interval(), Duration::from_secs(5), "an explicit interval wins");
    }

    /// The guard that makes [`NUMERIC_BOUNDS`] a *rule* rather than a list
    /// somebody once wrote. Every numeric key `Config` serializes has to have a
    /// bound, so a config key added later cannot reach `config.set` unchecked —
    /// the same way `config.get`'s key set is derived from `Config` rather than
    /// hand-written. It fails on the day the key is added, not on the day a
    /// user sets it to four billion.
    ///
    /// Its reach is exactly "numeric in a serialized `Config::default()`",
    /// which is every field `Config` has today (six `u32`s) but is not the
    /// same claim as "every future field". An `Option<u32>` defaulting to
    /// `None` serializes as `null`, so this loop would skip it and the key
    /// would reach `config.set` unbounded; a signed or floating key would be
    /// forced into the table here, but `check_ranges` reads values through
    /// `as_u64`, which is `None` for a negative, so the bound would never
    /// fire. Both want a change to `check_ranges`, not just a row in the
    /// table — noted here so a later reader does not take this test for more
    /// cover than it gives.
    #[test]
    fn every_numeric_config_key_is_range_checked() {
        let defaults = config_object(&Config::default()).expect("the config serializes");
        for (key, value) in &defaults {
            if !value.is_number() {
                continue;
            }
            assert!(
                NUMERIC_BOUNDS.iter().any(|(name, _, _)| name == key),
                "{key:?} is a numeric config key with no entry in NUMERIC_BOUNDS — config.set \
                 would take any value serde can coerce, including one that costs the machine its \
                 memory"
            );
        }

        // And nothing in the table names a key that no longer exists, which
        // would be a bound quietly guarding nothing.
        for (key, _, _) in NUMERIC_BOUNDS {
            assert!(
                defaults.contains_key(key),
                "NUMERIC_BOUNDS names {key:?}, which Config has not"
            );
        }
    }

    /// The refusal itself, at the state layer: it names the key, the value and
    /// the range, and it is an error rather than a panic. `dispatch.rs` covers
    /// the wire behaviour and the "wrote nothing" half.
    #[test]
    fn an_out_of_range_value_is_refused_with_the_range_in_the_message() {
        let daemon = idle("range", Config::default());
        let mut values = Map::new();
        values.insert("replay_seconds".to_string(), Value::from(u32::MAX));

        let error = match daemon.set_config(&values) {
            Ok(_) => panic!("a 136-year replay ring is not a setting"),
            Err(e) => format!("{e:#}"),
        };
        assert!(error.contains("replay_seconds"), "the error names the key: {error}");
        assert!(error.contains("4294967295"), "the error quotes the value: {error}");
        assert!(error.contains("600"), "the error states the accepted range: {error}");
    }

    /// Out-of-range is checked; wrong-*type* is still reported as the type
    /// error it is, because "must be 1 to 480" is a poor description of
    /// `"sixty"`. The two messages must not swap places.
    #[test]
    fn a_wrong_type_value_still_gets_the_type_error_not_a_range_error() {
        let daemon = idle("wrong-type", Config::default());
        let mut values = Map::new();
        values.insert("fps".to_string(), Value::from("sixty"));

        let error = match daemon.set_config(&values) {
            Ok(_) => panic!("fps is a number"),
            Err(e) => format!("{e:#}"),
        };
        assert!(error.contains("fps"), "the error names the key: {error}");
        assert!(
            error.contains("does not accept"),
            "a string fps is a type problem, not a range problem: {error}"
        );
    }

    /// `clip` has to name the missing step rather than reporting some internal
    /// "no engine" condition — this string is what a user sees.
    #[test]
    fn clipping_while_idle_names_the_missing_step() {
        let daemon = idle("clip-idle", Config::default());
        let error = match daemon.clip() {
            Ok(_) => panic!("an idle daemon has no ring to clip from"),
            Err(e) => format!("{e:#}"),
        };
        assert_eq!(error, "not armed — send arm first");
    }

    /// A clip that reaches the library must reach the clients too.
    ///
    /// This is the regression that shipped: `clip_saved` was broadcast by
    /// `dispatch::clip`, the socket command's handler, so a clip taken with
    /// the **hotkey** — which calls `Daemon::clip` directly from
    /// `window::handle_action` and never touches `dispatch` — was written to
    /// disk and announced to nobody. The desktop app's grid only showed it
    /// after a reload, while spec §10's stage-4 gate opens by requiring the
    /// opposite: "clip appears in the grid within a second of the hotkey".
    ///
    /// It survived three plans because the only way in was `Daemon::clip`,
    /// which needs an armed engine and a real capture ring and so is
    /// unreachable from any test. Asserting on `record_saved_clip` is what
    /// makes the guarantee testable at all.
    #[test]
    fn a_recorded_clip_is_announced_to_every_client() {
        use std::sync::mpsc::sync_channel;

        let daemon = idle("clip-saved-broadcast", Config::default());
        let (tx, rx) = sync_channel(crate::clients::OUTBOUND_QUEUE_DEPTH);
        daemon.clients.register(tx);

        daemon.record_saved_clip(&meta("20260803_120000"), PlaySound::Yes);

        // The library half — the part that already worked.
        assert_eq!(
            daemon.lock_library().first().map(|c| c.id.as_str()),
            Some("20260803_120000"),
            "a saved clip is prepended to the live library"
        );

        // The event half — the part that did not.
        let line = rx.try_recv().expect("a saved clip must broadcast clip_saved");
        let event: Event = serde_json::from_str(line.trim_end())
            .unwrap_or_else(|e| panic!("event line did not decode: {e}\nline: {line}"));
        assert_eq!(event.event, "clip_saved");
        assert_eq!(event.data.get("library_total").and_then(Value::as_u64), Some(1));
        assert_eq!(
            event.data.get("library_bytes").and_then(Value::as_u64),
            Some(meta("20260803_120000").bytes)
        );
        assert_eq!(event.data.get("removed_ids"), Some(&serde_json::json!([])));
        assert_eq!(
            event.data.get("id").and_then(Value::as_str),
            Some("20260803_120000"),
            "the event carries the ClipMeta the grid prepends"
        );
    }

    #[test]
    fn saved_clip_event_reports_automatic_pruning_and_remaining_bytes() {
        let (daemon, dir) = fixture("clip-prune-broadcast");
        daemon.lock_config().max_library_gb = 1;
        for clip in daemon.lock_library().iter_mut() {
            clip.bytes = 700_000_000;
            library::write_sidecar(&dir, clip).unwrap();
        }
        let saved = meta("20260726_130000");
        std::fs::write(library::mp4_path(&dir, &saved.id), b"video").unwrap();
        library::write_sidecar(&dir, &saved).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(crate::clients::OUTBOUND_QUEUE_DEPTH);
        daemon.clients.register(tx);

        daemon.record_saved_clip(&saved, PlaySound::No);

        let event: Event = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(
            event.data["removed_ids"],
            serde_json::json!(["20260726_100000", "20260726_110000"])
        );
        assert_eq!(event.data["library_total"], 2);
        assert_eq!(event.data["library_bytes"], 700_000_005_u64);
        assert_eq!(daemon.list(0, 200).total_bytes, 700_000_005);
        cleanup(&dir);
    }

    /// The sound must not be able to break the announcement. This drives the same
    /// function the hotkey reaches, with the sound turned on, and asserts the
    /// event still arrives -- the ordering the comment in `record_saved_clip`
    /// promises is otherwise only a comment.
    ///
    /// `idle` supplies the scratch `clip_dir`, and `config_path` is `None`, so
    /// nothing here can reach the developer's real config or clip folder.
    #[test]
    fn a_clip_is_still_announced_when_the_sound_is_on() {
        use std::sync::mpsc::sync_channel;

        let daemon = idle("clip-sound-on", Config { clip_sound: true, ..Config::default() });
        let (tx, rx) = sync_channel(crate::clients::OUTBOUND_QUEUE_DEPTH);
        daemon.clients.register(tx);

        daemon.record_saved_clip(&meta("20260817_120000"), PlaySound::Yes);

        let line = rx.try_recv().expect("a saved clip must still broadcast clip_saved");
        assert!(line.contains("clip_saved"), "the sound must not displace the event: {line}");
    }

    fn shot_meta(id: &str) -> ShotMeta {
        ShotMeta {
            id: id.to_string(),
            created: "2026-08-27T14:30:12".into(),
            bytes: 5,
            width: 1920,
            height: 1080,
        }
    }

    /// A screenshot that reaches disk must reach the clients too -- the same
    /// regression `a_recorded_clip_is_announced_to_every_client` guards
    /// against, for the sibling feature. `Daemon::screenshot` needs an armed
    /// engine and a real capture session, which is unreachable from this
    /// suite; asserting on `record_saved_shot` is what makes the guarantee
    /// testable ahead of Task 7's hotkey, which will call
    /// `Daemon::screenshot` directly the same way the clip hotkey calls
    /// `Daemon::clip`.
    #[test]
    fn a_recorded_shot_is_announced_to_every_client() {
        use std::sync::mpsc::sync_channel;

        let daemon = idle("shot-saved-broadcast", Config::default());
        let (tx, rx) = sync_channel(crate::clients::OUTBOUND_QUEUE_DEPTH);
        daemon.clients.register(tx);

        daemon.record_saved_shot(&shot_meta("20260827_143012"));

        let line = rx.try_recv().expect("a saved screenshot must broadcast shot_saved");
        let event: Event = serde_json::from_str(line.trim_end())
            .unwrap_or_else(|e| panic!("event line did not decode: {e}\nline: {line}"));
        assert_eq!(event.event, "shot_saved");
        assert_eq!(
            event.data.get("id").and_then(Value::as_str),
            Some("20260827_143012"),
            "the event carries the ShotMeta the Screenshots tab binds to"
        );
    }

    /// Writes one clip into `dir` and returns its id.
    fn plant(dir: &Path, id: &str) -> String {
        std::fs::create_dir_all(dir).expect("clip directory");
        std::fs::write(trix_core::library::mp4_path(dir, id), b"video").expect("mp4");
        trix_core::library::write_sidecar(dir, &meta(id)).expect("sidecar");
        id.to_string()
    }

    /// The cache `library.list` answers from was scanned against the old
    /// folder. Moving `clip_dir` invalidates every entry at once, so the move
    /// has to rebuild it — otherwise the grid keeps listing clips that are not
    /// in the configured folder any more, and every thumbnail points nowhere.
    #[test]
    fn moving_the_clips_folder_relists_what_is_in_the_new_one() {
        let (daemon, dir) = writable("clip-dir-move");
        let before = plant(&dir.join("clips"), "20260726_100000");
        daemon.rescan_library().expect("the starting folder scans");
        assert_eq!(
            daemon.list(0, 50).clips.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
            vec![before],
            "the fixture starts with the clip in the configured folder"
        );

        let moved = dir.join("moved");
        let after = plant(&moved, "20260726_120000");
        let mut values = Map::new();
        values.insert("clip_dir".into(), Value::from(moved.to_string_lossy().as_ref()));
        daemon.set_config(&values).expect("a writable folder is accepted");

        let page = daemon.list(0, 50);
        assert_eq!(
            page.clips.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
            vec![after],
            "the move must leave the library listing the new folder, not the old one"
        );
        assert_eq!(page.total, 1, "the old folder's clip must not be counted twice");
        cleanup(&dir);
    }

    /// The other half: a `clip_dir` that resolves to where it already pointed
    /// is not a move, and must not throw the cache away. `record_saved_clip`
    /// keeps that cache current between scans, so a needless rescan is not
    /// merely wasted I/O on a big library — it is the one place a clip written
    /// but not yet flushed could disappear from the list.
    #[test]
    fn setting_the_clips_folder_to_where_it_already_is_keeps_the_cache() {
        let (daemon, dir) = writable("clip-dir-same");
        let clips = dir.join("clips");
        std::fs::create_dir_all(&clips).expect("clip directory");
        // Only in the cache, never on disk: a rescan would drop it, and that is
        // exactly what this test is watching for.
        daemon.lock_library().push(meta("20260726_100000"));

        let mut values = Map::new();
        values.insert("clip_dir".into(), Value::from(clips.to_string_lossy().as_ref()));
        daemon.set_config(&values).expect("the folder it is already using is acceptable");

        assert_eq!(
            daemon.list(0, 50).total,
            1,
            "setting clip_dir to its current value must not rescan"
        );
        cleanup(&dir);
    }

    /// One `config.set` call carrying a single key.
    fn one(key: &str, value: u64) -> Map<String, Value> {
        let mut values = Map::new();
        values.insert(key.into(), Value::from(value));
        values
    }

    #[test]
    fn microphone_device_is_persisted_and_requires_rearm() {
        let (daemon, dir) = writable("mic-device");
        for device in ["{capture-endpoint-id}", ""] {
            let mut values = Map::new();
            values.insert("mic_device".into(), Value::from(device));
            let update = daemon.set_config(&values).expect("save input choice");
            assert_eq!(update.accepted["mic_device"], device);
            assert_eq!(update.requires_rearm, ["mic_device"]);
            let saved = std::fs::read_to_string(dir.join("config.toml")).unwrap();
            assert!(saved.contains(&format!("mic_device = {device:?}")));
        }
        assert!(daemon.set_config(&one("mic_device", 3)).is_err());
        assert_eq!(daemon.config_json().unwrap()["mic_device"], "");
        cleanup(&dir);
    }

    #[test]
    fn microphone_pending_changes_survive_a_ui_reconnect() {
        let config = Config { mic_device: "first".into(), mic_volume: 100, ..Config::default() };
        let pending = |changed: &Config| crate::recorder::outdated(&config, changed);
        assert!(pending(&config).is_empty());
        let mut changed = config.clone();
        changed.mic_device = "second".into();
        assert_eq!(pending(&changed), ["mic_device"]);
        changed.mic_volume = 0;
        assert_eq!(pending(&changed), ["mic_device", "mic_volume"]);
        changed.mic_device = "first".into();
        changed.mic_volume = 50;
        assert!(pending(&changed).is_empty(), "nonzero gain changes apply live");
    }

    /// What clients are told and what the daemon acts on must be the same
    /// settings: one that is only announced would be shown as applied and never
    /// recorded with.
    #[test]
    fn every_setting_that_needs_a_rearm_makes_a_recording_outdated() {
        let before = Config::default();
        for (key, value) in config_object(&before).unwrap() {
            let other = match &value {
                Value::Bool(on) => Value::Bool(!on),
                Value::Number(number) => Value::from(number.as_u64().unwrap() + 7),
                Value::String(text) => Value::from(format!("{text}x")),
                _ => panic!("{key} is of a kind this test does not know"),
            };
            let mut object = config_object(&before).unwrap();
            object.insert(key.clone(), other);
            let after: Config = serde_json::from_value(Value::Object(object)).unwrap();
            // A level counts at once. Its way to zero is the test above.
            let expected = REQUIRES_REARM.contains(&key.as_str()) || {
                let off = |config: &Config| (config.system_volume == 0, config.mic_volume == 0);
                off(&before) != off(&after)
            };
            let found = crate::recorder::outdated(&before, &after);
            assert_eq!(found, if expected { vec![key.as_str()] } else { vec![] }, "{key}");
        }
    }

    #[test]
    fn a_level_within_the_range_is_accepted() {
        let (daemon, dir) = writable("accepted");
        let update = daemon.set_config(&one("mic_volume", 40)).expect("40 is in range");
        assert_eq!(update.accepted.get("mic_volume"), Some(&Value::from(40)));
        cleanup(&dir);
    }

    #[test]
    fn a_level_above_the_range_is_refused() {
        let (daemon, dir) = writable("refused");
        let over = u64::from(MAX_VOLUME_PERCENT) + 1;
        let error = daemon
            .set_config(&one("mic_volume", over))
            .expect_err("one past the ceiling is out of range");
        assert!(format!("{error}").contains("0 to 200"), "unexpected message: {error}");
        cleanup(&dir);
    }

    /// The ceiling moved from 100 to 200, and a bounds table that did not move
    /// with it would refuse every boosted level the Settings slider can now
    /// reach — with the slider still happily offering them.
    /// `auto_arm` is off unless it was asked for, and turning it on does not
    /// arm anything now.
    ///
    /// The second half is the part worth pinning. `main` reads this key once,
    /// at startup, so a `config.set` that flipped it must leave the daemon
    /// exactly as idle as it found it — a settings toggle that seized the
    /// encoder the moment it was clicked would be answering a question about
    /// *next* launch by acting on this one.
    #[test]
    fn auto_arm_is_opt_in_and_does_not_arm_on_the_spot() {
        let (daemon, dir) = writable("auto-arm");
        assert!(!daemon.auto_arm(), "auto_arm must default to off");

        let mut values = Map::new();
        values.insert("auto_arm".into(), Value::Bool(true));
        let update = daemon.set_config(&values).expect("auto_arm is a known key");

        assert_eq!(update.accepted.get("auto_arm"), Some(&Value::Bool(true)));
        assert!(daemon.auto_arm(), "the daemon must read back what was saved");
        assert!(update.requires_rearm.is_empty(), "auto_arm has nothing to do with a session");
        assert!(!daemon.status().armed(), "setting auto_arm must not arm the daemon now");
        cleanup(&dir);
    }

    #[test]
    fn a_boosted_level_is_accepted() {
        let (daemon, dir) = writable("boost");
        let update = daemon
            .set_config(&one("mic_volume", u64::from(MAX_VOLUME_PERCENT)))
            .expect("the documented maximum is in range");
        assert_eq!(update.accepted.get("mic_volume"), Some(&Value::from(MAX_VOLUME_PERCENT)));
        assert!(update.requires_rearm.is_empty(), "a boost asked for a re-arm");
        cleanup(&dir);
    }

    /// How frames come off the screen is chosen when the session opens: the
    /// sink's converter and encoder are built on the backend's own D3D11
    /// device, and a texture cannot cross devices. Without the re-arm the
    /// dropdown would move, the file would save, and the running capture would
    /// carry on using the backend the user just switched away from.
    #[test]
    fn switching_capture_method_needs_a_rearm() {
        let (daemon, dir) = writable("capture-method");
        let mut values = Map::new();
        values.insert("capture_method".into(), Value::from("dd"));
        let update = daemon.set_config(&values).expect("dd is one of the offered values");
        assert_eq!(update.requires_rearm, vec!["capture_method".to_string()]);
        cleanup(&dir);
    }

    #[test]
    fn changing_a_level_within_the_range_needs_no_rearm() {
        // Re-arming destroys the replay ring. A volume slider that costs the
        // user their last fifteen seconds on every nudge is a broken slider.
        let (daemon, dir) = writable("no-rearm");
        let update = daemon.set_config(&one("mic_volume", 60)).expect("60 is in range");
        assert!(update.requires_rearm.is_empty(), "a mid-range nudge asked for a re-arm");
        cleanup(&dir);
    }

    #[test]
    fn muting_a_source_needs_a_rearm() {
        // 0 closes a real capture stream, which only happens at arm time.
        let (daemon, dir) = writable("mute");
        let update = daemon.set_config(&one("mic_volume", 0)).expect("0 is in range");
        assert_eq!(update.requires_rearm, vec!["mic_volume".to_string()]);
        cleanup(&dir);
    }

    #[test]
    fn unmuting_a_source_needs_a_rearm() {
        let (daemon, dir) = writable("unmute");
        daemon.set_config(&one("system_volume", 0)).expect("0 is in range");
        let update = daemon.set_config(&one("system_volume", 80)).expect("80 is in range");
        assert_eq!(update.requires_rearm, vec!["system_volume".to_string()]);
        cleanup(&dir);
    }

    #[test]
    fn an_accepted_level_reaches_the_shared_gains() {
        // Without this the slider would move, the file would save, and
        // nothing the capture session reads would change.
        let (daemon, dir) = writable("applied");
        daemon.set_config(&one("mic_volume", 25)).expect("25 is in range");
        assert_eq!(daemon.gains.mic_percent(), 25);
        cleanup(&dir);
    }

    #[test]
    fn a_refused_change_leaves_the_shared_gains_alone() {
        // config.set is all-or-nothing: a rejected request must not have
        // applied a level the caller was told did not land.
        let (daemon, dir) = writable("refused-gains");
        daemon.set_config(&one("mic_volume", 999)).expect_err("999 is out of range");
        assert_eq!(daemon.gains.mic_percent(), 100);
        cleanup(&dir);
    }

    #[test]
    fn setting_one_level_leaves_the_other_alone() {
        // `gains.set` takes both percentages at once, so it reads them out of
        // the committed config rather than the request. Reading them from the
        // request instead would look correct in every single-key test and
        // silently zero the untouched source the moment a user moved one
        // slider -- the failure would be a mic that went dead when you turned
        // the game down.
        let (daemon, dir) = writable("one-at-a-time");
        daemon.set_config(&one("mic_volume", 30)).expect("30 is in range");
        assert_eq!(daemon.gains.mic_percent(), 30);
        assert_eq!(daemon.gains.system_percent(), 100, "the untouched level keeps its value");

        daemon.set_config(&one("system_volume", 40)).expect("40 is in range");
        assert_eq!(daemon.gains.system_percent(), 40);
        assert_eq!(daemon.gains.mic_percent(), 30, "the level set a moment ago survives");
        cleanup(&dir);
    }

    /// The gate must refuse before anything is written, like every other gate in
    /// `set_config`. A user who picks a text file must end up with the sound they
    /// had, not with a config pointing at something that will never play.
    #[test]
    fn a_file_that_is_not_audio_is_refused_and_changes_nothing() {
        let (daemon, config_path, dir) = with_scratch_config("sound-refused");
        let bogus = dir.join("not-audio.mp3");
        std::fs::write(&bogus, b"this is text, not audio").unwrap();

        // A real write first, so the "unchanged" assertion below compares a
        // file that exists against itself rather than against absence.
        // Without this, the decode gate moving to *after* `updated.save_to`
        // would still leave the file simply absent both before and after --
        // the in-memory write happens later in the function regardless of
        // where the gate sits, and the cache write is never reached on this
        // refusal path either way, so only a real on-disk comparison catches
        // the gate moving. Mirrors
        // `config_set_refuses_an_out_of_range_value_for_every_bounded_key` in
        // dispatch.rs.
        daemon.set_config(&one("fps", 30)).expect("the seed write must land");
        let before = std::fs::read(&config_path).unwrap();

        let mut values = Map::new();
        values.insert("clip_sound_path".into(), Value::from(bogus.to_string_lossy().as_ref()));
        let refused = daemon.set_config(&values);

        assert!(refused.is_err(), "a text file must not be accepted as a sound");
        let message = format!("{:#}", refused.unwrap_err());
        assert!(message.contains("not-audio.mp3"), "the error must name the file: {message}");
        assert_eq!(daemon.lock_config().clip_sound_path, "", "the old value must still stand");
        assert!(
            !Config::sound_cache_path(&config_path).exists(),
            "a refused sound must not leave a cache behind"
        );
        assert_eq!(
            std::fs::read(&config_path).unwrap(),
            before,
            "a refused clip_sound_path must leave the file on disk byte-unchanged -- this is \
             what catches the decode gate moving to after the save"
        );

        cleanup(&dir);
    }

    /// Clearing the key is "Reset to default", and the cache has to go with it --
    /// otherwise the next play finds a stale file beside a config that says
    /// "built-in" and plays the sound the user just removed. The sidecar has
    /// to go with it too (Fix 1): left behind, it would still name a sound
    /// nothing points at any more, which is not itself a bug today -- an
    /// empty `clip_sound_path` never looks at the cache or the sidecar at
    /// all -- but it is exactly the kind of leftover this pairing exists to
    /// not require anyone to reason about case by case.
    #[test]
    fn clearing_the_path_deletes_the_cache() {
        let (daemon, config_path, dir) = with_scratch_config("sound-reset");
        let cache = Config::sound_cache_path(&config_path);
        let sidecar = Config::sound_src_path(&config_path);
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"RIFF____WAVEstale").unwrap();
        std::fs::write(&sidecar, r"C:\previous\sound.mp3").unwrap();

        let mut values = Map::new();
        values.insert("clip_sound_path".into(), Value::from(""));
        daemon.set_config(&values).expect("clearing the sound must be accepted");

        assert!(!cache.exists(), "Reset must remove the converted copy");
        assert!(!sidecar.exists(), "Reset must remove the sidecar along with the cache");

        cleanup(&dir);
    }

    /// A missing path is refused by name rather than by codec error, because that
    /// is the mistake people actually make.
    #[test]
    fn a_path_that_does_not_exist_is_refused() {
        let (daemon, _config_path, dir) = with_scratch_config("sound-missing");
        let mut values = Map::new();
        values.insert("clip_sound_path".into(), Value::from(r"Z:\nope\ghost.mp3"));

        let message = format!("{:#}", daemon.set_config(&values).unwrap_err());
        assert!(message.contains("ghost.mp3"), "the error must name the file: {message}");

        cleanup(&dir);
    }

    /// Finding 1's fix, proven against a real `write_sound_cache` failure
    /// rather than only reasoned about: even though the write fails, a stale
    /// cache from a *previous* sound must not survive it. Before the sidecar
    /// existed, `repair_sound_cache`'s only guard was "does a cache file
    /// exist" -- one left behind here would have been trusted as current
    /// forever, and the daemon would keep playing sound A while `config.get`
    /// reports sound B. The sidecar this test also checks for is Fix 1's
    /// belt-and-suspenders on top of that: even if this compensating delete
    /// of the cache itself were ever skipped, a sidecar still naming the old
    /// sound would go stale the moment `clip_sound_path` changed, and
    /// `needs_sound_cache_rebuild` would catch the mismatch on its own.
    ///
    /// The failure is injected by pre-creating `clip-sound.wav.tmp` as a
    /// directory, so `write_sound_cache`'s own write to that path fails
    /// without ever touching the final cache path -- the closest a test gets
    /// to "disk full" or "antivirus lock" without either, and it leaves the
    /// stale cache itself unlocked, so a passing test proves the delete
    /// actually ran rather than merely that both sides failed together.
    ///
    /// Needs Media Foundation to decode the fixture sound, so this is
    /// `#[ignore]`d like every other test in the codebase that exercises a
    /// real decode -- see `trix_core::sound::decode`'s
    /// `a_real_file_decodes_to_a_capped_wav`.
    #[test]
    #[ignore = "needs Media Foundation; run by hand with --ignored"]
    fn a_failed_cache_write_does_not_strand_a_stale_cache() {
        let (daemon, config_path, dir) = with_scratch_config("sound-write-fail");

        let sound = dir.join("chosen.wav");
        let pcm = vec![0u8; 4 * 44_100]; // one second of silence, real WAV bytes
        std::fs::write(&sound, trix_core::sound::wav_from_pcm(&pcm, 2, 44_100, 16)).unwrap();

        let cache = Config::sound_cache_path(&config_path);
        let sidecar = Config::sound_src_path(&config_path);
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"RIFF____WAVEstale-audio-from-a-previous-sound").unwrap();
        std::fs::write(&sidecar, r"C:\previous\sound.mp3").unwrap();
        // Forces the write inside `write_sound_cache` to fail without
        // touching `cache` at all, so the fix's best-effort delete of
        // `cache` is not fighting the same failure that broke the write.
        let temp = cache.with_extension("wav.tmp");
        std::fs::create_dir_all(&temp).unwrap();

        let mut values = Map::new();
        values.insert("clip_sound_path".into(), Value::from(sound.to_string_lossy().as_ref()));
        daemon.set_config(&values).expect("decode succeeds even though the cache write fails");

        assert!(
            !cache.exists(),
            "a failed cache write must not strand the previous sound's cache -- the next \
             startup has to see it missing and rebuild, not trust a file that names the \
             wrong sound"
        );
        assert!(
            !sidecar.exists(),
            "the sidecar must go with the cache it describes, so a survivor here could never \
             be misread as still matching a cache that is gone"
        );

        cleanup(&dir);
    }

    /// `write_sound_cache` itself, not through `set_config` -- no decode, so
    /// no Media Foundation needed to prove the pairing Fix 1 depends on.
    #[test]
    fn write_sound_cache_writes_the_sidecar_beside_it() {
        let (_daemon, config_path, dir) = with_scratch_config("sound-write-sidecar");
        let wav = trix_core::sound::wav_from_pcm(&[0u8; 8], 2, 44_100, 16);

        write_sound_cache(&config_path, &wav, r"C:\sounds\airhorn.mp3").unwrap();

        assert_eq!(std::fs::read(Config::sound_cache_path(&config_path)).unwrap(), wav);
        assert_eq!(
            std::fs::read_to_string(Config::sound_src_path(&config_path)).unwrap(),
            r"C:\sounds\airhorn.mp3",
            "the sidecar must name exactly the source `write_sound_cache` was given"
        );

        cleanup(&dir);
    }

    /// The review fix this closes: a sidecar write failing must not throw
    /// away a cache that landed correctly. Before this, `write_sound_cache`
    /// returned `Err` for *any* failure past the rename, including this one,
    /// and `set_config`'s caller treated every `Err` alike -- deleting the
    /// cache it had just correctly written, because it could not tell "the
    /// cache never landed" from "the cache landed but the bookkeeping file
    /// beside it didn't."
    ///
    /// The failure is injected by creating a directory at the sidecar's own
    /// path -- the same trick `a_failed_cache_write_does_not_strand_a_stale_cache`
    /// uses one file over, on `clip-sound.wav.tmp` -- so only the sidecar
    /// write fails; the cache's temp-then-rename has already landed by the
    /// time it runs.
    ///
    /// No decode involved, so no Media Foundation needed -- straight at
    /// `write_sound_cache`, like its neighbour above.
    #[test]
    fn write_sound_cache_survives_a_failed_sidecar_write() {
        let (_daemon, config_path, dir) = with_scratch_config("sound-sidecar-fail");
        let wav = trix_core::sound::wav_from_pcm(&[0u8; 8], 2, 44_100, 16);

        let cache = Config::sound_cache_path(&config_path);
        let sidecar = Config::sound_src_path(&config_path);
        // `with_scratch_config` already created `dir`, the parent both paths
        // share, so this is the only setup the injected failure needs.
        std::fs::create_dir_all(&sidecar).unwrap();

        write_sound_cache(&config_path, &wav, r"C:\sounds\airhorn.mp3").expect(
            "a sidecar write failing must not fail the whole call -- the cache it describes \
             already landed",
        );

        assert_eq!(
            std::fs::read(&cache).unwrap(),
            wav,
            "the newly converted sound must survive a sidecar failure, not be discarded over a \
             bookkeeping file"
        );
        assert!(
            needs_sound_cache_rebuild(
                r"C:\sounds\airhorn.mp3",
                cache.exists(),
                std::fs::read_to_string(&sidecar).ok().as_deref()
            ),
            "an unreadable sidecar must still read as needing a rebuild -- that is the healing \
             this fix relies on instead of deleting the cache on the spot"
        );

        cleanup(&dir);
    }

    /// The same failure as `write_sound_cache_survives_a_failed_sidecar_write`,
    /// but end to end through `set_config`: proves Settings actually keeps
    /// the newly chosen sound in place, not only that the pure function
    /// returns `Ok` in isolation.
    ///
    /// Needs Media Foundation to decode the fixture sound, so this is
    /// `#[ignore]`d like every other test in the codebase that exercises a
    /// real decode -- see `trix_core::sound::decode`'s
    /// `a_real_file_decodes_to_a_capped_wav`.
    #[test]
    #[ignore = "needs Media Foundation; run by hand with --ignored"]
    fn a_failed_sidecar_write_still_keeps_the_new_sound_through_set_config() {
        let (daemon, config_path, dir) = with_scratch_config("sound-sidecar-fail-e2e");

        let sound = dir.join("chosen.wav");
        let pcm = vec![0u8; 4 * 44_100]; // one second of silence, real WAV bytes
        std::fs::write(&sound, trix_core::sound::wav_from_pcm(&pcm, 2, 44_100, 16)).unwrap();

        let cache = Config::sound_cache_path(&config_path);
        let sidecar = Config::sound_src_path(&config_path);
        // Same trick as the pure-function test above, applied through
        // `set_config` this time: the rename inside `write_sound_cache` has
        // already published the new cache by the time this write is tried.
        std::fs::create_dir_all(&sidecar).unwrap();

        let mut values = Map::new();
        values.insert("clip_sound_path".into(), Value::from(sound.to_string_lossy().as_ref()));
        daemon.set_config(&values).expect(
            "a sidecar write failure must not surface as a config.set error -- the cache it was \
             supposed to describe already landed",
        );

        assert!(
            cache.exists(),
            "the newly converted sound must survive a sidecar failure -- `set_config` must not \
             delete a cache that was never stale"
        );
        assert_eq!(
            std::fs::read(&cache).unwrap(),
            trix_core::sound::decode::to_wav(&sound).unwrap(),
            "the surviving cache must hold the newly chosen sound, not a leftover from before \
             this call"
        );

        cleanup(&dir);
    }

    /// [`needs_sound_cache_rebuild`] with nothing configured: `resolve_sound`
    /// never looks at the cache when `clip_sound_path` is empty, so there is
    /// nothing for a rebuild to fix, however stale the files sitting there
    /// might be.
    #[test]
    fn needs_sound_cache_rebuild_is_false_with_nothing_configured() {
        assert!(!needs_sound_cache_rebuild("", false, None));
        assert!(!needs_sound_cache_rebuild("", true, Some("anything")));
    }

    #[test]
    fn needs_sound_cache_rebuild_is_true_when_the_cache_file_is_missing() {
        assert!(needs_sound_cache_rebuild(r"C:\sounds\airhorn.mp3", false, None));
    }

    /// A cache with no sidecar at all cannot be trusted, even though it
    /// exists -- exactly the gap the old "does a cache file exist" guard
    /// left open.
    #[test]
    fn needs_sound_cache_rebuild_is_true_when_the_sidecar_is_missing() {
        assert!(needs_sound_cache_rebuild(r"C:\sounds\airhorn.mp3", true, None));
    }

    #[test]
    fn needs_sound_cache_rebuild_is_false_when_the_sidecar_matches() {
        assert!(!needs_sound_cache_rebuild(
            r"C:\sounds\airhorn.mp3",
            true,
            Some(r"C:\sounds\airhorn.mp3")
        ));
    }

    /// Fix 1's headline case, and the whole reason the sidecar exists: pick
    /// `airhorn.mp3`, quit, hand-edit `clip_sound_path` in `config.toml` to
    /// `boom.mp3`, restart. The old guard (`chosen.is_empty() ||
    /// cache.exists()`) saw a cache and stopped there, so every clip kept
    /// playing `airhorn` forever while `config.get` reported `boom`.
    ///
    /// This builds exactly that on-disk state -- a cache and a sidecar both
    /// naming `airhorn.mp3` -- and reads the sidecar back the same way
    /// `repair_sound_cache` does, rather than handing
    /// `needs_sound_cache_rebuild` a string the test made up, so a future
    /// change to how the sidecar is read cannot drift silently away from
    /// what this test proves. It stops at the decision rather than a real
    /// decode, which needs Media Foundation -- see this module's other
    /// `#[ignore]`d sound tests for that half.
    #[test]
    fn a_hand_edited_config_naming_a_different_sound_is_detected_as_needing_rebuild() {
        let (_daemon, config_path, dir) = with_scratch_config("sound-hand-edited");
        let cache = Config::sound_cache_path(&config_path);
        let sidecar = Config::sound_src_path(&config_path);
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"RIFF____WAVEairhorn").unwrap();
        std::fs::write(&sidecar, r"C:\sounds\airhorn.mp3").unwrap();

        let on_disk_sidecar = std::fs::read_to_string(&sidecar).ok();
        assert!(
            needs_sound_cache_rebuild(
                r"C:\sounds\boom.mp3",
                cache.exists(),
                on_disk_sidecar.as_deref()
            ),
            "a config hand-edited to name a different sound than the cache was built from must \
             be rebuilt, not trusted just because a cache file happens to exist"
        );
        assert!(
            !needs_sound_cache_rebuild(
                r"C:\sounds\airhorn.mp3",
                cache.exists(),
                on_disk_sidecar.as_deref()
            ),
            "an unedited config must not trigger a needless rebuild"
        );

        cleanup(&dir);
    }
}
