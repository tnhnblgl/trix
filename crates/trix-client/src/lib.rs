//! `trix-client`: everything a Trix window does apart from being a window.
//!
//! Finding the recorder, talking to it, starting it, and updating Trix. Both
//! windows are built on it: the Tauri one (`trix-ui`) and the native one that
//! replaces it in 2.0. Sharing the code is what keeps the two from behaving
//! differently while both exist.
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
pub mod update;
