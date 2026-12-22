//! `Trix.exe`: the window, and behind `--background` the recorder.
//!
//! The only program that links both halves, and all it does is choose one. They
//! run as two processes, so that a window that crashes takes no recording with
//! it, and one that is closed gives all of its memory back.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write as _;

use anyhow::Context as _;
use trix_client::daemon::RecorderProgram;
use trix_daemon::programs::{Programs, RECORDER_ARG};
use trix_daemon::run;

fn main() -> anyhow::Result<()> {
    let told = |wanted: &str| std::env::args_os().skip(1).any(|arg| arg == wanted);

    if told("--version") {
        run::attach_parent_console();
        // Asked by a person or by the updater of 1.x, in the words `trix.exe`
        // has always answered in. Whoever stopped listening has their answer.
        let _ = writeln!(std::io::stdout(), "trix {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let exe = std::env::current_exe().context("could not find this program's path")?;
    if told(RECORDER_ARG) {
        run::init_logging();
        return run::run(Programs::single(&exe));
    }

    // Only for the asking. A window that borrows the terminal it was started
    // from goes when that closes, and with Ctrl+C in it.
    if told("--verbose") || told("-v") {
        run::init_logging();
    }
    trix_window::run(RecorderProgram { program: exe, args: vec![RECORDER_ARG.to_string()] });
    Ok(())
}
