//! Where a newer Trix comes from.
//!
//! In the program that is GitHub, through `trix-client`. It is behind a trait so
//! that the tests can have a newer Trix without there being one.

use std::sync::Arc;

use trix_client::daemon::Supervisor;
use trix_client::update::{self, Release, UpdateState};

/// All of it takes its time, so nothing of it is for the thread that draws.
pub trait Updater: Send + Sync + 'static {
    /// `None` if this is the newest.
    fn look(&self) -> Result<Option<Release>, String>;

    /// `Ok` means that this window has to go now: the new one waits for that.
    fn install(&self, release: &Release, report: &dyn Fn(UpdateState)) -> Result<(), String>;

    /// One of Trix's own pages, in the user's browser.
    fn open(&self, page: &str) -> Result<(), String>;
}

/// With whoever can stop the recorder while its program is exchanged.
pub struct GitHub(pub Arc<Supervisor>);

impl Updater for GitHub {
    fn look(&self) -> Result<Option<Release>, String> {
        update::check_for_update(&|_| ())
    }

    fn install(&self, release: &Release, report: &dyn Fn(UpdateState)) -> Result<(), String> {
        update::install(&self.0, release, report)
    }

    fn open(&self, page: &str) -> Result<(), String> {
        update::open_releases_page(page)
    }
}
