//! The recorder as a program: what `trix-daemon.exe` does, and from 2.0
//! `Trix.exe --background`.
//!
//! Wiring only. The state lives in `state::Daemon`, the request handling in
//! `dispatch` and the timing loops in `stats` and `watch`, where they can be
//! tested without a running process. What is left here is what cannot be:
//! logging, the console-control handler, the order things start in, and the
//! shutdown watcher that calls `std::process::exit`.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde_json::{Map, Value};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

use trix_core::config::Config;
use trix_core::control;
use trix_proto::Event;

use crate::pipe::{self, PIPE_NAME};
use crate::programs::Programs;
use crate::state::Daemon;
use crate::stats::{STATS_POLL, spawn_stats_thread};
use crate::watch::{WATCH_POLL, spawn_watch_thread};
use crate::{presence, window};

/// Sends the log to the terminal this program was started from, if there is one.
pub fn init_logging() {
    attach_parent_console();
    init_tracing();
}

/// Borrows the console of whatever launched this process, when there is one.
///
/// The recorder is a windowed binary in release (the `windows_subsystem`
/// attribute in `main.rs`). It has to be: autostart registers the program in
/// `HKCU\...\Run` (`autostart.rs`), Windows launches a Run entry as a bare
/// command with no creation flags, and a console-subsystem binary launched
/// that way is handed a console window — so every login opened a black window
/// full of log lines. `trix-client` avoids that when it spawns us by passing
/// `CREATE_NO_WINDOW`; a Run value is a string, with nowhere to put one.
///
/// The cost of a windowed binary is that there is no console at all, and
/// `tracing` writes to stdout — so running `trix-daemon.exe` in a terminal to
/// find out why something is broken would print nothing, and that output is
/// the daemon's only diagnostic channel. `ATTACH_PARENT_PROCESS` gets it back:
/// the parent is a shell when a person ran us, and `winlogon` at login, where
/// there is no console to attach and this fails. That failure is the normal
/// case and is why the result is dropped rather than reported.
///
/// Must run before [`init_tracing`], which resolves stdout when the subscriber
/// is installed; attaching afterwards would leave the writer pointed at the
/// nothing that was there first.
pub fn attach_parent_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Mirrors `trix-cli`'s `tracing_subscriber` setup (`crates/trix-cli/src/main.rs`):
/// `trix=info` by default, `trix=debug` under `-v`/`--verbose`, `RUST_LOG`
/// honoured when set. The recorder has no `clap` dependency, so the flag is
/// read straight off `std::env::args()` instead.
fn init_tracing() {
    let verbose = std::env::args().any(|arg| arg == "-v" || arg == "--verbose");
    let default_level = if verbose { "trix=debug" } else { "trix=info" };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_level)),
        )
        .with_target(false)
        .compact()
        .init();
}

/// Runs the recorder until somebody ends it.
///
/// Returns only if it could not start, and the usual reason is that another
/// recorder is running.
pub fn run(programs: Programs) -> anyhow::Result<()> {
    let config = Config::load();
    tracing::debug!(?config, "loaded configuration");

    control::install_shutdown_handler()?;

    // Installed before `Daemon::new`, which scans the clip library off the
    // disk: the handler above only sets a flag, so until this watcher is
    // running nothing acts on it, and a slow clip directory (a network path, a
    // spun-down drive) would be startup time in which Ctrl+C does nothing at
    // all. The daemon is handed over through the slot once it exists.
    let slot = Arc::new(OnceLock::new());
    // The window arrives through a slot of its own for the same reason the
    // daemon does: the watcher is installed before either exists, and a
    // shutdown during startup must still work.
    let window_slot: Arc<OnceLock<window::WindowHandle>> = Arc::new(OnceLock::new());
    spawn_shutdown_watcher(Arc::clone(&slot), Arc::clone(&window_slot))?;

    // The single-instance guarantee of the recorder, so it comes before
    // everything a second one must not do: a second tray icon, the hotkeys, a
    // scan of the clips. Whoever connects from here on waits until `serve`.
    //
    // Deliberately not `control::acquire_single_instance()`: that mutex is the
    // capture-session slot, taken on `arm` and released on `disarm` (see
    // `state.rs`). Acquiring it here would make the recorder and the command
    // line mutually exclusive for the recorder's whole lifetime.
    let listener = pipe::Listener::bind(PIPE_NAME)?;

    let daemon = Arc::new(Daemon::new(config, programs));
    // After the daemon exists and before the socket opens: a hand-edited
    // config or a deleted cache is repaired before the first clip can need it.
    daemon.repair_sound_cache();
    // `set` can only fail if something already filled the slot, and nothing
    // else ever writes to it.
    let _ = slot.set(Arc::clone(&daemon));

    // Started before the socket is answered so the first client to subscribe
    // is already being served by a running thread. It idles at one wakeup every
    // `STATS_POLL` until somebody actually subscribes. The loop itself lives in
    // `stats.rs` so it can be tested at a millisecond poll; the production
    // interval is passed here and nowhere else.
    spawn_stats_thread(Arc::clone(&daemon), STATS_POLL)?;

    // Beside the stats thread because it is the same shape — a `Weak<Daemon>`,
    // a poll, and a setting it re-reads every tick — and for the same reason it
    // is started before the socket: presence follows "the daemon is up", so
    // waiting for a client to connect would delay it for the one user who never
    // opens the window. It returns without spawning anything when no Discord
    // application id is compiled in, and never fails for a Discord that is not
    // running.
    presence::spawn_presence_thread(Arc::clone(&daemon))?;

    // The window is the daemon's only message pump: it owns the clip hotkey and
    // the tray icon. It is deliberately kept off `Daemon` — the pump must never
    // block, and every `Daemon` call can — so the two talk over this bounded
    // channel with a worker thread in between. Bound to `ACTION_QUEUE_DEPTH` so
    // a user mashing the hotkey during a mux drops requests instead of stalling
    // the pump; the drop is logged.
    //
    // The pump also owns the tray icon, so the handle goes into the slot the
    // shutdown watcher reads: `process::exit` runs no destructors, and the
    // icon has to be removed deliberately.
    let (actions_tx, actions_rx) = std::sync::mpsc::sync_channel(window::ACTION_QUEUE_DEPTH);
    let _ = window_slot.set(window::spawn(
        actions_tx,
        &daemon.clip_hotkey(),
        &daemon.screenshot_hotkey(),
        daemon.hotkey_mode(),
        Arc::clone(&daemon.clients),
    )?);

    let worker_daemon = Arc::clone(&daemon);
    std::thread::Builder::new().name("trix-tray-worker".into()).spawn(move || {
        for action in actions_rx {
            window::handle_action(&worker_daemon, action);
        }
    })?;

    // After the window, so that a loss has a tray icon to show itself on.
    spawn_watch_thread(&daemon, WATCH_POLL)?;

    spawn_auto_arm(Arc::clone(&daemon))?;

    listener.serve(daemon)
}

/// Arms the daemon on startup when `auto_arm` is set, on a thread of its own.
///
/// Off the main thread deliberately. `arm` brings a hardware encoder up and
/// takes seconds; doing it inline would hold the socket closed for that whole
/// time, and the desktop app launched alongside the daemon would find nothing
/// to connect to and report the daemon as down. Arming behind the pipe means
/// the app connects immediately and watches the arm land through `armed`,
/// exactly as if a person had clicked it.
///
/// A failure is only logged here. It is no reason for the daemon to refuse to
/// serve, and `Daemon::arm` has already seen to the rest: `status` and the tray
/// say what is wrong, and the watch thread tries again.
fn spawn_auto_arm(daemon: Arc<Daemon>) -> anyhow::Result<()> {
    if !daemon.auto_arm() {
        return Ok(());
    }
    std::thread::Builder::new().name("trix-auto-arm".into()).spawn(move || {
        tracing::info!("auto_arm is set — arming");
        match daemon.arm() {
            // `Daemon::arm` broadcasts `armed` itself, so a client that
            // connects later sees this through its own `status` call and one
            // that is already connected gets the event. Nothing to do here.
            Ok(_) => tracing::info!("armed on startup"),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "could not arm on startup");
            }
        }
    })?;
    Ok(())
}

/// How long clients get to hear that the recorder is going on purpose.
///
/// Each client has a thread that writes it at once, but that has to happen before
/// `process::exit`, which would take the message with it.
const FAREWELL: Duration = Duration::from_millis(100);

/// How long shutdown waits for `disarm` before exiting anyway.
///
/// A budget rather than an unbounded wait, because `disarm` takes the `recorder`
/// lock and that lock is held across `EngineHandle::spawn` (an untimed
/// readiness handshake) and `EngineHandle::clip` (a channel wait that survives
/// display rebuilds). If either wedges, an unbounded `disarm` here would make
/// Ctrl+C do *nothing at all*: `on_console_ctrl` returns `TRUE` for
/// `CTRL_C_EVENT` with no OS deadline behind it, so this `process::exit` is the
/// only thing that ends the process, and `taskkill` would be the user's only
/// way out. Three seconds is long enough for an honest finalize — the mux of a
/// ring already in memory — and short enough that a user who pressed Ctrl+C
/// does not conclude the daemon is hung.
///
/// It must also stay *under* the console handler's own wait, or the disarm it
/// exists to protect is pointless on the paths that need it most. For a console
/// close, logoff, or OS shutdown, `on_console_ctrl`
/// (`trix-core/src/control.rs`) parks its thread in `for _ in 0..80` at 50 ms —
/// exactly 4000 ms — waiting for `mark_finalized()`, and Windows kills the
/// process the moment that handler returns. A 4 s budget plus this watcher's
/// 100 ms poll would signal at ~4100 ms: the handler has already given up and
/// the mux dies mid-write, which is the exact loss the disarm was added to
/// prevent.
///
/// Count the whole path before changing this, not just the budget. The watcher
/// polls at 100 ms, spends up to this budget on the disarm, and *then* waits up
/// to 500 ms in `wait_for_exit` for the tray icon to go — `mark_finalized()` is
/// behind all three. [`FAREWELL`] is not a fourth: it runs beside the disarm.
/// Three seconds puts the worst case at ~3600 ms, so the real margin is ~400 ms,
/// not the ~900 ms the budget alone suggests. Raising this to 3.5 s would signal
/// at ~4100 ms and lose the mux, which is why the arithmetic is written out here.
const SHUTDOWN_DISARM_BUDGET: Duration = Duration::from_secs(3);

/// Polls `control::shutdown_requested()`, says goodbye, disarms within a budget,
/// and exits the process once it fires.
///
/// [`pipe::Listener::serve`] never returns and `control::install_shutdown_handler`
/// only sets a flag — it does not by itself unblock or kill anything. Without a
/// watcher the daemon would hang forever on Ctrl+C, blocked inside
/// `ConnectNamedPipe` waiting for a client that will never come. Interrupting
/// that blocking call cleanly would need overlapped IO — real unsafe
/// complexity — bought for a case (an idle daemon with no clients) that does
/// not need it.
///
/// `quitting` goes out before anything else happens, because it is how a window
/// tells a recorder that was asked to go from one that crashed: the first takes
/// the window along, the second is started again.
///
/// The `disarm()` is not optional now that the daemon can be armed:
/// `std::process::exit` does not run destructors, so without it a Ctrl+C
/// landing while a clip is being muxed would kill the process mid-write and
/// cost the user exactly the clip they had just asked for. `disarm` stops the
/// engine and joins its thread, which finishes any in-flight save. It runs on a
/// helper thread under [`SHUTDOWN_DISARM_BUDGET`] so that a wedged engine
/// delays the exit instead of preventing it.
///
/// `mark_finalized()` is called after that — once, on both the finished and the
/// timed-out path, immediately before the exit — releasing a blocked
/// console-close handler that would otherwise hold Windows open waiting for a
/// flush that has already happened, or that is never going to happen.
///
/// The daemon arrives through a `OnceLock` rather than as a value because this
/// watcher is installed *before* `Daemon::new`: that constructor scans the clip
/// library off the disk, and a slow or unresponsive clip directory must not be
/// a window in which Ctrl+C does nothing. Until the slot is filled there is
/// nothing armed to disarm, so shutting down during the scan simply exits.
fn spawn_shutdown_watcher(
    daemon: Arc<OnceLock<Arc<Daemon>>>,
    window: Arc<OnceLock<window::WindowHandle>>,
) -> anyhow::Result<()> {
    std::thread::Builder::new()
        .name("trix-shutdown-watcher".into())
        .spawn(move || {
            loop {
                if control::shutdown_requested() {
                    tracing::info!("shutdown requested, exiting");
                    // First, and without waiting: `process::exit` below does
                    // not run destructors, so the tray icon's `NIM_DELETE`
                    // has to be asked for here or the icon lingers in the
                    // tray until the user hovers it — which is exactly what a
                    // crashed app looks like. Asking before the disarm also
                    // means the icon vanishes the instant the user picks Quit
                    // rather than seconds later, and the disarm's own budget
                    // doubles as the pump's time to act.
                    if let Some(window) = window.get() {
                        window.request_exit();
                    }
                    if let Some(daemon) = daemon.get() {
                        let said = Instant::now();
                        daemon
                            .clients
                            .broadcast(&Event::new("quitting", Value::Object(Map::new())));
                        disarm_within_budget(Arc::clone(daemon));
                        if daemon.clients.any() {
                            std::thread::sleep(FAREWELL.saturating_sub(said.elapsed()));
                        }
                    }
                    // By now the pump has almost always finished; this is the
                    // residual wait for an idle daemon, whose disarm returned
                    // immediately and gave it no time at all.
                    if let Some(window) = window.get()
                        && !window.wait_for_exit(Duration::from_millis(500))
                    {
                        tracing::warn!("the tray icon may not have been removed before exit");
                    }
                    control::mark_finalized();
                    std::process::exit(0);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .context("failed to spawn the shutdown watcher thread")?;
    Ok(())
}

/// Runs `daemon.disarm()` on a helper thread and waits at most
/// [`SHUTDOWN_DISARM_BUDGET`] for it. Returns either way — the caller exits the
/// process next, and an exit that loses a clip is still better than one that
/// never happens.
fn disarm_within_budget(daemon: Arc<Daemon>) {
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let spawned =
        std::thread::Builder::new().name("trix-shutdown-disarm".into()).spawn(move || {
            if let Err(e) = daemon.disarm() {
                tracing::warn!(error = %format!("{e:#}"), "disarm on shutdown failed");
            }
            let _ = done_tx.send(());
        });
    match spawned {
        // The thread is deliberately not joined: on the timeout path it is
        // still inside `disarm`, and joining it is the unbounded wait this
        // whole function exists to avoid. `process::exit` takes it with us.
        Ok(_) => {
            if done_rx.recv_timeout(SHUTDOWN_DISARM_BUDGET).is_err() {
                tracing::warn!(
                    seconds = SHUTDOWN_DISARM_BUDGET.as_secs(),
                    "disarm did not finish in time; exiting anyway"
                );
            }
        }
        Err(e) => tracing::warn!(error = %e, "could not spawn the disarm thread; exiting anyway"),
    }
}
