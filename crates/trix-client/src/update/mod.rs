//! In-app updates: check, download, verify, swap, restart.
//!
//! The check is automatic; the install never is. Trix's job is to be running,
//! armed and invisible while somebody plays a game, and a background task that
//! stopped the recorder and replaced three executables would do it exactly when
//! the user could least tolerate it. Every entry point here is something the
//! user asked for, and every failure leaves the previous build in place.
//!
//! [`check_for_update`] and [`install`] block for as long as they take, so a
//! window calls them off its own thread. Both take a `report` callback and tell
//! it everything worth showing meanwhile.

mod check;
mod download;
mod swap;
mod verify;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value};

use crate::daemon::{self, Supervisor};
pub use check::{RELEASES_URL, Release};

/// Keeps a console off the screen when this windowed app spawns one of the
/// console-subsystem binaries beside it.
///
/// The same flag, for the same reason, as `Supervisor::launch`: `trix.exe` is a
/// console binary, so spawning it from here without this flashes a window the
/// user never asked for — once for the version probe, and again for the restart
/// helper, in the middle of an update. A console appearing mid-update does not
/// read as "an update is happening"; it reads as something going wrong.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The subcommand and flag `trix.exe` is relaunched with.
///
/// Named constants rather than three literals buried in the spawn below,
/// because the other half of this pair lives in another crate:
/// `crates/trix-cli/src/main.rs` defines `restart-ui` and `--wait-pid`, and its
/// `restart_ui_parses_the_flag_the_updater_sends` test pins that they still
/// parse. Nothing links the two crates — this one cannot depend on `trix-cli`
/// or on `trix-core` (spec §3.2) — so a rename on either side would break the
/// relaunch with both test suites green. These, and the test at the bottom of
/// this file, are what makes this half a reviewed value that appears once
/// instead of an argument list nobody is watching.
const RESTART_SUBCOMMAND: &str = "restart-ui";
const RESTART_PID_FLAG: &str = "--wait-pid";

/// The recorder's own binary, by name.
///
/// [`swap::BINARIES`] is the set that gets renamed; this is the one member of
/// it this module has to ask about on its own, because it is the only one
/// whose image is mapped by a process the updater starts.
///
/// Taken from that array rather than spelled again beside it, and pinned to
/// the name it is expected to be: a rename or a reorder over there would
/// otherwise leave [`a_failed_swap_stranded_the_daemon`] quietly asking about
/// `trix.exe`, or about a file that can no longer exist — and a check that can
/// never fire is indistinguishable from one that found nothing wrong.
const DAEMON_EXE: &str = swap::BINARIES[1];
const _: () = assert!(matches!(DAEMON_EXE.as_bytes(), b"trix-daemon.exe"));

/// The exact argument vector handed to `trix.exe`.
fn restart_args(pid: u32) -> [String; 3] {
    [RESTART_SUBCOMMAND.to_string(), RESTART_PID_FLAG.to_string(), pid.to_string()]
}

/// Set for as long as one install is running, and for good once one has worked.
///
/// One flag, held by the module that owns the install, rather than a disabled
/// button in the window. [`install`] can be called from any thread, so "the
/// user cannot press Install twice" is a claim about a window, and this module
/// has to hold whichever window is talking to it. The daemon's
/// `FILE_FLAG_FIRST_PIPE_INSTANCE` makes the same call: refuse at the layer
/// that owns the resource rather than trust whoever is asking.
///
/// What two concurrent installs do to each other is not subtle. They share one
/// staging path, so the second one's `remove_dir_all` deletes the first one's
/// half-finished download and both then write the same zip; the user is shown
/// `verify::check`'s checksum mismatch, which blames GitHub for a race Trix
/// caused itself. The worse interleaving reaches the swap: the second run
/// finds no pipe, because the first has already stopped the daemon, so it
/// skips the guard that exists for exactly that and calls `swap_in` on a
/// payload directory the first run has already consumed — the un-retryable
/// state `swap.rs` documents at length.
static INSTALLING: AtomicBool = AtomicBool::new(false);

/// Held for the length of one install, and given back on every way it can fail.
///
/// A guard rather than a pair of `store` calls, because `replace_this_build`
/// below has a dozen `?`s in it and a flag left set after one of them fires is
/// worse than no flag at all: every later install would be refused, for the
/// rest of the run, with a message about an install that is not happening.
struct InstallGuard;

impl InstallGuard {
    /// `None` when an install is already running.
    ///
    /// Not `.then_some(Self)`, which this was until 2.0: that builds the guard
    /// before it looks, and dropping the one nobody gets hands back a flag that
    /// belongs to the install already running.
    fn claim() -> Option<Self> {
        match INSTALLING.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => Some(Self),
            Err(_) => None,
        }
    }
}

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::SeqCst);
    }
}

/// Whether an install is in flight. [`Supervisor::launch`] says why that
/// matters to more than this module.
pub fn install_in_progress() -> bool {
    INSTALLING.load(Ordering::SeqCst)
}

/// What a window shows about an update. Serialised for the Tauri one, whose
/// frontend switches on `state`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum UpdateState {
    Checking,
    UpToDate,
    Available { release: Release },
    Downloading { received: u64, total: u64 },
    Verifying,
    Installing,
    Restarting,
    Failed { message: String },
}

/// Reports a failure to the same callback the progress went to, and hands it
/// back unchanged.
///
/// Wrapped around a whole fallible operation rather than written at each `?`:
/// the two entry points below have a dozen failure points between them, every
/// one of them already produces user-facing copy, and a step added later is
/// covered without anyone having to remember. The `Err` is returned untouched,
/// because the two are not alternatives — the report is how the banner finds
/// out, the `Err` is how the caller does.
///
/// This is the only thing that reports [`UpdateState::Failed`], and it matters
/// most for [`install`], which is of interest *only* when it fails: by then the
/// user has been watching a progress bar driven entirely by these reports, and
/// an `Err` alone would leave that bar sitting where it stopped.
fn reported<T>(report: &dyn Fn(UpdateState), result: Result<T, String>) -> Result<T, String> {
    if let Err(message) = &result {
        report(UpdateState::Failed { message: message.clone() });
    }
    result
}

/// `report` for the check: silent while an install has the user's attention.
///
/// A window has one place for both and shows one state in it, so the last report
/// wins — which is harmless in one direction and not in the other. The
/// install's reports are what the user is watching, and they are sparse: during
/// `Downloading` the next chunk repaints within milliseconds, but `Verifying`,
/// `Installing` and `Restarting` each sit there alone. A check completing in one
/// of those moments leaves "Up to date" on screen for the whole swap, until the
/// app disappears to restart — or worse, offers the release that is at that
/// moment being installed, or shows a failure in words about GitHub being
/// unreachable while the update is proceeding normally.
///
/// Nothing is lost by staying quiet. [`check_for_update`] also *returns* what it
/// found, and that is what a window's "Check now" goes by.
///
/// Asked at each report rather than once at the top of the check, because an
/// install can start at any point during a network round trip.
fn unless_installing(report: &dyn Fn(UpdateState)) -> impl Fn(UpdateState) {
    move |state| {
        if !install_in_progress() {
            report(state);
        }
    }
}

/// Clears away the previous build, and repairs an update that was interrupted.
///
/// Hands the install directory to [`swap::cleanup`], which is where the
/// load-bearing half lives. Deleting the `.old` copies and the staging folder
/// is the ordinary case; the branch that matters is the other one. Where a
/// binary's live name is *missing* and only its `.old` copy exists, that copy
/// is renamed back rather than deleted — [`swap::swap_in`] cannot leave the
/// install in that state, because its rollback closes the gap, but something
/// that stops the process outright between two renames can, and then the
/// `.old` file is the only copy of that program in existence.
///
/// A restore is not the same as a completed update, and this function has no
/// way to say so: any binary earlier in [`swap::BINARIES`] has already moved to
/// the new build, and the same pass deletes the staging folder the rest of the
/// payload was sitting in, so the install is left mixed-version and the update
/// has to be run again. A vacated `trix-ui.exe` cannot be repaired here at all,
/// since this only ever runs from inside `trix-ui.exe`. `swap::cleanup`'s own
/// doc has the full account.
///
/// Called once at startup, before the window opens and before the daemon
/// supervisor starts — the restore branch is the only thing that puts back a
/// `trix-daemon.exe` an interrupted update renamed away, and a supervisor
/// started first would be handed a moment where that binary is genuinely gone.
pub fn clean_up_after_update() {
    if let Ok(dir) = swap::install_dir() {
        swap::cleanup(&dir);
    }
}

/// The version of this build. Every crate in the workspace carries the same one.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The guard of [`open_releases_page`], as its own function so a test can ask
/// it the question without a browser opening behind every case that passes.
///
/// The prefix carries the `/` after the host, and that is what makes it a host
/// check as well as a path check: `https://github.com@evil.example/…` has no
/// `/` there, so it cannot match however the rest of the URL is arranged.
fn is_releases_page(url: &str) -> bool {
    url.starts_with(RELEASES_URL)
}

/// Opens a Trix releases page in the user's own browser.
///
/// The shell does it, so it lands in whatever browser the user actually uses.
/// `url` comes from a window and, for "What's new", from the release feed before
/// that — so it is checked against [`RELEASES_URL`] rather than trusted, and a
/// URL that does not start with it is refused without being passed to anything.
pub fn open_releases_page(url: &str) -> Result<(), String> {
    if !is_releases_page(url) {
        return Err(format!("{url} is not a Trix releases page, so nothing was opened"));
    }
    // `ShellExecuteW` reports failure as a value <= 32, which is the whole of
    // its error contract -- it is a HINSTANCE for historical reasons and never
    // a handle worth keeping.
    let url = windows::core::HSTRING::from(url);
    let result = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            &url,
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err("Windows could not open your browser".to_string());
    }
    Ok(())
}

/// Asks GitHub for a newer Trix.
///
/// `Ok(None)` is the common answer and is not shown to the user unless they
/// asked. A failed check returns `Err` and reports [`UpdateState::Failed`]; a
/// window shows either only for a manual "Check now" and discards both for an
/// automatic one, because the user did not ask to check for updates, they asked
/// to open a clip recorder.
///
/// Discarded really does mean gone. A window carries no logger, and under
/// `windows_subsystem = "windows"` there is no console to print to either, so
/// the returned `Err` and the report are the only two places a failed check
/// exists at all — which is also why both are produced rather than one.
pub fn check_for_update(report: &dyn Fn(UpdateState)) -> Result<Option<Release>, String> {
    let report = unless_installing(report);
    report(UpdateState::Checking);
    reported(&report, look_for_a_newer_release(&report))
}

fn look_for_a_newer_release(report: &dyn Fn(UpdateState)) -> Result<Option<Release>, String> {
    let body = download::fetch_text(check::RELEASE_API)?;
    let found = check::newer_release(&body, current_version())?;
    report(match &found {
        Some(release) => UpdateState::Available { release: release.clone() },
        None => UpdateState::UpToDate,
    });
    Ok(found)
}

/// Downloads, verifies, stops the recorder, swaps, puts the recorder back, and
/// arranges for the app to be started again.
///
/// **`Ok` means: exit now.** The new build is in place and `trix.exe` is waiting
/// for this process to end before it starts it. One at a time — see
/// [`INSTALLING`].
pub fn install(
    supervisor: &Supervisor,
    release: &Release,
    report: &dyn Fn(UpdateState),
) -> Result<(), String> {
    // Claimed before anything else, so a double-clicked Install cannot get two
    // runs as far as the shared staging directory.
    //
    // Refused with a bare `Err` rather than through `reported`, and this is the
    // one place in this module that is right. `reported` exists because an `Err`
    // with no report leaves the progress bar sitting where it stopped -- but
    // here the bar is not stopped, it is being driven by the install that is
    // actually running. A `Failed` would paint a failure over a download
    // proceeding normally: an answer about the second press, told as a lie
    // about the first.
    let Some(guard) = InstallGuard::claim() else {
        return Err("Trix is already installing an update.".to_string());
    };
    reported(report, replace_this_build(supervisor, release, report))?;
    // Kept for good once it worked. This process is the previous build now, and
    // until it exits it must neither install again, nor start a recorder, nor
    // let a check write over "Restarting".
    std::mem::forget(guard);
    Ok(())
}

/// Starts the recorder again, if it was running when this update went to stop
/// it and the `trix-daemon.exe` on disk is a file Trix may safely map.
///
/// `stopped` rather than an unconditional relaunch: a user who had the
/// recorder off before pressing Install must not find it on afterwards. The
/// update restores the state it found, it does not choose a new one.
///
/// `stranded` is the second half, and it is only ever true after a swap that
/// failed *and* could not put itself back — see
/// [`a_failed_swap_stranded_the_daemon`], which is the one thing allowed to
/// answer it. Launching then would map the new `trix-daemon.exe` while
/// [`swap::swap_in`]'s own message is asking the user to rename
/// `trix-daemon.exe.old` over that very file; on Windows that rename is
/// `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`, which has to delete the
/// target, and a mapped image cannot be deleted. The user would follow Trix's
/// instructions exactly and get a sharing violation, on the one recovery path
/// this project has decided is manual. It would also leave a new-build daemon
/// talking to an old-build `trix-ui.exe` over the control protocol.
///
/// `launch` is injected rather than the `&Supervisor` it comes from, for the
/// reason `daemon.rs`'s `wait_until_gone` takes its probe and `swap.rs`'s
/// `Rename` takes its rename: the decision is the part worth pinning, and a
/// regression in either direction here is silent — a recorder left off after
/// an update that worked, or switched on for a user who had it off.
fn put_the_recorder_back(stopped: bool, stranded: bool, launch: &dyn Fn()) {
    if stopped && !stranded {
        launch();
    }
}

/// Whether a swap that *failed* left `trix-daemon.exe` holding the new build.
///
/// Only meaningful after [`swap::swap_in`] has returned `Err`, and deliberately
/// not a question that can be asked at any other moment: a swap that worked
/// leaves a `trix-daemon.exe.old` too, on purpose, for [`swap::cleanup`] to
/// remove at the next launch. What gives the file its meaning here is the
/// failure beside it. `swap_in`'s rollback restores every name it vacated and
/// leaves no `.old` behind when it succeeds — `swap.rs`'s own
/// `assert_install_is_untouched` pins exactly that — so after a failure this
/// file is present only when the rollback could not put the old daemon back.
///
/// That is precise on every sub-case, including a failure before
/// `trix-daemon.exe` was ever moved aside: no `.old` was created there either,
/// the live binary is untouched, and relaunching it is right.
///
/// Read off the install directory rather than out of the returned message.
/// `swap_in`'s copy already says which shape it is in, but that string is
/// written for a person, and matching on it would make the recorder's
/// behaviour depend on wording another module is free to improve.
fn a_failed_swap_stranded_the_daemon(install: &Path) -> bool {
    install.join(format!("{DAEMON_EXE}{}", swap::OLD_SUFFIX)).exists()
}

fn replace_this_build(
    supervisor: &Supervisor,
    release: &Release,
    report: &dyn Fn(UpdateState),
) -> Result<(), String> {
    // What this release claims about itself, settled before a byte of it is
    // fetched. `release` is whatever the window passed in, which is not
    // necessarily what `check_for_update` built -- in the Tauri window it has
    // been through a webview in between. The version it names, whether it is an
    // upgrade at all, and where its files live are three separate claims, and
    // the host allowlist further down can check none of them -- it cannot even
    // tell this repository's releases from anyone else's, because both are
    // `github.com`. The asset filename comes back from that check rather than
    // being built here, so the name every later step keys off cannot exist
    // before the version has been vouched for.
    let zip_name = release.asset_to_install(current_version())?;

    // Then the preflight, in the order that costs least to refuse. Recording
    // first: a user mid-session must be told to stop, not have the recorder
    // pulled out from under them.
    //
    // Asked only while the socket is actually up, because a socket is the only
    // way to ask it at all: "armed" is the daemon's own answer about its own
    // state, not something observable from out here. The app is fully usable
    // with the daemon down -- that is what spec §4.5's "not running" panel is
    // for, and it is also the state a user is in when the daemon is the thing
    // that is broken. Letting a disconnected socket answer here would make the
    // one build that could fix that the one build that cannot be installed,
    // and it would refuse with "not connected to the Trix daemon", which says
    // nothing about the update the user just asked for.
    //
    // `is_connected` is not the same question as "is a daemon running", and
    // this is the only place it is allowed to stand in for it. The supervisor
    // reconnects with backoff, so a perfectly live daemon reads as
    // disconnected for seconds at a time and this check is simply skipped
    // then. The swap guard below must not be skipped in that window, so it
    // asks `pipe_exists` instead, and it re-asks this one on the way past.
    if supervisor.is_connected() {
        let status = supervisor.call("status", Map::new())?;
        if status.get("armed").and_then(Value::as_bool) == Some(true) {
            return Err("Stop recording before updating Trix.".into());
        }
    }

    let dir = swap::install_dir()?;
    swap::writable(&dir)?;

    let staging = dir.join(swap::STAGING);
    // A staging folder from an update that failed before cleanup ran. Safe to
    // remove outright only because `INSTALLING` guarantees no other install is
    // downloading into it right now.
    let _ = std::fs::remove_dir_all(&staging);

    let zip_path = staging.join("download").join(&zip_name);

    download::fetch_to_file(&release.zip_url, &zip_path, &|received, total| {
        report(UpdateState::Downloading { received, total });
    })?;

    report(UpdateState::Verifying);
    let sums = download::fetch_text(&release.sums_url)?;
    verify::check(&zip_path, &sums, &zip_name)?;

    let payload = swap::unpack(&zip_path, &staging.join("staged"))?;
    verify_payload_version(&payload, &release.version)?;

    report(UpdateState::Installing);

    // Whether the recorder was running when this update went to stop it, which
    // is half of what earns it a relaunch below. A user who pressed Install
    // with the daemon already stopped must not find it running afterwards.
    let mut stopped_the_recorder = false;

    // `pipe_exists`, not `is_connected`: the question here is whether a daemon
    // is *running*, and a running daemon this app has momentarily lost its
    // socket to is still running. Getting that wrong is silent rather than
    // loud, which is what makes it worth the extra care -- Windows lets a
    // running executable be renamed (the loader opens images with
    // FILE_SHARE_DELETE), so `swap_in` would succeed, report success, and
    // leave the old daemon executing out of `trix-daemon.exe.old` with the new
    // UI talking to it. `swap::cleanup` cannot delete a mapped image either,
    // so the next launch would not fix it, and the user would be told they had
    // been updated while the capture daemon was the previous build.
    if daemon::pipe_exists() {
        // The preflight above could not ask this if the socket happened to be
        // down when the user pressed Install. By now it may well be up, and
        // this is the last moment before the recorder is shut down under
        // whatever it was doing. A call that fails tells us nothing either way
        // and is left to `stop` below, which reports the real problem.
        if let Ok(status) = supervisor.call("status", Map::new())
            && status.get("armed").and_then(Value::as_bool) == Some(true)
        {
            return Err("Stop recording before updating Trix.".into());
        }

        // A daemon can leave between the check above and this call -- an idle
        // one exiting on its own, the user quitting it from the tray -- and
        // `stop` would then fail for want of anything to stop. Asking again is
        // what tells the two apart: nothing owns the pipe any more, so there
        // was nothing left to stop and the update carries on; something still
        // does, so the failure is real and swapping under it is exactly what
        // this guard exists to prevent.
        if let Err(e) = supervisor.stop()
            && daemon::pipe_exists()
        {
            // The message speaks only about the files, and has to. `stop` can
            // reach `TerminateProcess` and still return `Err`: its
            // post-terminate poll is two seconds, against a capture stack this
            // crate documents taking about ten to let go, so the recorder can
            // be dead and the pipe still resolving when this line is reached.
            // "Nothing was changed" would be read by a user whose recorder had
            // just been killed. What is true in every shape this branch can be
            // produced in is that no program of Trix's was replaced.
            return Err(format!(
                "{e}. The Trix recorder has to stop before its program can be replaced, so none \
                 of Trix's programs were replaced."
            ));
        }
        // Past this line a daemon was running when this block started and is
        // not now. Set here rather than only on the clean `stop()` -- the
        // branch above has already established that nothing owns the pipe any
        // more, which is the same outcome by a rougher road.
        //
        // Not necessarily an outcome this update caused, and the guard above
        // is there precisely because that cannot be known: an idle daemon
        // exiting on its own, or a user quitting it from the tray, lands here
        // too and gets switched back on below. That is more than
        // `put_the_recorder_back` promises -- it restores the state it found
        // rather than choosing a new one -- and it is the defensible half of
        // the trade. The window is a few hundred milliseconds; the other side
        // of it is leaving the recorder off after an update that stopped it,
        // every time.
        stopped_the_recorder = true;
    }
    // The relaunch's error is dropped, and there is nowhere better for it to
    // go. On the success path a failed relaunch must not turn an update that
    // worked into a reported failure, and on the failure path `swap_in`'s own
    // message is already the thing the user has to act on -- its
    // stranded-install branch asks them to rename files by hand, and appending
    // a second problem after that would bury it. A window has no logger and no
    // console either. What a dropped error actually costs is bounded: the app
    // is left showing spec §4.5's "not running" panel, which is the same panel
    // the user was looking at a moment ago and the one screen in Trix whose
    // entire content is a button that starts the recorder.
    //
    // Not `supervisor.launch()`, which is the answer to a person pressing that
    // button and refuses for as long as this function runs.
    let relaunch = || {
        let _ = daemon::start_recorder();
    };

    // `swap_in`'s message, passed through exactly as it comes. It already ends
    // by telling the user where they stand, and it says two different things:
    // "the version you were running is still installed" when the rollback
    // worked, and a repair procedure -- including the warning that dropping a
    // ".old" suffix can overwrite a working file rather than fill a gap --
    // when it did not. Appending anything about Trix being unchanged would
    // contradict the second, and it would be the last thing the user reads.
    if let Err(e) = swap::swap_in(&dir, &payload) {
        // A rollback that worked has put the old binaries back, so the old
        // daemon is once again the right thing to be running -- and the copy
        // above talks only about files, so a user reading "the version you
        // were running is still installed" would have no idea their recorder
        // had been switched off underneath it. A rollback that could not put
        // `trix-daemon.exe` back is the opposite case, and the only thing that
        // separates the two out here is what is on disk.
        put_the_recorder_back(
            stopped_the_recorder,
            a_failed_swap_stranded_the_daemon(&dir),
            &relaunch,
        );
        return Err(e);
    }
    // After the swap, so it is the new `trix-daemon.exe` that starts. Before
    // the relaunch of this app rather than after, because `restart-ui` starts
    // `trix-ui.exe` and nothing else: without this line every successful
    // update ended with the recorder off and the "not running" panel on
    // screen, which is not the state the user handed over.
    //
    // Not stranded, and that is a statement about the swap rather than about
    // the folder. `swap_in` returned `Ok`, so every rename completed and
    // `trix-daemon.exe` holds the build that was just installed -- while a
    // `trix-daemon.exe.old` does sit beside it, because a clean swap always
    // leaves one for `swap::cleanup` to remove at the next launch. Asking
    // `a_failed_swap_stranded_the_daemon` here would therefore refuse the
    // relaunch after every successful update, which is why the discriminator
    // is computed on the failure path and nowhere else.
    put_the_recorder_back(stopped_the_recorder, false, &relaunch);

    report(UpdateState::Restarting);
    let helper = dir.join("trix.exe");
    use std::os::windows::process::CommandExt as _;
    std::process::Command::new(&helper)
        .args(restart_args(std::process::id()))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        // Everything is already in place by the time this can fail, so the
        // message says so: the user has the new version, and the only thing
        // left undone is the part they can do themselves.
        .map_err(|e| {
            format!(
                "Trix was updated but could not restart itself: {e}. Close Trix and start it \
                 again to use the new version."
            )
        })?;
    Ok(())
}

/// Asks the staged `trix.exe` what version it is.
///
/// The same question `ship-zip.ps1` asks before it will write a zip, asked
/// again before installing. It costs one process spawn and it is the only check
/// that compares the *binaries* against the version being promised, rather than
/// comparing one piece of metadata with another.
fn verify_payload_version(payload: &Path, expected: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;

    let output = std::process::Command::new(payload.join("trix.exe"))
        .arg("--version")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("the downloaded update could not be checked: {e}"))?;
    let reported = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if reported == format!("trix {expected}") {
        Ok(())
    } else {
        Err(format!(
            "the downloaded update reports itself as {reported:?} rather than trix {expected}, \
             so it was not installed"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// [`INSTALLING`] is one flag for the whole process, and tests share a
    /// process. Held by every test that depends on it.
    fn the_flag_to_itself() -> MutexGuard<'static, ()> {
        static TESTS: Mutex<()> = Mutex::new(());
        TESTS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A release shaped like one `check::newer_release` produces.
    fn a_release() -> Release {
        const RELEASES: &str = "https://github.com/tnhnblgl/trix/releases";
        Release {
            version: "0.5.0".to_string(),
            notes_url: format!("{RELEASES}/tag/v0.5.0"),
            zip_url: format!("{RELEASES}/download/v0.5.0/trix-v0.5.0-win-x64.zip"),
            sums_url: format!("{RELEASES}/download/v0.5.0/SHA256SUMS.txt"),
            size: 3_400_000,
        }
    }

    /// Both links the banner offers must survive the guard, or the fix for
    /// the dead links is a fix for nothing.
    #[test]
    fn the_pages_the_banner_links_to_are_opened() {
        let release = a_release();
        assert!(is_releases_page(&release.notes_url));
        assert!(is_releases_page(check::RELEASES_URL));
    }

    /// `notes_url` arrives from the release feed and is handed back by a
    /// window, so it reaches `ShellExecuteW` as a string from the network.
    /// The prefix carries the `/` after the host, which is what stops a
    /// userinfo trick (`https://github.com@evil.example/…`) from matching.
    #[test]
    fn a_page_that_is_not_ours_is_not_opened() {
        for url in [
            "https://evil.example/",
            "https://github.com/attacker/trix/releases",
            "http://github.com/tnhnblgl/trix/releases",
            "https://github.com@evil.example/tnhnblgl/trix/releases",
            "file:///C:/Windows/System32/cmd.exe",
            "",
        ] {
            assert!(!is_releases_page(url), "{url} must not be opened");
        }
    }

    /// That an actual browser opens, which no assertion above reaches. Ignored
    /// because it opens one:
    ///
    /// ```text
    /// cargo test -p trix-client --lib -- --ignored really_opens_a_browser
    /// ```
    #[test]
    #[ignore = "opens a real browser window"]
    fn the_releases_page_really_opens_a_browser() {
        open_releases_page(RELEASES_URL).expect("Windows should open the releases page");
    }

    /// The Tauri window's frontend switches on `state`, so these strings are a
    /// contract with the webview, not debug output. Renaming one silently stops
    /// a banner rendering.
    #[test]
    fn every_state_serialises_under_the_name_the_frontend_matches() {
        let cases = [
            (UpdateState::Checking, "checking"),
            (UpdateState::UpToDate, "up-to-date"),
            (UpdateState::Available { release: a_release() }, "available"),
            (UpdateState::Downloading { received: 1, total: 2 }, "downloading"),
            (UpdateState::Verifying, "verifying"),
            (UpdateState::Installing, "installing"),
            (UpdateState::Restarting, "restarting"),
            (UpdateState::Failed { message: "x".into() }, "failed"),
        ];
        for (state, name) in cases {
            let json = serde_json::to_value(&state).expect("serialises");
            assert_eq!(json.get("state").and_then(|v| v.as_str()), Some(name));
        }
    }

    #[test]
    fn downloading_carries_both_numbers_the_progress_bar_needs() {
        let json = serde_json::to_value(UpdateState::Downloading { received: 40, total: 100 })
            .expect("serialises");
        assert_eq!(json.get("received").and_then(|v| v.as_u64()), Some(40));
        assert_eq!(json.get("total").and_then(|v| v.as_u64()), Some(100));
    }

    /// `trix-ui` hands its frontend a `Release` and takes one straight back, so
    /// the struct has to survive a round trip through JavaScript. Serialising it
    /// is not enough on its own -- without the matching `Deserialize`, its
    /// `update_install` command does not compile at all, and with only one side
    /// of the pair kept in step a renamed field would land as an "invalid args"
    /// string from Tauri rather than as anything the banner could explain.
    #[test]
    fn a_release_survives_the_round_trip_through_the_webview() {
        let release = a_release();
        let json = serde_json::to_string(&release).expect("serialises");
        let back: Release = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(back, release, "what the webview hands back must be what it was given");

        // Spelled out as literals rather than derived from the struct, which
        // is the only way a test can notice a renamed field: a round trip
        // through this crate's own `Serialize`/`Deserialize` agrees with
        // itself whatever the names are, while the banner is written against
        // these five strings and would quietly stop finding one.
        let value: Value = serde_json::from_str(&json).expect("is JSON");
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("a Release is a JSON object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["notes_url", "size", "sums_url", "version", "zip_url"],
            "these are the field names the webview reads; renaming one is a frontend change too"
        );
    }

    /// Two installs cannot run at once, and a finished one gives the flag back
    /// however it finished.
    ///
    /// The second half is the one worth pinning: an install is a dozen `?`s
    /// long, and a guard that only cleared itself on the success path would
    /// leave a failed update refusing every retry -- and `Supervisor::launch`
    /// refusing to start the recorder -- for the rest of the process's life.
    #[test]
    fn a_second_install_is_refused_while_the_first_is_running() {
        let _alone = the_flag_to_itself();
        let first = InstallGuard::claim().expect("no other test holds it");
        assert!(install_in_progress(), "this is what Supervisor::launch reads");
        assert!(InstallGuard::claim().is_none(), "a second install must not start");
        assert!(install_in_progress(), "and being refused must not end the first one");

        drop(first);
        assert!(!install_in_progress(), "and a finished install must give it back");
        assert!(InstallGuard::claim().is_some(), "so the next one is allowed");
    }

    /// What `report` was told, as `(a report callback, a way to read it)`.
    struct Reports(std::cell::RefCell<Vec<UpdateState>>);

    impl Reports {
        fn new() -> Self {
            Self(std::cell::RefCell::new(Vec::new()))
        }

        fn add(&self, state: UpdateState) {
            self.0.borrow_mut().push(state);
        }

        fn all(&self) -> Vec<UpdateState> {
            self.0.borrow().clone()
        }
    }

    /// The second press of a double-clicked Install. It is answered, and the
    /// progress bar of the first one never hears of it.
    #[test]
    fn a_refused_second_install_says_so_without_touching_the_progress_bar() {
        let _alone = the_flag_to_itself();
        let _first = InstallGuard::claim().expect("no other test holds it");
        let reports = Reports::new();

        let refused = install(&Supervisor::unconnected(), &a_release(), &|s| reports.add(s));

        assert_eq!(refused, Err("Trix is already installing an update.".to_string()));
        assert_eq!(reports.all(), [], "a failure here would be a lie about the first install");
        assert!(install_in_progress(), "and the first one is still the one running");
    }

    /// `a_release` is 0.5.0 and so never newer than this build, which makes this
    /// an install that fails before it touches the network or a file.
    #[test]
    fn a_failed_install_is_reported_once_and_can_be_tried_again() {
        let _alone = the_flag_to_itself();
        let reports = Reports::new();

        let message = install(&Supervisor::unconnected(), &a_release(), &|s| reports.add(s))
            .expect_err("a downgrade is not installed");

        assert_eq!(reports.all(), [UpdateState::Failed { message }]);
        assert!(!install_in_progress(), "a failed install must not block the next one");
    }

    /// A check is a network round trip long, so an install can begin under it.
    /// Its answer must then not be written over the progress the user watches.
    #[test]
    fn a_check_that_ends_during_an_install_keeps_quiet() {
        let _alone = the_flag_to_itself();
        let reports = Reports::new();
        let tell = |s| reports.add(s);
        let report = unless_installing(&tell);
        let offline = || Err::<(), _>("GitHub could not be reached".to_string());

        let installing = InstallGuard::claim().expect("no other test holds it");
        report(UpdateState::UpToDate);
        assert!(reported(&report, offline()).is_err(), "whoever asked still gets the answer");
        assert_eq!(reports.all(), []);

        drop(installing);
        assert!(reported(&report, offline()).is_err());
        assert_eq!(
            reports.all(),
            [UpdateState::Failed { message: "GitHub could not be reached".to_string() }],
            "asked at each report, not once at the start"
        );
    }

    /// While an update replaces `trix-daemon.exe` the window says "not running"
    /// and offers to start it. Taking that offer has to be refused: Windows lets
    /// a running program be renamed, so the old recorder would run on out of
    /// `trix-daemon.exe.old` after an update that reports success.
    #[test]
    fn the_recorder_cannot_be_started_during_an_install() {
        let _alone = the_flag_to_itself();
        let supervisor = Supervisor::unconnected();

        let installing = InstallGuard::claim().expect("no other test holds it");
        let refused = supervisor.launch().expect_err("not during an install");
        assert!(refused.contains("installing an update"), "{refused}");

        // There is no trix-daemon.exe beside a test binary, so this fails too,
        // but for a reason that has nothing to do with updates.
        drop(installing);
        let missing = supervisor.launch().expect_err("nothing to start here");
        assert!(missing.contains("trix-daemon.exe is not beside the app"), "{missing}");
    }

    /// Both questions `put_the_recorder_back` answers, and both fail silently
    /// when they are answered wrong: a recorder left off after an update that
    /// stopped it, a recorder switched on for a user who had it off, or a new
    /// `trix-daemon.exe` mapped into memory while the user is being asked to
    /// rename a file over it.
    #[test]
    fn the_recorder_comes_back_only_when_this_update_stopped_it_and_nothing_is_stranded() {
        for (stopped, stranded, expected) in
            [(true, false, 1), (false, false, 0), (true, true, 0), (false, true, 0)]
        {
            let launches = std::cell::Cell::new(0);
            put_the_recorder_back(stopped, stranded, &|| launches.set(launches.get() + 1));
            assert_eq!(
                launches.get(),
                expected,
                "stopped={stopped}, stranded={stranded} must launch the recorder {expected} times"
            );
        }
    }

    /// The discriminator itself, against real files. It is deliberately narrow:
    /// the daemon is the only binary the updater starts, so it is the only one
    /// whose `.old` file can be turned into a sharing violation by a relaunch.
    /// A `trix.exe.old` left behind by the same failure is the user's to repair
    /// and no reason to leave their recorder off.
    #[test]
    fn only_a_stranded_trix_daemon_holds_the_recorder_back() {
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Scratch(std::env::temp_dir().join(format!(
            "trix-update-stranded-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("scratch dir");

        assert!(
            !a_failed_swap_stranded_the_daemon(&dir.0),
            "a rollback that worked leaves no .old files at all"
        );

        std::fs::write(dir.0.join(format!("trix.exe{}", swap::OLD_SUFFIX)), "old trix.exe")
            .expect("write");
        assert!(
            !a_failed_swap_stranded_the_daemon(&dir.0),
            "another binary stranded is not a reason to leave the recorder off"
        );

        std::fs::write(dir.0.join(format!("{DAEMON_EXE}{}", swap::OLD_SUFFIX)), "old daemon")
            .expect("write");
        assert!(
            a_failed_swap_stranded_the_daemon(&dir.0),
            "this is the file swap_in's repair procedure asks the user to rename back"
        );
    }

    /// The command line `trix.exe` is relaunched with, pinned from this side.
    ///
    /// `crates/trix-cli/src/main.rs` pins that `trix.exe` parses exactly this;
    /// nothing links the two crates, so without this test this half could be
    /// changed with every suite in the workspace still green and the only
    /// symptom an updated install with no running app.
    #[test]
    fn the_relaunch_sends_the_command_line_trix_exe_parses() {
        assert_eq!(
            restart_args(4321),
            ["restart-ui", "--wait-pid", "4321"],
            "trix-cli's restart_ui_parses_the_flag_the_updater_sends is the other half of this"
        );
    }
}
