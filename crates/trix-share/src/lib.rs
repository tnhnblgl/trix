//! `Trix.exe --share`: sends one clip to Discord, or does one other thing there or asks
//! Steam what a game is, and ends.
//!
//! The recorder starts it. Neither a graphics driver that hangs nor a slow
//! connection can disturb a recording from in here, and nothing of either stays
//! in the recorder's memory. `trix_core::share` has what the two say to each
//! other.

mod address;
mod body;
mod discord;
mod sealed;
mod steam;
mod web;
mod work;

pub use address::Address;
pub use discord::{Discord, Known, Message, Trouble};
pub use sealed::seal;
pub use steam::Steam;

/// What `Trix.exe --share` is.
pub fn run() -> ! {
    work::run(&Discord::new(), &Steam::new())
}

/// The same with another Discord and another Steam, for the tests.
pub fn run_with(discord: &Discord, steam: &Steam) -> ! {
    work::run(discord, steam)
}
