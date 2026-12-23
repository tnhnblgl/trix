//! What happens when Trix is started. Everything but the window, so that the updates can
//! be rehearsed without one: see `examples/no_window.rs`.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;
use trix_client::daemon::RecorderProgram;
use trix_daemon::programs::{Programs, RECORDER_ARG};
use trix_daemon::run;
use trix_daemon::speed::FullSpeed;

use crate::role::{self, Role};
use crate::{leftovers, trouble};

/// How long after it has opened. By then the window has shown what there is to show, a
/// recorder of 1.x has made room for ours, and the browser the old window was made of has
/// closed as well.
const SETTLED: Duration = Duration::from_secs(5);

/// `window` opens it and returns once it is closed. It is given the recorder to start,
/// and what there is to do as soon as somebody can see it.
pub fn trix(
    window: impl FnOnce(RecorderProgram, Box<dyn FnOnce() + Send>) -> Result<(), String>,
) -> anyhow::Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let told = |wanted: &str| args.iter().any(|arg| arg == wanted);
    let exe = std::env::current_exe().context("could not find this program's path")?;

    match Role::of(&exe, &args) {
        Role::Version => {
            run::attach_parent_console();
            // Asked by a person or by the updater of 1.x, in the words `trix.exe` has
            // always answered in. Whoever stopped listening has their answer.
            let _ = writeln!(std::io::stdout(), "trix {}", env!("CARGO_PKG_VERSION"));
        }
        Role::Recorder => {
            run::init_logging();
            run::run(Programs::single(&exe))?;
        }
        Role::Share => trix_share::run(),
        Role::StandIn { program, args } => {
            if let Err(error) = role::start(&program, &args) {
                trouble::say(&format!("Trix could not be started: {error}"));
            }
        }
        Role::Window { after } => {
            // The recorder sees to that when it starts this. But so do others: the window
            // before this one, after an update.
            let speed = FullSpeed::begin();
            // Only for the asking. A window that borrows the terminal it was started
            // from goes when that closes, and with Ctrl+C in it.
            if told("--verbose") || told("-v") {
                run::init_logging();
            }
            let folder = exe.parent().map(Path::to_path_buf).unwrap_or_default();
            trouble::never_go_without_a_word(folder.clone());
            if let Some(process) = after {
                role::wait_for(process);
            }
            let recorder =
                RecorderProgram { program: exe.clone(), args: vec![RECORDER_ARG.to_string()] };
            let opened = move || {
                std::thread::sleep(SETTLED);
                drop(speed);
                leftovers::clear_away(&exe);
            };
            if let Err(why) = window(recorder, Box::new(opened)) {
                trouble::window_did_not_open(&why, &folder);
            }
        }
    }
    Ok(())
}
