//! In-app updates: check, download, verify, swap, restart.
//!
//! The check is automatic; the install never is. Trix's job is to be running,
//! armed and invisible while somebody plays a game, and a background task that
//! stopped the recorder and replaced its program would do it exactly when the
//! user could least tolerate it. Every entry point here is something the user
//! asked for, and every failure leaves the previous build in place.
//!
//! This is the updater of 2.x, which knows one program. The one in every 1.x
//! since 0.5.3 knows three, and gets a zip of its own as long as it is needed:
//! see `scripts/ship-zip.ps1`.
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
use std::sync::{Mutex, PoisonError};

use crate::daemon::{self, Supervisor};
pub use check::{RELEASES_URL, Release};
pub use swap::{OLD_SUFFIX, rename};

/// Keeps a console off the screen in a debug build, whose programs come with one.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the new Trix is started with, followed by the number of the process it has to
/// wait for. The updater of 1.x says exactly the same, and cannot learn anything else,
/// so this stays as it is for as long as that one is in use.
pub const RESTART: [&str; 2] = ["restart-ui", "--wait-pid"];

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

/// Held while the last update is being cleared away. An install takes it once after it has
/// set [`INSTALLING`]: a clearing that has begun is over by then, and no other one begins.
static CLEANING: Mutex<()> = Mutex::new(());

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

/// Clears away what the last update has left in `folder`: the program before this one, and
/// the download.
///
/// To be called once the new window has been seen. Until then the old program is what
/// somebody goes back to if the new one does not work for them.
///
/// If an update was cut off right between its two renames, there is no `Trix.exe`, and the
/// old one is the only copy there is. Then that one is put back.
///
/// Does nothing while an update is being installed. That uses the same folder, and somebody
/// may well press Update in the seconds before this is called.
pub fn clean_up_after(folder: &Path) {
    let _cleaning = CLEANING.lock().unwrap_or_else(PoisonError::into_inner);
    if !install_in_progress() {
        swap::cleanup(folder);
    }
}

/// The same beside this program.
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

/// Downloads, verifies, stops the recorder, replaces the program, starts the recorder
/// again, and arranges for the window to be opened again.
///
/// Recording is no reason to refuse. Trix records all the time, so a user who had to stop
/// that first would never get an update. What was in the buffer is gone, and a few seconds
/// later it records again.
///
/// **`Ok` means: exit now.** The new build is in place, and waits for this process to end
/// before it opens its window. One at a time — see [`INSTALLING`].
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

fn replace_this_build(
    supervisor: &Supervisor,
    release: &Release,
    report: &dyn Fn(UpdateState),
) -> Result<(), String> {
    // What this release claims about itself, settled before a byte of it is
    // fetched. `release` is whatever the window passed in, which is not
    // necessarily what `check_for_update` built. The version it names, whether it is an
    // upgrade at all, and where its files live are three separate claims, and
    // the host allowlist further down can check none of them -- it cannot even
    // tell this repository's releases from anyone else's, because both are
    // `github.com`. The asset filename comes back from that check rather than
    // being built here, so the name every later step keys off cannot exist
    // before the version has been vouched for.
    let zip_name = release.asset_to_install(current_version())?;

    let dir = swap::install_dir()?;
    swap::writable(&dir)?;

    drop(CLEANING.lock().unwrap_or_else(PoisonError::into_inner));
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

    // Whether this update has stopped a recorder. Whoever had none running must not find
    // one afterwards.
    let mut stopped = false;

    // `pipe_exists`, not `is_connected`: the question here is whether a recorder is
    // *running*, and one that this window has lost its connection to for a moment still
    // is. Getting that wrong would not be noticed. Windows lets a running program be
    // renamed, so the update would report success, and the old recorder would run on out
    // of `Trix.exe.old`.
    if daemon::pipe_exists() {
        // It finishes a clip that is being saved, and lets go of the graphics driver.
        //
        // One can also leave between that question and this call, and then there is
        // nothing left to stop. Asking again tells the two apart.
        if let Err(e) = supervisor.stop()
            && daemon::pipe_exists()
        {
            // Nothing is said about the recorder, because nothing is known: it may have
            // been ended the hard way and still hold its name for a while.
            return Err(format!(
                "{e}. The Trix recorder has to stop before its program can be replaced, so Trix \
                 was not updated."
            ));
        }
        stopped = true;
    }

    let swapped = swap::swap_in(&dir, &payload);
    // Either way: it is the new one now, or the old one still. Not left to the new window,
    // which may be slow to open or not open at all, and Trix is there to record.
    //
    // A failure to start it is not told. After an update that worked it must not read as
    // one that did not, and after one that failed there is already something to be done.
    // The window sees that there is no recorder, and brings it back or says so.
    if stopped {
        let _ = supervisor.start_during_an_install();
    }
    swapped?;

    report(UpdateState::Restarting);
    use std::os::windows::process::CommandExt as _;
    std::process::Command::new(dir.join(swap::PROGRAM))
        .args(RESTART)
        .arg(std::process::id().to_string())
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

/// Asks the program that was downloaded what version it is.
///
/// It costs one process, and it is the only check that compares the *program* with the
/// version that was promised, and not one piece of metadata with another.
fn verify_payload_version(payload: &Path, expected: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;

    let output = std::process::Command::new(payload.join(swap::PROGRAM))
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
    use std::sync::MutexGuard;

    use serde_json::Value;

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
            zip_url: format!("{RELEASES}/download/v0.5.0/Trix-0.5.0-Windows.zip"),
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

    /// The new window is open, and somebody presses Update before it has cleared away what
    /// the last one has left. What is being downloaded right then is in the same folder.
    #[test]
    fn nothing_is_cleared_away_under_an_install() {
        let _alone = the_flag_to_itself();
        let folder = std::env::temp_dir().join(format!("trix-clearing-{}", std::process::id()));
        let download = folder.join(swap::STAGING).join("download");
        std::fs::create_dir_all(&download).expect("dir");

        let installing = InstallGuard::claim().expect("no other test holds it");
        clean_up_after(&folder);
        assert!(download.exists(), "it is being filled");
        drop(installing);
        clean_up_after(&folder);
        assert!(!download.exists());
        let _ = std::fs::remove_dir_all(&folder);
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

    /// While an update replaces the program there is no recorder. Starting one has
    /// to be refused: Windows lets a running program be renamed, so the old one
    /// would run on out of `Trix.exe.old` after an update that reports success.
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

    /// The updater of every 1.x says this. No program that is out there can learn
    /// another one, so it must not change here either.
    #[test]
    fn the_new_trix_is_started_in_the_words_of_1x() {
        assert_eq!(RESTART, ["restart-ui", "--wait-pid"]);
    }
}
