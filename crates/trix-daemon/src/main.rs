//! `trix-daemon.exe`, the recorder as a program of its own. All of it is in the
//! library half, where `Trix.exe` finds the same recorder from 2.0 on.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Context as _;
use trix_daemon::{programs::Programs, run};

fn main() -> anyhow::Result<()> {
    run::init_logging();
    let exe = std::env::current_exe().context("could not find this program's path")?;
    run::run(Programs::separate(&exe))
}
