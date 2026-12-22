//! Trix without its window, for `scripts/update-rehearsal.ps1`.
//!
//! An update ends with a window that opens, and nobody wants one that opens by itself
//! while they work. All the rest is Trix as it is: what it takes itself for, how it waits
//! for the old window, the recorder, and what it clears away.
//!
//! `%TRIX_NO_WINDOW%` names a file. Whatever happens in place of a window is written there,
//! line by line. With `--update` somebody presses Update as soon as it is open. With
//! `--broken` it ends the way gpui does on a computer that cannot draw it.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::sync::mpsc;
use std::time::Duration;

use trix_client::daemon::{Notice, RecorderProgram, Supervisor, pipe_exists};
use trix_client::update;

#[path = "../src/leftovers.rs"]
mod leftovers;
#[path = "../src/role.rs"]
mod role;
#[path = "../src/start.rs"]
mod start;
#[path = "../src/trouble.rs"]
mod trouble;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long it stays open: until everything has been cleared away, and a little longer.
const OPEN: Duration = Duration::from_secs(8);

fn main() -> anyhow::Result<()> {
    start::trix(|recorder, opened| {
        if told("--broken") {
            panic!("no Direct3D device");
        }
        // What goes wrong is written down as well. Trix would show a message box.
        if let Err(why) = no_window(recorder, opened) {
            note(&format!("failed: {why}"));
        }
        Ok(())
    })
}

fn told(wanted: &str) -> bool {
    std::env::args_os().any(|arg| arg == wanted)
}

fn no_window(recorder: RecorderProgram, opened: Box<dyn FnOnce() + Send>) -> Result<(), String> {
    let beside = if pipe_exists() { "a recorder" } else { "no recorder" };
    note(&format!("{VERSION} opens as {} beside {beside}", recorder.program.display()));
    std::thread::spawn(opened);

    let (say, said) = mpsc::channel();
    let supervisor = Supervisor::start_with(recorder, move |notice| {
        if let Notice::Connected { status, .. } = notice {
            let _ = say.send(status["version"].as_str().unwrap_or_default().to_string());
        }
    });
    supervisor.ensure()?;
    // As the real window does it: the recorder of another version makes room for ours. It
    // does not go by the version alone, but here that is enough.
    loop {
        let version = said.recv_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
        note(&format!("recorder {version}"));
        if version == VERSION {
            break;
        }
        supervisor.stop()?;
        supervisor.ensure()?;
    }

    if told("--update") {
        match update::check_for_update(&|_| ())? {
            None => note("up to date"),
            Some(release) => {
                note(&format!("found {}", release.version));
                update::install(&supervisor, &release, &|state| {
                    if !matches!(state, update::UpdateState::Downloading { .. }) {
                        note(&format!("{state:?}"));
                    }
                })?;
                // `Ok` means: exit now.
                return Ok(());
            }
        }
    }
    std::thread::sleep(OPEN);
    Ok(())
}

fn note(line: &str) {
    let file =
        std::env::var_os("TRIX_NO_WINDOW").unwrap_or_else(|| OsString::from("no-window.txt"));
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(file, "{line}");
    }
}
