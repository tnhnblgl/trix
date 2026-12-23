//! `Trix.exe --share`: sends one clip to Discord, or does one other thing there,
//! and ends.
//!
//! The recorder starts it. Neither a graphics driver that hangs nor a slow
//! connection can disturb a recording from in here, and nothing of either stays
//! in the recorder's memory. `trix_core::share` has what the two say to each
//! other.

mod address;
mod body;
mod discord;
mod sealed;
mod work;

pub use address::Address;
pub use discord::{Discord, Known, Message, Trouble};
pub use sealed::seal;

/// What `Trix.exe --share` is.
pub fn run() -> ! {
    work::run(&Discord::new())
}

/// The same with another Discord, for the tests.
pub fn run_with(discord: &Discord) -> ! {
    work::run(discord)
}
