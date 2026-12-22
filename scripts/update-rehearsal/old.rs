//! The window of a 1.x in which somebody presses Update, without the window.
//!
//! Everything that decides anything is what users have on their computers: `update/`,
//! `daemon.rs`, `pipe.rs` and `pipe_reader.rs` come out of git, from the release that is
//! rehearsed, and only the address in them has been changed. See `update-rehearsal.ps1`.

#![allow(dead_code)]

use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use tauri::{AppHandle, State};

mod daemon;
mod pipe;
mod pipe_reader;
mod update;

fn main() {
    // In the order of the real one: `main.rs`, `setup`.
    update::clean_up_after_update();
    let supervisor: Arc<daemon::Supervisor> = daemon::Supervisor::start(AppHandle);
    // A person takes longer than that.
    std::thread::sleep(Duration::from_millis(1500));
    match now(update::update_check(AppHandle)) {
        Ok(None) => println!("nothing to offer"),
        Ok(Some(release)) => {
            println!("offers {}", release.version);
            // Comes back only if it failed.
            let failed = now(update::update_install(AppHandle, State(&supervisor), release));
            println!("failed: {}", failed.unwrap_err());
        }
        Err(why) => println!("could not look: {why}"),
    }
}

/// Nothing in here waits for anything: see `tauri.rs`.
fn now<T>(what: impl Future<Output = T>) -> T {
    match pin!(what).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("it waits for something"),
    }
}
