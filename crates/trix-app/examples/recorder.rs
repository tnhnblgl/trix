//! The recorder with another program to send clips with than itself, for
//! `tests/sharing.rs`: `Trix.exe --share` speaks to the real Discord and to nobody else.

use std::path::Path;

use anyhow::Context as _;
use trix_daemon::{programs::Programs, run};

fn main() -> anyhow::Result<()> {
    run::init_logging();
    let exe = std::env::current_exe()?;
    let helper = std::env::var_os("TRIX_HELPER").context("which program sends the clips?")?;
    run::run(Programs::single(&exe).sending_with(Path::new(&helper)))
}
