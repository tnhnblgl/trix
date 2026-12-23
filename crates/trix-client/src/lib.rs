//! `trix-client`: everything a Trix window does apart from being a window.
//!
//! Finding the recorder, talking to it, starting it, updating Trix, and showing what was
//! posted on Discord.
//!
//! Nothing in here knows what a window is. A window hands over a callback and
//! gets told: [`daemon::Notice`] about the recorder, [`update::UpdateState`]
//! about an update.
//!
//! No UI toolkit and no `trix-core`; `scripts/ui-isolation.ps1` checks both.
//! The second rule is older than this crate. It is the only thing that keeps
//! the protocol honest enough for a window somebody else writes to be a
//! first-class client.

pub mod daemon;
pub mod peer;
mod pipe;
pub mod post;
mod shell;
pub mod update;
